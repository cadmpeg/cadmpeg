// SPDX-License-Identifier: Apache-2.0
//! Edge operand history candidates, transitions, and active edge operands.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::binding_histories::visit_histories_with_topology;
use super::body_closures::stable_ref;
use super::face_boundaries::{
    collect_reference_edge_sets, edge_changes_across_state_chain, edge_recipe_reference_context_by,
    face_boundary_edges, face_changes_across_state_chain, EdgeBoundaryContext, EdgeChanges,
    FaceBoundaryArena,
};
use super::face_operand_history::{
    bind_historical_recipe_reference_candidates, historical_recipe_faces,
};
use super::projection_was_finalized;
use super::recipe_index::{RecipeTopologyIndex, ReferenceJoin};
use super::reference_edge::{side_one_common_edge, side_one_recipe_edge};
use super::selection::EdgeContextIndex;
use super::topology_cache::TopologyQueryCache;
use super::topology_rows::surface_of_face;
use super::treatment_candidates::{
    terminal_edge_recipe_faces, terminal_edge_recipe_reference_faces, treatment_radius_candidates,
};
use super::treatment_index::TreatmentCache;
use crate::design::decode::own_reference::precedes_closing_table;
use crate::design::edge_resolve::shared_edge::primary_side_shared_edge;
use crate::design::scope_histories::HistoryDraft;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::same_axis_line;
use cadmpeg_f3d_native::history_records::states::StateLookup;
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::topology::historical_context::DesignEdgeRecipeReferenceContext;
use cadmpeg_ir::scalar::UnitVector3;
use std::collections::BTreeSet;

pub(crate) fn bind_edge_operand_history_candidates(
    operands: &mut [cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand],
    scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    recipes: &[cadmpeg_f3d_native::records::recipes::ConstructionRecipe],
    histories: &[AsmHistory],
    scope_histories: &HistoryDraft,
) -> Result<
    Vec<cadmpeg_f3d_native::records::topology::historical_context::AsmFaceBoundary>,
    cadmpeg_core::CodecError,
> {
    super::edge_operand_history::bind_edge_operand_history_candidates_with_notes(
        operands,
        scopes,
        recipes,
        histories,
        scope_histories,
    )
    .map(|(face_boundaries, _)| face_boundaries)
}

pub(super) struct EdgeOperandJob<'a> {
    position: usize,
    scope: &'a cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    pub(super) state_index: usize,
    operand: &'a mut cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
}

#[derive(Default)]
pub(super) struct EdgeOperandBatch {
    first_error: Option<(usize, cadmpeg_core::CodecError)>,
    face_boundaries: FaceBoundaryArena,
    inferred: Vec<(usize, EdgeReading, String, i64, i64)>,
}

pub(super) struct EdgeOperandPlan<'a> {
    recipe_record_indices: FastMap<&'a str, i32>,
    pub(super) independent: bool,
    first_error: Option<(usize, cadmpeg_core::CodecError)>,
    inferred: Vec<(usize, EdgeReading, String, i64, i64)>,
}

pub(super) type PreparedEdgeOperandHistory<'s, 'o> =
    (EdgeOperandPlan<'s>, Vec<(usize, usize, EdgeOperandJob<'o>)>);

pub(super) fn prepare_edge_operand_history<'s, 'o>(
    operands: &'o mut [cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand],
    scopes: &'s [cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    recipes: &'s [cadmpeg_f3d_native::records::recipes::ConstructionRecipe],
    histories: &[AsmHistory],
    scope_histories: &HistoryDraft,
) -> Result<Option<PreparedEdgeOperandHistory<'s, 'o>>, cadmpeg_core::CodecError>
where
    's: 'o,
{
    if projection_was_finalized(histories) {
        return Ok(None);
    }
    let mut recipe_record_indices = FastMap::default();
    for recipe in recipes {
        if let Some(index) = recipe.record_index {
            recipe_record_indices.insert(recipe.id.as_str(), index.value);
        }
    }
    let lookup = StateLookup::new(histories);
    let scope_index = super::binding_histories::scope_index(scopes);
    let mut state_keys = FastSet::default();
    let independent = histories
        .iter()
        .flat_map(AsmHistory::states)
        .all(|state| state_keys.insert((state.id.as_str(), state.byte_offset)));
    drop(state_keys);
    let mut active = Vec::new();
    let mut jobs = Vec::new();
    let mut inferred = Vec::new();
    for (position, operand) in operands.iter_mut().enumerate() {
        operand.result_candidate_faces.clear();
        operand.result_boundary_edge_slots.clear();
        operand.preceding_candidate_faces.clear();
        operand.terminal_candidate_faces.clear();
        operand.changed_candidate_faces.clear();
        operand.preceding_boundary_edge_slots.clear();
        operand.terminal_boundary_edge_slots.clear();
        operand.changed_boundary_edge_slots.clear();
        operand.deleted_boundary_edge_slots.clear();
        operand.transition_deleted_edge_slots.clear();
        operand.clause_edge_slots.clear();
        operand.two_clause_edge_slot.0 = None;
        operand.updated_boundary_edge_slots.clear();
        operand.treatment_radius_candidates.clear();
        operand.changed_boundary_edge_contexts.clear();
        operand.terminal_boundary_edge_contexts.clear();
        operand.recipe_reference_contexts.clear();
        operand.recipe_selectors.clear();
        operand.recipe_state_id = None;
        operand.resolved_edge_slot = None;
        operand.resolved_edge_source = None;
        operand.resolved_axis = None;
        let stream = cadmpeg_f3d_native::ids::native_stream(&operand.id);
        let Some(Some(scope)) = scope_index
            .get(&(stream, operand.scope_record_index))
            .copied()
        else {
            continue;
        };
        let is_loft = crate::design::design_feature_family(&scope.kind())
            == Some(crate::design::DesignFeatureFamily::Loft);
        let bound = scope_histories
            .of(&scope.id)
            .and_then(|name| lookup.named(name));
        let Some(state_id) = scope.history_state_id() else {
            if is_loft {
                if let (Some(previous), Some(bound)) = (scope.previous_history_state_id(), bound) {
                    if let Some((reading, edge)) =
                        bind_loft_previous_edge_operand(operand, histories, bound, previous)?
                    {
                        if reading != EdgeReading::Plain {
                            inferred.push((position, reading, operand.id.clone(), previous, edge));
                        }
                    }
                }
            } else {
                active.push((position, scope, operand));
            }
            continue;
        };
        let Some(previous) = super::binding_histories::previous_state(scope, &lookup, bound) else {
            if !is_loft {
                active.push((position, scope, operand));
            }
            continue;
        };
        let Some(bound) = bound else {
            continue;
        };
        let Some((history_index, state_index, previous_index)) =
            lookup.pair(Some(bound), state_id, previous)
        else {
            if is_loft {
                if let Some((reading, edge)) =
                    bind_loft_previous_edge_operand(operand, histories, bound, previous)?
                {
                    if reading != EdgeReading::Plain {
                        inferred.push((position, reading, operand.id.clone(), previous, edge));
                    }
                }
            }
            continue;
        };
        jobs.push((
            history_index,
            previous_index,
            EdgeOperandJob {
                position,
                scope,
                state_index,
                operand,
            },
        ));
    }
    let mut first_error = None;
    if !active.is_empty() {
        let terminal_held = terminal_topologies(histories);
        let terminal_topologies: Vec<(i64, &AsmHistoricalTopology)> = terminal_held
            .iter()
            .map(|(state_id, topology)| (*state_id, &**topology))
            .collect();
        let workers = cadmpeg_core::parallelism();
        if workers > 1 && active.len() >= 16 {
            let active_locked: Vec<_> = active
                .into_iter()
                .map(|(position, scope, operand)| (position, scope, std::sync::Mutex::new(operand)))
                .collect();
            let chunk_size = active_locked
                .len()
                .checked_div(workers)
                .map_or(4, |size| size.clamp(4, 32));
            let chunks: Vec<_> = active_locked.chunks(chunk_size).collect();
            let bound = Schedule::at_once(workers).map(chunks.len(), |ci| {
                let mut topology_queries = TopologyQueryCache::default();
                let mut edge_context_cache = FastMap::default();
                let mut local_first = None;
                let mut readings = Vec::new();
                for (position, scope, operand) in chunks[ci] {
                    let mut guard = operand
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    match bind_active_edge_operand_for_scope(
                        *guard,
                        scope,
                        &terminal_topologies,
                        &mut topology_queries,
                        &mut edge_context_cache,
                    ) {
                        Ok(reading) => {
                            readings.extend(noted_active_reading(*position, &guard, reading));
                        }
                        Err(error) => keep_first_error(&mut local_first, *position, error),
                    }
                }
                (local_first, readings)
            });
            for (error, readings) in bound {
                inferred.extend(readings);
                if let Some((position, error)) = error {
                    keep_first_error(&mut first_error, position, error);
                }
            }
        } else {
            let mut topology_queries = TopologyQueryCache::default();
            let mut edge_context_cache = FastMap::default();
            for (position, scope, operand) in active {
                match bind_active_edge_operand_for_scope(
                    operand,
                    scope,
                    &terminal_topologies,
                    &mut topology_queries,
                    &mut edge_context_cache,
                ) {
                    Ok(reading) => {
                        inferred.extend(noted_active_reading(position, operand, reading));
                    }
                    Err(error) => keep_first_error(&mut first_error, position, error),
                }
            }
        }
    }
    Ok(Some((
        EdgeOperandPlan {
            recipe_record_indices,
            independent,
            first_error,
            inferred,
        },
        jobs,
    )))
}

type EdgeVisitContext<'a, 't> = (
    &'a FastMap<usize, Option<Box<AsmHistoricalTopology>>>,
    &'a cadmpeg_f3d_native::history_records::HeldTopologies<'a>,
    &'t mut TreatmentCache<'a>,
    &'t super::state_index::StateIndex,
);

