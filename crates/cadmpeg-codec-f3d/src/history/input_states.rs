// SPDX-License-Identifier: Apache-2.0
//! The geometry of the entities that operands select in the states before
//! their features.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::selection::Witness;
use cadmpeg_ir::features::evaluation::HistoricalFaceSurface;
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::units::UnitVector3;

use super::binding_histories::{history_state_indexes, visit_states_oldest_first};
use super::history_states::{
    bound_scope_history, effective_scope_previous_history_state_id, unique_history_state,
    unique_history_state_pair,
};
use crate::history_records::{AsmHistoricalTopology, AsmHistory};
use crate::ids::native_stream;
use crate::records::feature::input_state::{DesignInputEntity, DesignInputState};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::construction::{DesignConstructionOperandGroup, DesignGroupEntity};
use crate::records::topology::edge_identity::{DesignEdgeIdentityOperand, DesignEdgeOperand};
use crate::records::topology::entity_selection::DesignEntitySelectionOperand;
use crate::records::topology::face::DesignFaceOperand;

/// The operands whose entities the states show.
pub(crate) struct Sources<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) faces: &'a [DesignFaceOperand],
    pub(crate) edges: &'a [DesignEdgeOperand],
    pub(crate) identities: &'a [DesignEdgeIdentityOperand],
    pub(crate) entities: &'a [DesignEntitySelectionOperand],
}

/// The entities that one scope reads of each state.
type Requests = BTreeMap<i64, BTreeSet<(DesignGroupEntity, i64)>>;

/// State the geometry of the entities that the operands of each scope select.
pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    sources: &Sources<'_>,
    histories: &mut [AsmHistory],
    scope_histories: &HashMap<String, String>,
) {
    let requests = requests(scopes, sources);
    let mut jobs = Vec::new();
    for (position, scope) in scopes.iter().enumerate() {
        let all = &*histories;
        let bound = bound_scope_history(&scope.id, scope_histories, all);
        if bound.is_none() && scope_histories.contains_key(&scope.id) {
            continue;
        }
        let histories = bound.map_or(all, std::slice::from_ref);
        let mut read = requests.get(&position).cloned().unwrap_or_default();
        let first = makes_solid(&scope.kind())
            .then(|| effective_scope_previous_history_state_id(scope, histories))
            .flatten();
        if let Some(first) = first {
            read.entry(first).or_default();
        }
        for (state_id, entities) in read {
            let held = scope
                .history_state_id()
                .and_then(|result| {
                    unique_history_state_pair(histories, result, state_id)
                        .map(|(history, _, state)| (history, state))
                })
                .or_else(|| unique_history_state(histories, state_id));
            let Some((history, state)) =
                held.and_then(|(history, state)| history_state_indexes(all, history, state))
            else {
                continue;
            };
            let first = first == Some(state_id);
            jobs.push((history, state, (position, state_id, first, entities)));
        }
    }
    for scope in scopes.iter_mut() {
        scope.input_states.clear();
    }
    visit_states_oldest_first(histories, jobs, |history, state, job| {
        let (position, state_id, first, entities) = job;
        let Some(topology) = history.topology(state) else {
            return;
        };
        let empty = first
            && topology.bodies.is_empty()
            && topology.faces.is_empty()
            && topology.edges.is_empty()
            && topology.vertices.is_empty();
        let entities = entities
            .into_iter()
            .filter_map(|(entity, slot)| match entity {
                DesignGroupEntity::Edge => edge(topology, slot),
                DesignGroupEntity::Face => face(topology, slot),
            })
            .collect::<Vec<_>>();
        if empty || !entities.is_empty() {
            if let Some(scope) = scopes.get_mut(position) {
                scope.input_states.push(DesignInputState {
                    state_id,
                    empty,
                    entities,
                });
            }
        }
    });
    for scope in scopes {
        scope.input_states.sort_by_key(|state| state.state_id);
    }
}

/// Whether a feature of `kind` makes a new body of a join with no body.
fn makes_solid(kind: &DesignFeatureKind) -> bool {
    matches!(
        kind,
        DesignFeatureKind::Extrude
            | DesignFeatureKind::Revolve
            | DesignFeatureKind::Sweep
            | DesignFeatureKind::Pipe
            | DesignFeatureKind::Loft
            | DesignFeatureKind::SpirePrimitive
            | DesignFeatureKind::CoilPrimitive
            | DesignFeatureKind::BoxPrimitive
            | DesignFeatureKind::CylinderPrimitive
            | DesignFeatureKind::SpherePrimitive
            | DesignFeatureKind::TorusPrimitive
    )
}

