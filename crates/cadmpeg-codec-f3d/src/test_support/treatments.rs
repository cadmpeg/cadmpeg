// SPDX-License-Identifier: Apache-2.0
//! Treatment sets written as definitions of the feature arena.

use crate::design::edge_resolve::arena::copy_treatment;
use crate::design::edge_resolve::group_edges::{GroupEdges, TreatmentSet, TreatmentSize};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::features::edge_treatments::{ChamferSpec, RadiusSpec};
use cadmpeg_ir::features::selections::EdgeSelection;
use cadmpeg_ir::{
    design::ids::FeatureId,
    features::{FeatureDefinition, FeatureOperation},
};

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
        } => (
            state,
            edges.as_slice(),
            unresolved.iter().map(|id| id.as_str().to_owned()).collect(),
        ),
        _ => return GroupEdges::Current(Vec::new()),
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
            .map(|edge| {
                crate::ids::feature_input_edge_slot(feature, state_id, edge)
                    .expect("an edge of the input state")
            })
            .collect(),
        unresolved,
        inferred: false,
    }
}

/// The sets of a fillet or chamfer definition.
pub(crate) fn sets<'a>(
    definition: &FeatureDefinition,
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
    let FeatureDefinition::Operation(operation) = definition else {
        panic!("expected an operation");
    };
    match operation {
        FeatureOperation::Fillet { groups } => groups
            .iter()
            .map(|group| {
                let size = match group.radius {
                    RadiusSpec::Constant { radius } => TreatmentSize::Radius(radius.get()),
                    _ => TreatmentSize::Other,
                };
                set(&group.edges, size)
            })
            .collect(),
        FeatureOperation::Chamfer { groups, .. } => groups
            .iter()
            .map(|group| {
                let size = match group.spec {
                    ChamferSpec::Distance { distance } => {
                        TreatmentSize::Setbacks([distance.get(); 2])
                    }
                    ChamferSpec::TwoDistances { first, second } => {
                        TreatmentSize::Setbacks([first.get(), second.get()])
                    }
                    ChamferSpec::Unresolved { .. } | ChamferSpec::DistanceAngle { .. } => {
                        TreatmentSize::Other
                    }
                };
                set(&group.edges, size)
            })
            .collect(),
        other => panic!("expected a treatment, got {other:?}"),
    }
}

/// Write the edges of `sets` into `definition`.
pub(crate) fn write(
    definition: &mut FeatureDefinition,
    feature: &FeatureId,
    sets: Vec<TreatmentSet<'_>>,
) {
    let edges = sets
        .into_iter()
        .filter_map(|set| Some((set.group?.id.clone(), set.edges)))
        .collect();
    copy_treatment(definition, feature, &edges);
}
