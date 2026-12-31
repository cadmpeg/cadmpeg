// SPDX-License-Identifier: Apache-2.0
//! The stored states between features of a `SolidWorks` partition (§5.4).
//!
//! Feature records name persistent PMARK IDs. The linked main line supplies
//! their regeneration order and the deltas to replay from the partition.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod caps;
pub(in crate::design_v11) use caps::edge_samples;
mod hole_start;
mod join;
mod radius_law;
mod resolved;

#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use cadmpeg_core::decode::{
    u64_from_index, DecodeArena, DecodeCheckpoint, DecodeContext, DecodeTrace, Rollback,
};
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, Annotations, FieldName};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::configuration::DesignConfiguration;
use cadmpeg_ir::design::evaluation::{
    BaseChain, Evaluation, EvaluationStatus, HeldChain, HeldState, StateBase,
};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, FeatureId};
use cadmpeg_ir::design::names::{NameEntry, NativeName, NativeNameValue, TopoName};
use cadmpeg_ir::design::ops::sketch::{Planar, Sketch, SketchEntity};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, FaceId, Identity, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::deltas::replay::{
    Delta, MainLine, Replay, ReplayError, TransmitError, Written,
};
use cadmpeg_parasolid::records::deltas::{EventContent, Metadata};
use cadmpeg_parasolid::records::PrimaryRecords;
use cadmpeg_parasolid::xt::emitted::replay_solves::{ReplaySolves, StateBaseline};

use super::{resolved_stateless, state_records, take_state, topology_ids, topology_len, Scope};
use crate::ascii_case::contains_ascii_case_insensitive;
use crate::brep::attrib::NativeIdentity;
use crate::container::{ContainerScan, Section};
use crate::design_v11::break_corner::{carriers, prove, Carrier, JoinedCorners};
use crate::design_v11::edge_flange::length_of;
use crate::design_v11::names::{Names, Persistent};
use crate::loss::SldprtLossCode;
use crate::records::{FeatureHistory, FeatureInputLane};
use crate::resolved_features::hops::face_list_prefix;
use crate::rollback::{StoredMarks, StoredSite};
use crate::sole::sole;

use self::hole_start::CurrentFaces;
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
    pub(in crate::design_v11) caps: Option<&'a Caps<'a>>,
    pub(in crate::design_v11) corner_breaks: &'a BTreeMap<FeatureId, FeatureOperation>,
}

#[derive(Default)]
pub(in crate::design_v11) struct Between {
    pub(in crate::design_v11) evaluations: Vec<Evaluation>,
    pub(in crate::design_v11) records: usize,
    pub(in crate::design_v11) annotations: Annotations,
    pub(in crate::design_v11) resolved: Vec<Resolved>,
    pub(in crate::design_v11) blend_unavailable: Vec<BlendUnavailable>,
    corner_solids: Vec<CornerSolid>,
    pub(in crate::design_v11) corners_unproven: BTreeMap<FeatureId, &'static str>,
    pub(in crate::design_v11) regions: Vec<Regions>,
    pub(in crate::design_v11) hole_start_carriers: Vec<HoleStartCarriers>,
    /// The features whose input state another configuration stores too. None of them takes an
    /// entity of the active state.
    pub(in crate::design_v11) stored_elsewhere: HashSet<FeatureId>,
}

struct CornerSolid {
    feature: FeatureId,
    side: CornerSide,
}

enum CornerSide {
    Before(JoinedCorners, Evaluated, Vec<FieldName>),
    After(Vec<Carrier>),
}

pub(in crate::design_v11) struct HoleStartCarriers {
    feature: FeatureId,
    faces: Vec<FaceId>,
    at: Evaluated,
}

pub(in crate::design_v11) struct Regions {
    pub(in crate::design_v11) feature: FeatureId,
    pub(in crate::design_v11) picks: cadmpeg_ir::design::selection::OrderedSelection,
    at: Evaluated,
}

pub(in crate::design_v11) use caps::Caps;

pub(in crate::design_v11) struct Resolved {
    pub(in crate::design_v11) feature: FeatureId,
    pub(in crate::design_v11) operation: FeatureOperation,
    at: Evaluated,
    derived: Vec<FieldName>,
    geometry_only: Option<(FeatureOperation, Vec<FieldName>)>,
}

pub(in crate::design_v11) struct BlendUnavailable {
    pub(in crate::design_v11) feature: FeatureId,
    from_active: bool,
    pub(in crate::design_v11) reasons: Vec<&'static str>,
}

#[derive(Default)]
struct ResolvedFromState {
    resolved: Vec<Resolved>,
    blend_unavailable: Vec<BlendUnavailable>,
    hole_start_carriers: Vec<HoleStartCarriers>,
    corner_solids: Vec<CornerSolid>,
}

impl Between {
    fn prove_corners(
        &mut self,
        stated: &BTreeMap<FeatureId, FeatureOperation>,
        current: Option<&[Carrier]>,
        parameters: &[DesignParameter],
    ) {
        for feature in stated.keys() {
            let mut before = None;
            let mut after = None;
            for solid in &self.corner_solids {
                match &solid.side {
                    _ if &solid.feature != feature => {}
                    CornerSide::Before(joined, at, derived) => before = Some((joined, at, derived)),
                    CornerSide::After(carriers) => after = Some(carriers.as_slice()),
                }
            }
            let joined = before.map(|(joined, ..)| joined);
            let proven = prove(joined, after.or(current), |id| length_of(parameters, id));
            match (proven, before) {
                (Ok(operation), Some((_, at, derived))) => {
                    let mut derived = derived.clone();
                    derived.push(cadmpeg_ir::field_name!(
                        "definition.operation.value.kind.value.shape"
                    ));
                    self.resolved.push(Resolved {
                        feature: feature.clone(),
                        operation,
                        at: at.clone(),
                        derived,
                        geometry_only: None,
                    });
                }
                (Err(reason), _) => {
                    self.corners_unproven.insert(feature.clone(), reason);
                }
                (Ok(_), None) => {}
            }
        }
        self.corner_solids.clear();
    }

