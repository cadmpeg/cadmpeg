// SPDX-License-Identifier: Apache-2.0
//! The stored states between features of a `SolidWorks` partition (§5.4).
//!
//! Feature records name persistent PMARK IDs. The linked main line supplies
//! their regeneration order and the deltas to replay from the partition.

mod join;
mod name_order;
mod resolved;
#[cfg(test)]
mod tests;

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, Annotations, FieldName};
use cadmpeg_ir::design::configuration::DesignConfiguration;
use cadmpeg_ir::design::evaluation::{
    ChainBack, Evaluation, EvaluationStatus, HeldState, StateBase, StateContent,
};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::names::{NameEntry, TopoName};
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::ids::{BodyId, Identity, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::deltas::replay::{MainLine, Written};
use cadmpeg_parasolid::records::deltas::{EventContent, Metadata};
use cadmpeg_parasolid::records::PrimaryRecords;

use super::{
    admit_state, resolved_stateless, stateless, topology_ids, topology_len, GraphState, Reach,
    Scope, StateGraph,
};
use crate::brep::replay_solves::ReplaySolves;
use crate::container::{contains_ascii_case_insensitive, ContainerScan, Section};
use crate::design_v11::names::{Names, Persistent};
use crate::loss::SldprtLossCode;
use crate::records::{FeatureHistory, FeatureInputLane};
use crate::rollback::{StoredMarks, StoredSite};

use self::join::{FeatureIndex, Joined, Prefix};

pub(in crate::design_v11) struct Sources<'a> {
    pub(in crate::design_v11) scan: &'a ContainerScan<'a>,
    pub(in crate::design_v11) histories: &'a [FeatureHistory],
    pub(in crate::design_v11) lanes: &'a [FeatureInputLane],
    pub(in crate::design_v11) marks: &'a StoredMarks<'a>,
    pub(in crate::design_v11) solves: &'a ReplaySolves,
}

pub(in crate::design_v11) struct Latest<'a> {
    pub(in crate::design_v11) joins: Joins<'a>,
    pub(in crate::design_v11) at: &'a Position,
    pub(in crate::design_v11) names: &'a BTreeMap<EntityRef, NameEntry>,
    pub(in crate::design_v11) evaluations: &'a mut [Evaluation],
}

#[derive(Default)]
pub(in crate::design_v11) struct Between {
    pub(in crate::design_v11) evaluations: Vec<Evaluation>,
    pub(in crate::design_v11) records: usize,
    pub(in crate::design_v11) annotations: Annotations,
    /// The operations whose picks resolve in the state before them.
    pub(in crate::design_v11) resolved: Vec<Resolved>,
}

pub(in crate::design_v11) struct Resolved {
    pub(in crate::design_v11) feature: FeatureId,
    pub(in crate::design_v11) operation: FeatureOperation,
    /// The state the picks resolve in.
    at: Evaluated,
    derived: Vec<FieldName>,
}

impl Between {
    /// Keep the resolved picks that read a state of the configuration `active`
    /// alone, and mark what the decoder derived of them. `others` are the
    /// states of the part beside those between features.
    fn settle(&mut self, active: Option<&ConfigurationId>, others: &[Evaluation]) {
        let elsewhere = others
            .iter()
            .chain(&self.evaluations)
            .filter(|evaluation| evaluation.configuration.as_ref() != active)
            .filter(|evaluation| evaluation.content.is_some())
            .map(|evaluation| &evaluation.of)
            .collect::<HashSet<_>>();
        self.resolved
            .retain(|resolved| !elsewhere.contains(&resolved.at));
        let mut annotations = AnnotationBuilder::resume(std::mem::take(&mut self.annotations));
        for resolved in &self.resolved {
            for field in &resolved.derived {
                annotations.derived_field(&resolved.feature, field.clone());
            }
        }
        self.annotations = annotations.build();
    }
}

struct Active<'a> {
    section: Section<'a>,
    stored: &'a StoredSite<'a>,
}

pub(in crate::design_v11) struct Joins<'a> {
    active: Option<Active<'a>>,
    sites: BTreeMap<String, Joined>,
}

