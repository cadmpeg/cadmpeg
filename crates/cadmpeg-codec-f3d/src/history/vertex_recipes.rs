// SPDX-License-Identifier: Apache-2.0
//! Vertex recipe and edge treatment vertex history.

use super::body_closures::stable_ref;
use super::face_operand_history::bind_historical_recipe_reference_candidates;
use super::feature_states::{last_states, FeatureStates};
use super::recipe_index::RecipeTopologyCache;
use super::topology_cache::{TopologyQueryCache, VertexBoundaryIndex};
use super::WORK_POINT_POSITION_TOLERANCE;
use crate::history_records::states::{histories_of_scope, scope_state_pair};
use crate::history_records::{AsmHistoricalTopology, AsmHistory};
use crate::records::feature::work_geometry::{DesignVertexRecipe, DesignVertexResolution};
use cadmpeg_core::CodecError;
use std::collections::{HashMap, HashSet};

const NO_VERTEX: &str =
    "a vertex operand selects no unique common vertex in the preceding history state";

/// The three resolved recipes of a work plane, or why it has none.
type PlaneResult = Result<Box<[DesignVertexRecipe; 3]>, &'static str>;

pub(super) enum VertexRecipeJob {
    WorkPoint {
        entry_index: usize,
        state_id: i64,
        solved_position: cadmpeg_ir::math::Point3,
        recipe: DesignVertexRecipe,
    },
    WorkPlane {
        entry_index: usize,
        state_id: i64,
        transform: Option<[[f64; 4]; 4]>,
        inputs: Box<[DesignVertexRecipe; 3]>,
    },
}

pub(super) enum VertexRecipeOutcome {
    WorkPoint {
        entry_index: usize,
        recipe: DesignVertexRecipe,
    },
    WorkPlane {
        entry_index: usize,
        outcome: PlaneResult,
    },
}

struct WorkPlaneEntryPlan {
    scope_index: usize,
    checked_only: bool,
    /// Why the plane has no resolution where no state gives one.
    reason: &'static str,
}

pub(super) struct VertexRecipePlan {
    point_targets: Vec<(usize, usize)>,
    plane_entries: Vec<WorkPlaneEntryPlan>,
}

/// The states that the vertex recipes of a datum are read in, and whether a
/// feature before the datum stores a state.
struct DatumStates {
    states: Vec<(usize, usize, i64)>,
    stored: bool,
}