impl EdgeOperandPlan<'_> {
    pub(super) fn visit<'a, 'g>(
        &self,
        histories: &'a [AsmHistory],
        (history_index, previous_index): (usize, usize),
        topology: &'a AsmHistoricalTopology,
        group: Vec<EdgeOperandJob<'g>>,
        (stepped_by_state, held, treatment_cache, shared_state): EdgeVisitContext<'a, '_>,
        batch: &mut EdgeOperandBatch,
    ) {
        let Some(history) = histories.get(history_index) else {
            return;
        };
        let Some(previous) = history.states().get(previous_index) else {
            return;
        };
        let mut topology_queries = TopologyQueryCache::default();
        let mut transition_edge_sets = FastMap::default();
        for EdgeOperandJob {
            position,
            scope,
            state_index,
            operand,
        } in group
        {
            let Some(state) = history.states().get(state_index) else {
                continue;
            };
            let result_topology = if let Some(entry) = stepped_by_state.get(&state_index) {
                match entry {
                    Some(boxed) => boxed.as_ref(),
                    None => continue,
                }
            } else {
                let Some(found) = held.topology(history, state) else {
                    continue;
                };
                found
            };
            let transition = EdgeOperandTransition {
                scope,
                history,
                state,
                previous,
                result_topology,
                topology,
            };
            let reading = bind_edge_operand(
                operand,
                &transition,
                &self.recipe_record_indices,
                shared_state,
                (
                    treatment_cache,
                    &mut topology_queries,
                    &mut transition_edge_sets,
                ),
                &mut batch.face_boundaries,
            )
            .map(|reading| {
                if select_tagged_edge(operand, &transition, shared_state) {
                    EdgeReading::Plain
                } else {
                    reading
                }
            });
            match reading {
                Ok(EdgeReading::Plain) => {}
                Ok(reading) => {
                    let edges = if reading == EdgeReading::DifferingNames {
                        operand.clause_edge_slots.clone()
                    } else {
                        operand.resolved_edge_slot.into_iter().collect()
                    };
                    for edge in edges {
                        batch.inferred.push((
                            position,
                            reading,
                            operand.id.clone(),
                            previous.state_id,
                            edge,
                        ));
                    }
                }
                Err(error) => keep_first_error(&mut batch.first_error, position, error),
            }
        }
    }

    pub(super) fn finish(
        mut self,
        results: Vec<EdgeOperandBatch>,
        operands: &mut [cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand],
        scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
        histories: &[AsmHistory],
        scope_histories: &HistoryDraft,
    ) -> Result<
        (
            Vec<cadmpeg_f3d_native::records::topology::historical_context::AsmFaceBoundary>,
            Vec<cadmpeg_ir::report::loss::LossNote>,
        ),
        cadmpeg_core::CodecError,
    > {
        let mut face_boundaries = FaceBoundaryArena::default();
        for batch in results {
            face_boundaries.absorb(batch.face_boundaries);
            self.inferred.extend(batch.inferred);
            if let Some((position, error)) = batch.first_error {
                keep_first_error(&mut self.first_error, position, error);
            }
        }
        if let Some((_, error)) = self.first_error {
            return Err(error);
        }
        let scope_index = super::binding_histories::scope_index(scopes);
        bind_cross_history_pattern_direction_edges(
            operands,
            &scope_index,
            histories,
            scope_histories,
        )?;
        self.inferred.sort_by_key(|(position, ..)| *position);
        let notes = self
            .inferred
            .into_iter()
            .map(|(_, reading, operand, state, edge)| match reading {
                EdgeReading::OneSideZeroBased => one_side_zero_based_note(&operand, state, edge),
                EdgeReading::SideOneDisjointNames => {
                    side_one_disjoint_names_note(&operand, state, edge)
                }
                EdgeReading::DifferingNames => differing_names_note(&operand, state, edge),
                EdgeReading::WireReference => crate::loss::F3dLossCode::HistoricalSweepWireReferenceAssumed.note(format!("edge operand {operand} reads wire edge slot {edge} of history state {state} as the sweep path because its persistent references name only that wire edge; the remaining recipe program is not interpreted")),
                EdgeReading::OneEnd => one_end_note(&operand, state, edge),
                EdgeReading::FirstNamed => first_named_edge_note(&operand, state, edge),
                EdgeReading::TwoClauseTail => two_clause_tail_note(&operand, state, edge, false),
                EdgeReading::TwoClauseTailOfOneHistory => {
                    two_clause_tail_note(&operand, state, edge, true)
                }
                _ => inferred_edge_selection_note(&operand, state, edge),
            })
            .collect();
        Ok((face_boundaries.into_records(), notes))
    }
}

pub(crate) fn bind_edge_operand_history_candidates_with_notes(
    operands: &mut [cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand],
    scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    recipes: &[cadmpeg_f3d_native::records::recipes::ConstructionRecipe],
    histories: &[AsmHistory],
    scope_histories: &HistoryDraft,
) -> Result<
    (
        Vec<cadmpeg_f3d_native::records::topology::historical_context::AsmFaceBoundary>,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    ),
    cadmpeg_core::CodecError,
> {
    let Some((plan, jobs)) =
        prepare_edge_operand_history(operands, scopes, recipes, histories, scope_histories)?
    else {
        return Ok((Vec::new(), Vec::new()));
    };
    let independent = plan.independent;
    let results = visit_histories_with_topology(
        histories,
        jobs,
        independent,
        |histories, history_index, previous_index, topology, group, batch| {
            let held = cadmpeg_f3d_native::history_records::HeldTopologies::new(histories);
            let mut stepped_by_state = FastMap::default();
            if let Some(history) = histories.get(history_index) {
                if let Some(previous) = history.states().get(previous_index) {
                    for job in &group {
                        if let Some(state) = history.states().get(job.state_index) {
                            if state
                                .transition
                                .as_ref()
                                .is_some_and(|t| t.previous_state_id == Some(previous.state_id))
                            {
                                stepped_by_state.entry(job.state_index).or_insert_with(|| {
                                    let transition = state.transition.as_ref()?;
                                    let mut next = topology.clone();
                                    transition
                                        .apply_topology_without_envelopes(&mut next)
                                        .ok()?;
                                    (history.topology_scope
                                        != cadmpeg_f3d_native::history_records::AsmTopologyScope::Retained
                                        || next.has_retained_rows())
                                    .then(|| Box::new(next))
                                });
                            }
                        }
                    }
                }
            }
            let mut treatment_cache = TreatmentCache::default();
            let Some(history) = histories.get(history_index) else {
                return;
            };
            let Some(shared_state) = history.states().get(previous_index).map(|_| {
                super::state_index::StateIndex::new(std::sync::Arc::new(topology.clone()))
            }) else {
                return;
            };
            plan.visit(
                histories,
                (history_index, previous_index),
                topology,
                group,
                (
                    &stepped_by_state,
                    &held,
                    &mut treatment_cache,
                    &shared_state,
                ),
                batch,
            );
        },
    );
    plan.finish(results, operands, scopes, histories, scope_histories)
}

pub(super) fn keep_first_error(
    first: &mut Option<(usize, cadmpeg_core::CodecError)>,
    position: usize,
    error: cadmpeg_core::CodecError,
) {
    if first
        .as_ref()
        .is_none_or(|(earliest, _)| position < *earliest)
    {
        *first = Some((position, error));
    }
}

pub(super) fn terminal_topologies(
    histories: &[AsmHistory],
) -> Vec<(i64, std::sync::Arc<AsmHistoricalTopology>)> {
    histories
        .iter()
        .filter_map(|history| {
            let state = terminal_state(history)?;
            Some((state.state_id, history.topology(state)?))
        })
        .collect()
}

pub(super) fn terminal_state(history: &AsmHistory) -> Option<&AsmDeltaState> {
    let preceding: FastSet<i64> = history
        .states()
        .iter()
        .filter_map(|state| {
            state
                .transition
                .as_ref()
                .and_then(|transition| transition.previous_state_id)
        })
        .collect();
    let mut terminals = history
        .states()
        .iter()
        .filter(|state| !preceding.contains(&state.state_id));
    let state = terminals.next()?;
    terminals.next().is_none().then_some(state)
}

pub(super) struct EdgeOperandTransition<'s, 'a> {
    pub(super) scope: &'s cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    pub(super) history: &'a AsmHistory,
    pub(super) state: &'a AsmDeltaState,
    pub(super) previous: &'a AsmDeltaState,
    pub(super) result_topology: &'a AsmHistoricalTopology,
    pub(super) topology: &'a AsmHistoricalTopology,
}

pub(super) struct TransitionEdgeSets {
    changed_faces: FastSet<i64>,
    inserted_faces: Vec<i64>,
    deleted_edges: Vec<i64>,
    transition_deleted: Vec<i64>,
    updated_edges: Vec<i64>,
    changed_edges: FastSet<i64>,
}

/// Whether `edge` is the one tagged edge of a member of the scope other than
/// `record`.
fn has_other_tagged_member(
    edge: i64,
    record: u32,
    transition: &EdgeOperandTransition<'_, '_>,
    index: &super::pick_tags::PickTagIndex,
) -> bool {
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind::Edge;

    transition
        .topology
        .pick_tags
        .iter()
        .filter(|row| row.entity_kind == Edge && row.entity_ref == edge)
        .flat_map(|row| &row.picks)
        .any(|&pick| {
            pick != record
                && index.sole(Edge, pick) == Some(edge)
                && transition.scope.names_record(pick)
        })
}

/// Whether the tags of the preceding state admit `edge` as the edge of the
/// member `record`: they do not name the member, or `edge` is one of its tagged
/// edges and not the one tagged edge of another member.
fn tags_admit(
    edge: i64,
    record: u32,
    transition: &EdgeOperandTransition<'_, '_>,
    index: &super::pick_tags::PickTagIndex,
) -> bool {
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind::Edge;

    let tagged = index.entities(Edge, record);
    tagged.is_empty()
        || tagged.contains(&edge) && !has_other_tagged_member(edge, record, transition, index)
}

/// Select the one edge of the preceding state that is tagged with the record
/// index of `operand`, in place of the edge that its recipe gives. Of several
/// such edges, the edge that the recipe gives stands unless it is the one edge
/// of another member of the scope: the members select distinct edges, so the
/// operand takes the edge that they leave. The axis of the operand is the axis
/// of the selected edge. Returns whether the tags change the reading.
fn select_tagged_edge(
    operand: &mut cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    transition: &EdgeOperandTransition<'_, '_>,
    shared_state: &super::state_index::StateIndex,
) -> bool {
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind::Edge;

    let topology = transition.topology;
    let index = shared_state.pick_tags();
    let record = operand.record_index();
    let tagged = index.entities(Edge, record);
    let left = match tagged {
        [] => return false,
        [edge] => vec![*edge],
        _ => {
            let taken = |edge: i64| has_other_tagged_member(edge, record, transition, index);
            if !operand
                .resolved_edge_slot
                .is_some_and(|edge| tagged.contains(&edge) && taken(edge))
            {
                return false;
            }
            tagged
                .iter()
                .copied()
                .filter(|edge| !taken(*edge))
                .collect()
        }
    };
    operand.recipe_state_id = Some(transition.previous.state_id);
    operand.resolved_edge_slot = match left[..] {
        [edge] => Some(edge),
        _ => None,
    };
    operand.clause_edge_slots = left;
    operand.two_clause_edge_slot.0 = None;
    operand.resolved_axis = operand
        .resolved_edge_slot
        .filter(|_| {
            matches!(
                crate::design::design_feature_family(&transition.scope.kind()),
                Some(
                    crate::design::DesignFeatureFamily::CircularPattern
                        | crate::design::DesignFeatureFamily::Revolve
                )
            )
        })
        .and_then(|edge| historical_edge_axis(edge, topology, shared_state.edge_contexts()))
        .and_then(|(origin, direction)| design_axis(origin, direction));
    true
}

