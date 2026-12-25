// SPDX-License-Identifier: Apache-2.0
//! Vertex recipe and edge treatment vertex history.

use super::body_closures::stable_ref;
use super::datum_faces::{authored_input_states, locate_state};
use super::face_operand_history::bind_historical_recipe_reference_candidates;
use super::recipe_index::RecipeTopologyCache;
use super::topology_cache::{TopologyQueryCache, VertexBoundaryIndex};
use super::WORK_POINT_POSITION_TOLERANCE;
use crate::history_records::states::{histories_of_scope, scope_state_pair};
use crate::history_records::{AsmHistoricalTopology, AsmHistory};
use std::collections::{HashMap, HashSet};

const NO_VERTEX: &str =
    "a vertex operand selects no unique common vertex in the preceding history state";

type PlaneResult =
    Result<[crate::records::feature::work_geometry::DesignVertexResolution; 3], &'static str>;

pub(super) enum VertexRecipeJob {
    WorkPoint {
        entry_index: usize,
        state_id: i64,
        solved_position: cadmpeg_ir::math::Point3,
        recipe: crate::records::feature::work_geometry::DesignVertexRecipe,
    },
    WorkPlane {
        entry_index: usize,
        state_id: i64,
        transform: Option<[[f64; 4]; 4]>,
        inputs: Box<[crate::records::feature::work_geometry::DesignVertexRecipe; 3]>,
    },
}

pub(super) enum VertexRecipeOutcome {
    WorkPoint {
        entry_index: usize,
        resolution: Option<crate::records::feature::work_geometry::DesignVertexResolution>,
    },
    WorkPlane {
        entry_index: usize,
        outcome: PlaneResult,
    },
}

struct WorkPlaneEntryPlan {
    scope_index: usize,
    checked_only: bool,
    outcome: PlaneResult,
}

pub(super) struct VertexRecipePlan {
    point_targets: Vec<(usize, usize)>,
    plane_entries: Vec<WorkPlaneEntryPlan>,
}

pub(super) fn prepare_vertex_recipe_history(
    scopes: &mut [crate::records::feature::scope::DesignParameterScope],
    timelines: &[crate::records::entity_header::DesignFeatureTimeline],
    histories: &[AsmHistory],
) -> (VertexRecipePlan, Vec<(usize, usize, VertexRecipeJob)>) {
    let input_states = authored_input_states(
        scopes,
        timelines,
        &[
            crate::records::feature::scope::DesignFeatureKind::WorkPlane,
            crate::records::feature::scope::DesignFeatureKind::WorkPoint,
        ],
    );
    let mut point_targets = Vec::new();
    let mut plane_entries = Vec::new();
    let mut jobs = Vec::new();

    for (scope_index, scope) in scopes.iter_mut().enumerate() {
        match scope.kind() {
            crate::records::feature::scope::DesignFeatureKind::WorkPoint => {
                let state_id = input_states.get(&scope.id).copied();
                let Some(construction) = scope.work_point_construction_mut() else {
                    continue;
                };
                let solved_position = cadmpeg_ir::math::Point3::new(
                    construction.position[0].get() * 10.0,
                    construction.position[1].get() * 10.0,
                    construction.position[2].get() * 10.0,
                );
                for (recipe_index, recipe) in construction.rule.vertex_recipes_mut().enumerate() {
                    recipe.resolution = None;
                    let Some(state_id) = state_id else {
                        continue;
                    };
                    let Some((history_index, state_index)) = locate_state(histories, state_id)
                    else {
                        continue;
                    };
                    let entry_index = point_targets.len();
                    point_targets.push((scope_index, recipe_index));
                    jobs.push((
                        history_index,
                        state_index,
                        VertexRecipeJob::WorkPoint {
                            entry_index,
                            state_id,
                            solved_position,
                            recipe: recipe.clone(),
                        },
                    ));
                }
            }
            crate::records::feature::scope::DesignFeatureKind::WorkPlane => {
                let transform = scope.work_plane_transform();
                let state_id = input_states.get(&scope.id).copied();
                // A construction that the frame does not name is kept only on a checked resolution.
                let checked_only = scope.work_plane_reference().is_none();
                let Some(construction) = scope.work_plane_construction_mut() else {
                    continue;
                };
                construction.clear_resolution();
                let entry_index = plane_entries.len();
                let initial = match state_id {
                    None => Err("no authored feature before it has a history state"),
                    Some(state_id) => match locate_state(histories, state_id) {
                        None => Err("no history holds its preceding history state once"),
                        Some((history_index, state_index)) => {
                            let [first, second, third] = construction.inputs();
                            jobs.push((
                                history_index,
                                state_index,
                                VertexRecipeJob::WorkPlane {
                                    entry_index,
                                    state_id,
                                    transform: transform.map(
                                        crate::records::sketch_placement::SketchPlacementMatrix::rows,
                                    ),
                                    inputs: Box::new([
                                        first.clone(),
                                        second.clone(),
                                        third.clone(),
                                    ]),
                                },
                            ));
                            Err("its preceding history state holds no topology")
                        }
                    },
                };
                plane_entries.push(WorkPlaneEntryPlan {
                    scope_index,
                    checked_only,
                    outcome: initial,
                });
            }
            _ => {}
        }
    }

    (
        VertexRecipePlan {
            point_targets,
            plane_entries,
        },
        jobs,
    )
}