impl Joins<'_> {
    pub(in crate::design_v11) fn earlier(&self, feature: &FeatureId) -> bool {
        self.active
            .as_ref()
            .and_then(|active| self.sites.get(&active.section.site_key()))
            .is_some_and(|joined| joined.states.values().any(|id| id == feature))
    }

    pub(in crate::design_v11) fn orders(&self) -> impl Iterator<Item = &[FeatureId]> {
        let active = self.active.as_ref().map(|site| site.section.site_key());
        let first = active.as_ref().and_then(|key| self.sites.get(key));
        first
            .into_iter()
            .chain(
                self.sites
                    .iter()
                    .filter(move |(key, _)| Some(*key) != active.as_ref())
                    .map(|(_, join)| join),
            )
            .map(|join| join.order.as_slice())
    }
}

pub(in crate::design_v11) fn joins<'a>(
    sources: &Sources<'a>,
    features: &[cadmpeg_ir::design::feature::Feature],
) -> Joins<'a> {
    let features = FeatureIndex::new(features, sources.histories);
    let section =
        crate::container::select_active_parasolid_site(sources.scan).map(|site| site.section);
    let active = section.and_then(|section| {
        let stored = sources.marks.get(&section.site_key())?;
        Some(Active { section, stored })
    });
    let sites = sources
        .marks
        .iter()
        .filter_map(|(key, stored)| Some((key.clone(), joined(&features, stored, sources.lanes)?)))
        .collect();
    Joins { active, sites }
}

fn joined(
    features: &FeatureIndex<'_>,
    stored: &StoredSite<'_>,
    lanes: &[FeatureInputLane],
) -> Option<Joined> {
    let chain = stored.chain.as_ref()?;
    let marks = stored.marks.as_ref().ok()?;
    let lane = lanes
        .iter()
        .find(|lane| Some(&lane.id) == marks.lane.as_ref())?;
    Some(features.join(chain, &marks.records, lane))
}

pub(in crate::design_v11) fn states(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    scope: &Scope<'_>,
    latest: Latest<'_>,
    names: &Names<'_>,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Between, CodecError> {
    let reader = Reader {
        ctx,
        names,
        definition: scope.definition,
        features: scope.features,
        solves: sources.solves,
    };
    let mut between = Between::default();
    let mut output = Output {
        between: &mut between,
        losses,
    };
    let index = |configuration| -> Result<FeatureIndex<'_>, CodecError> {
        let flags = scope
            .features
            .iter()
            .map(|feature| resolved_stateless(scope.resolver, feature, configuration))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(FeatureIndex::new(scope.features, sources.histories).with_stateless(flags))
    };
    let active_index = index(scope.active)?;
    let active = latest.joins.active.and_then(|active| {
        let joined = joined(&active_index, active.stored, sources.lanes)?;
        Some((active, joined))
    });
    if let Some((Active { section, stored }, joined)) = active {
        let has_current = !scope.current.is_empty();
        let end = End {
            configuration: scope.active,
            base: if has_current {
                StateBase::Current(latest.at.clone())
            } else {
                StateBase::Empty
            },
            status: EvaluationStatus::Current,
            held: if has_current {
                Held::Current {
                    geometry: &ir.geometry,
                    names: latest.names,
                    bodies: scope.current,
                }
            } else {
                Held::Empty
            },
        };
        let site = Site {
            section,
            qualifier: qualified(section, scope.current),
        };
        let unread = reader.site(&site, stored, &end, joined, &mut output)?;
        output.losses.extend(unread.note(end.configuration));
    }

    let timeline = name_order::Timeline::new(scope.features);
    for evaluation in latest.evaluations.iter_mut() {
        let (Some(configuration), Some(content)) = (&evaluation.configuration, &evaluation.content)
        else {
            continue;
        };
        let Some(configuration) = scope
            .configurations
            .iter()
            .find(|record| &record.id == configuration)
        else {
            continue;
        };
        let (section, has_unjoined_history) =
            configuration_site(sources, configuration, &content.delta.records);
        let Some(section) = section else {
            if has_unjoined_history {
                output.losses.push(configuration_unread(
                    configuration,
                    "its partition site could not be uniquely identified",
                ));
            }
            continue;
        };
        let key = section.site_key();
        let Some(stored) = sources.marks.get(&key) else {
            continue;
        };
        let configuration_index = index(Some(&configuration.id))?;
        let Some(mut joined) = joined(&configuration_index, stored, sources.lanes) else {
            if has_earlier_marks(stored) {
                output.losses.push(configuration_unread(
                    configuration,
                    "its saved marks cannot be joined to feature records",
                ));
            }
            continue;
        };
        if let Ok(marks) = &stored.marks {
            if marks.inferred && (!joined.states.is_empty() || joined.tip.is_some()) {
                output
                    .losses
                    .push(crate::rollback::mark_class_inferred(&marks.configuration));
            }
        }
        if let Some(feature) = joined.tip.take() {
            evaluation.of = Evaluated::State(Position::After(Member::Feature(feature)));
        } else if let Evaluated::State(Position::After(Member::Feature(feature))) = &evaluation.of {
            // The configuration's inferred tip and an earlier explicit mark
            // cannot occupy the same evaluation key.
            joined.states.retain(|_, earlier| {
                if earlier == feature {
                    joined.unread.feature(
                        "their mark conflicts with the unjoined configuration tip",
                        earlier,
                    );
                    false
                } else {
                    true
                }
            });
        }
        let end = End {
            configuration: Some(&configuration.id),
            base: StateBase::Evaluation(evaluation.id.clone()),
            status: evaluation.status,
            held: Held::Evaluation {
                records: &content.delta.records,
                names: &content.delta.names,
            },
        };
        let site = Site {
            section,
            qualifier: Some(section.site_key()),
        };
        let start = output.between.evaluations.len();
        let unread = reader.site(&site, stored, &end, joined, &mut output)?;
        output.losses.extend(unread.note(end.configuration));
        output
            .losses
            .extend(timeline.project(evaluation, &mut output.between.evaluations[start..]));
    }
    between.settle(scope.active, latest.evaluations);
    between.records += between
        .evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .map(|content| content.delta.names.len())
        .sum::<usize>();
    Ok(between)
}