type EdgeScratch<'a, 't> = (
    &'t mut TreatmentCache<'a>,
    &'t mut TopologyQueryCache<'a>,
    &'t mut FastMap<*const AsmDeltaState, Option<TransitionEdgeSets>>,
);

/// The persistent names of a recipe with a closing table select its edge
/// before its own Design reference does.
fn bind_edge_operand<'a>(
    operand: &mut cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    transition: &EdgeOperandTransition<'_, 'a>,
    recipe_record_indices: &FastMap<&str, i32>,
    shared_state: &super::state_index::StateIndex,
    scratch: EdgeScratch<'a, '_>,
    face_boundaries: &mut FaceBoundaryArena,
) -> Result<EdgeReading, cadmpeg_core::CodecError> {
    let (treatment, topology_queries, transition_edge_sets) = scratch;
    if precedes_closing_table(&operand.recipe_prefix_bytes) {
        let mut named = operand.clone();
        named.candidate_faces.clear();
        let mut boundaries = FaceBoundaryArena::default();
        let reading = bind_historical_edge_operand(
            &mut named,
            transition,
            &FastMap::default(),
            shared_state,
            (treatment, topology_queries, transition_edge_sets),
            &mut boundaries,
        )?;
        if !named.clause_edge_slots.is_empty()
            || crate::design::edge_resolve::resolved_edge_operand(&named).is_some()
        {
            *operand = named;
            face_boundaries.absorb(boundaries);
            return Ok(reading);
        }
    }
    bind_historical_edge_operand(
        operand,
        transition,
        recipe_record_indices,
        shared_state,
        (treatment, topology_queries, transition_edge_sets),
        face_boundaries,
    )
}

pub(super) fn bind_historical_edge_operand<'a>(
    operand: &mut cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    transition: &EdgeOperandTransition<'_, 'a>,
    recipe_record_indices: &FastMap<&str, i32>,
    shared_state: &super::state_index::StateIndex,
    scratch: EdgeScratch<'a, '_>,
    face_boundaries: &mut FaceBoundaryArena,
) -> Result<EdgeReading, cadmpeg_core::CodecError> {
    let recipe_topology = shared_state.recipe_topology();
    for reference in &mut operand.recipe_references {
        bind_historical_recipe_reference_candidates(reference, recipe_topology)?;
    }
    if let Some(recipe_record_index) = recipe_record_indices.get(operand.recipe_id.as_str()) {
        let faces =
            |join| historical_recipe_faces(i64::from(*recipe_record_index), recipe_topology, join);
        let plain = faces(ReferenceJoin::Plain)?;
        let named = faces(ReferenceJoin::Named(&operand.recipe_references))?;
        if named != plain {
            let mut attempt = operand.clone();
            attempt.candidate_faces = named;
            let mut boundaries = FaceBoundaryArena::default();
            let reading = bind_edge_operand_transition(
                &mut attempt,
                transition,
                shared_state,
                (scratch.0, scratch.1, scratch.2),
                &mut boundaries,
            )?;
            if reading != EdgeReading::FirstNamed
                && crate::design::edge_resolve::resolved_edge_operand(&attempt).is_some()
            {
                *operand = attempt;
                face_boundaries.absorb(boundaries);
                return Ok(reading);
            }
        }
        operand.candidate_faces = plain;
    }
    bind_edge_operand_transition(operand, transition, shared_state, scratch, face_boundaries)
}

fn prepare_reference_edge_selectors<'a, 'e>(
    operand: &mut cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
    edge_contexts: &'e EdgeContextIndex,
) -> Result<(Vec<Vec<i64>>, &'e EdgeContextIndex), cadmpeg_core::CodecError> {
    let reference_faces = terminal_edge_recipe_reference_faces(
        &operand.recipe_references,
        operand.local_topology_references.as_deref(),
    )?;
    let reference_edge_sets =
        collect_reference_edge_sets(&reference_faces, topology, topology_queries);
    let mut candidate_edges: Vec<i64> = reference_edge_sets.iter().flatten().copied().collect();
    candidate_edges.sort_unstable();
    candidate_edges.dedup();
    let contexts = candidate_edges
        .into_iter()
        .map(|edge| edge_contexts.context(edge))
        .collect::<Vec<_>>();
    operand.recipe_selectors =
        super::selection::recipe_selector_candidates(operand.recipe_structure.as_ref(), &contexts);
    Ok((reference_edge_sets, edge_contexts))
}

struct ReferenceEdgeSelection {
    all_reference_edge_sets: Vec<Vec<i64>>,
    reference_edge_sets: Vec<Vec<i64>>,
    boundary_edges: Vec<i64>,
    contexts:
        Vec<cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalEdgeContext>,
    selectors:
        Vec<cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext>,
}

fn collect_reference_edge_selection<'a>(
    references: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
    local_topology_references: Option<&[std::num::NonZeroU32]>,
    recipe_structure: Option<
        &cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure,
    >,
    candidate_faces: Option<&[cadmpeg_ir::ids::FaceId]>,
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
    edge_contexts: &EdgeContextIndex,
) -> Result<(ReferenceEdgeSelection, Option<Vec<cadmpeg_ir::ids::FaceId>>), cadmpeg_core::CodecError>
{
    let all_reference_faces = terminal_edge_recipe_reference_faces(references, None)?;
    let reference_faces =
        terminal_edge_recipe_reference_faces(references, local_topology_references)?;
    let (resolved_faces, boundary_edges, reference_edge_sets, all_reference_edge_sets) =
        if let Some(candidate_faces) = candidate_faces {
            let terminal_faces = terminal_edge_recipe_faces(candidate_faces, &reference_faces);
            let faces = super::selection::faces_in_topology(&terminal_faces, topology);
            let edges = face_boundary_edges(&faces, topology, topology_queries);
            let ref_sets =
                collect_reference_edge_sets(&reference_faces, topology, topology_queries);
            let all_sets =
                collect_reference_edge_sets(&all_reference_faces, topology, topology_queries);
            (Some(faces), edges, ref_sets, all_sets)
        } else {
            let ref_sets =
                collect_reference_edge_sets(&reference_faces, topology, topology_queries);
            let all_sets =
                collect_reference_edge_sets(&all_reference_faces, topology, topology_queries);
            let mut edges: Vec<i64> = ref_sets
                .iter()
                .chain(all_sets.iter())
                .flatten()
                .copied()
                .collect();
            edges.sort_unstable();
            edges.dedup();
            (None, edges, ref_sets, all_sets)
        };
    let contexts: Vec<_> = boundary_edges
        .iter()
        .copied()
        .map(|edge| edge_contexts.context(edge))
        .collect();
    let selectors = super::selection::recipe_selector_candidates(recipe_structure, &contexts);
    Ok((
        ReferenceEdgeSelection {
            all_reference_edge_sets,
            reference_edge_sets,
            boundary_edges,
            contexts,
            selectors,
        },
        resolved_faces,
    ))
}