pub(super) fn visit_vertex_recipe_refs(
    topology: &AsmHistoricalTopology,
    jobs: &[&VertexRecipeJob],
    out: &mut Vec<VertexRecipeOutcome>,
) {
    let mut topology_queries = TopologyQueryCache::default();
    for &job in jobs {
        match job {
            VertexRecipeJob::WorkPoint {
                entry_index,
                state_id,
                solved_position,
                recipe,
            } => {
                let resolution = vertex_recipe_candidate(recipe, topology, &mut topology_queries)
                    .filter(|&(_, position)| point_matches(position, *solved_position))
                    .and_then(|(vertex, _)| {
                        crate::records::feature::work_geometry::DesignVertexResolution::new(
                            *state_id, vertex,
                        )
                    });
                out.push(VertexRecipeOutcome::WorkPoint {
                    entry_index: *entry_index,
                    resolution,
                });
            }
            VertexRecipeJob::WorkPlane {
                entry_index,
                state_id,
                transform,
                inputs,
            } => {
                let [first, second, third] = inputs.as_ref();
                let outcome = (|| {
                    let candidates = [
                        vertex_recipe_candidate(first, topology, &mut topology_queries)
                            .ok_or(NO_VERTEX)?,
                        vertex_recipe_candidate(second, topology, &mut topology_queries)
                            .ok_or(NO_VERTEX)?,
                        vertex_recipe_candidate(third, topology, &mut topology_queries)
                            .ok_or(NO_VERTEX)?,
                    ];
                    if !three_point_plane_matches(
                        *transform,
                        candidates.map(|(_, position)| position),
                    ) {
                        return Err("its three vertices are not distinct non-collinear vertices on the solved placement plane with a parallel normal");
                    }
                    let [Some(first), Some(second), Some(third)] = candidates.map(|(vertex, _)| {
                        crate::records::feature::work_geometry::DesignVertexResolution::new(
                            *state_id, vertex,
                        )
                    }) else {
                        return Err("a selected vertex has a negative slot");
                    };
                    Ok([first, second, third])
                })();
                out.push(VertexRecipeOutcome::WorkPlane {
                    entry_index: *entry_index,
                    outcome,
                });
            }
        }
    }
}

