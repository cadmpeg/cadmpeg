// SPDX-License-Identifier: Apache-2.0
//! The states of a part other than its current state (§5.4).
//!
//! `SolidWorks` stores the model of a configuration it has rebuilt as a
//! partition of its own (`Config-N-Partition`). The active configuration's is
//! the current geometry (§5.5). Every other configuration whose partition the
//! decoder reads has its state at the end of the tree as an evaluation of its
//! own, based on `Empty`: its partition is a kernel index space the current
//! geometry does not hold, so its records leave the current geometry. A
//! configuration whose partition is not stored and that the source flags as
//! needing a rebuild (`swConfigurationNeedsUpdate`) has an evaluation with no
//! content and status `Stale`; a stored partition so flagged is a stale state.
//! A configuration whose partition is not stored charges a loss that names
//! it.
//!
//! The states between features are in [`between`]. A configuration's
//! partition stores them as its Deltas stream, which replays mark by mark
//! along the main line to the node set of every earlier state (§3.1, Stored
//! states). The first word of a feature's `moPMarkRecord_c` is the PMARK id
//! of the mark set after it. A state joined to a feature is the state after
//! it, `of: State(After(feature))`: its records those the partition's
//! builder makes of that node set, its names those of [`Names::entries`],
//! and its base the next later stated state, the last one on the
//! configuration's latest state (§5.4). A stored state that is not stated
//! has no evaluation, which §5.4 reads as not read, and charges a loss of
//! its configuration.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::configuration::DesignConfiguration;
use cadmpeg_ir::design::evaluation::{
    BaseChain, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::ids::{ContainerId, EvaluationId};
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, FaceId, Identity, ProductDefinitionId};
use cadmpeg_ir::queries::ExtentIndex;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::EntitySchema;

use super::names::Names;
use crate::brep::attrib::NativeIdentity;

pub(super) mod between;
pub(super) mod booleans;
pub(super) mod name_order;
use crate::design_read::configurations::{of_record, Configuration};
use crate::history::project::neutral_configuration_id;
use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;

pub(super) struct Scope<'a> {
    pub(super) resolver: &'a CadIr,
    pub(super) definition: &'a ProductDefinitionId,
    pub(super) timeline: &'a ContainerId,
    pub(super) features: &'a [Feature],
    pub(super) configurations: &'a [DesignConfiguration],
    pub(super) active: Option<&'a ConfigurationId>,
    pub(super) stored: &'a [Configuration],
    pub(super) current: &'a [BodyId],
    pub(super) given_up: &'a BTreeSet<String>,
    pub(super) held_wrapped: &'a [NativeIdentity<FaceId>],
}

#[derive(Default)]
pub(super) struct States {
    pub(super) evaluations: Vec<Evaluation>,
    pub(super) records: usize,
    /// The geometry records that only those states hold, by id, with the
    /// configuration whose state holds each: no current body reaches them,
    /// so they are no part of the current geometry (§5.5).
    pub(super) retired: BTreeMap<String, ConfigurationId>,
}

pub(super) fn configuration_states(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    scope: &Scope<'_>,
    names: &Names<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<States, CodecError> {
    let current = scope.current.iter().collect::<HashSet<_>>();
    let mut evaluations = Vec::new();
    let mut records = 0_usize;
    let mut inactive = Inactive::default();
    for configuration in scope.configurations {
        if Some(&configuration.id) == scope.active {
            continue;
        }
        let (at, depended) = end_of_tree(scope, &configuration.id)?;
        let native = configuration
            .native_ref
            .as_ref()
            .and_then(|id| of_record(scope.stored, id.as_str()));
        let stale = native.is_some_and(|native| native.needs_update(ir.source.as_ref()));
        let bodies = native.and_then(|native| native.bodies.as_deref());
        let content = match bodies {
            Some(bodies) => {
                let Some(topology) = inactive.hold_bodies(
                    &ir.geometry,
                    &configuration.id,
                    bodies,
                    &current,
                    losses,
                    |extents| extents.records(bodies).map(sorted),
                )?
                else {
                    continue;
                };
                let base = BaseChain::new(StateBase::Empty, 0, &ctx.policy().limits)
                    .link(evaluation_id(&configuration.id))?;
                let table = names.held_entries(scope.held_wrapped, &topology, bodies, |feature| {
                    depended.contains(feature)
                });
                let added = topology_len(&topology)
                    .and_then(|n| n.checked_add(table.len()))
                    .ok_or_else(|| CodecError::malformed("state record count overflow"))?;
                records = records
                    .checked_add(added)
                    .ok_or_else(|| CodecError::malformed("state record count overflow"))?;
                topology_ids(&topology, |id| {
                    inactive.hold(id.as_str(), &configuration.id);
                });
                Some(StateContent {
                    base,
                    delta: StateDelta {
                        records: topology,
                        names: table
                            .into_iter()
                            .map(|(entity, entry)| (entity, Some(entry)))
                            .collect(),
                        ..StateDelta::default()
                    },
                })
            }
            None => {
                if let Some(native) = native {
                    let given_up = native
                        .native_ref
                        .as_ref()
                        .is_some_and(|native_ref| scope.given_up.contains(native_ref));
                    losses.push(not_stored(configuration, stale, given_up));
                }
                if !stale {
                    continue;
                }
                None
            }
        };
        evaluations.push(Evaluation {
            configuration: Some(configuration.id.clone()),
            content,
            ..Evaluation::new(
                evaluation_id(&configuration.id),
                scope.definition.clone(),
                Evaluated::State(at.clone()),
                if stale {
                    EvaluationStatus::Stale
                } else {
                    EvaluationStatus::Current
                },
            )
        });
    }
    Ok(States {
        evaluations,
        records,
        retired: inactive.retired(scope.current)?,
    })
}

#[derive(Default)]
struct Inactive<'g> {
    extents: Option<ExtentIndex<'g>>,
    held: BTreeMap<String, ConfigurationId>,
}