fn configuration_site<'a>(
    sources: &Sources<'a>,
    configuration: &DesignConfiguration,
    records: &Topology,
) -> (Option<Section<'a>>, bool) {
    let index = sources
        .histories
        .iter()
        .flat_map(|history| &history.configurations)
        .find(|record| {
            Some(record.id.as_str()) == configuration.native_ref.as_ref().map(Identity::as_str)
        })
        .and_then(crate::records::Configuration::partition_index)
        .and_then(|index| usize::try_from(index).ok());
    let partitions = || {
        sources.scan.sections().filter_map(|section| {
            let name = section
                .name()
                .filter(|name| crate::container::is_partition_section(name))?;
            Some((
                section,
                index.is_some() && crate::container::configuration_index(name) == index,
            ))
        })
    };
    let mut matches = partitions().filter(|(section, indexed)| {
        if records.bodies.is_empty() {
            *indexed
        } else {
            let tail = format!("@{}", section.site_key());
            records
                .bodies
                .iter()
                .all(|body| body.id.as_str().ends_with(&tail))
        }
    });
    let site = matches
        .next()
        .filter(|_| matches.next().is_none())
        .map(|(section, _)| section);
    let has_unjoined_history = site.is_none()
        && partitions().any(|(section, indexed)| {
            let key = section.site_key();
            let tail = format!("@{key}");
            ((records.bodies.is_empty() && indexed)
                || records
                    .bodies
                    .iter()
                    .any(|body| body.id.as_str().ends_with(&tail)))
                && sources.marks.get(&key).is_some_and(has_earlier_marks)
        });
    (site, has_unjoined_history)
}

fn has_earlier_marks(stored: &StoredSite<'_>) -> bool {
    stored.chain.as_ref().map_or_else(
        || {
            stored
                .frame
                .events()
                .iter()
                .any(|event| matches!(event.content(), EventContent::Metadata(Metadata::Pmark(_))))
        },
        |chain| chain.main.len() > 1,
    )
}

fn configuration_unread(configuration: &DesignConfiguration, reason: &str) -> LossNote {
    SldprtLossCode::HistoryStatesUnread.note(format!(
        "Configuration {} ({:?}) stores states between features that could not be read ({}).",
        configuration.id, configuration.name, reason,
    ))
}

fn qualified(section: Section<'_>, bodies: &[BodyId]) -> Option<String> {
    let site = section.site_key();
    let tail = format!("@{site}");
    (!bodies.is_empty() && bodies.iter().all(|body| body.as_str().ends_with(&tail))).then_some(site)
}

struct Site<'a> {
    section: Section<'a>,
    qualifier: Option<String>,
}

