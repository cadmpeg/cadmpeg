// SPDX-License-Identifier: Apache-2.0
//! The geometry of the entities that operands select in the states before
//! their features.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::history_records::{
    same_axis_line, sole_relation_members, AsmHistoricalTopology, HistoricalFaceSurface,
};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::selection::Witness;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use plain_edges::PlainEdges;

use super::binding_histories::history_state_indexes;
#[cfg(test)]
use super::binding_histories::{visit_histories_with_topology, BindingHistories};
use crate::history_records::fast_map::{FastMap, FastSet};
use crate::history_records::states::{
    effective_scope_previous_history_state_id, histories_of_scope, unique_history_state,
    unique_history_state_pair,
};
use crate::history_records::{AsmHistoricalEdgeSample, AsmHistoricalFaceSample, AsmHistory};
use crate::ids::native_stream;
use crate::records::feature::hole::DesignPlacementFace;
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
#[cfg(test)]
pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    sources: &Sources<'_>,
    histories: &mut [AsmHistory],
    scope_histories: &HashMap<String, String>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let direct_jobs = prepare_direct_hole_start_faces(scopes, &[], histories, scope_histories);
    let _ = direct_jobs;
    let placement_jobs = prepare_placement_faces(scopes, histories, scope_histories);
    let placement_batches = visit_histories_with_topology(
        BindingHistories::Shared(histories),
        placement_jobs,
        true,
        |all, h, _s, topology, group, out: &mut Vec<(usize, DesignPlacementFace)>| {
            for job in group {
                if let Some(face) = visit_placement_plane_job(all, h, topology, None, &job) {
                    out.push((job.target_index, face));
                }
            }
        },
    );
    finish_placement_faces(placement_batches.into_iter().flatten(), scopes);
    let jobs = prepare_input_state_jobs(scopes, sources, histories, scope_histories);
    for scope in scopes.iter_mut() {
        scope.input_states.clear();
    }
    let collected = visit_histories_with_topology(
        BindingHistories::Shared(histories),
        jobs,
        true,
        |_all, _history_idx, _state_idx, topology, group, out: &mut Vec<StagedInputState>| {
            let refs: Vec<&InputStateJob> = group.iter().collect();
            visit_input_state_group(topology, &refs, out);
        },
    );
    finish_input_states(collected.into_iter().flatten(), scopes, ctx)
}

pub(super) struct InputStateJob {
    position: usize,
    state_id: i64,
    first: bool,
    entities: BTreeSet<(DesignGroupEntity, i64)>,
    beveled: bool,
}

pub(super) struct StagedInputState {
    position: usize,
    state: DesignInputState,
    charge: u64,
}

pub(super) struct PlacementPlaneJob {
    pub(super) target_index: usize,
    pub(super) result_history_index: usize,
    pub(super) result_state_index: usize,
    points: Vec<[FiniteReal; 3]>,
    drilling: Option<[f64; 3]>,
    direction: [FiniteReal; 3],
}