    /// Drops what the pass resolved in a state that another configuration stores too. `inputs` holds
    /// the features whose input state another configuration stores, which can stand after another
    /// feature there.
    fn settle(
        &mut self,
        active: Option<&ConfigurationId>,
        others: &[Evaluation],
        inputs: &HashSet<FeatureId>,
    ) {
        let elsewhere = others
            .iter()
            .chain(&self.evaluations)
            .filter(|evaluation| evaluation.configuration.as_ref() != active)
            .filter(|evaluation| evaluation.content.is_some())
            .map(|evaluation| &evaluation.of)
            .collect::<HashSet<_>>();
        self.resolved.retain_mut(|resolved| {
            if !elsewhere.contains(&resolved.at) && !inputs.contains(&resolved.feature) {
                return true;
            }
            let Some((operation, derived)) = resolved.geometry_only.take() else {
                return false;
            };
            resolved.operation = operation;
            resolved.derived = derived;
            true
        });
        let active_failures = self
            .blend_unavailable
            .iter()
            .filter(|entry| entry.from_active)
            .map(|entry| entry.feature.clone())
            .collect::<HashSet<_>>();
        self.blend_unavailable
            .retain(|entry| entry.from_active || !active_failures.contains(&entry.feature));
        // The regions come from the state after the feature.
        self.regions.retain(|entry| !elsewhere.contains(&entry.at));
        self.stored_elsewhere.clone_from(inputs);
        let starts = self.hole_start_carriers.iter();
        let starts = starts.filter(|entry| elsewhere.contains(&entry.at));
        self.stored_elsewhere
            .extend(starts.map(|entry| entry.feature.clone()));
        let stored = &self.stored_elsewhere;
        self.hole_start_carriers
            .retain(|entry| !stored.contains(&entry.feature));
        let mut annotations = AnnotationBuilder::resume(std::mem::take(&mut self.annotations));
        for resolved in &self.resolved {
            for field in &resolved.derived {
                annotations.derived_field(&resolved.feature, field.clone());
            }
        }
        for regions in &self.regions {
            annotations.derived_field(
                &regions.feature,
                cadmpeg_ir::field_name!("definition.operation.value.profile"),
            );
        }
        self.annotations = annotations.build();
    }
}

/// Those of `features`, each with whether it is stateless, whose input state is in `states`. The
/// state before a feature stands after the last feature before it that is not stateless.
fn stored_inputs<'a>(
    timeline: &ContainerId,
    features: &[(&'a FeatureId, bool)],
    states: &HashSet<&Evaluated>,
) -> impl Iterator<Item = &'a FeatureId> {
    let mut input = Evaluated::State(Position::Start(timeline.clone()));
    let mut stored = Vec::new();
    for &(feature, stateless) in features {
        if states.contains(&input) {
            stored.push(feature);
        }
        if !stateless {
            input = Evaluated::State(Position::After(Member::Feature(feature.clone())));
        }
    }
    stored.into_iter()
}

/// Those of `features` whose input state is in none of `evaluations`, so that no face stands in it.
pub(in crate::design_v11) fn unstored_inputs<'a>(
    timeline: &ContainerId,
    features: &'a [Feature],
    evaluations: impl Iterator<Item = &'a Evaluation>,
) -> impl Iterator<Item = &'a FeatureId> {
    let states = evaluations.map(|evaluation| &evaluation.of).collect();
    let held = features.iter();
    let held = held.map(|feature| (&feature.id, feature.is_stateless()));
    let stored = stored_inputs(timeline, &held.collect::<Vec<_>>(), &states);
    let stored = stored.collect::<HashSet<_>>();
    let ids = features.iter().map(|feature| &feature.id);
    ids.filter(move |id| !stored.contains(id))
}

pub(in crate::design_v11) fn current_faces<'a>(
    identities: &'a [NativeIdentity<FaceId>],
    makers: &'a HashMap<&'a FaceId, usize>,
    geometry: &'a Topology,
) -> CurrentFaces<'a> {
    CurrentFaces {
        identities,
        makers,
        faces: &geometry.faces,
        surfaces: &geometry.surfaces,
        shells: &geometry.shells,
        regions: &geometry.regions,
    }
}

pub(in crate::design_v11) fn apply_plane_starts(
    features: &mut [Feature],
    starts: &[HoleStartCarriers],
    elsewhere: &HashSet<FeatureId>,
    current: &CurrentFaces<'_>,
    sketches: &[Sketch],
    entities: &[SketchEntity<Planar>],
) -> Vec<LossNote> {
    let carriers = starts
        .iter()
        .map(|start| hole_start::StateCarriers {
            feature: &start.feature,
            faces: &start.faces,
        })
        .collect::<Vec<_>>();
    hole_start::apply_plane_starts(features, &carriers, elsewhere, current, sketches, entities)
}

pub(in crate::design_v11) fn apply_radius_laws(
    features: &mut [Feature],
    parameters: &[DesignParameter],
    makers: &HashMap<&FaceId, usize>,
    geometry: &Topology,
    annotations: &mut Annotations,
) -> Result<(), CodecError> {
    let stated = radius_law::apply(features, parameters, makers, geometry)
        .map_err(CodecError::ResourceLimit)?;
    let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
    for (feature, field) in stated {
        builder.derived_field(&feature, field);
    }
    *annotations = builder.build();
    Ok(())
}