impl<'g> Inactive<'g> {
    fn extents(&mut self, geometry: &'g Topology) -> Result<&ExtentIndex<'g>, CodecError> {
        Ok(match &mut self.extents {
            Some(extents) => extents,
            slot @ None => slot.insert(ExtentIndex::new(geometry).map_err(CodecError::malformed)?),
        })
    }

    fn hold(&mut self, id: &str, configuration: &ConfigurationId) {
        if !self.held.contains_key(id) {
            self.held.insert(id.to_owned(), configuration.clone());
        }
    }

    fn hold_bodies<T>(
        &mut self,
        geometry: &'g Topology,
        owner: &ConfigurationId,
        bodies: &[BodyId],
        current: &HashSet<&BodyId>,
        losses: &mut Vec<LossNote>,
        read: impl FnOnce(&ExtentIndex<'g>) -> Result<T, cadmpeg_ir::queries::EditError>,
    ) -> Result<Option<T>, CodecError> {
        if let Some(note) = shared_bodies(owner, bodies, current) {
            losses.push(note);
            return Ok(None);
        }
        let value = read(self.extents(geometry)?).map_err(CodecError::malformed)?;
        Ok(Some(value))
    }

    fn retired(self, current: &[BodyId]) -> Result<BTreeMap<String, ConfigurationId>, CodecError> {
        let mut held = self.held;
        if let Some(extents) = self.extents.filter(|_| !held.is_empty()) {
            for id in extents.ids(current).map_err(CodecError::malformed)? {
                held.remove(id);
            }
        }
        Ok(held)
    }
}

fn shared_bodies(
    configuration: &ConfigurationId,
    bodies: &[BodyId],
    current: &HashSet<&BodyId>,
) -> Option<LossNote> {
    let shared = bodies
        .iter()
        .filter(|body| current.contains(body))
        .map(BodyId::as_str)
        .collect::<Vec<_>>();
    (!shared.is_empty()).then(|| {
        SldprtLossCode::ConfigStateUnstated.note(format!(
            "configuration {configuration}: its stored bodies share {} id(s) with the current bodies ({}); its state is not stated.",
            shared.len(),
            shared.join(", ")
        ))
    })
}

pub(super) fn retired_records(
    ir: &CadIr,
    stored: &[Configuration],
    histories: &[FeatureHistory],
    current: &[BodyId],
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<String, ConfigurationId>, CodecError> {
    let Some((configurations, active)) =
        super::configurations::native_with_active(histories, ir.source.as_ref())
    else {
        return Ok(BTreeMap::new());
    };
    let current_ids = current.iter().collect::<HashSet<_>>();
    let mut inactive = Inactive::default();
    let active = &configurations[active].id;
    for configuration in &configurations {
        if &configuration.id == active {
            continue;
        }
        let Some(bodies) = of_record(stored, &configuration.id)
            .and_then(|native| native.bodies.as_deref())
            .filter(|bodies| !bodies.is_empty())
        else {
            continue;
        };
        let owner = neutral_configuration_id(&configuration.id)?;
        let Some(held) = inactive.hold_bodies(
            &ir.geometry,
            &owner,
            bodies,
            &current_ids,
            losses,
            |extents| extents.ids(bodies),
        )?
        else {
            continue;
        };
        for id in held {
            inactive.hold(id, &owner);
        }
    }
    inactive.retired(current)
}

pub(crate) fn unstated_records(
    geometry: &Topology,
    bodies: &[BodyId],
    kept: &[BodyId],
) -> Result<BTreeMap<String, usize>, CodecError> {
    let extents = ExtentIndex::new(geometry).map_err(CodecError::malformed)?;
    let kept = extents.ids(kept).map_err(CodecError::malformed)?;
    let kept = kept.into_iter().collect::<HashSet<_>>();
    let mut records = BTreeMap::new();
    for (position, body) in bodies.iter().enumerate() {
        for id in extents.ids([body]).map_err(CodecError::malformed)? {
            if !kept.contains(id) {
                records.entry(id.to_owned()).or_insert(position);
            }
        }
    }
    Ok(records)
}

pub(super) fn modifiers_unstated(
    names: &Names<'_>,
    modifiers: &[(String, u32)],
    (geometry, bodies, table): (&Topology, &[BodyId], &BTreeMap<EntityRef, NameEntry>),
    evaluations: &[Evaluation],
) -> Option<LossNote> {
    let modifiers = modifiers
        .iter()
        .map(|(body, source)| (body.as_str(), *source))
        .collect::<HashMap<_, _>>();
    let mut unstated = NamedCount::default();
    for (body, feature) in
        names.unnamed_modifiers(&modifiers, geometry, bodies.iter(), table.iter())
    {
        unstated.push(format!("{} by {}", body.as_str(), feature.as_str()));
    }
    for evaluation in evaluations {
        let (Some(configuration), Some(content)) = (&evaluation.configuration, &evaluation.content)
        else {
            continue;
        };
        let StateDelta {
            records,
            names: table,
            ..
        } = &content.delta;
        let table = table.iter();
        let entries = table.filter_map(|(entity, entry)| Some((entity, entry.as_ref()?)));
        let bodies = records.bodies.iter().map(|body| &body.id);
        for (body, feature) in names.unnamed_modifiers(&modifiers, records, bodies, entries) {
            unstated.push(format!(
                "{} of {} by {}",
                body.as_str(),
                configuration.as_str(),
                feature.as_str()
            ));
        }
    }
    (!unstated.is_empty()).then(|| {
        SldprtLossCode::DesignBodyModifierUnstated.note(format!(
            "{} bodies do not state the feature that modified them last, which no name of their \
             faces states: {unstated}",
            unstated.count()
        ))
    })
}

fn not_stored(configuration: &DesignConfiguration, stale: bool, given_up: bool) -> LossNote {
    let (code, partition, flagged) = if given_up {
        (
            SldprtLossCode::ConfigStateUnstated,
            "its stored partition is given up",
            " and the file flags it as needing a rebuild, so its state is stale",
        )
    } else {
        (
            SldprtLossCode::ConfigStateNotStored,
            "the file stores no partition of it",
            " and flags it as needing a rebuild, so its state is stale",
        )
    };
    let flag = if stale {
        flagged
    } else {
        ", so its state is not stated"
    };
    code.note(format!(
        "configuration {} ({:?}): {partition}{flag}.",
        configuration.id, configuration.name
    ))
}

/// The state at the end of the tree, spelled after its last member that is
/// not stateless (§5.4), and the features that state depends on.
fn end_of_tree<'a>(
    scope: &Scope<'a>,
    configuration: &ConfigurationId,
) -> Result<(Position, HashSet<&'a FeatureId>), CodecError> {
    let features = scope.features.iter().map(|feature| &feature.id);
    let last = scope
        .resolver
        .last_state_change(features.clone(), Some(configuration))
        .map_err(|error| CodecError::malformed(error.to_string()))?;
    let Some(last) = last else {
        return Ok((Position::Start(scope.timeline.clone()), HashSet::new()));
    };
    let depended = features
        .take_while(|feature| *feature != last)
        .chain([last])
        .collect();
    Ok((Position::After(Member::Feature(last.clone())), depended))
}

fn resolved_stateless(
    ir: &CadIr,
    feature: &Feature,
    configuration: Option<&ConfigurationId>,
) -> Result<bool, CodecError> {
    ir.is_stateless(&feature.id, configuration)
        .map_err(|error| CodecError::malformed(error.to_string()))
}

fn evaluation_id(configuration: &ConfigurationId) -> EvaluationId {
    EvaluationId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "model", "evaluation"),
        Identity::from(configuration.clone()).key(),
    ))
}

