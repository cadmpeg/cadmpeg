// SPDX-License-Identifier: Apache-2.0
//! Treatment sets read from and written into fillet and chamfer definitions
//! that a test states, so that blend binding tests state their groups as
//! definitions.

use crate::design::edge_resolve::group_edges::{GroupEdges, TreatmentSet, TreatmentSize};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::{EdgeId, FeatureInputTopologyId, HistoricalEdgeId};
use cadmpeg_ir::scalar::PositiveLength;
use std::collections::{HashMap, HashSet};

/// The edges that a treatment group selects.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EdgeSelection {
    Unresolved,
    Edges(Vec<EdgeId>),
    /// Distinct edges of the feature's input topology `state`.
    Historical {
        state: FeatureInputTopologyId,
        edges: Vec<HistoricalEdgeId>,
        native: String,
    },
    /// The edges of `state` that history proves for part of the native
    /// group, and the native members it does not prove.
    HistoricalPartial {
        state: FeatureInputTopologyId,
        edges: Vec<HistoricalEdgeId>,
        unresolved: Vec<String>,
        native: String,
    },
    Native(String),
}

fn distinct<T: Eq + std::hash::Hash>(members: &[T]) -> bool {
    let mut seen = HashSet::new();
    members.iter().all(|member| seen.insert(member))
}

impl EdgeSelection {
    fn historical(
        state: FeatureInputTopologyId,
        edges: Vec<HistoricalEdgeId>,
        native: String,
    ) -> Option<Self> {
        (!edges.is_empty() && distinct(&edges) && !native.trim().is_empty()).then_some(
            Self::Historical {
                state,
                edges,
                native,
            },
        )
    }

    fn historical_partial(
        state: FeatureInputTopologyId,
        edges: Vec<HistoricalEdgeId>,
        unresolved: Vec<String>,
        native: String,
    ) -> Option<Self> {
        (distinct(&edges)
            && !unresolved.is_empty()
            && unresolved.iter().all(|member| !member.trim().is_empty())
            && distinct(&unresolved)
            && !native.trim().is_empty())
        .then_some(Self::HistoricalPartial {
            state,
            edges,
            unresolved,
            native,
        })
    }
}

/// The radius of a fillet group.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RadiusSpec {
    Constant { radius: PositiveLength },
    Chordal { chord_length: PositiveLength },
}

/// The setback of a chamfer group.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ChamferSpec {
    Distance { distance: PositiveLength },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FilletGroup {
    pub(crate) edges: EdgeSelection,
    pub(crate) radius: RadiusSpec,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChamferGroup {
    pub(crate) edges: EdgeSelection,
    pub(crate) spec: ChamferSpec,
}

/// A fillet or chamfer definition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Definition {
    Fillet { groups: Vec<FilletGroup> },
    Chamfer { groups: Vec<ChamferGroup> },
}

/// The history-input edge `slot` of `feature` at `state_id`.
fn edge_id(feature: &FeatureId, state_id: i64, slot: i64) -> HistoricalEdgeId {
    HistoricalEdgeId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "history-input", "edge"),
        crate::ids::feature_input_prefix(feature, state_id).colon(slot),
    )
}

/// The slot of the history-input `edge` of `feature` at `state_id`.
fn edge_slot(feature: &FeatureId, state_id: i64, edge: &HistoricalEdgeId) -> Option<i64> {
    let prefix = crate::ids::feature_input_prefix(feature, state_id);
    let (_, key) = edge.as_str().split_once('#')?;
    let slot = key
        .strip_prefix(prefix.as_str())?
        .strip_prefix(':')?
        .parse::<i64>()
        .ok()
        .filter(|slot| *slot >= 0)?;
    (edge_id(feature, state_id, slot) == *edge).then_some(slot)
}

/// `edges` as the selection of the group `native` of `feature`.
pub(crate) fn selection(edges: &GroupEdges, feature: &FeatureId, native: &str) -> EdgeSelection {
    let selection = match edges {
        GroupEdges::Unread => None,
        GroupEdges::Unresolved => Some(EdgeSelection::Unresolved),
        GroupEdges::Current(edges) => Some(EdgeSelection::Edges(edges.clone())),
        GroupEdges::State {
            state_id,
            slots,
            unresolved,
            ..
        } => {
            let state = crate::ids::feature_input_topology_id(feature, *state_id);
            let edges = slots
                .iter()
                .map(|slot| edge_id(feature, *state_id, *slot))
                .collect();
            let native = native.to_owned();
            if unresolved.is_empty() {
                EdgeSelection::historical(state, edges, native)
            } else {
                EdgeSelection::historical_partial(state, edges, unresolved.clone(), native)
            }
        }
    };
    selection.unwrap_or_else(|| EdgeSelection::Native(native.to_owned()))
}