pub(in crate::design_v11) fn blend_edge_geometry_losses(
    features: &[Feature],
    unavailable: &[BlendUnavailable],
) -> Option<LossNote> {
    let by_feature = unavailable
        .iter()
        .map(|entry| (&entry.feature, entry.reasons.as_slice()))
        .collect::<std::collections::HashMap<_, _>>();
    let mut total_edges = 0usize;
    let mut entries = Vec::new();
    for feature in features {
        let missing = resolved::blend_picks(&feature.definition.operation)
            .into_iter()
            .filter(|pick| {
                !pick
                    .witness
                    .as_ref()
                    .is_some_and(resolved::has_source_geometry)
            })
            .count();
        if missing == 0 {
            continue;
        }
        total_edges = total_edges.checked_add(missing)?;
        let mut reasons = Vec::new();
        for &reason in by_feature.get(&feature.id).copied().unwrap_or(&[]) {
            if !reasons.contains(&reason) {
                reasons.push(reason);
            }
        }
        if reasons.is_empty() {
            reasons.push("the input state before the feature is not stated");
        }
        let edge_word = if missing == 1 { "edge" } else { "edges" };
        entries.push(format!(
            "{} ({missing} {edge_word}: {})",
            feature.id.as_str(),
            reasons.join(", ")
        ));
    }
    if entries.is_empty() {
        return None;
    }
    let edge_word = if total_edges == 1 { "edge" } else { "edges" };
    let feature_word = if entries.len() == 1 {
        "feature"
    } else {
        "features"
    };
    Some(SldprtLossCode::DesignBlendEdgeGeometryUnavailable.note(format!(
        "{total_edges} blend {edge_word} selected by generated identity have no available source geometry across {} {feature_word}: {}.",
        entries.len(),
        NamedCount::of(&entries).separated("; ")
    )))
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
        workers: cadmpeg_core::parallelism().min(MAX_STATE_WORKERS),
        names,
        definition: scope.definition,
        features: scope.features,
        solves: sources.solves,
        caps: latest.caps,
        corner_breaks: latest.corner_breaks,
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
    let mut current_carriers = None;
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
        if has_current && !latest.corner_breaks.is_empty() {
            current_carriers = Some(carriers(&end.held.state()?));
        }
    }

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
        } else if let Some(feature) = evaluation.of.state().and_then(Position::feature) {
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
        let unread = reader.site(&site, stored, &end, joined, &mut output)?;
        output.losses.extend(unread.note(end.configuration));
    }
    between.prove_corners(
        latest.corner_breaks,
        current_carriers.as_deref(),
        &scope.resolver.design.parameters,
    );
    let mut stored = BTreeMap::<_, HashSet<_>>::new();
    for evaluation in latest.evaluations.iter().chain(&between.evaluations) {
        let configuration = evaluation.configuration.as_ref();
        if configuration != scope.active && evaluation.content.is_some() {
            let states = stored.entry(configuration).or_default();
            states.insert(&evaluation.of);
        }
    }
    let mut inputs = HashSet::new();
    for (configuration, states) in stored {
        let features = scope.features.iter();
        let features = features.map(|feature| {
            let stateless = resolved_stateless(scope.resolver, feature, configuration)?;
            Ok((&feature.id, stateless))
        });
        let features = features.collect::<Result<Vec<_>, CodecError>>()?;
        inputs.extend(stored_inputs(scope.timeline, &features, &states).cloned());
    }
    between.settle(scope.active, latest.evaluations, &inputs);
    let added = between
        .evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .try_fold(0_usize, |acc, content| {
            acc.checked_add(content.delta.names.len())
        })
        .ok_or_else(|| CodecError::malformed("state record count overflow"))?;
    between.records = between
        .records
        .checked_add(added)
        .ok_or_else(|| CodecError::malformed("state record count overflow"))?;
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
    let matches = partitions().filter(|(section, indexed)| {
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
    let site = sole(matches).map(|(section, _)| section);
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
    fn state(&self) -> Result<HeldState, CodecError> {
        Ok(match self {
            Self::Current {
                geometry,
                names,
                bodies,
            } => HeldState {
                records: state_records(geometry, bodies)?,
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

    fn identities<'n>(&self, names: &Names<'n>) -> Cow<'n, [NativeIdentity<FaceId>]> {
        match self {
            Self::Current { .. } => Cow::Borrowed(names.identities()),
            Self::Evaluation { names, .. } => Cow::Owned(face_identities(names)),
            Self::Empty => Cow::Borrowed(&[]),
        }
    }

    fn has_bodies(&self) -> bool {
        match self {
            Self::Current { bodies, .. } => !bodies.is_empty(),
            Self::Evaluation { records, .. } => !records.bodies.is_empty(),
            Self::Empty => false,
        }
    }
}

fn face_identities(names: &BTreeMap<EntityRef, Option<NameEntry>>) -> Vec<NativeIdentity<FaceId>> {
    let mut identities = Vec::new();
    for (entity, entry) in names {
        let EntityRef::Face(face) = entity else {
            continue;
        };
        let Some(NativeName {
            value: NativeNameValue::Integers(values),
            ..
        }) = entry.as_ref().and_then(|entry| entry.native.as_ref())
        else {
            continue;
        };
        for list in face_list_prefix(values) {
            let Some(values) = list
                .iter()
                .map(|value| u32::try_from(*value).ok())
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            identities.push(NativeIdentity {
                target: face.clone(),
                values,
            });
        }
    }
    identities
}

fn state_identities(
    base: &[NativeIdentity<FaceId>],
    state: Vec<NativeIdentity<FaceId>>,
) -> Vec<NativeIdentity<FaceId>> {
    let stated = state
        .iter()
        .map(|identity| &identity.target)
        .collect::<HashSet<_>>();
    let mut identities = base
        .iter()
        .filter(|identity| !stated.contains(&identity.target))
        .cloned()
        .collect::<Vec<_>>();
    identities.extend(state);
    identities
}

struct Output<'a> {
    between: &'a mut Between,
    losses: &'a mut Vec<LossNote>,
}

struct Reader<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    workers: usize,
    names: &'a Names<'a>,
    definition: &'a ProductDefinitionId,
    features: &'a [Feature],
    solves: &'a ReplaySolves,
    caps: Option<&'a Caps<'a>>,
    corner_breaks: &'a BTreeMap<FeatureId, FeatureOperation>,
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
        let (names, solves) = (self.names, self.solves);
        let baseline = Arc::new(StateBaseline::new(&primary, line.deltas()));
        let read = |ctx: &DecodeContext<'_>, written: Written, mark: u32, prefix: &Prefix| {
            read_state_written(
                ctx,
                names,
                &solves.at_mark(&baseline, mark),
                site,
                written,
                mark,
                prefix,
            )
        };
        self.replay_written(end, &line, &primary, &mut joined, read, output)?;
        Ok(joined.unread)
    }

    #[cfg(test)]
    fn replay(
        &self,
        end: &End<'_>,
        line: &MainLine<'_>,
        primary: &PrimaryRecords<'_>,
        joined: &mut Joined,
        read: impl Fn(&DecodeContext<'_>, PrimaryRecords<'_>, u32, &Prefix) -> ReadResult + Sync,
        output: &mut Output<'_>,
    ) -> Result<(), CodecError> {
        self.replay_written(
            end,
            line,
            primary,
            joined,
            |ctx, written, mark, prefix| Ok(read(ctx, written.records()?, mark, prefix)),
            output,
        )
    }

    fn replay_written(
        &self,
        end: &End<'_>,
        line: &MainLine<'_>,
        primary: &PrimaryRecords<'_>,
        joined: &mut Joined,
        read: impl Fn(&DecodeContext<'_>, Written, u32, &Prefix) -> Result<ReadResult, TransmitError>
            + Sync,
        output: &mut Output<'_>,
    ) -> Result<(), CodecError> {
        let read = |ctx: &DecodeContext<'_>, written: Written, mark: u32, prefix: &Prefix| {
            read_uncharged(ctx, |ctx| read(ctx, written, mark, prefix))
        };
        let scout = match line.replay(primary) {
            Ok(scout) => scout,
            Err(error) => {
                joined.refuse(&format!("the replay refuses ({error})"));
                return Ok(());
            }
        };
        let initial_empty = scout.state().is_empty();
        let (workers, capacity, done_cap) = if self.workers <= 1 {
            (self.workers, 1, 1)
        } else {
            (
                self.workers,
                self.workers
                    .checked_add(LOOKAHEAD_STATES)
                    .map_or(MAX_PENDING_STATES, |n| n.min(MAX_PENDING_STATES)),
                64,
            )
        };
        if joined.states.len() <= 1 || workers <= 1 {
            return self.replay_from(
                (end, line, primary),
                (Some(scout), None, initial_empty),
                joined,
                &read,
                output,
            );
        }
        let requested = workers.min(joined.states.len());
        let available = cadmpeg_core::parallelism::available_helpers();
        let queue = Queue::default();
        let prefix = joined.prefix.clone();
        let worker_task = || queue.work(Some(self.solves), &read, &prefix);
        let mut run_driver = |scout| {
            let _closing = Closing(&queue);
            let ahead = Ahead {
                queue: &queue,
                scout: Some(scout),
                deltas: line.deltas(),
                next: 0,
                step_error: None,
                pending: joined.states.keys().copied().collect(),
                changed: end.held.has_bodies() == initial_empty,
                capacity,
                done_cap,
                issued: BTreeSet::new(),
            };
            self.replay_from(
                (end, line, primary),
                (None, Some(ahead), initial_empty),
                joined,
                &read,
                output,
            )
        };
        // Tests that run side by side share the pool, so it can be empty.
        #[cfg(test)]
        if available < requested {
            return std::thread::scope(|scope| {
                for _ in 0..requested {
                    lock(&queue.shared).pending_workers += 1;
                    if std::thread::Builder::new()
                        .name("cadmpeg-state-test".to_owned())
                        .spawn_scoped(scope, worker_task)
                        .is_err()
                    {
                        let mut shared = lock(&queue.shared);
                        shared.pending_workers = shared.pending_workers.saturating_sub(1);
                        if shared.no_workers() {
                            queue.wait_signal.notify_all();
                        }
                        break;
                    }
                }
                run_driver(scout)
            });
        }
        if available > 0 {
            let pool_workers = requested.min(available);
            return cadmpeg_core::parallelism::join_pool(pool_workers, &worker_task, || {
                run_driver(scout)
            });
        }
        self.replay_from(
            (end, line, primary),
            (Some(scout), None, initial_empty),
            joined,
            &read,
            output,
        )
    }

    fn replay_from<'a, 'r>(
        &self,
        (end, line, primary): (&End<'_>, &'a MainLine<'r>, &'r PrimaryRecords<'r>),
        (mut replay, mut ahead, initial_empty): (
            Option<Replay<'a, 'r>>,
            Option<Ahead<'_, 'a, 'r>>,
            bool,
        ),
        joined: &mut Joined,
        read: &(impl Fn(&DecodeContext<'_>, Written, u32, &Prefix) -> Result<ReadResult, TransmitError>
              + Sync),
        output: &mut Output<'_>,
    ) -> Result<(), CodecError> {
        let mut changed = end.held.has_bodies() == initial_empty;
        let bases = BaseChain::new(
            end.base.clone(),
            u64::from(matches!(end.base, StateBase::Evaluation(_))),
            &self.ctx.policy().limits,
        );
        let mut chain = None;
        let mut identities = Cow::Borrowed(&[][..]);
        let mut generated = None;
        for (index, delta) in line.deltas().iter().enumerate() {
            if joined.states.is_empty() {
                break;
            }
            if let Some(replay) = &mut replay {
                if let Err(error) = replay.step() {
                    joined.refuse(&format!("the replay refuses ({error})"));
                    break;
                }
            } else if let Some(ahead) = &mut ahead {
                if let Some(error) = ahead.step_past(self.ctx, index) {
                    joined.refuse(&format!("the replay refuses ({error})"));
                    break;
                }
            }
            changed |= !delta.is_empty();
            let mark = delta.target().identifier();
            let Some(feature) = joined.states.remove(&mark) else {
                continue;
            };
            let id = evaluation_id(end.configuration, &feature);
            let (content, annotations) = if changed {
                let state = if let Some(state) =
                    ahead.as_mut().and_then(|ahead| ahead.take(self.ctx, index))
                {
                    Ok(state)
                } else {
                    let fallback = match &mut replay {
                        Some(replay) => replay,
                        None => {
                            let mut built = match line.replay(primary) {
                                Ok(built) => built,
                                Err(error) => {
                                    joined.refuse(&format!("the replay refuses ({error})"));
                                    break;
                                }
                            };
                            let mut step_err = None;
                            for _ in 0..=index {
                                if let Err(error) = built.step() {
                                    step_err = Some(error);
                                    break;
                                }
                            }
                            if let Some(error) = step_err {
                                joined.refuse(&format!("the replay refuses ({error})"));
                                break;
                            }
                            replay.insert(built)
                        }
                    };
                    write_and_read(self.ctx, read, fallback, mark, &joined.prefix)
                };
                let state = match state {
                    Ok(state) => state,
                    Err(error) => {
                        joined.unread.feature(
                            &format!("the replay writes no transmit of their state ({error})"),
                            &feature,
                        );
                        continue;
                    }
                };
                let state = match state? {
                    Ok(state) => state,
                    Err(reason) => {
                        joined
                            .unread
                            .feature(&format!("their state does not decode ({reason})"), &feature);
                        continue;
                    }
                };
                let chain = match &mut chain {
                    Some(chain) => chain,
                    None => {
                        identities = end.held.identities(self.names);
                        chain.insert(HeldChain::new(bases.clone(), end.held.state()?))
                    }
                };
                let content = chain.push(id.clone(), state.held)?;
                identities = Cow::Owned(state_identities(&identities, state.faces));
                annotate_losses(&id, mark, state.losses, output.losses)?;
                changed = false;
                generated = None;
                (content, state.annotations)
            } else {
                let chain = match &mut chain {
                    Some(chain) => chain,
                    None => {
                        identities = end.held.identities(self.names);
                        chain.insert(HeldChain::new(bases.clone(), end.held.state()?))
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
                (
                    chain.push_shared(id.clone(), clear)?,
                    Annotations::default(),
                )
            };

            if let Some(chain) = &chain {
                let found = self.resolve_state(end, &feature, chain.state(), &identities)?;
                if end.status == EvaluationStatus::Current {
                    let held = self.features.iter().find(|held| held.id == feature);
                    if let Some((caps, held)) = self.caps.zip(held) {
                        if let Some(picks) = caps
                            .regions(held, chain.state())
                            .map_err(CodecError::ResourceLimit)?
                        {
                            output.between.regions.push(Regions {
                                feature: feature.clone(),
                                picks,
                                at: Evaluated::State(Position::After(Member::Feature(
                                    feature.clone(),
                                ))),
                            });
                        }
                    }
                }
                output.between.resolved.extend(found.resolved);
                output
                    .between
                    .blend_unavailable
                    .extend(found.blend_unavailable);
                output
                    .between
                    .hole_start_carriers
                    .extend(found.hole_start_carriers);
                output.between.corner_solids.extend(found.corner_solids);
            }
            let mut held =
                HashSet::with_hasher(cadmpeg_ir::identity_hash::FastBuildHasher::default());
            topology_ids(&content.delta.records, |record| {
                held.insert(record.as_str());
            });
            output
                .between
                .annotations
                .append(annotations.in_delta(&id, |record| held.contains(record)))
                .map_err(CodecError::from)?;
            let records_len = topology_len(&content.delta.records)
                .ok_or_else(|| CodecError::malformed("state record count overflow"))?;
            let total_len = records_len
                .checked_add(content.delta.removed.len())
                .ok_or_else(|| CodecError::malformed("state record count overflow"))?;
            self.ctx.charge_entities(
                u64_from_index(total_len),
                "admit SLDPRT stored state records",
            )?;
            output.between.evaluations.push(Evaluation {
                configuration: end.configuration.cloned(),
                content: Some(content),
                ..Evaluation::new(
                    id,
                    self.definition.clone(),
                    Evaluated::State(Position::After(Member::Feature(feature))),
                    end.status,
                )
            });
        }
        joined.refuse("the replay does not reach their mark");
        Ok(())
    }
}

impl Reader<'_, '_> {
    /// The features after `feature` up to and including the first that is not
    /// stateless (§5.4), each where it reads `state`, the active
    /// configuration's, and a pick of it resolves there. A stateless feature
    /// in between, a suppressed one among them, reads the same state, whose
    /// faces carry the stored lists `identities`.
    fn resolve_state(
        &self,
        end: &End<'_>,
        feature: &FeatureId,
        state: &HeldState,
        identities: &[NativeIdentity<FaceId>],
    ) -> Result<ResolvedFromState, CodecError> {
        let mut found = ResolvedFromState::default();
        let Some(index) = self.features.iter().position(|held| &held.id == feature) else {
            return Ok(found);
        };
        let from_active = !matches!(end.base, StateBase::Evaluation(_));
        if !from_active || end.status != EvaluationStatus::Current {
            let reason = if from_active {
                "the stored input state before the feature is not current"
            } else {
                "the input state before the feature is stored only in inactive configurations"
            };
            for next in self.features.iter().skip(index).skip(1) {
                if resolved::blend_picks(&next.definition.operation)
                    .iter()
                    .any(|pick| {
                        !pick
                            .witness
                            .as_ref()
                            .is_some_and(resolved::has_source_geometry)
                    })
                {
                    found.blend_unavailable.push(BlendUnavailable {
                        feature: next.id.clone(),
                        from_active,
                        reasons: vec![reason],
                    });
                }
                if !next.is_stateless() {
                    break;
                }
            }
            return Ok(found);
        }
        let at = Evaluated::State(Position::After(Member::Feature(feature.clone())));
        found.corner_solids.extend(self.broken_corner(index, state));
        let lookup = resolved::StateLookup::new(state, identities);
        for next in self.features.iter().skip(index).skip(1) {
            let corners = self
                .corner_breaks
                .get(&next.id)
                .filter(|_| !next.is_stateless());
            let resolution = resolved::resolve_operation_in(
                self.ctx,
                corners.unwrap_or(&next.definition.operation),
                &lookup,
            )?;
            if corners.is_some() {
                if let (Some((operation, derived)), false) =
                    (resolution.resolved, resolution.corners.is_empty())
                {
                    let joined = JoinedCorners {
                        operation,
                        corners: resolution.corners,
                        before: carriers(state),
                    };
                    found.corner_solids.push(CornerSolid {
                        feature: next.id.clone(),
                        side: CornerSide::Before(joined, at, derived),
                    });
                }
                break;
            }
            let recorded = {
                let operation = resolution
                    .resolved
                    .as_ref()
                    .map_or(&next.definition.operation, |(operation, _)| operation);
                if let FeatureOperation::Hole(hole) = operation {
                    hole_start::start_carriers(hole, identities, &state.records.faces)
                } else {
                    None
                }
            };
            if let Some(faces) = recorded {
                found.hole_start_carriers.push(HoleStartCarriers {
                    feature: next.id.clone(),
                    faces,
                    at: at.clone(),
                });
            }
            if let Some((operation, derived)) = resolution.resolved {
                found.resolved.push(Resolved {
                    feature: next.id.clone(),
                    operation,
                    at: at.clone(),
                    derived,
                    geometry_only: resolution.geometry_only,
                });
            }
            if !resolution.blend_unavailable.is_empty() {
                found.blend_unavailable.push(BlendUnavailable {
                    feature: next.id.clone(),
                    from_active: true,
                    reasons: resolution.blend_unavailable,
                });
            }
            if !next.is_stateless() {
                break;
            }
        }
        Ok(found)
    }

    fn broken_corner(&self, index: usize, state: &HeldState) -> Option<CornerSolid> {
        let feature = self
            .features
            .get(..=index)?
            .iter()
            .rev()
            .find(|feature| !feature.is_stateless())?;
        self.corner_breaks
            .contains_key(&feature.id)
            .then(|| CornerSolid {
                feature: feature.id.clone(),
                side: CornerSide::After(carriers(state)),
            })
    }
}

fn generated_names(
    names: &BTreeMap<EntityRef, NameEntry>,
    prefix: &Prefix,
) -> BTreeMap<Option<Reverse<usize>>, Vec<EntityRef>> {
    let mut generated = BTreeMap::<_, Vec<_>>::new();
    for (entity, entry) in names {
        let mentioned = entry.name.iter().flat_map(TopoName::features);
        // An unranked feature is out of order at every mark, so it sorts first.
        let latest = mentioned
            .map(|feature| prefix.rank(feature))
            .reduce(|latest, rank| latest.zip(rank).map(|(latest, rank)| latest.max(rank)));
        if let Some(latest) = latest {
            generated
                .entry(latest.map(Reverse))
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
    faces: Vec<NativeIdentity<FaceId>>,
    annotations: Annotations,
    losses: Vec<LossNote>,
}

type ReadResult = Result<Result<Read, String>, CodecError>;

fn read_uncharged(
    ctx: &DecodeContext<'_>,
    read: impl FnOnce(&DecodeContext<'_>) -> Result<ReadResult, TransmitError>,
) -> Result<ReadResult, TransmitError> {
    let arena = DecodeArena::new();
    let mut refusal = None;
    let rolled_back = ctx.try_transaction(&arena, |task| {
        let result = Box::new(read(task));
        refusal = task.resource_refusal();
        Err::<std::convert::Infallible, _>(result)
    });
    match rolled_back {
        Ok(never) => match never {},
        Err(Rollback::Failed(result)) => *result,
        Err(Rollback::Unfit) => Ok(Err(refusal.map_or_else(
            || CodecError::malformed("the read of a stored state did not commit"),
            CodecError::ResourceLimit,
        ))),
    }
}

fn read_state_written(
    ctx: &DecodeContext<'_>,
    names: &Names<'_>,
    solves: &ReplaySolves,
    site: &Site<'_>,
    written: Written,
    mark: u32,
    prefix: &Prefix,
) -> Result<ReadResult, TransmitError> {
    let decoded = match crate::design_v11::replayed_states::decode_written_state(
        ctx,
        site.section,
        site.qualifier.as_deref(),
        written,
        solves,
    ) {
        Ok(crate::design_v11::replayed_states::WrittenState::State(Ok(decoded))) => *decoded,
        Ok(crate::design_v11::replayed_states::WrittenState::State(Err(reason))) => {
            return Ok(Ok(Err(reason)))
        }
        Ok(crate::design_v11::replayed_states::WrittenState::Reframe) => {
            return Err(TransmitError::Reframe)
        }
        Err(error) => return Ok(Err(error)),
    };
    let records = match take_state(decoded.geometry, &decoded.bodies) {
        Ok(records) => records,
        Err(error) => return Ok(Err(error)),
    };
    let names = names.state_entries(
        Persistent {
            faces: &decoded.faces,
            wrapped: &decoded.wrapped,
            bodies: &decoded.body_identities,
        },
        &records,
        &decoded.bodies,
        |id| prefix.includes(mark, id),
    );
    Ok(Ok(Ok(Read {
        held: HeldState {
            names,
            ..HeldState::new(records)
        },
        faces: decoded.faces,
        annotations: decoded.annotations,
        losses: decoded.losses,
    })))
}

fn write_and_read(
    ctx: &DecodeContext<'_>,
    read: &(impl Fn(&DecodeContext<'_>, Written, u32, &Prefix) -> Result<ReadResult, TransmitError>
          + Sync),
    replay: &Replay<'_, '_>,
    mark: u32,
    prefix: &Prefix,
) -> Result<ReadResult, TransmitError> {
    let written = replay.write()?;
    read(ctx, written, mark, prefix)
}

struct Ahead<'q, 'a, 'r> {
    queue: &'q Queue,
    scout: Option<Replay<'a, 'r>>,
    deltas: &'a [Delta<'r>],
    next: usize,
    step_error: Option<(usize, ReplayError)>,
    pending: BTreeSet<u32>,
    changed: bool,
    capacity: usize,
    done_cap: usize,
    issued: BTreeSet<usize>,
}

const LOOKAHEAD_STATES: usize = 2;
// resource-cap: MAX_STATE_WORKERS = N
const MAX_STATE_WORKERS: usize = 12;
// resource-cap: MAX_PENDING_STATES = N
const MAX_PENDING_STATES: usize = 14;
const DONE_RESULTS_BYTES_CAP: usize = 64 * 1024 * 1024;
const PENDING_WRITTEN_BYTES_CAP: usize = 40 * 1024 * 1024;

impl Ahead<'_, '_, '_> {
    fn step_one(
        &mut self,
        ctx: &DecodeContext<'_>,
        jobs: &mut Vec<Job>,
    ) -> Option<(usize, ReplayError)> {
        let Some(scout) = &mut self.scout else {
            return None;
        };
        let Some(delta) = self.deltas.get(self.next) else {
            self.scout = None;
            return None;
        };
        if self.pending.is_empty() {
            self.scout = None;
            return None;
        }
        if let Err(error) = scout.step() {
            let err_index = self.next;
            self.step_error = Some((err_index, error));
            self.scout = None;
            return Some((err_index, error));
        }
        let index = self.next;
        let Some(next_idx) = self.next.checked_add(1) else {
            self.scout = None;
            return None;
        };
        self.next = next_idx;
        self.changed |= !delta.is_empty();
        let mark = delta.target().identifier();
        if !self.pending.remove(&mark) || !self.changed {
            if self.pending.is_empty() {
                self.scout = None;
            }
            return None;
        }
        if let Ok(written) = scout.write() {
            self.changed = false;
            let written_bytes = written.byte_len();
            self.issued.insert(index);
            self.queue
                .pending_bytes
                .fetch_add(written_bytes, Ordering::Relaxed);
            self.queue.in_flight.fetch_add(1, Ordering::Relaxed);
            jobs.push(Job {
                index,
                mark,
                written,
                written_bytes,
                checkpoint: ctx.checkpoint(),
            });
        }
        if self.pending.is_empty() {
            self.scout = None;
        }
        None
    }

    fn flush_jobs(&self, jobs: Vec<Job>, scout_done: bool) {
        if !jobs.is_empty() || scout_done {
            let mut shared = lock(&self.queue.shared);
            shared.jobs.extend(jobs);
            if scout_done {
                shared.scout_done = true;
            }
            self.queue.work_signal.notify_all();
        }
    }

    fn step_past(&mut self, ctx: &DecodeContext<'_>, target: usize) -> Option<ReplayError> {
        if let Some((err_index, error)) = self.step_error {
            if err_index == target {
                return Some(error);
            }
            return None;
        }
        let had_scout = self.scout.is_some();
        let mut jobs = Vec::new();
        let mut target_error = None;
        while self.next <= target && self.scout.is_some() {
            if let Some((err_index, error)) = self.step_one(ctx, &mut jobs) {
                if err_index == target {
                    target_error = Some(error);
                }
                break;
            }
        }
        self.flush_jobs(jobs, had_scout && self.scout.is_none());
        target_error
    }

    fn take(&mut self, ctx: &DecodeContext<'_>, index: usize) -> Option<ReadResult> {
        self.issued = self.issued.split_off(&index);
        let ready = {
            let mut shared = lock(&self.queue.shared);
            let mut dropped_bytes = 0usize;
            let mut dropped_jobs = 0usize;
            shared.jobs.retain(|job| {
                let keep = job.index >= index;
                if !keep {
                    if let Some(next) = dropped_bytes.checked_add(job.written_bytes) {
                        dropped_bytes = next;
                    }
                    if let Some(next) = dropped_jobs.checked_add(1) {
                        dropped_jobs = next;
                    }
                }
                keep
            });
            if dropped_bytes > 0 {
                self.queue
                    .pending_bytes
                    .fetch_sub(dropped_bytes, Ordering::Relaxed);
            }
            if dropped_jobs > 0 {
                self.queue
                    .in_flight
                    .fetch_sub(dropped_jobs, Ordering::Relaxed);
            }
            let mut kept = shared.done.split_off(&index);
            let mut dropped_done_bytes = 0_usize;
            for (_, bytes) in shared.done.values() {
                if let Some(next) = dropped_done_bytes.checked_add(*bytes) {
                    dropped_done_bytes = next;
                }
            }
            let ready = if self.issued.contains(&index) {
                kept.remove(&index).map(|(outcome, bytes)| {
                    if let Some(next) = dropped_done_bytes.checked_add(bytes) {
                        dropped_done_bytes = next;
                    }
                    outcome
                })
            } else {
                None
            };
            if dropped_done_bytes > 0 {
                self.queue
                    .done_bytes
                    .fetch_sub(dropped_done_bytes, Ordering::Relaxed);
            }
            shared.done = kept;
            ready
        };
        if !self.issued.remove(&index) {
            self.issue(ctx);
            return None;
        }
        let outcome = match ready {
            Some(outcome) => outcome,
            None => {
                self.issue(ctx);
                loop {
                    let can_refill = self.scout.is_some() && self.issued.len() < self.done_cap;
                    match self.queue.wait_or_refill(index, can_refill, self.capacity) {
                        WaitStep::Done(outcome) => break *outcome,
                        WaitStep::Refill => self.issue(ctx),
                        WaitStep::RunLocal => return None,
                    }
                }
            }
        };
        self.issue(ctx);
        let (result, trace) = outcome?;
        let refused = matches!(result, Err(CodecError::ResourceLimit(_)));
        (!refused && ctx.accept_trace(&trace)).then_some(result)
    }

    fn issue(&mut self, ctx: &DecodeContext<'_>) {
        if self.scout.is_none() {
            return;
        }
        let mut jobs = Vec::new();
        while self.queue.in_flight.load(Ordering::Relaxed) < self.capacity
            && self.issued.len() < self.done_cap
            && self.scout.is_some()
            && (self.issued.is_empty()
                || (self.queue.pending_bytes.load(Ordering::Relaxed) < PENDING_WRITTEN_BYTES_CAP
                    && self.queue.done_bytes.load(Ordering::Relaxed) < DONE_RESULTS_BYTES_CAP))
        {
            if self.step_one(ctx, &mut jobs).is_some() {
                break;
            }
        }
        self.flush_jobs(jobs, self.scout.is_none());
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Job {
    index: usize,
    mark: u32,
    written: Written,
    written_bytes: usize,
    checkpoint: DecodeCheckpoint,
}

type Outcome = Option<(ReadResult, DecodeTrace)>;

enum WaitStep {
    Done(Box<Outcome>),
    Refill,
    RunLocal,
}

fn outcome_approx_bytes(outcome: &Outcome) -> Option<usize> {
    let Some((Ok(Ok(read)), _)) = outcome else {
        return Some(0);
    };
    let records = topology_len(&read.held.records)?;
    records
        .checked_mul(256)?
        .checked_add(read.held.names.len().checked_mul(128)?)?
        .checked_add(read.annotations.provenance.len().checked_mul(128)?)?
        .checked_add(read.losses.len().checked_mul(128)?)
}

#[derive(Default)]
struct Queue {
    shared: Mutex<Shared>,
    pending_bytes: AtomicUsize,
    in_flight: AtomicUsize,
    done_bytes: AtomicUsize,
    work_signal: Condvar,
    wait_signal: Condvar,
}

#[derive(Default)]
struct Shared {
    jobs: VecDeque<Job>,
    done: BTreeMap<usize, (Outcome, usize)>,
    #[cfg(test)]
    pending_workers: usize,
    active_workers: usize,
    scout_done: bool,
    closed: bool,
    failed: bool,
}

impl Shared {
    fn no_workers(&self) -> bool {
        #[cfg(test)]
        {
            self.active_workers == 0 && self.pending_workers == 0
        }
        #[cfg(not(test))]
        {
            self.active_workers == 0
        }
    }
}

struct ActiveWorker<'q>(&'q Queue);

impl Drop for ActiveWorker<'_> {
    fn drop(&mut self) {
        let mut shared = lock(&self.0.shared);
        if let Some(remaining) = shared.active_workers.checked_sub(1) {
            shared.active_workers = remaining;
        }
        if shared.active_workers == 0 {
            self.0.wait_signal.notify_all();
        }
    }
}

impl Queue {
    fn work(
        &self,
        solves: Option<&ReplaySolves>,
        read: &(impl Fn(&DecodeContext<'_>, Written, u32, &Prefix) -> Result<ReadResult, TransmitError>
              + Sync),
        prefix: &Prefix,
    ) {
        {
            let mut shared = lock(&self.shared);
            #[cfg(test)]
            {
                shared.pending_workers = shared.pending_workers.saturating_sub(1);
            }
            let Some(next) = shared.active_workers.checked_add(1) else {
                return;
            };
            shared.active_workers = next;
        }
        let _active = ActiveWorker(self);
        let _failing = Failing(self);
        loop {
            let job = {
                let mut shared = lock(&self.shared);
                loop {
                    if let Some(job) = shared.jobs.pop_front() {
                        break Some(job);
                    }
                    if shared.closed || shared.scout_done {
                        break None;
                    }
                    shared = self
                        .work_signal
                        .wait(shared)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            let Some(job) = job else {
                return;
            };
            let Job {
                index,
                mark,
                written,
                written_bytes,
                checkpoint,
            } = job;
            self.pending_bytes
                .fetch_sub(written_bytes, Ordering::Relaxed);
            let outcome = {
                let _worker = solves.map(|solves| solves.reserve_state_workers(1));
                let arena = DecodeArena::new();
                let local = checkpoint.resume(&arena);
                read(&local, written, mark, prefix)
                    .ok()
                    .map(|result| (result, local.take_trace()))
            };
            let approx_bytes = outcome_approx_bytes(&outcome).unwrap_or(DONE_RESULTS_BYTES_CAP);
            {
                let mut shared = lock(&self.shared);
                if approx_bytes > 0 {
                    self.done_bytes.fetch_add(approx_bytes, Ordering::Relaxed);
                }
                self.in_flight.fetch_sub(1, Ordering::Relaxed);
                shared.done.insert(index, (outcome, approx_bytes));
            }
            self.wait_signal.notify_all();
        }
    }

    fn wait_or_refill(&self, index: usize, can_refill: bool, capacity: usize) -> WaitStep {
        let mut shared = lock(&self.shared);
        loop {
            if let Some((outcome, bytes)) = shared.done.remove(&index) {
                if bytes > 0 {
                    self.done_bytes.fetch_sub(bytes, Ordering::Relaxed);
                }
                return WaitStep::Done(Box::new(outcome));
            }
            if shared.failed {
                return WaitStep::Done(Box::new(None));
            }
            if can_refill
                && self.in_flight.load(Ordering::Relaxed) < capacity
                && self.pending_bytes.load(Ordering::Relaxed) < PENDING_WRITTEN_BYTES_CAP
                && self.done_bytes.load(Ordering::Relaxed) < DONE_RESULTS_BYTES_CAP
            {
                return WaitStep::Refill;
            }
            if shared.no_workers() {
                let (guard, timed_out) = self
                    .wait_signal
                    .wait_timeout(shared, std::time::Duration::from_millis(5))
                    .unwrap_or_else(PoisonError::into_inner);
                shared = guard;
                if timed_out.timed_out() && shared.no_workers() {
                    if let Some(pos) = shared.jobs.iter().position(|job| job.index == index) {
                        if let Some(job) = shared.jobs.remove(pos) {
                            self.pending_bytes
                                .fetch_sub(job.written_bytes, Ordering::Relaxed);
                            self.in_flight.fetch_sub(1, Ordering::Relaxed);
                        }
                        return WaitStep::RunLocal;
                    }
                }
            } else {
                shared = self
                    .wait_signal
                    .wait(shared)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
    }
}

struct Closing<'q>(&'q Queue);

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        lock(&self.0.shared).closed = true;
        self.0.work_signal.notify_all();
    }
}

struct Failing<'q>(&'q Queue);

impl Drop for Failing<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            lock(&self.0.shared).failed = true;
            self.0.wait_signal.notify_all();
        }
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