fn sorted(mut extent: Topology) -> Topology {
    macro_rules! sort {
        ($($field:ident $arm:ident),*) => {
            $(extent.$field.sort_by(|a, b| a.identity().cmp(b.identity()));)*
        };
    }
    cadmpeg_ir::topology_arenas!(sort);
    extent
}

/// The records of `geometry` that belong to the state of `bodies`, each arena
/// sorted by id.
fn state_records(geometry: &Topology, bodies: &[BodyId]) -> Result<Topology, CodecError> {
    let index = ExtentIndex::new(geometry).map_err(CodecError::malformed)?;
    index
        .records(bodies)
        .map(sorted)
        .map_err(CodecError::malformed)
}

fn take_state(geometry: Topology, bodies: &[BodyId]) -> Result<Topology, CodecError> {
    geometry
        .into_extent(bodies)
        .map(sorted)
        .map_err(CodecError::malformed)
}

fn topology_len(topology: &Topology) -> Option<usize> {
    macro_rules! count {
        ($($field:ident $arm:ident),*) => {
            Some(0_usize) $(.and_then(|n| n.checked_add(topology.$field.len())))*
        };
    }
    cadmpeg_ir::topology_arenas!(count)
}

pub(crate) fn topology_ids<'a>(topology: &'a Topology, mut visit: impl FnMut(&'a Identity)) {
    macro_rules! visit_ids {
        ($($field:ident $arm:ident),*) => {
            $(for record in &topology.$field {
                visit(record.id.as_ref());
            })*
        };
    }
    cadmpeg_ir::topology_arenas!(visit_ids);
}