/// The edges that `selection` states for `feature`.
pub(crate) fn group_edges(selection: &EdgeSelection, feature: &FeatureId) -> GroupEdges {
    let (state, edges, unresolved) = match selection {
        EdgeSelection::Native(_) => return GroupEdges::Unread,
        EdgeSelection::Unresolved => return GroupEdges::Unresolved,
        EdgeSelection::Edges(edges) => return GroupEdges::Current(edges.clone()),
        EdgeSelection::Historical { state, edges, .. } => (state, edges.as_slice(), Vec::new()),
        EdgeSelection::HistoricalPartial {
            state,
            edges,
            unresolved,
            ..
        } => (state, edges.as_slice(), unresolved.clone()),
    };
    let state_id = state
        .as_str()
        .rsplit(':')
        .next()
        .and_then(|id| id.parse().ok())
        .expect("state id");
    GroupEdges::State {
        state_id,
        slots: edges
            .iter()
            .map(|edge| edge_slot(feature, state_id, edge).expect("an edge of the input state"))
            .collect(),
        unresolved,
        inferred: false,
    }
}

/// The sets of a fillet or chamfer definition.
pub(crate) fn sets<'a>(
    definition: &Definition,
    feature: &FeatureId,
    scope: &DesignParameterScope,
    groups: &'a [DesignConstructionOperandGroup],
) -> Vec<TreatmentSet<'a>> {
    let set = |edges: &EdgeSelection, size| {
        let native = match edges {
            EdgeSelection::Native(native) => native.as_str(),
            EdgeSelection::Historical { native, .. } => native.as_str(),
            EdgeSelection::HistoricalPartial { native, .. } => native.as_str(),
            _ => "",
        };
        TreatmentSet {
            group: match groups
                .iter()
                .filter(|group| {
                    group.id == native
                        && group.scope_record_index == scope.record_index
                        && crate::ids::native_stream(&group.id)
                            == crate::ids::native_stream(&scope.id)
                })
                .collect::<Vec<_>>()
                .as_slice()
            {
                [group] => Some(group),
                _ => None,
            },
            edges: group_edges(edges, feature),
            size,
        }
    };
    match definition {
        Definition::Fillet { groups } => groups
            .iter()
            .map(|group| {
                let size = match group.radius {
                    RadiusSpec::Constant { radius } => TreatmentSize::Radius(radius.get()),
                    RadiusSpec::Chordal { .. } => TreatmentSize::Other,
                };
                set(&group.edges, size)
            })
            .collect(),
        Definition::Chamfer { groups } => groups
            .iter()
            .map(|group| {
                let ChamferSpec::Distance { distance } = group.spec;
                set(&group.edges, TreatmentSize::Setbacks([distance.get(); 2]))
            })
            .collect(),
    }
}

/// Write the edges of `sets` into `definition`.
pub(crate) fn write(definition: &mut Definition, feature: &FeatureId, sets: Vec<TreatmentSet<'_>>) {
    let edges = sets
        .into_iter()
        .filter_map(|set| Some((set.group?.id.clone(), set.edges)))
        .collect();
    copy_treatment(definition, feature, &edges);
}

fn copy_treatment(
    definition: &mut Definition,
    feature: &FeatureId,
    groups: &HashMap<String, GroupEdges>,
) {
    let selections: Vec<&mut EdgeSelection> = match definition {
        Definition::Fillet { groups } => groups.iter_mut().map(|g| &mut g.edges).collect(),
        Definition::Chamfer { groups } => groups.iter_mut().map(|g| &mut g.edges).collect(),
    };
    for edges in selections {
        let native = match &*edges {
            EdgeSelection::Native(native) => native.clone(),
            EdgeSelection::HistoricalPartial { native, .. } => native.clone(),
            _ => continue,
        };
        if let Some(group) = groups.get(&native) {
            *edges = selection(group, feature, &native);
        }
    }
}

/// The edge slots that a historical selection names, in order.
#[track_caller]
pub(crate) fn historical_slots(selection: &EdgeSelection) -> Vec<String> {
    let EdgeSelection::Historical { edges, .. } = selection else {
        panic!("expected a historical selection, got {selection:?}");
    };
    edges
        .iter()
        .map(|edge| edge.as_str().rsplit(':').next().unwrap().to_owned())
        .collect()
}