fn bind_edge_operand_transition<'a>(
    operand: &mut cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    transition: &EdgeOperandTransition<'_, 'a>,
    shared_state: &super::state_index::StateIndex,
    (treatment_cache, topology_queries, transition_edge_sets): EdgeScratch<'a, '_>,
    face_boundaries: &mut FaceBoundaryArena,
) -> Result<EdgeReading, cadmpeg_core::CodecError> {
    let &EdgeOperandTransition {
        scope,
        history,
        state,
        previous,
        result_topology,
        topology,
    } = transition;
    let previous_state_id = previous.state_id;
    let Some(sets) = transition_edge_sets
        .entry(std::ptr::from_ref(state))
        .or_insert_with(|| {
            let changed_faces = face_changes_across_state_chain(history, state, previous_state_id)?;
            let EdgeChanges {
                deleted: chain_deleted_edges,
                updated: chain_updated_edges,
            } = edge_changes_across_state_chain(history, state, previous_state_id)?;
            let preceding_faces =
                cadmpeg_f3d_native::history_records::FamilySlots::new(&topology.faces);
            let inserted_faces = result_topology
                .faces
                .iter()
                .copied()
                .filter(|face| !preceding_faces.contains(*face))
                .collect::<Vec<_>>();
            let result_edges =
                cadmpeg_f3d_native::history_records::FamilySlots::new(&result_topology.edges);
            let deleted_edges = topology
                .edges
                .iter()
                .copied()
                .filter(|edge| !result_edges.contains(*edge) && chain_deleted_edges.contains(edge))
                .collect::<Vec<_>>();
            let updated_edges = topology
                .edges
                .iter()
                .copied()
                .filter(|edge| {
                    result_edges.contains(*edge)
                        && (chain_deleted_edges.contains(edge)
                            || chain_updated_edges.contains(edge))
                })
                .collect::<Vec<_>>();
            let mut transition_deleted = deleted_edges.clone();
            transition_deleted.sort_unstable();
            let mut changed_edges = FastSet::with_capacity_and_hasher(
                0,
                cadmpeg_ir::identity_hash::FastBuildHasher::default(),
            );
            if let Some(capacity) = deleted_edges.len().checked_add(updated_edges.len()) {
                changed_edges.reserve(capacity);
            }
            for edge in deleted_edges.iter().chain(&updated_edges) {
                changed_edges.insert(*edge);
            }
            Some(TransitionEdgeSets {
                changed_faces,
                inserted_faces,
                deleted_edges,
                transition_deleted,
                updated_edges,
                changed_edges,
            })
        })
        .as_ref()
    else {
        return Ok(EdgeReading::Plain);
    };
    let changed_faces = &sets.changed_faces;
    let inserted_faces = &sets.inserted_faces;
    let deleted_edges = &sets.deleted_edges;
    let updated_edges = &sets.updated_edges;
    let changed_edges = &sets.changed_edges;
    operand.recipe_state_id = Some(previous_state_id);
    operand.transition_deleted_edge_slots = sets.transition_deleted.clone();
    operand.result_candidate_faces =
        super::selection::faces_in_topology(&operand.candidate_faces, result_topology);
    operand.result_boundary_edge_slots = face_boundary_edges(
        &operand.result_candidate_faces,
        result_topology,
        topology_queries,
    );
    operand.preceding_candidate_faces =
        super::selection::faces_in_topology(&operand.candidate_faces, topology);
    operand.changed_candidate_faces = (operand.preceding_candidate_faces.iter().filter(|face| {
        stable_ref(face.as_str()).is_some_and(|slot| changed_faces.contains(&slot))
    }))
    .cloned()
    .collect::<Vec<_>>();
    operand.preceding_boundary_edge_slots = face_boundary_edges(
        &operand.preceding_candidate_faces,
        topology,
        topology_queries,
    );
    operand.changed_boundary_edge_slots = operand
        .preceding_boundary_edge_slots
        .iter()
        .copied()
        .filter(|edge| changed_edges.contains(edge))
        .collect::<Vec<_>>();
    operand.deleted_boundary_edge_slots = super::selection::boundary_edges_in_changes(
        &operand.preceding_boundary_edge_slots,
        deleted_edges,
    );
    operand.updated_boundary_edge_slots = super::selection::boundary_edges_in_changes(
        &operand.preceding_boundary_edge_slots,
        updated_edges,
    );
    operand.treatment_radius_candidates = treatment_radius_candidates(
        Some(&operand.result_candidate_faces),
        inserted_faces,
        result_topology,
        topology,
        deleted_edges,
        treatment_cache,
    );
    let edge_contexts = shared_state.edge_contexts();
    operand.changed_boundary_edge_contexts = operand
        .changed_boundary_edge_slots
        .iter()
        .map(|&edge| edge_contexts.context(edge))
        .collect::<Vec<_>>();
    if crate::design::design_feature_family(&scope.kind())
        == Some(crate::design::DesignFeatureFamily::CircularPattern)
    {
        operand.resolved_edge_slot = clause_edge(operand, topology, shared_state.face_recipes());
        operand.resolved_axis = operand
            .resolved_edge_slot
            .and_then(|edge| historical_edge_axis(edge, topology, edge_contexts))
            .and_then(|(origin, direction)| design_axis(origin, direction));
        return Ok(EdgeReading::Plain);
    }
    let mut reference_contexts = Vec::new();
    let mut common_reference_contexts = Vec::new();
    let mut union_boundaries = FaceBoundaryArena::default();
    let mut common_boundaries = FaceBoundaryArena::default();
    for (ordinal, lane) in
        cadmpeg_f3d_native::records::dimensions::reference_lanes(&operand.recipe_references)
            .into_iter()
            .enumerate()
    {
        let Ok(reference_ordinal) = u32::try_from(ordinal) else {
            continue;
        };
        for (names, contexts, boundaries) in [
            (
                super::recipe_index::NameReferences::Union,
                &mut reference_contexts,
                &mut union_boundaries,
            ),
            (
                super::recipe_index::NameReferences::Common,
                &mut common_reference_contexts,
                &mut common_boundaries,
            ),
        ] {
            contexts.push(edge_recipe_reference_context_by(
                reference_ordinal,
                (lane, names),
                EdgeBoundaryContext {
                    state,
                    topology: result_topology,
                    boundary_edges: &operand.result_boundary_edge_slots,
                },
                EdgeBoundaryContext {
                    state: previous,
                    topology,
                    boundary_edges: &operand.preceding_boundary_edge_slots,
                },
                shared_state,
                changed_edges,
                topology_queries,
                boundaries,
            ));
        }
    }
    let union_only_boundaries = face_boundaries.absorb(union_boundaries);
    operand.recipe_reference_contexts = reference_contexts;
    if scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::SurfacePatch
        && operand.surface_patch_recipe_structure.is_some()
    {
        operand.resolved_edge_slot = surface_patch_edge_operand_slot(
            operand.surface_patch_recipe_structure.as_ref(),
            &operand.recipe_references,
            topology,
            topology_queries,
        );
        return Ok(EdgeReading::Plain);
    }
    if matches!(
        crate::design::design_feature_family(&scope.kind()),
        Some(crate::design::DesignFeatureFamily::Sweep | crate::design::DesignFeatureFamily::Loft)
    ) || scope.kind()
        == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::PathPattern
    {
        return resolve_swept_edge_in_topology(
            operand,
            topology,
            topology_queries,
            edge_contexts,
            shared_state.face_recipes(),
        );
    }
    if crate::design::design_feature_family(&scope.kind())
        == Some(crate::design::DesignFeatureFamily::Pipe)
    {
        let own_edge = super::own_edge::own_edge(operand, topology, edge_contexts);
        if let Some(edge) =
            own_edge.or_else(|| path_clause_edge(operand, topology, shared_state.face_recipes()))
        {
            operand.resolved_edge_slot = Some(edge);
            return Ok(EdgeReading::Plain);
        }
    }
    if crate::design::design_feature_family(&scope.kind())
        == Some(crate::design::DesignFeatureFamily::Revolve)
    {
        let (reference_edge_sets, _) =
            prepare_reference_edge_selectors(operand, topology, topology_queries, edge_contexts)?;
        operand.resolved_edge_slot =
            crate::design::edge_resolve::resolved_edge_candidate_intersection(
                &operand.recipe_selectors,
                reference_edge_sets.iter().map(Vec::as_slice),
            )
            .or_else(|| {
                side_one_recipe_edge(
                    operand.recipe_structure.as_ref(),
                    &operand.recipe_reference_contexts,
                    &operand.recipe_selectors,
                    &operand.preceding_boundary_edge_slots,
                )
            });
        let resolved_axis = if let Some(edge) = operand.resolved_edge_slot {
            historical_edge_axis(edge, topology, edge_contexts)
                .and_then(|(origin, direction)| design_axis(origin, direction))
        } else {
            None
        };
        if let Some(axis) = resolved_axis {
            operand.resolved_axis = Some(axis);
        }
        return Ok(EdgeReading::Plain);
    }
    let changed_edge_contexts = topology
        .edges
        .iter()
        .copied()
        .filter(|edge| changed_edges.contains(edge))
        .map(|edge| edge_contexts.context(edge))
        .collect::<Vec<_>>();
    operand.recipe_selectors = super::selection::recipe_selector_candidates(
        operand.recipe_structure.as_ref(),
        &changed_edge_contexts,
    );
    if scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::SurfaceRuled
    {
        let edge = super::own_edge::own_edge(operand, topology, edge_contexts);
        if edge.is_some() {
            operand.resolved_edge_slot = edge;
            return Ok(EdgeReading::Plain);
        }
    }
    let is_treatment = matches!(
        crate::design::design_feature_family(&scope.kind()),
        Some(
            crate::design::DesignFeatureFamily::Fillet
                | crate::design::DesignFeatureFamily::Chamfer
        )
    );
    let clause_candidates = if is_treatment {
        operand.transition_deleted_edge_slots.clone()
    } else if matches!(
        crate::design::design_feature_family(&scope.kind()),
        Some(
            crate::design::DesignFeatureFamily::SheetMetalEdgeFlange
                | crate::design::DesignFeatureFamily::SheetMetalHem
        )
    ) {
        topology
            .edges
            .iter()
            .copied()
            .filter(|edge| changed_edges.contains(edge))
            .collect()
    } else {
        Vec::new()
    };
    if !clause_candidates.is_empty() && (is_treatment || operand.recipe_structure.is_some()) {
        let any_name = named_faces(operand);
        let [common, union] = [
            &common_reference_contexts,
            &operand.recipe_reference_contexts,
        ]
        .map(|contexts| {
            contexts
                .iter()
                .map(|context| face_slots(&context.preceding_faces))
                .collect::<Vec<_>>()
        });
        let readings = [common, union, any_name];
        let bound = readings.iter().enumerate().find_map(|(reading, lanes)| {
            let edges = clause_edge_slots(
                operand,
                lanes,
                &clause_candidates,
                shared_state.face_recipes(),
            );
            (!edges.is_empty()).then_some((reading, edges))
        });
        if let Some((reading, edges)) = bound.filter(|(_, edges)| is_treatment || edges.len() == 1)
        {
            if let [edge] = edges[..] {
                operand.resolved_edge_slot = Some(edge);
                if reading == 0 {
                    operand.recipe_reference_contexts = common_reference_contexts;
                    face_boundaries.remove(&union_only_boundaries);
                    face_boundaries.absorb(common_boundaries);
                }
            }
            let differing_names = operand.recipe_structure.is_none()
                && clause_edge_slots(
                    operand,
                    &agreed_face_lanes(operand),
                    &clause_candidates,
                    shared_state.face_recipes(),
                ) != edges;
            operand.clause_edge_slots = edges;
            return Ok(if differing_names {
                EdgeReading::DifferingNames
            } else {
                EdgeReading::Plain
            });
        }
        if is_treatment {
            let recipes = shared_state.face_recipes();
            let edge = readings.iter().find_map(|lanes| {
                let node = clause_node(operand, lanes)?;
                let edges = recipes.node_open_edges(&node, lanes, &clause_candidates);
                (!edges.is_empty()).then(|| recipes.edge_by_one_end(&node, lanes, &edges))
            });
            let record = operand.record_index();
            if let Some(edge) = edge
                .flatten()
                .filter(|&edge| tags_admit(edge, record, transition, shared_state.pick_tags()))
            {
                operand.resolved_edge_slot = Some(edge);
                return Ok(EdgeReading::OneEnd);
            }
        }
    }
    operand.resolved_edge_slot = is_treatment
        .then(|| {
            side_one_common_edge(
                operand.recipe_structure.as_ref(),
                &common_reference_contexts,
                &operand.preceding_boundary_edge_slots,
            )
        })
        .flatten()
        .filter(|edge| operand.transition_deleted_edge_slots.contains(edge));
    let mut side_one_union_disjoint = false;
    if operand.resolved_edge_slot.is_some() {
        operand.recipe_reference_contexts = common_reference_contexts;
        face_boundaries.remove(&union_only_boundaries);
        face_boundaries.absorb(common_boundaries);
    } else {
        operand.resolved_edge_slot = side_one_recipe_edge(
            operand.recipe_structure.as_ref(),
            &operand.recipe_reference_contexts,
            &operand.recipe_selectors,
            &operand.preceding_boundary_edge_slots,
        );
        if operand.resolved_edge_slot.is_some() {
            let has_mixed_selectors = operand.recipe_references.windows(2).any(|pair| {
                pair[1].operand_offset.is_some()
                    && pair[1].operand_offset == pair[0].operand_offset
                    && pair[1].selector_offset != pair[0].selector_offset
            });
            if has_mixed_selectors {
                if let Some(ordinals) = operand
                    .recipe_structure
                    .as_ref()
                    .and_then(|structure| structure.sides.first())
                    .and_then(cadmpeg_f3d_native::records::topology::edge_recipe::DesignTopologyRecipeSide::reference_ordinals)
                {
                    let lanes = cadmpeg_f3d_native::records::dimensions::reference_lanes(
                        &operand.recipe_references,
                    );
                    side_one_union_disjoint = ordinals.into_iter().any(|ordinal| {
                        lanes
                            .get(ordinal)
                            .is_some_and(|lane| super::recipe_index::lane_names_disjoint(lane))
                    });
                }
            }
        }
    }
    if operand.resolved_edge_slot.is_none()
        && operand.preceding_candidate_faces.is_empty()
        && is_treatment
    {
        let preceding_edges =
            cadmpeg_f3d_native::history_records::FamilySlots::new(&topology.edges);
        operand.resolved_edge_slot = operand.recipe_structure.as_ref().and_then(|structure| {
            super::reference_edge::primary_reference_common_edge(structure, |ordinal| {
                let context = DesignEdgeRecipeReferenceContext::at(
                    &operand.recipe_reference_contexts,
                    ordinal,
                )?;
                let [face] = context.preceding_faces.as_slice() else {
                    return None;
                };
                let face_slot = stable_ref(face.as_str())?;
                let [boundary_id] = context.preceding_face_boundary_ids.as_slice() else {
                    return None;
                };
                let boundary = face_boundaries.records.get(boundary_id)?;
                if boundary.face_slot != face_slot || boundary.loops.is_empty() {
                    return None;
                }
                let mut edges = Vec::new();
                for face_loop in &boundary.loops {
                    let before = edges.len();
                    for coedge in face_loop.boundary.coedges() {
                        if !preceding_edges.contains(coedge.edge_slot) {
                            return None;
                        }
                        edges.push(coedge.edge_slot);
                    }
                    if edges.len() == before {
                        return None;
                    }
                }
                Some((face_slot, edges))
            })
        });
    }
    if operand.resolved_edge_slot.is_none() && is_treatment {
        if let Some(edge) = super::reference_face::side_one_reference_face_edge(
            operand.recipe_structure.as_ref(),
            &operand.recipe_references,
            &operand.preceding_boundary_edge_slots,
            &operand.transition_deleted_edge_slots,
            topology,
            topology_queries,
        ) {
            operand.resolved_edge_slot = Some(edge.slot);
            return Ok(if edge.inferred {
                EdgeReading::Inferred
            } else {
                EdgeReading::Plain
            });
        }
        operand.resolved_edge_slot = super::reference_edge::fan_pair_common_edge(
            operand.recipe_structure.as_ref(),
            &operand.recipe_reference_contexts,
            &operand.transition_deleted_edge_slots,
        );
        if operand.resolved_edge_slot.is_some() {
            return Ok(EdgeReading::OneSideZeroBased);
        }
    }
    if scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::SurfaceExtend
    {
        if let Some(edge) = surface_extend_edge_slot(operand, topology, topology_queries) {
            if crate::design::edge_resolve::bind_two_clause_edge(operand, edge) {
                return Ok(EdgeReading::TwoClauseTail);
            }
        }
    }
    Ok(if side_one_union_disjoint {
        EdgeReading::SideOneDisjointNames
    } else {
        EdgeReading::Plain
    })
}