/// By index of its scope, the states of each work point and work plane.
fn datum_states(
    scopes: &[crate::records::feature::scope::DesignParameterScope],
    timelines: &[crate::records::entity_header::DesignFeatureTimeline],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> HashMap<usize, DatumStates> {
    use crate::records::feature::scope::DesignFeatureKind;

    let order = crate::design::features::ordinals(scopes, timelines);
    let features = FeatureStates::new(scopes, &order.positions, histories, scope_histories);
    let datums = scopes.iter().enumerate().filter(|(_, scope)| {
        matches!(
            scope.kind(),
            DesignFeatureKind::WorkPoint | DesignFeatureKind::WorkPlane
        )
    });
    datums
        .map(|(index, scope)| {
            let before = features.before(scope);
            let states = last_states(before)
                .into_iter()
                .filter_map(|(history, state)| {
                    let held = histories.get(history)?.states().get(state)?;
                    Some((history, state, held.state_id))
                })
                .collect();
            let stored = !before.is_empty();
            (index, DatumStates { states, stored })
        })
        .collect()
}

pub(super) fn prepare_vertex_recipe_history(
    scopes: &mut [crate::records::feature::scope::DesignParameterScope],
    timelines: &[crate::records::entity_header::DesignFeatureTimeline],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> (VertexRecipePlan, Vec<(usize, usize, VertexRecipeJob)>) {
    let datum_states = datum_states(scopes, timelines, histories, scope_histories);
    let mut point_targets = Vec::new();
    let mut plane_entries = Vec::new();
    let mut jobs = Vec::new();

    for (scope_index, scope) in scopes.iter_mut().enumerate() {
        let Some(DatumStates { states, stored }) = datum_states.get(&scope_index) else {
            continue;
        };
        let transform = scope.work_plane_transform();
        // A construction that the frame does not name is kept only on a checked resolution.
        let checked_only = scope.work_plane_reference().is_none();
        if let Some(construction) = scope.work_point_construction_mut() {
            let solved_position = cadmpeg_ir::math::Point3::new(
                construction.position[0].get() * 10.0,
                construction.position[1].get() * 10.0,
                construction.position[2].get() * 10.0,
            );
            for (recipe_index, recipe) in construction.rule.vertex_recipes_mut().enumerate() {
                recipe.resolution = None;
                let entry_index = point_targets.len();
                point_targets.push((scope_index, recipe_index));
                jobs.extend(states.iter().map(|&(history, state, state_id)| {
                    let job = VertexRecipeJob::WorkPoint {
                        entry_index,
                        state_id,
                        solved_position,
                        recipe: recipe.clone(),
                    };
                    (history, state, job)
                }));
            }
        } else if let Some(construction) = scope.work_plane_construction_mut() {
            construction.clear_resolution();
            let entry_index = plane_entries.len();
            jobs.extend(states.iter().map(|&(history, state, state_id)| {
                let job = VertexRecipeJob::WorkPlane {
                    entry_index,
                    state_id,
                    transform: transform
                        .map(crate::records::sketch_placement::SketchPlacementMatrix::rows),
                    inputs: Box::new(construction.inputs().clone()),
                };
                (history, state, job)
            }));
            plane_entries.push(WorkPlaneEntryPlan {
                scope_index,
                checked_only,
                reason: match (states.is_empty(), stored) {
                    (false, _) => "its preceding history state holds no topology",
                    (true, true) => "no history holds its preceding history state once",
                    (true, false) => "no authored feature before it has a history state",
                },
            });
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
    out: &mut Vec<Result<VertexRecipeOutcome, CodecError>>,
) {
    let mut caches = VertexCaches::default();
    for &job in jobs {
        match job {
            VertexRecipeJob::WorkPoint {
                entry_index,
                state_id,
                solved_position,
                recipe,
            } => {
                let mut recipe = recipe.clone();
                let found = resolve_vertex(&mut recipe, *state_id, topology, &mut caches);
                out.extend(
                    found
                        .map(|position| {
                            position
                                .filter(|&position| point_matches(position, *solved_position))
                                .map(|_| VertexRecipeOutcome::WorkPoint {
                                    entry_index: *entry_index,
                                    recipe,
                                })
                        })
                        .transpose(),
                );
            }
            VertexRecipeJob::WorkPlane {
                entry_index,
                state_id,
                transform,
                inputs,
            } => out.push(
                resolve_plane(inputs.clone(), *state_id, *transform, topology, &mut caches).map(
                    |outcome| VertexRecipeOutcome::WorkPlane {
                        entry_index: *entry_index,
                        outcome,
                    },
                ),
            ),
        }
    }
}

/// Resolve the three vertices of a work plane in one state, and check them
/// against its solved placement.
fn resolve_plane<'a>(
    mut inputs: Box<[DesignVertexRecipe; 3]>,
    state_id: i64,
    transform: Option<[[f64; 4]; 4]>,
    topology: &'a AsmHistoricalTopology,
    caches: &mut VertexCaches<'a>,
) -> Result<PlaneResult, CodecError> {
    let mut positions = [cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0); 3];
    for (input, at) in inputs.iter_mut().zip(&mut positions) {
        let Some(position) = resolve_vertex(input, state_id, topology, caches)? else {
            return Ok(Err(NO_VERTEX));
        };
        *at = position;
    }
    Ok(if three_point_plane_matches(transform, positions) {
        Ok(inputs)
    } else {
        Err("its three vertices are not distinct non-collinear vertices on the solved placement plane with a parallel normal")
    })
}

/// State what the recipes select. A datum takes the vertices of the one
/// history whose state holds vertices that agree with its solved geometry.
pub(super) fn finish_vertex_recipe_history(
    plan: VertexRecipePlan,
    outcomes: impl IntoIterator<Item = Result<VertexRecipeOutcome, CodecError>>,
    scopes: &mut [crate::records::feature::scope::DesignParameterScope],
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let mut points = HashMap::<usize, Vec<DesignVertexRecipe>>::new();
    let mut planes = HashMap::<usize, Vec<PlaneResult>>::new();
    for outcome in outcomes {
        match outcome? {
            VertexRecipeOutcome::WorkPoint {
                entry_index,
                recipe,
            } => points.entry(entry_index).or_default().push(recipe),
            VertexRecipeOutcome::WorkPlane {
                entry_index,
                outcome,
            } => planes.entry(entry_index).or_default().push(outcome),
        }
    }

    for (entry_index, (scope_index, recipe_index)) in plan.point_targets.into_iter().enumerate() {
        let found = points.remove(&entry_index).unwrap_or_default();
        let (Ok([resolved]), Some(construction)) = (
            <[DesignVertexRecipe; 1]>::try_from(found),
            scopes[scope_index].work_point_construction_mut(),
        ) else {
            continue;
        };
        if let Some(recipe) = construction.rule.vertex_recipes_mut().nth(recipe_index) {
            *recipe = resolved;
        }
    }

    let mut losses = Vec::new();
    for (entry_index, entry) in plan.plane_entries.into_iter().enumerate() {
        let scope = &mut scopes[entry.scope_index];
        let (mut agreeing, mut reason) = (Vec::new(), entry.reason);
        for outcome in planes.remove(&entry_index).unwrap_or_default() {
            match outcome {
                Ok(inputs) => agreeing.push(inputs),
                Err(found) => reason = found,
            }
        }
        if agreeing.len() > 1 {
            reason = "the states of several histories hold three vertices that agree with it";
        }
        if let Ok([inputs]) = <[Box<[DesignVertexRecipe; 3]>; 1]>::try_from(agreeing) {
            if let Some(construction) = scope.work_plane_construction_mut() {
                construction
                    .try_set_inputs(inputs)
                    .map_err(CodecError::malformed)?;
            }
        } else if entry.checked_only {
            if let Some(frame) = scope.work_plane_frame_mut() {
                frame.work_plane_construction = None;
            }
            losses.push(crate::loss::F3dLossCode::WorkPlaneThreePointUnchecked.note(format!(
                "WorkPlane {} withholds the three-point construction of its placement because {reason}; it states its solved frame.",
                scope.id
            )));
        }
    }
    Ok(losses)
}

/// Resolve persistent vertex recipes in the states that precede their owning
/// construction in authored timeline order, and the losses of the three-point
/// constructions withheld for want of a checked resolution.
#[cfg(test)]
pub(crate) fn bind_vertex_recipe_history(
    scopes: &mut [crate::records::feature::scope::DesignParameterScope],
    timelines: &[crate::records::entity_header::DesignFeatureTimeline],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let (plan, jobs) = prepare_vertex_recipe_history(scopes, timelines, histories, scope_histories);
    let batches = super::binding_histories::visit_histories_with_topology(
        super::binding_histories::BindingHistories::Shared(histories),
        jobs,
        true,
        |_histories, _h, _s, topology, group, out: &mut Vec<Result<VertexRecipeOutcome, _>>| {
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
    let mut caches = VertexCaches::default();
    for VertexHistoryJob {
        position,
        previous_state_id,
        operand,
    } in group
    {
        let vertex = common_recipe_vertex(
            &mut operand.recipe,
            topology,
            &mut caches.recipe_topologies,
            &mut caches.topology_queries,
        );
        match vertex {
            Ok(vertex) => {
                operand.recipe.resolution = vertex
                    .and_then(|vertex| DesignVertexResolution::new(previous_state_id, vertex));
            }
            Err(error) => {
                super::edge_operand_history::keep_first_error(first_error, position, error);
            }
        }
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

/// The indexes of the states that vertex recipes are read in.
#[derive(Default)]
struct VertexCaches<'a> {
    recipe_topologies: RecipeTopologyCache<'a>,
    topology_queries: TopologyQueryCache<'a>,
}

/// Bind the names of `recipe` to the faces that carry them in `topology`, and
/// return the one vertex that the names share there. All fragments of a face
/// that carry a name stand for it together.
pub(super) fn common_recipe_vertex<'a>(
    recipe: &mut DesignVertexRecipe,
    topology: &'a AsmHistoricalTopology,
    recipe_topologies: &mut RecipeTopologyCache<'a>,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Result<Option<i64>, CodecError> {
    for reference in &mut recipe.recipe_references {
        bind_historical_recipe_reference_candidates(reference, topology, recipe_topologies)?;
    }
    let names = recipe.recipe_references.iter().map(|reference| {
        let faces = reference.candidate_faces.iter();
        faces.filter_map(|face| stable_ref(face.as_str()))
    });
    Ok(common_vertex(names, topology, topology_queries))
}

/// Resolve `recipe` in the state `state_id`, and return the position of its
/// vertex there.
fn resolve_vertex<'a>(
    recipe: &mut DesignVertexRecipe,
    state_id: i64,
    topology: &'a AsmHistoricalTopology,
    caches: &mut VertexCaches<'a>,
) -> Result<Option<cadmpeg_ir::math::Point3>, CodecError> {
    let vertex = common_recipe_vertex(
        recipe,
        topology,
        &mut caches.recipe_topologies,
        &mut caches.topology_queries,
    )?;
    recipe.resolution = vertex.and_then(|vertex| DesignVertexResolution::new(state_id, vertex));
    let resolved = recipe.resolution.map(DesignVertexResolution::vertex_slot);
    Ok(resolved.and_then(|vertex| unique_historical_vertex_position(vertex, topology)))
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

/// The one vertex that the boundaries of every set of `names` share. A set
/// without a face of the state shares none.
pub(super) fn common_vertex<'a>(
    names: impl IntoIterator<Item = impl IntoIterator<Item = i64>>,
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Option<i64> {
    let index = topology_queries
        .vertices
        .get(topology, VertexBoundaryIndex::new);
    let edge_endpoints = topology_queries
        .endpoints
        .get(topology, super::topology_cache::endpoint_index);
    let mut common = None::<HashSet<i64>>;
    for faces in names {
        let faces = faces.into_iter().filter(|face| index.faces.contains(face));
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