pub(super) fn prepare_input_state_jobs(
    scopes: &[DesignParameterScope],
    sources: &Sources<'_>,
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Vec<(usize, usize, InputStateJob)> {
    let requests = requests(scopes, sources, scope_histories);
    let mut jobs = Vec::new();
    for (position, scope) in scopes.iter().enumerate() {
        let held_histories = histories_of_scope(&scope.id, scope_histories, histories);
        let mut read = requests.get(&position).cloned().unwrap_or_default();
        let first = joins_bodies(&scope.kind())
            .then(|| effective_scope_previous_history_state_id(scope, held_histories))
            .flatten();
        if let Some(first) = first {
            read.entry(first).or_default();
        }
        for (state_id, entities) in read {
            let held = scope
                .history_state_id()
                .and_then(|result| {
                    unique_history_state_pair(held_histories, result, state_id)
                        .map(|(history, _, state)| (history, state))
                })
                .or_else(|| unique_history_state(held_histories, state_id));
            let Some((history, state)) =
                held.and_then(|(history, state)| history_state_indexes(histories, history, state))
            else {
                continue;
            };
            let first = first == Some(state_id);
            let beveled = scope.kind() == DesignFeatureKind::Chamfer;
            jobs.push((
                history,
                state,
                InputStateJob {
                    position,
                    state_id,
                    first,
                    entities,
                    beveled,
                },
            ));
        }
    }
    jobs
}

pub(super) fn visit_input_state_group(
    topology: &AsmHistoricalTopology,
    group: &[&InputStateJob],
    out: &mut Vec<StagedInputState>,
) {
    let empty_topo = topology.bodies.is_empty()
        && topology.faces.is_empty()
        && topology.edges.is_empty()
        && topology.vertices.is_empty();
    let mut wanted_faces = FastSet::default();
    let mut wanted_edges = FastSet::default();
    for job in group {
        for &(kind, slot) in &job.entities {
            match kind {
                DesignGroupEntity::Face => {
                    wanted_faces.insert(slot);
                }
                DesignGroupEntity::Edge => {
                    wanted_edges.insert(slot);
                }
            }
        }
    }
    if wanted_faces.is_empty() && wanted_edges.is_empty() {
        for job in group {
            let empty = job.first && empty_topo;
            if empty {
                out.push(StagedInputState {
                    position: job.position,
                    state: DesignInputState {
                        state_id: job.state_id,
                        empty,
                        entities: Vec::new(),
                    },
                    charge: 0,
                });
            }
        }
        return;
    }
    let live_faces: FastSet<i64> = if topology.faces.in_key_order() {
        wanted_faces
            .iter()
            .copied()
            .filter(|slot| topology.faces.binary_search(slot).is_ok())
            .collect()
    } else {
        topology
            .faces
            .iter()
            .copied()
            .filter(|slot| wanted_faces.contains(slot))
            .collect()
    };
    let live_edges: FastSet<i64> = if topology.edges.in_key_order() {
        wanted_edges
            .iter()
            .copied()
            .filter(|slot| topology.edges.binary_search(slot).is_ok())
            .collect()
    } else {
        topology
            .edges
            .iter()
            .copied()
            .filter(|slot| wanted_edges.contains(slot))
            .collect()
    };
    let face_rows = fast_rows(&topology.face_samples, |s| s.face, &live_faces);
    let edge_rows = fast_rows(&topology.edge_samples, |s| s.edge, &live_edges);
    let end_rows = fast_rows(&topology.edge_vertices, |e| e.edge, &live_edges);
    let vertices: FastSet<i64> = end_rows
        .values()
        .flat_map(|e| [e.start_vertex, e.end_vertex])
        .collect();
    let carriers = fast_rows(&topology.vertex_points, |b| b.entity, &vertices);
    let points: FastSet<i64> = carriers.values().map(|b| b.carrier).collect();
    let positions = fast_rows(&topology.point_positions, |p| p.point, &points);
    let vertex_pos =
        |vertex: &i64| FinitePoint3::new(positions.get(&carriers.get(vertex)?.carrier)?.position);
    let plain = group
        .iter()
        .any(|job| job.beveled)
        .then(|| PlainEdges::new(topology));
    for job in group {
        let plain = plain.as_ref().filter(|_| job.beveled);
        let empty = job.first && empty_topo;
        let resolved: Vec<DesignInputEntity> = job
            .entities
            .iter()
            .filter_map(|&(kind, slot)| match kind {
                DesignGroupEntity::Edge => {
                    let ends = end_rows.get(&slot).and_then(|ends| {
                        Some([
                            vertex_pos(&ends.start_vertex)?,
                            vertex_pos(&ends.end_vertex)?,
                        ])
                    });
                    let is_plain = plain.is_some_and(|plain| plain.contains(slot));
                    edge(edge_rows.get(&slot)?, ends, is_plain)
                }
                DesignGroupEntity::Face => Some(face(face_rows.get(&slot)?)),
            })
            .collect();
        let charge: u64 = resolved.iter().map(copied).sum();
        if empty || !resolved.is_empty() || charge > 0 {
            out.push(StagedInputState {
                position: job.position,
                state: DesignInputState {
                    state_id: job.state_id,
                    empty,
                    entities: resolved,
                },
                charge,
            });
        }
    }
}

pub(super) fn finish_input_states(
    staged: impl IntoIterator<Item = StagedInputState>,
    scopes: &mut [DesignParameterScope],
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let mut staged: Vec<StagedInputState> = staged.into_iter().collect();
    staged.sort_by_key(|item| (item.position, item.state.state_id));
    let mut charged = Ok(());
    for item in staged {
        charged = ctx.charge_entities(item.charge, "copy F3D input state entities");
        if charged.is_err() {
            break;
        }
        if item.state.empty || !item.state.entities.is_empty() {
            if let Some(scope) = scopes.get_mut(item.position) {
                scope.input_states.push(item.state);
            }
        }
    }
    charged
}

pub(super) fn collect_hole_followup_jobs(
    scopes: &[DesignParameterScope],
    sources: &Sources<'_>,
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Vec<(usize, usize, InputStateJob)> {
    let mut jobs = Vec::new();
    for (position, scope) in scopes.iter().enumerate() {
        let selected = [
            hole_start_face(scope, scope_histories).map(|(slot, _)| slot),
            direct_hole_start_face(scope, sources.faces).map(|(_, placed)| placed.slot),
        ];
        let Some(state_id) = scope.previous_history_state_id() else {
            continue;
        };
        let entities: BTreeSet<(DesignGroupEntity, i64)> = selected
            .into_iter()
            .flatten()
            .map(|slot| (DesignGroupEntity::Face, slot))
            .collect();
        if entities.is_empty() {
            continue;
        }
        let held_histories = histories_of_scope(&scope.id, scope_histories, histories);
        let held = scope
            .history_state_id()
            .and_then(|result| {
                unique_history_state_pair(held_histories, result, state_id)
                    .map(|(history, _, state)| (history, state))
            })
            .or_else(|| unique_history_state(held_histories, state_id));
        let Some((history, state)) =
            held.and_then(|(history, state)| history_state_indexes(histories, history, state))
        else {
            continue;
        };
        let existing = scope.input_states.iter().find(|s| s.state_id == state_id);
        let missing: BTreeSet<(DesignGroupEntity, i64)> = entities
            .into_iter()
            .filter(|&(kind, slot)| {
                !existing.is_some_and(|s| {
                    s.entities
                        .iter()
                        .any(|e| e.entity == kind && e.slot == slot)
                })
            })
            .collect();
        if missing.is_empty() {
            continue;
        }
        jobs.push((
            history,
            state,
            InputStateJob {
                position,
                state_id,
                first: false,
                entities: missing,
                beveled: false,
            },
        ));
    }
    jobs
}

pub(super) fn merge_hole_followup_states(
    staged: impl IntoIterator<Item = StagedInputState>,
    scopes: &mut [DesignParameterScope],
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let mut staged: Vec<StagedInputState> = staged.into_iter().collect();
    staged.sort_by_key(|item| (item.position, item.state.state_id));
    for item in staged {
        ctx.charge_entities(item.charge, "copy F3D input state entities")?;
        if item.state.entities.is_empty() {
            continue;
        }
        let Some(scope) = scopes.get_mut(item.position) else {
            continue;
        };
        if let Some(existing) = scope
            .input_states
            .iter_mut()
            .find(|s| s.state_id == item.state.state_id)
        {
            for entity in item.state.entities {
                if !existing
                    .entities
                    .iter()
                    .any(|e| e.entity == entity.entity && e.slot == entity.slot)
                {
                    existing.entities.push(entity);
                }
            }
            existing
                .entities
                .sort_by_key(|e| (matches!(e.entity, DesignGroupEntity::Face), e.slot));
        } else {
            scope.input_states.push(item.state);
            scope.input_states.sort_by_key(|s| s.state_id);
        }
    }
    Ok(())
}

fn prepare_placement_job(
    target_index: usize,
    scope: &DesignParameterScope,
    all_histories: &[AsmHistory],
    held_histories: &[AsmHistory],
) -> Option<(usize, usize, PlacementPlaneJob)> {
    let construction = scope.hole_construction()?;
    let points = construction.entry_points()?;
    let drilling = scope
        .hole_extent()
        .and_then(|extent| extent.direction_control.as_ref())
        .and_then(|control| construction.drilling_direction(control.value));
    let state_id = effective_scope_previous_history_state_id(scope, held_histories)?;
    let (history, state) = unique_history_state(held_histories, state_id)?;
    let (result_history, result) = unique_history_state(held_histories, scope.history_state_id()?)?;
    result.transition.as_ref()?;
    let (history_index, state_index) = history_state_indexes(all_histories, history, state)?;
    let (result_history_index, result_state_index) =
        history_state_indexes(all_histories, result_history, result)?;
    Some((
        history_index,
        state_index,
        PlacementPlaneJob {
            target_index,
            result_history_index,
            result_state_index,
            points,
            drilling,
            direction: construction.direction,
        },
    ))
}

pub(super) fn prepare_placement_faces(
    scopes: &mut [DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Vec<(usize, usize, PlacementPlaneJob)> {
    let mut jobs = Vec::new();
    for (scope_index, scope) in scopes.iter_mut().enumerate() {
        let held = histories_of_scope(&scope.id, scope_histories, histories);
        let job = (|| {
            let construction = scope.hole_construction()?;
            let selection = construction.face_selection.as_ref()?;
            let previous = effective_scope_previous_history_state_id(scope, held)?;
            if selection
                .historical_face_candidates
                .iter()
                .any(|candidate| candidate.historical.state_ids.contains(&previous))
            {
                return None;
            }
            prepare_placement_job(scope_index, scope, histories, held)
        })();
        if let Some(selection) = scope
            .hole_construction_mut()
            .and_then(|construction| construction.face_selection.as_mut())
        {
            selection.placement_face = None;
        }
        if let Some(job) = job {
            jobs.push(job);
        }
    }
    jobs
}

pub(super) fn prepare_direct_hole_start_faces(
    scopes: &[DesignParameterScope],
    operands: &[DesignFaceOperand],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Vec<(usize, usize, PlacementPlaneJob)> {
    let mut jobs = Vec::new();
    for scope in scopes {
        let Some(position) = direct_hole_operand_position(scope, operands) else {
            continue;
        };
        let operand = &operands[position];
        let Some(construction) = scope.hole_construction() else {
            continue;
        };
        if construction
            .face_selection
            .as_ref()
            .is_some_and(|selection| selection.record_index == operand.record_index())
            || !operand.resolved_face_slots.is_empty()
            || operand.resolved_active_face.is_some()
        {
            continue;
        }
        let held = histories_of_scope(&scope.id, scope_histories, histories);
        if let Some(job) = prepare_placement_job(position, scope, histories, held) {
            jobs.push(job);
        }
    }
    jobs
}

pub(super) fn visit_placement_plane_job(
    all_histories: &[AsmHistory],
    history_index: usize,
    topology: &AsmHistoricalTopology,
    stepped_after: Option<&AsmHistoricalTopology>,
    job: &PlacementPlaneJob,
) -> Option<DesignPlacementFace> {
    let result_history = all_histories.get(job.result_history_index)?;
    let result = result_history.states().get(job.result_state_index)?;
    let changed = &result.transition.as_ref()?.topology.faces;
    let mut found = Vec::new();
    for sample in &topology.face_samples {
        let HistoricalFaceSurface::Plane(plane) = &sample.surface else {
            continue;
        };
        if !(changed.updated.contains(&sample.face) || changed.deleted.contains(&sample.face)) {
            continue;
        }
        if !holds(plane, &job.points) {
            continue;
        }
        if let Some([x, y, z]) = job.drilling {
            let normal = *plane.frame().axis().as_raw();
            let length = (x * x + y * y + z * z).sqrt();
            let side = if sample.reversed { -1.0 } else { 1.0 };
            let cosine = side * (normal.x * x + normal.y * y + normal.z * z) / length;
            if !cosine.is_finite() || cosine > -1.0 + EPS_HOLE_PLACEMENT_AXIS {
                continue;
            }
        }
        found.push(sample.face);
    }
    let updated = found.iter().any(|face| changed.updated.contains(face));
    let mut owned_after = None;
    if updated {
        found.retain(|face| changed.updated.contains(face));
    } else if !found.is_empty() {
        // Slot numbers are those of one history.
        if job.result_history_index != history_index {
            return None;
        }
        let after = if let Some(topo) = stepped_after {
            topo
        } else {
            owned_after = result_history.topology(result);
            owned_after.as_deref()?
        };
        let carriers = after
            .face_samples
            .iter()
            .filter(|sample| changed.inserted.contains(&sample.face))
            .filter(|sample| {
                matches!(&sample.surface, HistoricalFaceSurface::Plane(plane) if holds(plane, &job.points))
            })
            .filter_map(|sample| surface_slot(after, sample.face))
            .collect::<Vec<_>>();
        found.retain(|face| {
            surface_slot(topology, *face).is_some_and(|slot| carriers.contains(&slot))
        });
    }
    let [slot] = found[..] else {
        return None;
    };
    let is_drilled = if updated {
        let after_opt = if let Some(topo) =
            stepped_after.filter(|_| job.result_history_index == history_index)
        {
            Some(topo)
        } else {
            if owned_after.is_none() {
                owned_after = result_history.topology(result);
            }
            owned_after.as_deref()
        };
        after_opt.is_some_and(|after| {
            drilled_with_direction(job.direction, &job.points, slot, &changed.inserted, after)
        })
    } else {
        false
    };
    Some(DesignPlacementFace {
        slot,
        drilled: is_drilled,
    })
}

pub(super) fn finish_placement_faces(
    outcomes: impl IntoIterator<Item = (usize, DesignPlacementFace)>,
    scopes: &mut [DesignParameterScope],
) {
    for (scope_index, face) in outcomes {
        if let Some(selection) = scopes
            .get_mut(scope_index)
            .and_then(|scope| scope.hole_construction_mut())
            .and_then(|construction| construction.face_selection.as_mut())
        {
            selection.placement_face = Some(face);
        }
    }
}

pub(super) fn finish_direct_hole_start_faces(
    outcomes: impl IntoIterator<Item = (usize, DesignPlacementFace)>,
    operands: &mut [DesignFaceOperand],
) {
    for (position, face) in outcomes {
        if let Some(operand) = operands.get_mut(position) {
            operand.placement_face = Some(face);
        }
    }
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

/// Whether a feature of `kind` can join a body that it makes, which is a new
/// body where its input state has none.
fn joins_bodies(kind: &DesignFeatureKind) -> bool {
    matches!(
        kind,
        DesignFeatureKind::Extrude
            | DesignFeatureKind::Revolve
            | DesignFeatureKind::Sweep
            | DesignFeatureKind::Pipe
            | DesignFeatureKind::Loft
            | DesignFeatureKind::SpirePrimitive
            | DesignFeatureKind::CoilPrimitive
            | DesignFeatureKind::BoundaryFill
    ) || crate::design::is_solid_primitive(kind)
}

/// The [`placement_plane`] of `scope`, where its Hole has a face selection
/// without a face proof.
#[cfg(test)]
fn placement_face(
    scope: &DesignParameterScope,
    histories: &[AsmHistory],
) -> Option<DesignPlacementFace> {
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

/// The one plane face of the state before `scope` that holds every entry point
/// of its Hole, faces against the drilling direction and is updated by the
/// transition that drills the Hole. Where that transition updates no such face,
/// the one such face that it replaces: it deletes the face and inserts a plane
/// face that holds the entry points on the same surface slot. Entry points are
/// in centimetres and history geometry is in millimetres.
#[cfg(test)]
fn placement_plane(
    scope: &DesignParameterScope,
    histories: &[AsmHistory],
) -> Option<DesignPlacementFace> {
    let construction = scope.hole_construction()?;
    let points = construction.entry_points()?;
    let drilling = scope
        .hole_extent()
        .and_then(|extent| extent.direction_control.as_ref())
        .and_then(|control| construction.drilling_direction(control.value));
    let state_id = effective_scope_previous_history_state_id(scope, histories)?;
    let (history, state) = unique_history_state(histories, state_id)?;
    let topology = history.topology(state)?;
    let (result_history, result) = unique_history_state(histories, scope.history_state_id()?)?;
    let changed = &result.transition.as_ref()?.topology.faces;
    let mut found = Vec::new();
    for sample in &topology.face_samples {
        let HistoricalFaceSurface::Plane(plane) = &sample.surface else {
            continue;
        };
        if !(changed.updated.contains(&sample.face) || changed.deleted.contains(&sample.face)) {
            continue;
        }
        if !holds(plane, &points) {
            continue;
        }
        if let Some([x, y, z]) = drilling {
            let normal = *plane.frame().axis().as_raw();
            let length = (x * x + y * y + z * z).sqrt();
            let side = if sample.reversed { -1.0 } else { 1.0 };
            let cosine = side * (normal.x * x + normal.y * y + normal.z * z) / length;
            if !cosine.is_finite() || cosine > -1.0 + EPS_HOLE_PLACEMENT_AXIS {
                continue;
            }
        }
        found.push(sample.face);
    }
    let updated = found.iter().any(|face| changed.updated.contains(face));
    if updated {
        found.retain(|face| changed.updated.contains(face));
    } else if !found.is_empty() {
        // Slot numbers are those of one history.
        if !std::ptr::eq(history, result_history) {
            return None;
        }
        let after = result_history.topology(result)?;
        let carriers = after
            .face_samples
            .iter()
            .filter(|sample| changed.inserted.contains(&sample.face))
            .filter(|sample| {
                matches!(&sample.surface, HistoricalFaceSurface::Plane(plane) if holds(plane, &points))
            })
            .filter_map(|sample| surface_slot(&after, sample.face))
            .collect::<Vec<_>>();
        found.retain(|face| {
            surface_slot(&topology, *face).is_some_and(|slot| carriers.contains(&slot))
        });
    }
    let [slot] = found[..] else {
        return None;
    };
    Some(DesignPlacementFace {
        slot,
        drilled: updated
            && result_history.topology(result).is_some_and(|topology| {
                drilled_with_direction(
                    construction.direction,
                    &points,
                    slot,
                    &changed.inserted,
                    &topology,
                )
            }),
    })
}

/// Whether `plane`, in millimetres, holds each of `points`, in centimetres.
fn holds(plane: &PlaneSurface, points: &[[FiniteReal; 3]]) -> bool {
    let origin = plane.origin().get();
    let normal = *plane.frame().axis().as_raw();
    points.iter().all(|point| {
        let distance = (point[0].get() * MM_PER_CM - origin.x) * normal.x
            + (point[1].get() * MM_PER_CM - origin.y) * normal.y
            + (point[2].get() * MM_PER_CM - origin.z) * normal.z;
        distance.abs() <= EPS_HOLE_PLACEMENT_MM
    })
}

/// The surface slot of `face` in the state `topology`.
fn surface_slot(topology: &AsmHistoricalTopology, face: i64) -> Option<i64> {
    let mut bindings = topology.face_surfaces.iter();
    bindings
        .find(|binding| binding.entity == face)
        .map(|binding| binding.carrier)
}

/// Whether `topology`, the state after a Hole, has the holes of `points` in the
/// plane `face`: the plane is normal to the hole axis, each cylinder or cone on
/// an inserted face is about the axis of a point, and for each point such a
/// face shares an edge with `face`. That edge is on a circle about the point.
fn drilled_with_direction(
    direction: [FiniteReal; 3],
    points: &[[FiniteReal; 3]],
    face: i64,
    inserted: &[i64],
    topology: &AsmHistoricalTopology,
) -> bool {
    let [x, y, z] = direction.map(FiniteReal::get);
    let Some(axis) = UnitVector3::normalized(Vector3::new(x, y, z)) else {
        return false;
    };
    let normal = topology
        .face_samples
        .iter()
        .find(|sample| sample.face == face)
        .and_then(|sample| match &sample.surface {
            HistoricalFaceSurface::Plane(plane) => Some(*plane.frame().axis().as_raw()),
            _ => None,
        });
    if normal.is_none_or(|normal| {
        (normal.dot(*axis.as_raw()).abs() - 1.0).abs() > EPS_HOLE_PLACEMENT_AXIS
    }) {
        return false;
    }
    let face_edges = |face: i64| {
        let loops = sole_relation_members(&topology.face_loops, face).unwrap_or_default();
        topology
            .coedge_topology
            .iter()
            .filter(|coedge| loops.contains(&coedge.owner_loop))
            .map(|coedge| coedge.edge)
            .collect::<BTreeSet<_>>()
    };
    let rims = face_edges(face);
    let bores = topology
        .face_samples
        .iter()
        .filter(|sample| inserted.contains(&sample.face))
        .filter_map(|sample| {
            let (origin, frame) = match &sample.surface {
                HistoricalFaceSurface::Cylinder(cylinder) => (cylinder.origin(), *cylinder.frame()),
                HistoricalFaceSurface::Cone(cone) => (cone.origin(), *cone.frame()),
                _ => return None,
            };
            Some((sample.face, (origin.get(), *frame.axis())))
        })
        .collect::<Vec<_>>();
    let entries = points
        .iter()
        .map(|point| {
            let [x, y, z] = point.map(|value| value.get() * MM_PER_CM);
            (Point3::new(x, y, z), axis)
        })
        .collect::<Vec<_>>();
    bores
        .iter()
        .all(|(_, bore)| entries.iter().any(|entry| same_axis_line(*bore, *entry)))
        && entries.iter().all(|entry| {
            bores.iter().any(|(bore_face, bore)| {
                same_axis_line(*bore, *entry) && !face_edges(*bore_face).is_disjoint(&rims)
            })
        })
}

#[cfg(test)]
pub(crate) fn bind_direct_hole_start_faces(
    scopes: &[DesignParameterScope],
    operands: &mut [DesignFaceOperand],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) {
    for operand in operands.iter_mut() {
        operand.placement_face = None;
    }
    for scope in scopes {
        let Some(position) = direct_hole_operand_position(scope, operands) else {
            continue;
        };
        let face = direct_placement_face(scope, &operands[position], histories, scope_histories);
        operands[position].placement_face = face;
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
) -> Option<(u32, DesignPlacementFace)> {
    let operand = operands.get(direct_hole_operand_position(scope, operands)?)?;
    Some((operand.record_index(), operand.placement_face?))
}

#[cfg(test)]
fn direct_placement_face(
    scope: &DesignParameterScope,
    operand: &DesignFaceOperand,
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Option<DesignPlacementFace> {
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
    placement_plane(
        scope,
        histories_of_scope(&scope.id, scope_histories, histories),
    )
}

/// The face slot that the face selection of a Hole names in its input state,
/// with whether the decoder assumes it from the placement of the Hole.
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
) -> crate::history_records::fast_map::FastMap<usize, Requests> {
    let positions = scopes
        .iter()
        .enumerate()
        .filter_map(|(position, scope)| {
            Some(((native_stream(&scope.id)?, scope.record_index), position))
        })
        .collect::<HashMap<_, _>>();
    let mut requests = crate::history_records::fast_map::FastMap::<usize, Requests>::default();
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
        let slots = operand.resolved_face_slots.as_slice();
        // A Draft can have several coplanar neutral faces.
        let drafts = native_stream(&operand.id)
            .and_then(|stream| positions.get(&(stream, operand.scope_record_index)))
            .is_some_and(|position| scopes[*position].kind() == DesignFeatureKind::Draft);
        if slots.len() != 1 && !drafts {
            continue;
        }
        for slot in slots.iter().copied() {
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
            direct_hole_start_face(scope, sources.faces).map(|(_, placed)| placed.slot),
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

/// The first row of each key of `wanted`.
fn fast_rows<'a, T>(
    rows: &'a crate::history_records::SharedVec<T>,
    key: impl Fn(&T) -> i64,
    wanted: &FastSet<i64>,
) -> FastMap<i64, &'a T> {
    let mut found = FastMap::default();
    if wanted.is_empty() {
        return found;
    }
    if wanted.len().checked_mul(16).is_some_and(|n| n < rows.len()) && rows.is_sorted_by_key(&key) {
        for &target in wanted {
            let idx = rows.partition_point(|row| key(row) < target);
            if let Some(row) = rows.get(idx).filter(|row| key(row) == target) {
                found.insert(target, row);
            }
        }
        return found;
    }
    for row in rows {
        let k = key(row);
        if wanted.contains(&k) {
            found.entry(k).or_insert(row);
        }
    }
    found
}

pub(super) fn face(sample: &AsmHistoricalFaceSample) -> DesignInputEntity {
    DesignInputEntity {
        entity: DesignGroupEntity::Face,
        slot: sample.face,
        witness: Witness {
            surface: Some(sample.surface.inline()),
            ..Witness::default()
        },
        reversed: sample.reversed,
        plain_edge: false,
    }
}

fn edge(
    sample: &AsmHistoricalEdgeSample,
    endpoints: Option<[FinitePoint3; 2]>,
    plain_edge: bool,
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
        plain_edge,
    })
}

mod plain_edges;
#[cfg(test)]
mod tests;