fn face_slots<'f>(faces: impl IntoIterator<Item = &'f cadmpeg_ir::ids::FaceId>) -> FastSet<i64> {
    faces
        .into_iter()
        .filter_map(|face| stable_ref(face.as_str()))
        .collect()
}

fn named_faces(
    operand: &cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
) -> Vec<FastSet<i64>> {
    cadmpeg_f3d_native::records::dimensions::reference_lanes(&operand.recipe_references)
        .into_iter()
        .map(|lane| {
            face_slots(
                lane.iter()
                    .flat_map(crate::design::face_resolve::effective_faces),
            )
        })
        .collect()
}

fn clause_edge(
    operand: &cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    topology: &AsmHistoricalTopology,
    face_recipes: &super::face_recipe::FaceRecipeIndex,
) -> Option<i64> {
    let lanes = named_faces(operand);
    match clause_edge_slots(operand, &lanes, &topology.edges.to_vec(), face_recipes)[..] {
        [edge] => Some(edge),
        _ => None,
    }
}

fn path_clause_edge(
    operand: &cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    topology: &AsmHistoricalTopology,
    face_recipes: &super::face_recipe::FaceRecipeIndex,
) -> Option<i64> {
    operand.recipe_structure.as_ref()?;
    clause_edge(operand, topology, face_recipes)
}

fn clause_edge_slots(
    operand: &cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    lanes: &[FastSet<i64>],
    candidates: &[i64],
    face_recipes: &super::face_recipe::FaceRecipeIndex,
) -> Vec<i64> {
    let Some(node) = clause_node(operand, lanes) else {
        return Vec::new();
    };
    face_recipes.node_edges(&node, lanes, candidates)
}

/// The two named faces and the endpoint clauses of an edge recipe, when `lanes`
/// hold a face for each of the two names.
fn clause_node(
    operand: &cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    lanes: &[FastSet<i64>],
) -> Option<cadmpeg_f3d_native::records::topology::face::DesignFaceRecipeStructure> {
    let [_, _, 2, root, _, other, _, ..] = *operand.recipe_program.as_slice() else {
        return None;
    };
    let (clause_count, clauses) = endpoint_clauses(operand)?;
    let names_faces = |ordinal: i32| {
        usize::try_from(ordinal)
            .ok()
            .and_then(|ordinal| lanes.get(ordinal))
            .is_some_and(|faces| !faces.is_empty())
    };
    (names_faces(root) && names_faces(other)).then(|| {
        cadmpeg_f3d_native::records::topology::face::DesignFaceRecipeStructure {
            root,
            prelude: [other, clause_count],
            sides: clauses.to_vec(),
            postlude_value: None,
        }
    })
}

fn endpoint_clauses(
    operand: &cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
) -> Option<(
    i32,
    &[cadmpeg_f3d_native::records::topology::edge_recipe::DesignTopologyRecipeSide],
)> {
    use crate::design::decode::operands::recipe_structure::names_faces_without_clauses;
    match &operand.recipe_structure {
        Some(structure) => Some((structure.root, structure.sides.as_slice())),
        None if names_faces_without_clauses(&operand.recipe_program) => Some((0, &[])),
        None => None,
    }
}

fn agreed_face_lanes(
    operand: &cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
) -> Vec<FastSet<i64>> {
    cadmpeg_f3d_native::records::dimensions::reference_lanes(&operand.recipe_references)
        .into_iter()
        .map(|lane| {
            lane.iter()
                .map(|reference| {
                    face_slots(crate::design::face_resolve::effective_faces(reference))
                })
                .filter(|faces| !faces.is_empty())
                .reduce(|agreed, faces| agreed.intersection(&faces).copied().collect())
                .unwrap_or_default()
        })
        .collect()
}

pub(crate) fn inferred_edge_selection_note(
    operand: &str,
    state: i64,
    edge: i64,
) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::HistoricalEdgeSelectionInferred.note(format!(
        "edge operand {operand} reads edge slot {edge} of history state {state} from the faces its recipe's first side names: they share only that edge. The edge bounds none of the recipe's candidate faces, so the reading assumes those candidates are incomplete."
    ))
}

fn side_one_disjoint_names_note(
    operand: &str,
    state: i64,
    edge: i64,
) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::HistoricalEdgeSelectionInferred.note(format!(
        "edge operand {operand} reads edge slot {edge} of history state {state} from the faces its recipe's first side names; the Design references of a named face join disjoint face sets, so the reading assumes the union of those sets."
    ))
}

fn differing_names_note(
    operand: &str,
    state: i64,
    edge: i64,
) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::HistoricalEdgeSelectionInferred.note(format!(
        "edge operand {operand} binds closed edge slot {edge} of history state {state} from the two faces its recipe names; the recipe stores no endpoint clause. The Design references of a named face join different faces, so the reading assumes a face that only some of them join."
    ))
}

pub(crate) fn one_side_zero_based_note(
    operand: &str,
    state: i64,
    edge: i64,
) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::HistoricalEdgeOneSideBaseAssumed.note(format!(
        "edge operand {operand} reads edge slot {edge} of history state {state} from a one-side recipe whose two values are taken as zero-based prefix-reference ordinals; the faces around the ends of the edge do not match the clause as the face fan of one closed edge."
    ))
}

fn one_end_note(operand: &str, state: i64, edge: i64) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::HistoricalEdgeSelectionInferred.note(format!(
        "edge operand {operand} reads edge slot {edge} of history state {state} from one endpoint clause of its recipe. The deleted edges between the two faces that the recipe names are mirror images at that end, and the clause runs against the face loops at this edge alone. No edge matches both clauses, so the reading assumes that the faces around the other end changed after the pick."
    ))
}

fn first_named_edge_note(
    operand: &str,
    state: i64,
    edge: i64,
) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::HistoricalEdgeFirstNameAssumed.note(format!(
        "edge operand {operand} reads edge slot {edge} of history state {state} from the names that its recipe gives the edge; its Design references and the adjacent edges that it names do not prove that this edge is the selected one."
    ))
}