fn requests(scopes: &[DesignParameterScope], sources: &Sources<'_>) -> HashMap<usize, Requests> {
    let positions = scopes
        .iter()
        .enumerate()
        .filter_map(|(position, scope)| {
            Some(((native_stream(&scope.id)?, scope.record_index), position))
        })
        .collect::<HashMap<_, _>>();
    let mut requests = HashMap::<usize, Requests>::new();
    let mut add = |id: &str, scope: u32, state: Option<i64>, entity, slot: Option<i64>| {
        let position = native_stream(id).and_then(|stream| positions.get(&(stream, scope)));
        let (Some(position), Some(slot)) = (position, slot) else {
            return;
        };
        if let Some(state) = state.or(scopes[*position].previous_history_state_id()) {
            requests
                .entry(*position)
                .or_default()
                .entry(state)
                .or_default()
                .insert((entity, slot));
        }
    };
    for group in sources.groups {
        let Some(selected) = &group.selected else {
            continue;
        };
        let own = selected.member_slots.iter().copied();
        for slot in own.chain(selected.slots.iter().copied().map(Some)) {
            add(
                &group.id,
                group.scope_record_index,
                Some(selected.state_id),
                selected.entity,
                slot,
            );
        }
    }
    for operand in sources.faces {
        if let [slot] = operand.resolved_face_slots[..] {
            add(
                &operand.id,
                operand.scope_record_index,
                None,
                DesignGroupEntity::Face,
                Some(slot),
            );
        }
    }
    for operand in sources.edges {
        add(
            &operand.id,
            operand.scope_record_index,
            operand.recipe_state_id,
            DesignGroupEntity::Edge,
            operand.resolved_edge_slot,
        );
    }
    for operand in sources.identities {
        add(
            &operand.id,
            operand.scope_record_index,
            None,
            DesignGroupEntity::Edge,
            operand.resolved_edge_slot,
        );
    }
    for operand in sources.entities {
        add(
            &operand.id,
            operand.scope_record_index,
            None,
            DesignGroupEntity::Edge,
            operand.resolved_edge_slot,
        );
    }
    requests
}

fn face(topology: &AsmHistoricalTopology, slot: i64) -> Option<DesignInputEntity> {
    if !topology.faces.contains(&slot) {
        return None;
    }
    let sample = topology
        .face_samples
        .iter()
        .find(|sample| sample.face == slot)?;
    let surface = match &sample.surface {
        HistoricalFaceSurface::Plane(value) => InlineSurface::Plane(*value),
        HistoricalFaceSurface::Cylinder(value) => InlineSurface::Cylinder(*value),
        HistoricalFaceSurface::Cone(value) => InlineSurface::Cone(*value),
        HistoricalFaceSurface::Sphere(value) => InlineSurface::Sphere(*value),
        HistoricalFaceSurface::Torus(value) => InlineSurface::Torus(*value),
        HistoricalFaceSurface::Nurbs(value) => InlineSurface::Nurbs(value.clone()),
    };
    Some(DesignInputEntity {
        entity: DesignGroupEntity::Face,
        slot,
        witness: Witness {
            surface: Some(surface),
            ..Witness::default()
        },
        reversed: sample.reversed,
    })
}

fn edge(topology: &AsmHistoricalTopology, slot: i64) -> Option<DesignInputEntity> {
    if !topology.edges.contains(&slot) {
        return None;
    }
    let sample = topology
        .edge_samples
        .iter()
        .find(|sample| sample.edge == slot)?;
    let position = |vertex: i64| {
        let point = topology
            .vertex_points
            .iter()
            .find(|binding| binding.entity == vertex)?
            .carrier;
        let position = topology
            .point_positions
            .iter()
            .find(|held| held.point == point)?;
        FinitePoint3::new(position.position)
    };
    let endpoints = topology
        .edge_vertices
        .iter()
        .find(|ends| ends.edge == slot)
        .and_then(|ends| Some([position(ends.start_vertex)?, position(ends.end_vertex)?]));
    Some(DesignInputEntity {
        entity: DesignGroupEntity::Edge,
        slot,
        witness: Witness {
            point: Some(FinitePoint3::new(sample.interior)?),
            direction: sample.tangent.and_then(UnitVector3::new),
            endpoints,
            ..Witness::default()
        },
        reversed: false,
    })
}

#[cfg(test)]
mod tests;