struct End<'a> {
    configuration: Option<&'a ConfigurationId>,
    base: StateBase,
    status: EvaluationStatus,
    held: Held<'a>,
}

enum Held<'a> {
    Current {
        geometry: &'a Topology,
        names: &'a BTreeMap<EntityRef, NameEntry>,
        bodies: &'a [BodyId],
    },
    Evaluation {
        records: &'a Topology,
        names: &'a BTreeMap<EntityRef, Option<NameEntry>>,
    },
    Empty,
}

impl Held<'_> {
    fn state(&self, ctx: &DecodeContext<'_>) -> Result<HeldState, CodecError> {
        Ok(match self {
            Self::Current {
                geometry,
                names,
                bodies,
            } => HeldState {
                records: Reach::new(ctx, geometry)?.state(ctx, bodies)?,
                names: (*names).clone(),
            },
            Self::Evaluation { records, names } => HeldState {
                records: (*records).clone(),
                names: names
                    .iter()
                    .filter_map(|(entity, entry)| Some((entity.clone(), entry.clone()?)))
                    .collect(),
            },
            Self::Empty => HeldState::default(),
        })
    }

    fn has_bodies(&self) -> bool {
        match self {
            Self::Current { bodies, .. } => !bodies.is_empty(),
            Self::Evaluation { records, .. } => !records.bodies.is_empty(),
            Self::Empty => false,
        }
    }
}

struct Output<'a> {
    between: &'a mut Between,
    losses: &'a mut Vec<LossNote>,
}

struct Reader<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    names: &'a Names<'a>,
    definition: &'a ProductDefinitionId,
    /// The timeline.
    features: &'a [Feature],
    solves: &'a ReplaySolves,
}