pub(crate) fn two_clause_tail_note(
    operand: &str,
    state: i64,
    edge: i64,
    one_history: bool,
) -> cadmpeg_ir::report::loss::LossNote {
    let history = if one_history {
        " Several histories have a terminal state, and the reading assumes that the operand names the one history in which the tail selects an edge."
    } else {
        ""
    };
    crate::loss::F3dLossCode::HistoricalEdgeSelectionTwoClauseTailAssumed.note(format!(
        "edge operand {operand} reads edge slot {edge} of history state {state} from the two-clause tail of its recipe, with the assumption that the edge reference and the face reference that the two clauses share name the selected edge and its face.{history}"
    ))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum EdgeReading {
    WireReference,
    Plain,
    Inferred,
    FirstNamed,
    OneSideZeroBased,
    SideOneDisjointNames,
    DifferingNames,
    OneEnd,
    TwoClauseTail,
    TwoClauseTailOfOneHistory,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct SideOneEdge {
    pub(crate) slot: i64,
    pub(crate) inferred: bool,
}

pub(super) fn design_axis(
    origin: cadmpeg_ir::math::Point3,
    direction: cadmpeg_ir::math::Vector3,
) -> Option<cadmpeg_f3d_native::records::recipes::DesignAxis> {
    cadmpeg_f3d_native::records::recipes::DesignAxis::from_parts(
        cadmpeg_ir::scalar::FinitePoint3::new(origin)?,
        cadmpeg_ir::scalar::FiniteVector3::new(direction)?,
    )
}

pub(super) fn historical_edge_axis(
    edge: i64,
    topology: &AsmHistoricalTopology,
    edge_contexts: &EdgeContextIndex,
) -> Option<(cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3)> {
    if let Some(axis) = topology
        .edge_curves
        .iter()
        .find(|binding| binding.entity == edge)
        .and_then(|binding| binding.carrier)
        .and_then(|curve| topology.curve_axes.iter().find(|axis| axis.curve == curve))
    {
        return Some((axis.origin, axis.direction));
    }
    let mut support_surfaces = FastSet::default();
    for carrier in edge_contexts
        .context(edge)
        .incident_loops
        .into_iter()
        .filter_map(|context| surface_of_face(topology, context.face_slot))
    {
        support_surfaces.insert(carrier);
    }
    let mut axes = topology
        .surface_axes
        .iter()
        .filter(|axis| support_surfaces.contains(&axis.surface))
        .map(|axis| (axis.origin, axis.direction));
    let first = axes.next()?;
    let line = |(origin, direction)| Some((origin, UnitVector3::normalized(direction)?));
    let first_line = line(first);
    axes.all(|axis| {
        first_line
            .zip(line(axis))
            .is_some_and(|(first, axis)| same_axis_line(first, axis))
    })
    .then_some(first)
}

fn surface_extend_edge_slot<'a>(
    operand: &cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Option<i64> {
    let structure = operand.surface_patch_recipe_structure.as_ref()?;
    let references = &operand.recipe_references;
    if !crate::design::decode::dimension_frames::one_reference_per_operand(
        &operand.recipe_prefix_bytes,
        references,
    ) {
        return None;
    }
    let [first, second] = &structure.clauses;
    let face = crate::design::edge_resolve::surface_patch::common_reference(
        &first.face_reference_ordinals,
        &second.face_reference_ordinals,
    )?;
    let edge = crate::design::edge_resolve::surface_patch::common_reference(
        &first.edge_reference_ordinals,
        &second.edge_reference_ordinals,
    )?;
    let [named_edge, _, 1, named_face, ..] = operand.recipe_program[..] else {
        return None;
    };
    if u32::try_from(named_edge) != Ok(edge) || u32::try_from(named_face) != Ok(face) {
        return None;
    }
    let face = references.get(usize::try_from(face).ok()?)?;
    if face.candidate_faces.len() != 1 {
        return None;
    }
    surface_patch_edge_operand_slot(Some(structure), references, topology, topology_queries)
}

fn bind_terminal_surface_extend_edge<'a>(
    operand: &mut cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    terminal_topologies: &[(i64, &'a AsmHistoricalTopology)],
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Result<EdgeReading, cadmpeg_core::CodecError> {
    if crate::design::edge_resolve::resolved_edge_operand(operand).is_some() {
        return Ok(EdgeReading::Plain);
    }
    let mut matched = None;
    for (state_id, topology) in terminal_topologies {
        if let Some(edge) = surface_extend_edge_slot(operand, topology, topology_queries) {
            if matched.is_some() {
                return Ok(EdgeReading::Plain);
            }
            matched = Some((*state_id, *topology, edge));
        }
    }
    let Some((state_id, topology, edge)) = matched else {
        return Ok(EdgeReading::Plain);
    };
    if terminal_topologies
        .iter()
        .filter(|(other, _)| *other == state_id)
        .count()
        != 1
        || operand
            .recipe_state_id
            .is_some_and(|other| other != state_id)
    {
        return Ok(EdgeReading::Plain);
    }
    let mut bound = operand.clone();
    let mut edge_context_cache = FastMap::default();
    bind_active_edge_operand_candidates(
        &mut bound,
        &[(state_id, topology)],
        topology_queries,
        &mut edge_context_cache,
    )?;
    if crate::design::edge_resolve::resolved_edge_operand(&bound) == Some(edge) {
        bound.two_clause_edge_slot.0 = Some(edge);
    } else if !crate::design::edge_resolve::bind_two_clause_edge(&mut bound, edge) {
        return Ok(EdgeReading::Plain);
    }
    *operand = bound;
    Ok(if terminal_topologies.len() > 1 {
        EdgeReading::TwoClauseTailOfOneHistory
    } else {
        EdgeReading::TwoClauseTail
    })
}

pub(super) fn bind_active_edge_operand_for_scope<'a>(
    operand: &mut cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    terminal_topologies: &[(i64, &'a AsmHistoricalTopology)],
    topology_queries: &mut TopologyQueryCache<'a>,
    edge_context_cache: &mut FastMap<*const AsmHistoricalTopology, EdgeContextIndex>,
) -> Result<EdgeReading, cadmpeg_core::CodecError> {
    bind_active_edge_operand_candidates(
        operand,
        terminal_topologies,
        topology_queries,
        edge_context_cache,
    )?;
    if scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::SurfaceExtend
    {
        return bind_terminal_surface_extend_edge(operand, terminal_topologies, topology_queries);
    }
    if scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::SurfacePatch
        && operand.surface_patch_recipe_structure.is_some()
    {
        operand.recipe_state_id = None;
        operand.resolved_edge_slot = None;
        let mut matched = None;
        let mut ambiguous = false;
        for (state_id, topology) in terminal_topologies {
            if let Some(edge) = surface_patch_edge_operand_slot(
                operand.surface_patch_recipe_structure.as_ref(),
                &operand.recipe_references,
                topology,
                topology_queries,
            ) {
                if matched.is_some() {
                    ambiguous = true;
                    break;
                }
                matched = Some((*state_id, edge));
            }
        }
        if !ambiguous {
            if let Some((state_id, edge)) = matched {
                operand.recipe_state_id = Some(state_id);
                operand.resolved_edge_slot = Some(edge);
            }
        }
    }
    if crate::design::design_feature_family(&scope.kind())
        == Some(crate::design::DesignFeatureFamily::Revolve)
    {
        let topology = operand.recipe_state_id.and_then(|state_id| {
            terminal_topologies
                .iter()
                .find(|(candidate, _)| *candidate == state_id)
                .map(|(_, topology)| *topology)
        });
        let resolved_axis = if let Some((edge, topology)) = operand.resolved_edge_slot.zip(topology)
        {
            let edge_contexts = edge_context_cache
                .entry(std::ptr::from_ref(topology))
                .or_insert_with(|| EdgeContextIndex::new(topology));
            historical_edge_axis(edge, topology, edge_contexts)
                .and_then(|(origin, direction)| design_axis(origin, direction))
        } else {
            None
        };
        if let Some(axis) = resolved_axis {
            operand.resolved_axis = Some(axis);
        }
    }
    Ok(EdgeReading::Plain)
}

fn noted_active_reading(
    position: usize,
    operand: &cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    reading: EdgeReading,
) -> Option<(usize, EdgeReading, String, i64, i64)> {
    if reading == EdgeReading::Plain {
        return None;
    }
    Some((
        position,
        reading,
        operand.id.clone(),
        operand.recipe_state_id?,
        operand.two_clause_edge_slot.0?,
    ))
}

fn bind_loft_previous_edge_operand(
    operand: &mut cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    histories: &[AsmHistory],
    history_index: usize,
    previous_state_id: i64,
) -> Result<Option<(EdgeReading, i64)>, cadmpeg_core::CodecError> {
    let Some(history) = histories.get(history_index) else {
        return Ok(None);
    };
    let Some(prev_state) = history
        .states()
        .iter()
        .find(|state| state.state_id == previous_state_id)
    else {
        return Ok(None);
    };
    let held = cadmpeg_f3d_native::history_records::HeldTopologies::new(histories);
    let Some(topology) = held.topology(history, prev_state) else {
        return Ok(None);
    };
    let mut topology_queries = TopologyQueryCache::default();
    let edge_contexts = EdgeContextIndex::new(topology);
    let face_recipes = super::face_recipe::FaceRecipeIndex::new(topology);
    operand.recipe_state_id = Some(previous_state_id);
    if operand.preceding_candidate_faces.is_empty() && !operand.candidate_faces.is_empty() {
        operand.preceding_candidate_faces =
            super::selection::faces_in_topology(&operand.candidate_faces, topology);
        operand.preceding_boundary_edge_slots = face_boundary_edges(
            &operand.preceding_candidate_faces,
            topology,
            &mut topology_queries,
        );
    }
    let reading = resolve_swept_edge_in_topology(
        operand,
        topology,
        &mut topology_queries,
        &edge_contexts,
        &face_recipes,
    )?;
    Ok(operand.resolved_edge_slot.map(|edge| (reading, edge)))
}

fn resolve_swept_edge_in_topology<'a>(
    operand: &mut cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
    edge_contexts: &EdgeContextIndex,
    face_recipes: &super::face_recipe::FaceRecipeIndex,
) -> Result<EdgeReading, cadmpeg_core::CodecError> {
    let bound_by_clauses = path_clause_edge(operand, topology, face_recipes);
    let (reference_edge_sets, edge_contexts) =
        prepare_reference_edge_selectors(operand, topology, topology_queries, edge_contexts)?;
    let own_edges = super::own_edge::own_edges(operand, topology, edge_contexts);
    let own_edge = super::own_edge::named_edge(
        &own_edges,
        &operand.recipe_references,
        operand.recipe_structure.as_ref(),
        topology,
    );
    operand.resolved_edge_slot = own_edge
        .filter(|(_, reading)| *reading == EdgeReading::Plain)
        .map(|(edge, _)| edge)
        .or(bound_by_clauses)
        .or_else(|| {
            crate::design::edge_resolve::unique_incidence_edge_shared_by_reference_faces(
                &operand.recipe_selectors,
                reference_edge_sets.iter().map(Vec::as_slice),
            )
        })
        .or_else(|| {
            side_one_recipe_edge(
                operand.recipe_structure.as_ref(),
                &operand.recipe_reference_contexts,
                &operand.recipe_selectors,
                &operand.preceding_boundary_edge_slots,
            )
        });
    if operand.resolved_edge_slot.is_none() {
        let named = if own_edges.is_empty() {
            unique_open_boundary_recipe_edge(
                &operand.recipe_references,
                operand.recipe_structure.as_ref(),
                topology,
                edge_contexts,
            )
        } else {
            own_edge.filter(|_| {
                crate::design::edge_resolve::resolved_edge_operand(operand)
                    .is_none_or(|edge| !own_edges.contains(&edge))
            })
        };
        if let Some((edge, reading)) = named {
            operand.resolved_edge_slot = Some(edge);
            return Ok(reading);
        }
    }
    if operand.resolved_edge_slot.is_none() && operand.recipe_structure.is_none() {
        operand.resolved_edge_slot = named_wire_edge(&operand.recipe_references, topology);
        if operand.resolved_edge_slot.is_some() {
            return Ok(EdgeReading::WireReference);
        }
    }
    Ok(EdgeReading::Plain)
}

pub(super) fn unique_open_boundary_recipe_edge(
    references: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
    structure: Option<
        &cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure,
    >,
    topology: &AsmHistoricalTopology,
    edge_contexts: &super::selection::EdgeContextIndex,
) -> Option<(i64, EdgeReading)> {
    let structure = structure?;
    let first_side = structure.sides.first()?;
    if first_side.header_value != 1 && !first_side.scalars.contains(&1) {
        return None;
    }
    let (first, rest) = references.split_first()?;
    if !first.candidate_faces.is_empty() || rest.is_empty() {
        return None;
    }
    let mut corroborated_faces = FastSet::default();
    for reference in rest {
        for face in crate::design::face_resolve::effective_faces(reference) {
            if let Some(slot) = stable_ref(face.as_str()) {
                corroborated_faces.insert(slot);
            }
        }
    }
    if corroborated_faces.is_empty() {
        return None;
    }
    let free_edges =
        |reference: &cadmpeg_f3d_native::records::dimensions::DesignRecipeReference| {
            let mut edges = BTreeSet::new();
            for edge in &reference.candidate_edges {
                let slot = stable_ref(edge.as_str())?;
                if !topology.edges.contains(&slot) {
                    continue;
                }
                let context = edge_contexts.context(slot);
                let mut incident_faces = FastSet::default();
                for incident in &context.incident_loops {
                    incident_faces.insert(incident.face_slot);
                }
                if incident_faces.len() == 1
                    && incident_faces
                        .iter()
                        .all(|face| corroborated_faces.contains(face))
                {
                    edges.insert(slot);
                }
            }
            Some(edges)
        };
    let own = super::own_edge::first_operand(references);
    let named = own
        .iter()
        .filter(|reference| reference.design_reference >= 0)
        .filter_map(free_edges)
        .flatten()
        .collect::<BTreeSet<_>>();
    if named.is_empty() {
        let marked = own
            .iter()
            .filter_map(free_edges)
            .flatten()
            .collect::<BTreeSet<_>>();
        let edge = sole(marked.into_iter()).or_else(|| {
            let mut marks = own.iter().filter_map(free_edges);
            sole(marks.find(|edges| !edges.is_empty())?.into_iter())
        })?;
        return Some((edge, EdgeReading::FirstNamed));
    }
    super::own_edge::named_edge(&named, references, Some(structure), topology)
}

pub(super) fn surface_patch_edge_operand_slot<'a>(
    structure: Option<
        &cadmpeg_f3d_native::records::topology::edge_recipe::DesignSurfacePatchRecipeStructure,
    >,
    recipe_references: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Option<i64> {
    let structure = structure?;
    let [first, second] = &structure.clauses;
    let common_edge_reference = crate::design::edge_resolve::surface_patch::common_reference(
        &first.edge_reference_ordinals,
        &second.edge_reference_ordinals,
    )?;
    let common_face_reference = crate::design::edge_resolve::surface_patch::common_reference(
        &first.face_reference_ordinals,
        &second.face_reference_ordinals,
    )?;
    let edge_reference = usize::try_from(common_edge_reference)
        .ok()
        .and_then(|ordinal| recipe_references.get(ordinal))?;
    let face_reference = usize::try_from(common_face_reference)
        .ok()
        .and_then(|ordinal| recipe_references.get(ordinal))?;
    if edge_reference.candidate_edges.is_empty() {
        return None;
    }
    if face_reference.candidate_faces.is_empty()
        || face_reference
            .candidate_faces
            .iter()
            .collect::<FastSet<_>>()
            .len()
            != face_reference.candidate_faces.len()
    {
        return None;
    }
    let faces = super::selection::faces_in_topology(&face_reference.candidate_faces, topology);
    let face_boundary_edges =
        super::face_boundaries::complete_face_boundary_edges(&faces, topology, topology_queries)?;
    let mut candidates = edge_reference
        .candidate_edges
        .iter()
        .filter_map(|edge| stable_ref(edge.as_str()))
        .filter(|edge| face_boundary_edges.contains(edge))
        .collect::<Vec<_>>();
    candidates.sort_unstable_by(Ord::cmp);
    candidates.dedup();
    match candidates.as_slice() {
        [edge] => Some(*edge),
        _ => None,
    }
}

pub(super) fn operand_terminal_faces(
    lane: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
) -> Vec<cadmpeg_ir::ids::FaceId> {
    let mut faces = Vec::new();
    for reference in lane {
        let reference_faces = crate::design::face_resolve::effective_faces(reference);
        for face in reference_faces {
            if !faces.contains(face) {
                faces.push(face.clone());
            }
        }
    }
    faces
}

pub(super) fn bind_active_edge_operand_candidates<'a>(
    operand: &mut cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand,
    topologies: &[(i64, &'a AsmHistoricalTopology)],
    topology_queries: &mut TopologyQueryCache<'a>,
    edge_context_cache: &mut FastMap<*const AsmHistoricalTopology, EdgeContextIndex>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut unique = None;
    for (state_id, topology) in topologies {
        let reference_faces = terminal_edge_recipe_reference_faces(
            &operand.recipe_references,
            operand.local_topology_references.as_deref(),
        )?;
        let terminal_faces = terminal_edge_recipe_faces(&operand.candidate_faces, &reference_faces);
        let candidate_faces = super::selection::faces_in_topology(&terminal_faces, topology);
        if topologies.len() != 1 && candidate_faces.is_empty() {
            continue;
        }
        let edge_contexts = edge_context_cache
            .entry(std::ptr::from_ref(*topology))
            .or_insert_with(|| EdgeContextIndex::new(topology));
        let (sel, candidate_faces) = collect_reference_edge_selection(
            &operand.recipe_references,
            operand.local_topology_references.as_deref(),
            operand.recipe_structure.as_ref(),
            Some(&operand.candidate_faces),
            topology,
            topology_queries,
            edge_contexts,
        )?;
        let candidate_faces = candidate_faces.unwrap_or_default();
        let mut edge = crate::design::edge_resolve::resolved_edge_candidate_intersection(
            &sel.selectors,
            sel.reference_edge_sets.iter().map(Vec::as_slice),
        );
        let reference_primary = primary_side_shared_edge(
            operand.recipe_structure.as_ref(),
            |ordinal| sel.all_reference_edge_sets.get(ordinal),
            &sel.boundary_edges,
        );
        if edge.is_none() && reference_primary.is_none() {
            let lanes = cadmpeg_f3d_native::records::dimensions::reference_lanes(
                &operand.recipe_references,
            );
            edge = primary_side_shared_edge(
                operand.recipe_structure.as_ref(),
                |ordinal| {
                    let faces = operand_terminal_faces(lanes.get(ordinal)?);
                    let faces = super::selection::faces_in_topology(&faces, topology);
                    Some(face_boundary_edges(&faces, topology, topology_queries))
                },
                &sel.boundary_edges,
            );
        }
        if unique.is_some() {
            return Ok(());
        }
        unique = Some((*state_id, edge, candidate_faces, sel));
    }
    let Some((state_id, edge, candidate_faces, sel)) = unique else {
        return Ok(());
    };
    operand.terminal_candidate_faces = candidate_faces;
    operand.terminal_boundary_edge_slots = sel.boundary_edges;
    operand.terminal_boundary_edge_contexts = sel.contexts;
    operand.terminal_reference_edge_slots = sel.all_reference_edge_sets;
    operand.recipe_selectors = sel.selectors;
    operand.recipe_state_id = Some(state_id);
    operand.resolved_edge_slot = edge;
    Ok(())
}

fn named_wire_edge(
    references: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
    topology: &AsmHistoricalTopology,
) -> Option<i64> {
    if references
        .iter()
        .any(|reference| !reference.candidate_faces.is_empty())
    {
        return None;
    }
    let candidates = references
        .iter()
        .flat_map(|reference| &reference.candidate_edges)
        .map(|edge| stable_ref(edge.as_str()))
        .collect::<Option<FastSet<_>>>()?;
    let mut candidates = candidates.into_iter();
    let edge = candidates.next()?;
    if candidates.next().is_some() || !topology.edges.contains(&edge) {
        return None;
    }
    topology
        .shell_wire_edges
        .iter()
        .any(|row| topology.shells.contains(&row.owner_ref) && row.member_refs.contains(&edge))
        .then_some(edge)
}

fn bind_cross_history_pattern_direction_edges(
    operands: &mut [cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand],
    scope_index: &FastMap<
        (Option<&str>, u32),
        Option<&cadmpeg_f3d_native::records::feature::scope::DesignParameterScope>,
    >,
    histories: &[AsmHistory],
    scope_histories: &HistoryDraft,
) -> Result<(), cadmpeg_core::CodecError> {
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
    let eligible: Vec<usize> = operands
        .iter()
        .enumerate()
        .filter_map(|(idx, operand)| {
            if operand.resolved_edge_slot.is_some()
                || !operand.candidate_faces.is_empty()
                || operand.recipe_references.is_empty()
                || operand.recipe_structure.is_none()
                || operand.recipe_references.iter().any(|reference| {
                    !reference.candidate_faces.is_empty() || !reference.candidate_edges.is_empty()
                })
            {
                return None;
            }
            let stream = cadmpeg_f3d_native::ids::native_stream(&operand.id);
            let scope = scope_index
                .get(&(stream, operand.scope_record_index))
                .copied()
                .flatten()?;
            matches!(
                scope.kind(),
                DesignFeatureKind::RPattern | DesignFeatureKind::RectangularPattern
            )
            .then_some(idx)
        })
        .collect();
    if eligible.is_empty() || histories.is_empty() {
        return Ok(());
    }
    let held = cadmpeg_f3d_native::history_records::HeldTopologies::new(histories);
    let terminals: Vec<(&AsmHistory, i64, &str, &AsmHistoricalTopology)> = histories
        .iter()
        .filter_map(|history| {
            let source = super::brep_source::historical_brep_source(&history.id)?;
            let state = terminal_state(history)?;
            let topology = held.topology(history, state)?;
            Some((history, state.state_id, source, topology))
        })
        .collect();
    if terminals.is_empty() {
        return Ok(());
    }
    let mut topology_queries = TopologyQueryCache::default();
    let mut recipe_index_cache = FastMap::default();
    let mut edge_context_cache = FastMap::default();
    for idx in eligible {
        let operand = &mut operands[idx];
        let stream = cadmpeg_f3d_native::ids::native_stream(&operand.id);
        let Some(Some(scope)) = scope_index
            .get(&(stream, operand.scope_record_index))
            .copied()
        else {
            continue;
        };
        let own_history = scope_histories.of(&scope.id);
        let mut matches = terminals.iter().filter(|(history, _, _, topology)| {
            if own_history == Some(history.id.as_str()) {
                return false;
            }
            if !cadmpeg_f3d_native::ids::same_native_occurrence(&operand.id, &history.id) {
                return false;
            }
            let index = recipe_index_cache
                .entry(std::ptr::from_ref(*topology))
                .or_insert_with(|| RecipeTopologyIndex::new(topology));
            operand.recipe_references.iter().all(|reference| {
                index.has_matching_tag(
                    &reference.token,
                    (reference.token_integer, reference.discriminator),
                    reference.design_reference,
                )
            })
        });
        let (Some(&(_, state_id, source, topology)), None) = (matches.next(), matches.next())
        else {
            continue;
        };
        let recipe_topology = recipe_index_cache
            .entry(std::ptr::from_ref(topology))
            .or_insert_with(|| RecipeTopologyIndex::new(topology));
        let mut references = operand.recipe_references.clone();
        for reference in &mut references {
            bind_historical_recipe_reference_candidates(reference, recipe_topology)?;
        }
        let edge_contexts = edge_context_cache
            .entry(std::ptr::from_ref(topology))
            .or_insert_with(|| EdgeContextIndex::new(topology));
        let (sel, _) = collect_reference_edge_selection(
            &references,
            operand.local_topology_references.as_deref(),
            operand.recipe_structure.as_ref(),
            None,
            topology,
            &mut topology_queries,
            edge_contexts,
        )?;
        let resolved =
            crate::design::edge_resolve::unique_incidence_edge_shared_by_reference_faces(
                &sel.selectors,
                sel.reference_edge_sets.iter().map(Vec::as_slice),
            )
            .or_else(|| {
                primary_side_shared_edge(
                    operand.recipe_structure.as_ref(),
                    |ordinal| sel.all_reference_edge_sets.get(ordinal),
                    &sel.boundary_edges,
                )
            });
        if let Some(edge) = resolved {
            operand.recipe_references = references;
            operand.recipe_selectors = sel.selectors;
            operand.recipe_state_id = Some(state_id);
            operand.resolved_edge_slot = Some(edge);
            operand.resolved_edge_source = Some(source.to_owned());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::history::{delta_state, edge_operand, referencing_history_scope};
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCurveAxis, AsmHistoricalOptionalCarrierBinding, AsmHistoricalPickTags,
    };
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
    use cadmpeg_f3d_native::records::recipes::DesignAxis;
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
    use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;
    use cadmpeg_ir::math::{Point3, Vector3};

    /// The operand with record index 20, whose recipe gives edge 17 with the
    /// axis `axis`, after the tags of `picks` in a scope of `kind` with the
    /// members 20 and 30, and whether the tags change its reading. The edge 18
    /// is a line on the curve 28, and the edge 19 has no curve.
    fn select_by_tags(
        kind: DesignFeatureKind,
        axis: Option<DesignAxis>,
        picks: &[(i64, &[u32])],
    ) -> (DesignEdgeOperand, bool) {
        let scope = referencing_history_scope(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            kind,
            10,
            2,
            1,
            vec![20, 30],
        );
        let topology = AsmHistoricalTopology {
            edges: vec![17, 18, 19].into(),
            edge_curves: vec![AsmHistoricalOptionalCarrierBinding {
                entity: 18,
                carrier: Some(28),
            }]
            .into(),
            curve_axes: vec![AsmHistoricalCurveAxis {
                curve: 28,
                origin: Point3::new(4.0, 5.0, 0.0),
                direction: Vector3::new(0.0, 1.0, 0.0),
            }]
            .into(),
            pick_tags: picks
                .iter()
                .map(|&(entity_ref, picks)| AsmHistoricalPickTags {
                    entity_ref,
                    entity_kind: AsmHistoricalEntityKind::Edge,
                    picks: picks.to_vec(),
                })
                .collect(),
            ..AsmHistoricalTopology::default()
        };
        let history = AsmHistory::new("history".into(), 0, None, false, Vec::new());
        let [previous, state] = [1, 2].map(|id| delta_state(format!("state#{id}"), "history", id));
        let mut operand = edge_operand("f3d:Design/BulkStream.dat", 20);
        operand.resolved_edge_slot = Some(17);
        operand.resolved_axis = axis;
        let shared_state =
            crate::history::state_index::StateIndex::new(std::sync::Arc::new(topology));
        let topology = shared_state.topology();
        let changed = select_tagged_edge(
            &mut operand,
            &EdgeOperandTransition {
                scope: &scope,
                history: &history,
                state: &state,
                previous: &previous,
                result_topology: topology,
                topology,
            },
            &shared_state,
        );
        (operand, changed)
    }

    /// The edges that the tags of `picks` leave to the operand of a `Chamfer`.
    fn left_by_tags(picks: &[(i64, &[u32])]) -> Option<(Option<i64>, Vec<i64>)> {
        let (operand, changed) = select_by_tags(DesignFeatureKind::Chamfer, None, picks);
        changed.then_some((
            operand.resolution.resolved_edge_slot,
            operand.resolution.clause_edge_slots,
        ))
    }

    #[test]
    fn a_tagged_edge_replaces_the_axis_of_the_recipe_edge() {
        let axis = |origin, direction| design_axis(origin, direction).unwrap();
        let recipe = axis(Point3::new(1.0, 2.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        let line = axis(Point3::new(4.0, 5.0, 0.0), Vector3::new(0.0, 1.0, 0.0));
        for kind in [
            DesignFeatureKind::CircularPattern,
            DesignFeatureKind::Revolve,
        ] {
            let after = |picks: &[(i64, &[u32])]| {
                let (operand, _) = select_by_tags(kind.clone(), Some(recipe), picks);
                (operand.resolved_edge_slot, operand.resolved_axis)
            };
            assert_eq!(after(&[]), (Some(17), Some(recipe)));
            assert_eq!(after(&[(18, &[20])]), (Some(18), Some(line)));
            assert_eq!(after(&[(19, &[20])]), (Some(19), None));
            let several: &[(i64, &[u32])] = &[(17, &[20, 30]), (18, &[20]), (19, &[20])];
            assert_eq!(after(several), (None, None));
        }
    }

    #[test]
    fn several_tagged_edges_leave_the_edge_that_no_other_member_has() {
        let several =
            |other: &[u32], last: &[u32]| left_by_tags(&[(17, other), (18, &[20]), (19, last)]);
        assert_eq!(several(&[20], &[]), None);
        assert_eq!(several(&[20, 30], &[]), Some((Some(18), vec![18])));
        assert_eq!(several(&[20, 30], &[20]), Some((None, vec![18, 19])));
        // The pick 40 belongs to another feature, and the pick 30 has several
        // edges itself.
        assert_eq!(several(&[20, 40], &[]), None);
        assert_eq!(several(&[20, 30], &[30]), None);
    }

    #[test]
    fn side_one_disjoint_names_reports_dedicated_reading_and_note() {
        use cadmpeg_f3d_native::history_records::{AsmHistoricalCoedge, AsmHistoricalRelation};
        use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
        use cadmpeg_f3d_native::records::topology::edge_recipe::{
            DesignEdgeRecipeStructure, DesignTopologyRecipeSide,
        };
        use cadmpeg_ir::ids::FaceId;

        let scope = referencing_history_scope(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Fillet,
            10,
            2,
            1,
            vec![20],
        );
        let topology = AsmHistoricalTopology {
            faces: vec![1, 2].into(),
            edges: vec![17].into(),
            face_loops: vec![
                AsmHistoricalRelation {
                    owner_ref: 1,
                    member_refs: vec![10],
                },
                AsmHistoricalRelation {
                    owner_ref: 2,
                    member_refs: vec![20],
                },
            ]
            .into(),
            loop_coedges: vec![
                AsmHistoricalRelation {
                    owner_ref: 10,
                    member_refs: vec![100],
                },
                AsmHistoricalRelation {
                    owner_ref: 20,
                    member_refs: vec![200],
                },
            ]
            .into(),
            coedge_topology: vec![
                AsmHistoricalCoedge {
                    coedge: 100,
                    owner_loop: 10,
                    edge: 17,
                    next: 100,
                    previous: 100,
                    radial_next: 200,
                },
                AsmHistoricalCoedge {
                    coedge: 200,
                    owner_loop: 20,
                    edge: 17,
                    next: 200,
                    previous: 200,
                    radial_next: 100,
                },
            ]
            .into(),
            ..AsmHistoricalTopology::default()
        };
        let mut previous = delta_state("state#1".into(), "history", 1);
        previous.node_index = 1;
        let mut state = delta_state("state#2".into(), "history", 2);
        state.node_index = 0;
        let history = crate::test_support::history::history(
            "history".into(),
            0,
            None,
            false,
            vec![
                (state, Some(topology.clone()), Vec::new()),
                (previous, Some(topology.clone()), Vec::new()),
            ],
        );
        let mut operand = edge_operand("f3d:Design/BulkStream.dat", 20);
        operand.candidate_faces = vec![
            FaceId::mint("f3d:test:face#1").unwrap(),
            FaceId::mint("f3d:test:face#2").unwrap(),
        ];
        operand.recipe_structure = Some(DesignEdgeRecipeStructure {
            root: 0,
            sides: vec![DesignTopologyRecipeSide {
                header_value: 0,
                scalars: vec![1],
                payload_prefix: vec![0],
                entries: Vec::new(),
            }],
        });
        let recipe_ref = |selector_offset, face: &str| DesignRecipeReference {
            selector: 1,
            selector_offset,
            token: "F".into(),
            token_integer: 0,
            discriminator: 0,
            token_offset: selector_offset + 4,
            design_reference: 1,
            design_reference_offset: selector_offset + 8,
            candidate_faces: vec![FaceId::mint(face).unwrap()],
            candidate_edges: Vec::new(),
            alternate_selector_faces: Vec::new(),
            alternate_selector_edges: Vec::new(),
            operand_offset: Some(0),
        };
        operand.recipe_references = vec![
            recipe_ref(0, "f3d:test:face#1"),
            recipe_ref(16, "f3d:test:face#2"),
        ];
        let mut boundaries = FaceBoundaryArena::default();
        let shared_state =
            crate::history::state_index::StateIndex::new(std::sync::Arc::new(topology));
        let topology = shared_state.topology();
        let reading = bind_edge_operand_transition(
            &mut operand,
            &EdgeOperandTransition {
                scope: &scope,
                history: &history,
                state: &history.states()[0],
                previous: &history.states()[1],
                result_topology: topology,
                topology,
            },
            &shared_state,
            (
                &mut TreatmentCache::default(),
                &mut TopologyQueryCache::default(),
                &mut FastMap::default(),
            ),
            &mut boundaries,
        )
        .expect("transition binds");
        assert_eq!(reading, EdgeReading::SideOneDisjointNames);
        assert_eq!(operand.resolved_edge_slot, Some(17));
        let note = side_one_disjoint_names_note(&operand.id, 1, 17);
        assert!(note.message.contains("disjoint face sets"));
        assert!(!note
            .message
            .contains("bounds none of the recipe's candidate faces"));
    }
}