pub(super) fn finish_vertex_recipe_history(
    mut plan: VertexRecipePlan,
    outcomes: impl IntoIterator<Item = VertexRecipeOutcome>,
    scopes: &mut [crate::records::feature::scope::DesignParameterScope],
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, cadmpeg_core::CodecError> {
    for outcome in outcomes {
        match outcome {
            VertexRecipeOutcome::WorkPoint {
                entry_index,
                resolution,
            } => {
                if let Some(&(scope_index, recipe_index)) = plan.point_targets.get(entry_index) {
                    if let Some(construction) = scopes[scope_index].work_point_construction_mut() {
                        if let Some(recipe) =
                            construction.rule.vertex_recipes_mut().nth(recipe_index)
                        {
                            recipe.resolution = resolution;
                        }
                    }
                }
            }
            VertexRecipeOutcome::WorkPlane {
                entry_index,
                outcome,
            } => {
                if let Some(entry) = plan.plane_entries.get_mut(entry_index) {
                    entry.outcome = outcome;
                }
            }
        }
    }

    let mut losses = Vec::new();
    for entry in plan.plane_entries {
        let scope = &mut scopes[entry.scope_index];
        match entry.outcome {
            Ok(resolution) => {
                if let Some(construction) = scope.work_plane_construction_mut() {
                    construction
                        .try_set_resolution(resolution)
                        .map_err(cadmpeg_core::CodecError::malformed)?;
                }
            }
            Err(reason) if entry.checked_only => {
                if let Some(frame) = scope.work_plane_frame_mut() {
                    frame.work_plane_construction = None;
                }
                losses.push(crate::loss::F3dLossCode::WorkPlaneThreePointUnchecked.note(format!(
                    "WorkPlane {} withholds the three-point construction of its placement because {reason}; it states its solved frame.",
                    scope.id
                )));
            }
            Err(_) => {}
        }
    }
    Ok(losses)
}

/// Resolve persistent vertex recipes in the last history-bearing feature state
/// that precedes their owning construction in authored timeline order, and
/// the losses of the three-point constructions withheld for want of a checked
/// resolution.
#[cfg(test)]
pub(crate) fn bind_vertex_recipe_history(
    scopes: &mut [crate::records::feature::scope::DesignParameterScope],
    timelines: &[crate::records::entity_header::DesignFeatureTimeline],
    histories: &[AsmHistory],
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, cadmpeg_core::CodecError> {
    let (plan, jobs) = prepare_vertex_recipe_history(scopes, timelines, histories);
    let batches = super::binding_histories::visit_histories_with_topology(
        super::binding_histories::BindingHistories::Shared(histories),
        jobs,
        true,
        |_histories, _h, _s, topology, group, out: &mut Vec<VertexRecipeOutcome>| {
            let refs: Vec<&VertexRecipeJob> = group.iter().collect();
            visit_vertex_recipe_refs(topology, &refs, out);
        },
    );
    finish_vertex_recipe_history(plan, batches.into_iter().flatten(), scopes)
}

pub(super) struct VertexHistoryJob<'a> {
    position: usize,
    previous_state_id: i64,
    operand: &'a mut crate::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand,
}

pub(super) fn prepare_edge_treatment_vertex_history<'a>(
    operands: &'a mut [crate::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand],
    scopes: &[crate::records::feature::scope::DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Vec<(usize, usize, VertexHistoryJob<'a>)> {
    let mut history_indices = HashMap::new();
    for (index, history) in histories.iter().enumerate() {
        history_indices.insert(std::ptr::from_ref::<AsmHistory>(history), index);
    }
    let mut jobs = Vec::new();
    for (position, operand) in operands.iter_mut().enumerate() {
        operand.recipe.resolution = None;
        let stream = crate::ids::native_stream(&operand.id);
        let mut matching_scopes = scopes.iter().filter(|scope| {
            scope.record_index == operand.scope_record_index
                && crate::ids::native_stream(&scope.id) == stream
        });
        let Some(scope) = matching_scopes.next() else {
            continue;
        };
        if matching_scopes.next().is_some() {
            continue;
        }
        if !scope_histories.contains_key(&scope.id) {
            continue;
        }
        let held = histories_of_scope(&scope.id, scope_histories, histories);
        let Some((history, _, previous)) = scope_state_pair(scope, held) else {
            continue;
        };
        let Some(&history_index) = history_indices.get(&std::ptr::from_ref::<AsmHistory>(history))
        else {
            continue;
        };
        let Some(previous_index) = history
            .states()
            .iter()
            .position(|state| std::ptr::eq(state, previous))
        else {
            continue;
        };
        jobs.push((
            history_index,
            previous_index,
            VertexHistoryJob {
                position,
                previous_state_id: previous.state_id,
                operand,
            },
        ));
    }
    jobs
}

pub(super) fn visit_edge_treatment_vertex_group(
    topology: &AsmHistoricalTopology,
    group: Vec<VertexHistoryJob<'_>>,
    first_error: &mut Option<(usize, cadmpeg_core::CodecError)>,
) {
    let mut topology_queries = TopologyQueryCache::default();
    let mut recipe_topologies = RecipeTopologyCache::default();
    for VertexHistoryJob {
        position,
        previous_state_id,
        operand,
    } in group
    {
        let mut failed = false;
        for reference in &mut operand.recipe.recipe_references {
            if let Err(error) = bind_historical_recipe_reference_candidates(
                reference,
                topology,
                &mut recipe_topologies,
            ) {
                super::edge_operand_history::keep_first_error(first_error, position, error);
                failed = true;
                break;
            }
        }
        if failed {
            continue;
        }
        let Some(vertex) =
            recipe_reference_common_vertex(&operand.recipe, topology, &mut topology_queries)
        else {
            continue;
        };
        operand.recipe.resolution =
            crate::records::feature::work_geometry::DesignVertexResolution::new(
                previous_state_id,
                vertex,
            );
    }
}

/// Resolve edge-treatment corner recipes in their bound feature-input state.
pub(crate) fn bind_edge_treatment_vertex_history(
    operands: &mut [crate::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand],
    scopes: &[crate::records::feature::scope::DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Result<(), cadmpeg_core::CodecError> {
    let jobs = prepare_edge_treatment_vertex_history(operands, scopes, histories, scope_histories);
    let results = super::binding_histories::visit_histories_with_topology(
        super::binding_histories::BindingHistories::Shared(histories),
        jobs,
        true,
        |_histories, _history_index, _previous_index, topology, group, first_error| {
            visit_edge_treatment_vertex_group(topology, group, first_error);
        },
    );
    let mut first_error = None;
    for error in results.into_iter().flatten() {
        super::edge_operand_history::keep_first_error(&mut first_error, error.0, error.1);
    }
    if let Some((_, error)) = first_error {
        return Err(error);
    }
    Ok(())
}

pub(super) fn vertex_recipe_candidate<'a>(
    recipe: &crate::records::feature::work_geometry::DesignVertexRecipe,
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Option<(i64, cadmpeg_ir::math::Point3)> {
    let mut face_slots = Vec::new();
    for reference in &recipe.recipe_references {
        let mut slots = reference
            .candidate_faces
            .iter()
            .filter_map(|face| stable_ref(face.as_str()))
            .filter(|face| topology.faces.contains(face))
            .collect::<Vec<_>>();
        slots.sort_unstable_by(Ord::cmp);
        slots.dedup();
        let [slot] = slots.as_slice() else {
            return None;
        };

        face_slots.push(*slot);
    }
    if face_slots.is_empty() {
        return None;
    }
    let vertex = common_face_vertex(&face_slots, topology, topology_queries)?;
    unique_historical_vertex_position(vertex, topology).map(|position| (vertex, position))
}

pub(super) fn three_point_plane_matches(
    transform: Option<[[f64; 4]; 4]>,
    points: [cadmpeg_ir::math::Point3; 3],
) -> bool {
    use cadmpeg_ir::math::{Point3, Vector3};

    let Some(transform) = transform else {
        return false;
    };
    let origin = Point3::new(
        transform[0][3] * 10.0,
        transform[1][3] * 10.0,
        transform[2][3] * 10.0,
    );
    let Some(normal) = Vector3::new(transform[0][2], transform[1][2], transform[2][2]).unit()
    else {
        return false;
    };
    let Some(point_normal) = points[1]
        .vector_from(points[0])
        .cross(points[2].vector_from(points[0]))
        .unit()
    else {
        return false;
    };
    let scale = points
        .iter()
        .flat_map(|point| [point.x.abs(), point.y.abs(), point.z.abs()])
        .fold(1.0_f64, f64::max);
    (normal.dot(point_normal).abs() - 1.0).abs() <= WORK_POINT_POSITION_TOLERANCE
        && points.iter().all(|point| {
            point.vector_from(origin).dot(normal).abs() <= WORK_POINT_POSITION_TOLERANCE * scale
        })
}

pub(super) fn boundary_vertices_for_faces(
    faces: impl IntoIterator<Item = i64>,
    index: &VertexBoundaryIndex,
    edge_endpoints: &super::topology_cache::EdgeEndpoints,
) -> Option<HashSet<i64>> {
    let mut vertices = HashSet::new();
    for face in faces {
        let edges = index.boundaries.get(face)?;
        for edge_slot in edges {
            let [start, end] = edge_endpoints.get(edge_slot).copied().flatten()?;
            if !index.vertices.contains(&start) || !index.vertices.contains(&end) {
                return None;
            }
            vertices.insert(start);
            vertices.insert(end);
        }
    }
    (!vertices.is_empty()).then_some(vertices)
}

/// The one vertex that the boundaries of every face set share.
fn sole_common_vertex(
    face_sets: impl IntoIterator<Item = impl IntoIterator<Item = i64>>,
    index: &VertexBoundaryIndex,
    edge_endpoints: &super::topology_cache::EdgeEndpoints,
) -> Option<i64> {
    let mut common = None::<HashSet<i64>>;
    for faces in face_sets {
        let vertices = boundary_vertices_for_faces(faces, index, edge_endpoints)?;
        if let Some(common) = &mut common {
            common.retain(|vertex| vertices.contains(vertex));
        } else {
            common = Some(vertices);
        }
    }
    let common = common?;
    if common.len() == 1 {
        common.into_iter().next()
    } else {
        None
    }
}

pub(super) fn common_face_vertex<'a>(
    face_slots: &[i64],
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Option<i64> {
    let index = topology_queries
        .vertices
        .get(topology, VertexBoundaryIndex::new);
    let edge_endpoints = topology_queries
        .endpoints
        .get(topology, super::topology_cache::endpoint_index);
    sole_common_vertex(
        face_slots.iter().map(|&face| std::iter::once(face)),
        index,
        edge_endpoints,
    )
}

pub(super) fn recipe_reference_common_vertex<'a>(
    recipe: &crate::records::feature::work_geometry::DesignVertexRecipe,
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Option<i64> {
    let index = topology_queries
        .vertices
        .get(topology, VertexBoundaryIndex::new);
    let edge_endpoints = topology_queries
        .endpoints
        .get(topology, super::topology_cache::endpoint_index);
    sole_common_vertex(
        recipe.recipe_references.iter().map(|reference| {
            reference
                .candidate_faces
                .iter()
                .filter_map(|face| stable_ref(face.as_str()))
                .filter(|face| index.faces.contains(face))
        }),
        index,
        edge_endpoints,
    )
}

pub(super) fn unique_historical_vertex_position(
    vertex: i64,
    topology: &AsmHistoricalTopology,
) -> Option<cadmpeg_ir::math::Point3> {
    let mut bindings = topology
        .vertex_points
        .iter()
        .filter(|binding| binding.entity == vertex);
    let point = bindings.next()?.carrier;
    if bindings.next().is_some() {
        return None;
    }
    let mut positions = topology
        .point_positions
        .iter()
        .filter(|position| position.point == point);
    let position = positions.next()?.position;
    (positions.next().is_none() && position.is_finite()).then_some(position)
}

pub(super) fn point_matches(
    left: cadmpeg_ir::math::Point3,
    right: cadmpeg_ir::math::Point3,
) -> bool {
    [(left.x, right.x), (left.y, right.y), (left.z, right.z)]
        .into_iter()
        .all(|(left, right)| {
            let scale = left.abs().max(right.abs()).max(1.0);
            (left - right).abs() <= WORK_POINT_POSITION_TOLERANCE * scale
        })
}