impl Reader<'_, '_> {
    fn site(
        &self,
        site: &Site<'_>,
        stored: &StoredSite<'_>,
        end: &End<'_>,
        mut joined: Joined,
        output: &mut Output<'_>,
    ) -> Result<Unread, CodecError> {
        if joined.states.is_empty() {
            return Ok(joined.unread);
        }
        let line = match MainLine::read(&stored.frame) {
            Ok(line) => line,
            Err(error) => {
                joined.refuse(&format!("their main line does not read ({error})"));
                return Ok(joined.unread);
            }
        };
        let partition = site.section.ps_streams().iter().find(|stream| {
            let description = &stream.header.description;
            contains_ascii_case_insensitive(description, "partition")
                && !contains_ascii_case_insensitive(description, "deltas")
        });
        let Some(partition) = partition else {
            joined.refuse("the site stores no partition transmit");
            return Ok(joined.unread);
        };
        let primary = match PrimaryRecords::read(&partition.payload) {
            Ok(Some(primary)) => primary,
            Ok(None) => {
                joined.refuse("the partition transmit has no header");
                return Ok(joined.unread);
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                joined.refuse(&format!("the partition transmit does not read ({error})"));
                return Ok(joined.unread);
            }
        };
        let empty = End {
            configuration: end.configuration,
            base: StateBase::Empty,
            status: end.status,
            held: Held::Empty,
        };
        let end = if primary.records().is_empty() && matches!(end.base, StateBase::Current(_)) {
            &empty
        } else {
            end
        };
        let mut graph = StateGraph::default();
        let read = |transmit: &PrimaryRecords<'_>, mark: u32, prefix: &Prefix| {
            self.read(site, &mut graph, transmit, mark, prefix)
        };
        self.replay(end, &line, &primary, &mut joined, read, output)?;
        Ok(joined.unread)
    }

    /// The state that `transmit` writes. `graph` holds the last state read
    /// of the site, which the chain holds as its later state.
    fn read(
        &self,
        site: &Site<'_>,
        graph: &mut StateGraph,
        transmit: &PrimaryRecords<'_>,
        mark: u32,
        prefix: &Prefix,
    ) -> Result<Result<Read, String>, CodecError> {
        let decoded = match crate::decode::replayed_states::decode_state(
            self.ctx,
            site.section,
            site.qualifier.as_deref(),
            transmit,
            self.solves,
        )? {
            Ok(decoded) => decoded,
            Err(reason) => return Ok(Err(reason)),
        };
        let GraphState { records, changed } =
            graph.state(self.ctx, decoded.geometry, &decoded.bodies)?;
        let names = self.names.state_entries(
            Persistent {
                faces: &decoded.faces,
                bodies: &decoded.body_identities,
            },
            &records,
            &decoded.bodies,
            |id| prefix.includes(mark, id),
        );
        Ok(Ok(Read {
            held: HeldState { records, names },
            changed,
            annotations: decoded.annotations,
            losses: decoded.losses,
        }))
    }

    fn replay(
        &self,
        end: &End<'_>,
        line: &MainLine<'_>,
        primary: &PrimaryRecords<'_>,
        joined: &mut Joined,
        mut read: impl FnMut(
            &PrimaryRecords<'_>,
            u32,
            &Prefix,
        ) -> Result<Result<Read, String>, CodecError>,
        output: &mut Output<'_>,
    ) -> Result<(), CodecError> {
        let mut replay = match line.replay(primary) {
            Ok(replay) => replay,
            Err(error) => {
                joined.refuse(&format!("the replay refuses ({error})"));
                return Ok(());
            }
        };
        let mut depth = u64::from(matches!(end.base, StateBase::Evaluation(_)));
        let mut chain = None;
        let mut changed = end.held.has_bodies() == replay.state().is_empty();
        let mut generated = None;
        for delta in line.deltas() {
            if joined.states.is_empty() {
                break;
            }
            if let Err(error) = replay.step() {
                joined.refuse(&format!("the replay refuses ({error})"));
                break;
            }
            changed |= !delta.is_empty();
            let mark = delta.target().identifier();
            let Some(feature) = joined.states.remove(&mark) else {
                continue;
            };
            let id = evaluation_id(end.configuration, &feature);
            let (content, annotations) = if changed {
                let written = replay.write();
                let state = match written
                    .as_ref()
                    .map_err(|error| *error)
                    .and_then(Written::records)
                {
                    Ok(transmit) => match read(&transmit, mark, &joined.prefix)? {
                        Ok(state) => state,
                        Err(reason) => {
                            joined.unread.feature(
                                &format!("their state does not decode ({reason})"),
                                &feature,
                            );
                            continue;
                        }
                    },
                    Err(error) => {
                        joined.unread.feature(
                            &format!("the replay writes no transmit of their state ({error})"),
                            &feature,
                        );
                        continue;
                    }
                };
                admit_state(self.ctx, depth)?;
                let chain = match &mut chain {
                    Some(chain) => chain,
                    None => {
                        chain.insert(ChainBack::new(end.base.clone(), end.held.state(self.ctx)?))
                    }
                };
                let content = push(chain, id.clone(), state.held, state.changed.as_ref());
                annotate_losses(&id, mark, state.losses, output.losses)?;
                changed = false;
                generated = None;
                (content, state.annotations)
            } else {
                admit_state(self.ctx, depth)?;
                let chain = match &mut chain {
                    Some(chain) => chain,
                    None => {
                        chain.insert(ChainBack::new(end.base.clone(), end.held.state(self.ctx)?))
                    }
                };
                let generated = generated
                    .get_or_insert_with(|| generated_names(&chain.state().names, &joined.prefix));
                let cutoff = joined.prefix.cutoff(mark);
                let mut clear = Vec::new();
                while generated.first_key_value().is_some_and(|(rank, _)| {
                    rank.zip(cutoff)
                        .is_none_or(|(Reverse(rank), cutoff)| rank > cutoff)
                }) {
                    if let Some((_, entities)) = generated.pop_first() {
                        clear.extend(entities);
                    }
                }
                (chain.push_shared(id.clone(), clear), Annotations::default())
            };

            if let Some(chain) = &chain {
                let resolved = self.resolved(end, &feature, chain.state());
                output.between.resolved.extend(resolved);
            }
            let mut held = HashSet::new();
            topology_ids(&content.delta.records, |record| {
                held.insert(record.as_str().to_owned());
            });
            output
                .between
                .annotations
                .append(annotations.in_delta(&id, |record| held.contains(record)))
                .map_err(CodecError::from)?;
            output.between.records +=
                topology_len(&content.delta.records) + content.delta.removed.len();
            output.between.evaluations.push(Evaluation {
                id,
                scope: self.definition.clone(),
                configuration: end.configuration.cloned(),
                of: Evaluated::State(Position::After(Member::Feature(feature))),
                status: end.status,
                content: Some(content),
                native_ref: None,
            });
            depth += 1;
        }
        joined.refuse("the replay does not reach their mark");
        Ok(())
    }
}

