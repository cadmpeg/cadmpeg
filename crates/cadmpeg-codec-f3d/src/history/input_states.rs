// SPDX-License-Identifier: Apache-2.0
//! The geometry of the entities that operands select in the states before
//! their features.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::history_records::HistoricalFaceSurface;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::selection::Witness;
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use super::binding_histories::{history_state_indexes, visit_states_oldest_first};
use crate::history_records::states::{
    bound_scope_history, effective_scope_previous_history_state_id, unique_history_state,
    unique_history_state_pair,
};
use crate::history_records::{
    AsmHistoricalEdgeSample, AsmHistoricalFaceSample, AsmHistoricalTopology, AsmHistory,
};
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

const MM_PER_CM: f64 = 10.0;

/// Largest distance, in millimetres, between a Hole position and the plane of
/// the face that the position selects.
const EPS_HOLE_PLACEMENT_MM: f64 = 1.0e-6;

/// Largest deviation of the cosine between a face normal and the drilling
/// direction of a Hole from its exact value.
const EPS_HOLE_PLACEMENT_AXIS: f64 = 1.0e-9;

/// The entities that one scope reads of each state.
type Requests = BTreeMap<i64, BTreeSet<(DesignGroupEntity, i64)>>;

/// State the geometry of the entities that the operands of each scope select.
pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    sources: &Sources<'_>,
    histories: &mut [AsmHistory],
    scope_histories: &HashMap<String, String>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    bind_placement_faces(scopes, histories, scope_histories);
    let requests = requests(scopes, sources, scope_histories);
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
    let mut charged = Ok(());
    visit_states_oldest_first(histories, jobs, |history, state, job| {
        if charged.is_err() {
            return;
        }
        let (position, state_id, first, entities) = job;
        let Some(topology) = history.topology(state) else {
            return;
        };
        let empty = first
            && topology.bodies.is_empty()
            && topology.faces.is_empty()
            && topology.edges.is_empty()
            && topology.vertices.is_empty();
        let entities = held(&topology, &entities);
        charged = ctx.charge_entities(
            entities.iter().map(copied).sum(),
            "copy F3D input state entities",
        );
        if charged.is_err() {
            return;
        }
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
    charged
}

/// The number of values that the copy of `entity` holds.
fn copied(entity: &DesignInputEntity) -> u64 {
    match &entity.witness.surface {
        Some(InlineSurface::Nurbs(surface)) => {
            u64_from_index(surface.u_count() * surface.v_count())
        }
        _ => 1,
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

/// The face of its input state that the stored placement of a Hole selects,
/// for each Hole whose face selection has no face proof.
fn bind_placement_faces(
    scopes: &mut [DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) {
    for scope in scopes {
        let bound = bound_scope_history(&scope.id, scope_histories, histories);
        if bound.is_none() && scope_histories.contains_key(&scope.id) {
            continue;
        }
        let slot = placement_face(scope, bound.map_or(histories, std::slice::from_ref));
        if let Some(selection) = scope
            .hole_construction_mut()
            .and_then(|construction| construction.face_selection.as_mut())
        {
            selection.placement_face_slot = slot;
        }
    }
}

/// The one plane face of the state before `scope` that holds every entry point
/// of its Hole, faces against the drilling direction and is updated by the
/// transition that drills the Hole, where the Hole has a face selection without
/// a face proof. Entry points are in centimetres and history geometry is in
/// millimetres.
fn placement_face(scope: &DesignParameterScope, histories: &[AsmHistory]) -> Option<i64> {
    let construction = scope.hole_construction()?;
    let selection = construction.face_selection.as_ref()?;
    let previous = effective_scope_previous_history_state_id(scope, histories)?;
    if selection
        .historical_face_candidates
        .iter()
        .any(|candidate| candidate.historical.state_ids.contains(&previous))
    {
        return None;
    }
    placement_plane(scope, histories)
}

fn placement_plane(scope: &DesignParameterScope, histories: &[AsmHistory]) -> Option<i64> {
    let construction = scope.hole_construction()?;
    let points = construction.entry_points()?;
    let drilling = scope
        .hole_extent()
        .and_then(|extent| extent.direction_control.as_ref())
        .and_then(|control| construction.drilling_direction(control.value));
    let state_id = effective_scope_previous_history_state_id(scope, histories)?;
    let (history, state) = unique_history_state(histories, state_id)?;
    let topology = history.topology(state)?;
    let updated = scope
        .history_state_id()
        .and_then(|id| unique_history_state(histories, id))
        .and_then(|(_, state)| state.transition.as_ref())
        .map(|transition| &transition.topology.faces.updated)?;
    let mut found = None;
    for sample in &topology.face_samples {
        let HistoricalFaceSurface::Plane(plane) = &sample.surface else {
            continue;
        };
        let origin = plane.origin().get();
        let normal = *plane.frame().axis().as_raw();
        if !updated.contains(&sample.face) {
            continue;
        }
        let on_plane = points.iter().all(|point| {
            let distance = (point[0].get() * MM_PER_CM - origin.x) * normal.x
                + (point[1].get() * MM_PER_CM - origin.y) * normal.y
                + (point[2].get() * MM_PER_CM - origin.z) * normal.z;
            distance.abs() <= EPS_HOLE_PLACEMENT_MM
        });
        if !on_plane {
            continue;
        }
        if let Some([x, y, z]) = drilling {
            let length = (x * x + y * y + z * z).sqrt();
            let side = if sample.reversed { -1.0 } else { 1.0 };
            let cosine = side * (normal.x * x + normal.y * y + normal.z * z) / length;
            if !cosine.is_finite() || cosine > -1.0 + EPS_HOLE_PLACEMENT_AXIS {
                continue;
            }
        }
        if found.replace(sample.face).is_some() {
            return None;
        }
    }
    found
}

pub(crate) fn bind_direct_hole_start_faces(
    scopes: &[DesignParameterScope],
    operands: &mut [DesignFaceOperand],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) {
    for operand in operands.iter_mut() {
        operand.placement_face_slot = None;
    }
    for scope in scopes {
        let Some(position) = direct_hole_operand_position(scope, operands) else {
            continue;
        };
        let slot = direct_placement_face(scope, &operands[position], histories, scope_histories);
        operands[position].placement_face_slot = slot;
    }
}

fn direct_hole_operand_position(
    scope: &DesignParameterScope,
    operands: &[DesignFaceOperand],
) -> Option<usize> {
    scope.hole_construction()?;
    let stream = native_stream(&scope.id)?;
    operands
        .iter()
        .enumerate()
        .filter(|(_, operand)| {
            operand.group.is_none()
                && operand.scope_record_index == scope.record_index
                && native_stream(&operand.id) == Some(stream)
        })
        .min_by_key(|(_, operand)| operand.scope_reference_ordinal)
        .map(|(position, _)| position)
}

pub(crate) fn direct_hole_start_face(
    scope: &DesignParameterScope,
    operands: &[DesignFaceOperand],
) -> Option<(u32, i64)> {
    let operand = operands.get(direct_hole_operand_position(scope, operands)?)?;
    Some((operand.record_index(), operand.placement_face_slot?))
}

fn direct_placement_face(
    scope: &DesignParameterScope,
    operand: &DesignFaceOperand,
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Option<i64> {
    let construction = scope.hole_construction()?;
    if construction
        .face_selection
        .as_ref()
        .is_some_and(|selection| selection.record_index == operand.record_index())
        || !operand.resolved_face_slots.is_empty()
        || operand.resolved_active_face.is_some()
    {
        return None;
    }
    let bound = bound_scope_history(&scope.id, scope_histories, histories);
    if bound.is_none() && scope_histories.contains_key(&scope.id) {
        return None;
    }
    placement_plane(scope, bound.map_or(histories, std::slice::from_ref))
}

/// The face slot that the face selection of a Hole names in its input state,
/// with whether the placement of the Hole supplies it.
pub(crate) fn hole_start_face(
    scope: &DesignParameterScope,
    scope_histories: &HashMap<String, String>,
) -> Option<(i64, bool)> {
    let selection = scope.hole_construction()?.face_selection.as_ref()?;
    selection.input_face_slot(
        scope_histories.get(&scope.id).map(String::as_str),
        scope.previous_history_state_id(),
    )
}

fn requests(
    scopes: &[DesignParameterScope],
    sources: &Sources<'_>,
    scope_histories: &HashMap<String, String>,
) -> HashMap<usize, Requests> {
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
    for (position, scope) in scopes.iter().enumerate() {
        let selected = [
            hole_start_face(scope, scope_histories).map(|(slot, _)| slot),
            direct_hole_start_face(scope, sources.faces).map(|(_, slot)| slot),
        ];
        if let Some(state) = scope.previous_history_state_id() {
            for slot in selected.into_iter().flatten() {
                requests
                    .entry(position)
                    .or_default()
                    .entry(state)
                    .or_default()
                    .insert((DesignGroupEntity::Face, slot));
            }
        }
    }
    requests
}

/// The entities of `requested` that `topology` holds, in their order.
fn held(
    topology: &AsmHistoricalTopology,
    requested: &BTreeSet<(DesignGroupEntity, i64)>,
) -> Vec<DesignInputEntity> {
    let slots = |of, held: &[i64]| {
        let held = held.iter().filter(|slot| requested.contains(&(of, **slot)));
        held.copied().collect::<BTreeSet<_>>()
    };
    let faces = slots(DesignGroupEntity::Face, &topology.faces);
    let edges = slots(DesignGroupEntity::Edge, &topology.edges);
    let faces = rows(&topology.face_samples, |sample| sample.face, &faces);
    let samples = rows(&topology.edge_samples, |sample| sample.edge, &edges);
    let ends = rows(&topology.edge_vertices, |ends| ends.edge, &edges);
    let vertices = ends
        .values()
        .flat_map(|ends| [ends.start_vertex, ends.end_vertex])
        .collect();
    let carriers = rows(&topology.vertex_points, |binding| binding.entity, &vertices);
    let points = carriers.values().map(|binding| binding.carrier).collect();
    let positions = rows(&topology.point_positions, |held| held.point, &points);
    let position =
        |vertex| FinitePoint3::new(positions.get(&carriers.get(vertex)?.carrier)?.position);
    let between_planes = edges_between_planes(topology, &edges);
    let entity = |&(entity, slot): &(DesignGroupEntity, i64)| match entity {
        DesignGroupEntity::Edge => {
            let ends = ends.get(&slot).and_then(|ends| {
                Some([position(&ends.start_vertex)?, position(&ends.end_vertex)?])
            });
            edge(samples.get(&slot)?, ends, between_planes.contains(&slot))
        }
        DesignGroupEntity::Face => Some(face(faces.get(&slot)?)),
    };
    requested.iter().filter_map(entity).collect()
}

/// The edges of `wanted` whose two coedges belong to plane faces.
fn edges_between_planes(topology: &AsmHistoricalTopology, wanted: &BTreeSet<i64>) -> BTreeSet<i64> {
    let mut loops: HashMap<i64, Vec<i64>> = HashMap::new();
    for coedge in topology.coedge_topology.iter() {
        if wanted.contains(&coedge.edge) {
            loops
                .entry(coedge.edge)
                .or_default()
                .push(coedge.owner_loop);
        }
    }
    let planes = topology
        .face_samples
        .iter()
        .filter(|sample| matches!(sample.surface, HistoricalFaceSurface::Plane(_)))
        .map(|sample| sample.face)
        .collect::<BTreeSet<_>>();
    let plane_loops = topology
        .face_loops
        .iter()
        .filter(|face| planes.contains(&face.owner_ref))
        .flat_map(|face| face.member_refs.iter().copied())
        .collect::<BTreeSet<_>>();
    loops
        .into_iter()
        .filter(|(_, loops)| {
            loops.len() == 2 && loops.iter().all(|owner| plane_loops.contains(owner))
        })
        .map(|(edge, _)| edge)
        .collect()
}

/// The first row of each key of `wanted`.
fn rows<'a, T>(
    rows: &'a [T],
    key: impl Fn(&T) -> i64,
    wanted: &BTreeSet<i64>,
) -> HashMap<i64, &'a T> {
    let mut found = HashMap::new();
    for row in rows.iter().filter(|row| wanted.contains(&key(row))) {
        found.entry(key(row)).or_insert(row);
    }
    found
}

fn face(sample: &AsmHistoricalFaceSample) -> DesignInputEntity {
    let surface = match &sample.surface {
        HistoricalFaceSurface::Plane(value) => InlineSurface::Plane(*value),
        HistoricalFaceSurface::Cylinder(value) => InlineSurface::Cylinder(*value),
        HistoricalFaceSurface::Cone(value) => InlineSurface::Cone(*value),
        HistoricalFaceSurface::Sphere(value) => InlineSurface::Sphere(*value),
        HistoricalFaceSurface::Torus(value) => InlineSurface::Torus(*value),
        HistoricalFaceSurface::Nurbs(value) => InlineSurface::Nurbs(value.0.as_ref().clone()),
    };
    DesignInputEntity {
        entity: DesignGroupEntity::Face,
        slot: sample.face,
        witness: Witness {
            surface: Some(surface),
            ..Witness::default()
        },
        reversed: sample.reversed,
        between_planes: false,
    }
}

fn edge(
    sample: &AsmHistoricalEdgeSample,
    endpoints: Option<[FinitePoint3; 2]>,
    between_planes: bool,
) -> Option<DesignInputEntity> {
    Some(DesignInputEntity {
        entity: DesignGroupEntity::Edge,
        slot: sample.edge,
        witness: Witness {
            point: Some(FinitePoint3::new(sample.interior)?),
            direction: sample.tangent.and_then(UnitVector3::new),
            endpoints,
            ..Witness::default()
        },
        reversed: false,
        between_planes,
    })
}

#[cfg(test)]
mod tests;