impl Reader<'_, '_> {
    /// The feature after `feature` where it reads `state`, the active
    /// configuration's, and a pick of it resolves there.
    fn resolved(&self, end: &End<'_>, feature: &FeatureId, state: &HeldState) -> Option<Resolved> {
        if end.status != EvaluationStatus::Current || matches!(end.base, StateBase::Evaluation(_)) {
            return None;
        }
        let index = self.features.iter().position(|held| &held.id == feature)?;
        let next = self.features.get(index.checked_add(1)?)?;
        let (operation, derived) = resolved::resolved(&next.definition.operation, state)?;
        Some(Resolved {
            feature: next.id.clone(),
            operation,
            at: Evaluated::State(Position::After(Member::Feature(feature.clone()))),
            derived,
        })
    }
}

fn generated_names(
    names: &BTreeMap<EntityRef, NameEntry>,
    prefix: &Prefix,
) -> BTreeMap<Option<Reverse<usize>>, Vec<EntityRef>> {
    let mut generated = BTreeMap::<_, Vec<_>>::new();
    for (entity, entry) in names {
        if let Some(TopoName::Generated { feature, .. }) = &entry.name {
            generated
                .entry(prefix.rank(feature).map(Reverse))
                .or_default()
                .push(entity.clone());
        }
    }
    generated
}

fn annotate_losses(
    id: &EvaluationId,
    mark: u32,
    state_losses: Vec<LossNote>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for mut loss in state_losses {
        let identity: &Identity = id.as_ref();
        let key = identity.key();
        cadmpeg_ir::unknown::part::rescope_give_up(&mut loss, |record| {
            Ok(format!("{record}@state/{key}"))
        })?;
        loss.message = format!("Evaluation {id} (PMARK {mark}): {}", loss.message);
        losses.push(loss);
    }
    Ok(())
}

fn evaluation_id(configuration: Option<&ConfigurationId>, feature: &FeatureId) -> EvaluationId {
    let feature = Identity::from(feature.clone()).key();
    let key = match configuration {
        Some(configuration) => Identity::from(configuration.clone()).key().colon(feature),
        None => cadmpeg_ir::identity_key!("state").colon(feature),
    };
    EvaluationId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "model", "evaluation"),
        key,
    ))
}

struct Read {
    held: HeldState,
    /// The ids of the records that can differ from the chain's later state's
    /// records of the same id, or `None` where every record can.
    changed: Option<HashSet<String>>,
    annotations: Annotations,
    losses: Vec<LossNote>,
}

/// Push `held`, the state read after the state `chain` holds, onto `chain`.
/// `changed` holds the ids of its records that can differ from the chain's
/// records of the same id, or is `None` where every record can.
fn push(
    chain: &mut ChainBack,
    id: EvaluationId,
    held: HeldState,
    changed: Option<&HashSet<String>>,
) -> StateContent {
    match changed {
        Some(changed) => chain.push_changed(id, held, |record| changed.contains(record)),
        None => chain.push(id, held),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Unread(BTreeMap<String, Vec<FeatureId>>);

impl Joined {
    fn refuse(&mut self, reason: &str) {
        for feature in std::mem::take(&mut self.states).into_values() {
            self.unread.feature(reason, &feature);
        }
    }
}

impl Unread {
    fn feature(&mut self, reason: &str, feature: &FeatureId) {
        self.0
            .entry(reason.to_owned())
            .or_default()
            .push(feature.clone());
    }

    fn note(&self, configuration: Option<&ConfigurationId>) -> Option<LossNote> {
        if self.0.is_empty() {
            return None;
        }
        let subject = configuration.map_or_else(
            || "The part".to_owned(),
            |configuration| format!("Configuration {configuration}"),
        );
        let parts = self
            .0
            .iter()
            .map(|(reason, features)| {
                let mut ids = features.iter().map(FeatureId::as_str).collect::<Vec<_>>();
                ids.sort_unstable();
                ids.dedup();
                let ids = ids.join(", ");
                format!("the states after {ids} ({reason})")
            })
            .collect::<Vec<_>>();
        Some(SldprtLossCode::HistoryStatesUnread.note(format!(
            "{subject} stores states between features that are not stated: {}.",
            parts.join("; ")
        )))
    }
}
