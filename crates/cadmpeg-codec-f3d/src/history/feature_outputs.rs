// SPDX-License-Identifier: Apache-2.0
//! Feature output binding, history states, and sweep result modes.

use super::body_closures::{bodies_touching, changed_topology_family_refs, EntityBodyCache};
use super::face_resolution::historical_brep_source;
use super::historical_index::HistoricalBodyIndex;
use crate::design::stored_results::Producer;
use crate::history_records::fast_map::{FastMap, FastSet};
use crate::history_records::states::{
    bound_history_index, history_state_pair, scope_states, unique_history_state_pair,
    HistoryPlacement, PlacedState, PredecessorSource, PreviousState, ScopeStates, StateConflict,
};
use crate::history_records::AsmHistory;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::DesignStoredFlag;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload, DesignSweepScope};
use cadmpeg_ir::topology::BodyKind;
use std::collections::{BTreeSet, HashMap};

/// Whether a Combine transition deletes a solid body. None means its
/// history, transition, or deleted body topology cannot be read.
pub(crate) fn combine_deletes_solid(
    scope: &DesignParameterScope,
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Option<bool> {
    let state = super::face_selections::scope_selection_state(
        scope,
        scope_histories,
        histories,
        |_, _| false,
    )?;
    let history = &histories[state.history];
    let transition = history.states()[state.state].transition.as_ref()?;
    let deleted = &transition.topology.bodies.deleted;
    if deleted.is_empty() {
        return Some(false);
    }
    let before = history.topology(&history.states()[state.previous])?;
    if deleted.iter().any(|body| !before.bodies.contains(body)) {
        return None;
    }
    let bodies = HistoricalBodyIndex::new(&before);
    if deleted
        .iter()
        .any(|body| bodies.has_complete_solid_topology(*body) && bodies.is_solid(*body))
    {
        return Some(true);
    }
    deleted
        .iter()
        .all(|body| bodies.has_complete_solid_topology(*body))
        .then_some(false)
}

/// State the kind of the inserted bodies on each new-body `Loft` or `Sweep` of
/// `scopes` whose solid flag states no form. The histories must still hold the
/// region and shell rows that [`super::discard_projection_caches`] releases.
pub(crate) fn state_inserted_body_kinds(
    scopes: &mut [DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) {
    for scope in scopes {
        scope.inserted_body_kind = makes_bodies_of_unstated_form(scope)
            .then(|| inserted_body_kind(scope, histories, scope_histories))
            .flatten();
    }
}

/// Whether `scope` is a new-body `Loft` or `Sweep` whose solid flag states no
/// form.
fn makes_bodies_of_unstated_form(scope: &DesignParameterScope) -> bool {
    let (operation, solid) = match scope.payload() {
        DesignScopePayload::Loft(Some(loft)) => (loft.operation, loft.solid_flag),
        DesignScopePayload::Sweep(Some(DesignSweepScope {
            construction: Some(sweep),
            ..
        })) => (sweep.operation, sweep.solid_flag),
        _ => return false,
    };
    operation == DesignExtrudeOperation::NewBody && solid.and_then(DesignStoredFlag::set).is_none()
}

/// The one kind of all bodies with faces that the history transition of
/// `scope` inserts. `None` where it inserts none, where their kinds differ, or
/// where its history, transition, or inserted body topology cannot be read.
fn inserted_body_kind(
    scope: &DesignParameterScope,
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Option<BodyKind> {
    let state = super::face_selections::extrude_selection_state(scope, scope_histories, histories)?;
    let history = &histories[state.history];
    let before = history.topology(&history.states()[state.previous])?;
    let after = history.topology(&history.states()[state.state])?;
    let bodies = HistoricalBodyIndex::new(&after);
    let mut kinds = after
        .bodies
        .iter()
        .filter(|body| !before.bodies.contains(body) && !bodies.is_faceless(**body))
        .map(|body| {
            bodies.has_complete_solid_topology(*body).then(|| {
                if bodies.is_solid(*body) {
                    BodyKind::Solid
                } else {
                    BodyKind::Sheet
                }
            })
        });
    let kind = kinds.next()??;
    kinds.all(|other| other == Some(kind)).then_some(kind)
}

/// The output bindings that the source histories state for timeline scopes.
pub(crate) struct SourceOutputs {
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) placements: Vec<Option<PlacedState>>,
    pub(crate) intervals: Vec<Vec<PlacedState>>,
    pub(crate) bodies: HashMap<String, Vec<cadmpeg_ir::ids::BodyId>>,
    /// The scopes that make or change bodies of which none is active.
    pub(crate) inactive: BTreeSet<String>,
}

/// The bodies that each producer makes or changes and the state that places
/// it, as the source histories state them.
pub(crate) fn bind_source_outputs(
    producers: &[Producer<'_>],
    histories: &mut [AsmHistory],
    active_bodies: &[cadmpeg_ir::topology::Body],
    scope_histories: &HashMap<String, String>,
    primary_brep: Option<&str>,
    body_keys: &[cadmpeg_asm::brep::records::BodyNativeKey],
) -> Result<SourceOutputs, cadmpeg_core::CodecError> {
    let placements = feature_placements(producers, histories, scope_histories);
    let feature_sources = producers
        .iter()
        .zip(&placements)
        .map(|(producer, placement)| {
            let placement = (*placement)?;
            let PreviousState::Linked(previous_state_id, origin) = placement.from.previous else {
                return None;
            };
            let state_id = placement.state_id;
            let interval_history = placement.interval_history(origin);
            let (history, _, _) = match interval_history {
                HistoryPlacement::Unresolved => {
                    unique_history_state_pair(histories, state_id, previous_state_id).or_else(
                        || {
                            super::output_blob::output_blob_history_pair(
                                producer.results.as_deref()?,
                                state_id,
                                previous_state_id,
                                histories,
                            )
                        },
                    )
                }
                history => history_state_pair(
                    &histories[history.index()?],
                    state_id,
                    previous_state_id,
                    false,
                ),
            }?;
            if placement.from.state_id != state_id
                && history_state_pair(
                    history,
                    placement.from.state_id,
                    previous_state_id,
                    !matches!(origin, PredecessorSource::Stored),
                )
                .is_none()
            {
                return None;
            }
            histories
                .iter()
                .position(|candidate| std::ptr::eq(candidate, history))
        })
        .collect::<Vec<_>>();
    let output_chains = placements
        .iter()
        .zip(&feature_sources)
        .map(|(placement, source)| {
            let placement = (*placement)?;
            let PreviousState::Linked(previous, _) = placement.from.previous else {
                return None;
            };
            let chain = super::output_chain::OutputChain::resolve(
                histories,
                placement.state_id,
                previous,
                Some(histories[(*source)?].id.as_str()),
            )?;
            (chain.states.contains(&placement.from.state_id)).then_some(chain)
        })
        .collect::<Vec<_>>();
    let mut by_history = FastMap::<_, FastSet<_>>::default();
    for (history, state) in feature_sources
        .iter()
        .zip(&placements)
        .filter_map(|(source, placement)| Some(((*source)?, (*placement)?.state_id)))
        .chain(output_chains.iter().flatten().flat_map(|chain| {
            chain
                .states
                .iter()
                .map(move |&state| (chain.history, state))
        }))
    {
        by_history.entry(history).or_default().insert(state);
    }
    let mut active = histories
        .iter_mut()
        .enumerate()
        .filter_map(|(index, history)| {
            Some((
                index,
                std::sync::Mutex::new(history),
                by_history.get(&index)?,
            ))
        })
        .collect::<Vec<_>>();
    active.sort_by_key(|(index, history, _)| {
        let len = history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .states()
            .len();
        (std::cmp::Reverse(len), *index)
    });
    let workers = cadmpeg_core::parallelism();
    let active_len = active.len();
    let state_outputs = crate::scoped::ordered(active_len, |i| {
        let (history_index, history, output_states) = &active[i];
        let history_index = *history_index;
        let mut history = history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut state_outputs = HashMap::<(usize, i64), Option<Vec<i64>>>::new();
        let by_node = history
            .states()
            .iter()
            .enumerate()
            .map(|(index, state)| (state.node_index, index))
            .collect::<HashMap<_, _>>();
        if by_node.len() != history.states().len() {
            return state_outputs;
        }
        let order = history
            .states_oldest_first()
            .unwrap_or_else(|| (0..history.states().len()).collect());
        if order.len() >= 64 && workers > 1 && active_len < workers {
            let chunk_count = workers.min(8).min(order.len() / 16).max(1);
            let chunk_len = order.len().div_ceil(chunk_count);
            let history_ref: &AsmHistory = &history;
            let last_rank = order.len() - 1;
            let spacing =
                crate::history_records::chain::checkpoint_spacing(history_ref.states().len());
            let needs_warm = !history_ref.has_checkpoints_through(last_rank);
            let ready = (
                std::sync::Mutex::new(if needs_warm { None } else { Some(usize::MAX) }),
                std::sync::Condvar::new(),
            );
            let chunks = crate::scoped::scope(|scope| {
                let producer = needs_warm.then(|| {
                    scope.spawn(|| {
                        history_ref.warm_checkpoints_streaming(last_rank, |bucket| {
                            let (lock, cvar) = &ready;
                            let mut cur = lock
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            *cur = Some(cur.map_or(bucket, |prev| prev.max(bucket)));
                            cvar.notify_all();
                        });
                    })
                });
                let results = crate::scoped::ordered(chunk_count, |chunk_idx| {
                    let start = chunk_idx * chunk_len;
                    let end = ((chunk_idx + 1) * chunk_len).min(order.len());
                    let mut local_outputs = Vec::<(i64, Vec<i64>)>::new();
                    if start >= end {
                        return local_outputs;
                    }
                    let needed = start / spacing.max(1);
                    if needed > 0 {
                        let (lock, cvar) = &ready;
                        let mut cur = lock
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        while cur.is_none_or(|b| b < needed) {
                            cur = cvar
                                .wait(cur)
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                        }
                    }
                    let mut curr_topo: Option<(
                        usize,
                        crate::history_records::AsmHistoricalTopology,
                    )> = None;
                    let mut body_cache: Option<(usize, EntityBodyCache)> = None;
                    let mut walked_deletions: Option<(usize, Option<Vec<i64>>)> = None;
                    for position in start..end {
                        let index = order[position];
                        let state = &history_ref.states()[index];
                        let is_output = output_states.contains(&state.state_id);
                        let next_is_output = order.get(position + 1).is_some_and(|&next| {
                            output_states.contains(&history_ref.states()[next].state_id)
                        });
                        let walked = walked_deletions.take();
                        if !is_output && !next_is_output {
                            if let (Some((cached_idx, ref mut topo)), Some(transition)) =
                                (&mut curr_topo, state.transition.as_ref())
                            {
                                let previous = match state.next_ref {
                                    Some(node) => by_node.get(&node).copied(),
                                    None => None,
                                };
                                if previous == Some(*cached_idx)
                                    && transition.previous_state_id
                                        == previous.map(|p| history_ref.states()[p].state_id)
                                    && transition.apply_topology_without_envelopes(topo).is_ok()
                                {
                                    *cached_idx = index;
                                    match &mut body_cache {
                                        Some((cached, cache)) if Some(*cached) == previous => {
                                            cache.advance(transition, topo);
                                            *cached = index;
                                        }
                                        _ => body_cache = None,
                                    }
                                    continue;
                                }
                            }
                            curr_topo = None;
                            body_cache = None;
                            continue;
                        }
                        let deleted_bodies = match state.next_ref.map(|node| by_node.get(&node)) {
                            Some(Some(&previous)) if is_output => {
                                match walked.filter(|(walked, _)| *walked == previous) {
                                    Some((_, bodies)) => bodies,
                                    None => state.transition.as_ref().and_then(|transition| {
                                        let deleted_refs = changed_topology_family_refs(
                                            &transition.topology,
                                            true,
                                        );
                                        body_cache
                                            .as_ref()
                                            .filter(|(cached, _)| *cached == previous)
                                            .and_then(|(_, cache)| {
                                                cache.bodies_touching(&[&deleted_refs])
                                            })
                                            .or_else(|| {
                                                curr_topo
                                                    .as_ref()
                                                    .filter(|(c, _)| *c == previous)
                                                    .and_then(|(_, t)| {
                                                        bodies_touching(t, &[&deleted_refs])
                                                    })
                                            })
                                            .or_else(|| {
                                                bodies_touching(
                                                    &*history_ref.topology(
                                                        &history_ref.states()[previous],
                                                    )?,
                                                    &[&deleted_refs],
                                                )
                                            })
                                            .and_then(|touched| touched.into_iter().next())
                                    }),
                                }
                            }
                            _ => None,
                        };
                        let mut next_deletions = None;
                        let outputs = (|| {
                            let previous = match state.next_ref {
                                Some(node) => Some(*by_node.get(&node)?),
                                None => None,
                            };
                            let transition = state.transition.as_ref()?;
                            if transition.previous_state_id
                                != previous.map(|p| history_ref.states()[p].state_id)
                            {
                                return None;
                            }
                            let advanced = match &mut curr_topo {
                                Some((cached_idx, ref mut topo))
                                    if previous == Some(*cached_idx) =>
                                {
                                    if transition.apply_topology_without_envelopes(topo).is_ok() {
                                        *cached_idx = index;
                                        true
                                    } else {
                                        false
                                    }
                                }
                                _ => false,
                            };
                            if !advanced {
                                let arc = history_ref.topology(state)?;
                                curr_topo = Some((index, (*arc).clone()));
                            }
                            let (_, ref topology) = curr_topo.as_ref()?;
                            if history_ref.topology_scope
                                == crate::history_records::AsmTopologyScope::Retained
                                && !topology.has_retained_rows()
                            {
                                return None;
                            }
                            match &mut body_cache {
                                Some((cached, cache)) if Some(*cached) == previous => {
                                    cache.advance(transition, topology);
                                    *cached = index;
                                }
                                _ => {
                                    body_cache =
                                        Some((index, EntityBodyCache::from_topology(topology)));
                                }
                            }
                            if !is_output {
                                return None;
                            }
                            let successor_deleted = order
                                .get(position + 1)
                                .map(|&next| &history_ref.states()[next])
                                .filter(|next| {
                                    next.next_ref.and_then(|node| by_node.get(&node).copied())
                                        == Some(index)
                                })
                                .and_then(|next| next.transition.as_ref())
                                .map(|next| changed_topology_family_refs(&next.topology, true))
                                .unwrap_or_default();
                            let changed_refs =
                                changed_topology_family_refs(&transition.topology, false);
                            let Some([mut affected, successor_bodies]) = body_cache
                                .as_ref()
                                .and_then(|(_, cache)| {
                                    cache.bodies_touching(&[&changed_refs, &successor_deleted])
                                })
                                .or_else(|| {
                                    bodies_touching(topology, &[&changed_refs, &successor_deleted])
                                })
                                .and_then(|touched| <[_; 2]>::try_from(touched).ok())
                            else {
                                next_deletions = Some((index, None));
                                return None;
                            };
                            next_deletions = Some((index, Some(successor_bodies)));
                            if previous.is_some() {
                                affected.extend(deleted_bodies?);
                                affected.sort_unstable();
                                affected.dedup();
                            }
                            Some((state.state_id, affected))
                        })();
                        walked_deletions = next_deletions;
                        if let Some(pair) = outputs {
                            local_outputs.push(pair);
                        }
                    }
                    local_outputs
                });
                if let Some(handle) = producer {
                    drop(handle.join());
                }
                results
            });
            for (state_id, outputs) in chunks.into_iter().flatten() {
                state_outputs
                    .entry((history_index, state_id))
                    .and_modify(|slot| *slot = None)
                    .or_insert_with(|| Some(outputs));
            }
            return state_outputs;
        }
        let keep_materialized =
            history.states().len() <= crate::history_records::archive::KEEP_MATERIALIZED_MAX_STATES;
        let mut walked_deletions: Option<(usize, Option<Vec<i64>>)> = None;
        let mut body_cache: Option<(usize, EntityBodyCache)> = None;
        for (position, &index) in order.iter().enumerate() {
            let state = &history.states()[index];
            let walked = walked_deletions.take();
            let deleted_bodies = match state.next_ref.map(|node| by_node.get(&node)) {
                Some(Some(&previous)) if output_states.contains(&state.state_id) => {
                    match walked.filter(|(walked, _)| *walked == previous) {
                        Some((_, bodies)) => bodies,
                        None => state.transition.as_ref().and_then(|transition| {
                            let deleted_refs =
                                changed_topology_family_refs(&transition.topology, true);
                            body_cache
                                .as_ref()
                                .filter(|(cached, _)| *cached == previous)
                                .and_then(|(_, cache)| cache.bodies_touching(&[&deleted_refs]))
                                .or_else(|| {
                                    bodies_touching(
                                        &*history.topology(&history.states()[previous])?,
                                        &[&deleted_refs],
                                    )
                                })
                                .and_then(|touched| touched.into_iter().next())
                        }),
                    }
                }
                _ => None,
            };
            history.advance_topology(index);
            let mut next_deletions = None;
            let outputs = (|| {
                let state = &history.states()[index];
                let previous = match state.next_ref {
                    Some(node) => Some(*by_node.get(&node)?),
                    None => None,
                };
                let transition = state.transition.as_ref()?;
                if transition.previous_state_id
                    != previous.map(|index| history.states()[index].state_id)
                {
                    return None;
                }
                let topology = history.topology(state)?;
                match &mut body_cache {
                    Some((cached, cache)) if Some(*cached) == previous => {
                        cache.advance(transition, &topology);
                        *cached = index;
                    }
                    _ => {
                        body_cache = Some((index, EntityBodyCache::from_topology(&topology)));
                    }
                }
                if !output_states.contains(&state.state_id) {
                    return None;
                }
                let successor_deleted = order
                    .get(position + 1)
                    .map(|&next| &history.states()[next])
                    .filter(|next| {
                        next.next_ref.and_then(|node| by_node.get(&node).copied()) == Some(index)
                    })
                    .and_then(|next| next.transition.as_ref())
                    .map(|next| changed_topology_family_refs(&next.topology, true))
                    .unwrap_or_default();
                let changed_refs = changed_topology_family_refs(&transition.topology, false);
                let Some([mut affected, successor_bodies]) = body_cache
                    .as_ref()
                    .and_then(|(_, cache)| {
                        cache.bodies_touching(&[&changed_refs, &successor_deleted])
                    })
                    .or_else(|| bodies_touching(&topology, &[&changed_refs, &successor_deleted]))
                    .and_then(|touched| <[_; 2]>::try_from(touched).ok())
                else {
                    next_deletions = Some((index, None));
                    return None;
                };
                next_deletions = Some((index, Some(successor_bodies)));
                if previous.is_some() {
                    affected.extend(deleted_bodies?);
                    affected.sort_unstable();
                    affected.dedup();
                }
                Some((state.state_id, affected))
            })();
            walked_deletions = next_deletions;
            if !keep_materialized {
                history.retain_topology_and_checkpoints(index, position);
            }
            let Some((state_id, outputs)) = outputs else {
                continue;
            };
            state_outputs
                .entry((history_index, state_id))
                .and_modify(|outputs| *outputs = None)
                .or_insert_with(|| Some(outputs));
        }
        state_outputs
    })
    .into_iter()
    .flatten()
    .collect::<HashMap<_, _>>();
    let stored_active = super::stored_bodies::ActiveBodies::new(active_bodies, primary_brep);
    let mut losses = Vec::new();
    let mut bodies = HashMap::new();
    let mut inactive = BTreeSet::new();
    for (index, producer) in producers.iter().enumerate() {
        let chain = output_chains[index]
            .as_ref()
            .and_then(|chain| Some((chain.history, chain.outputs(&state_outputs)?)));
        let bound = if let Some(bindings) = &producer.history_bindings {
            let resolved = bindings
                .iter()
                .map(|binding| {
                    if let Some(body) = &binding.body {
                        return Some(body.clone());
                    }
                    if !binding.history_only {
                        return None;
                    }
                    let selected = crate::brep::resolve_map_selector(
                        body_keys.iter().filter(|key| {
                            crate::ids::same_native_occurrence(
                                key.source_namespace.as_str(),
                                binding.id(),
                            ) && key.source_brep.as_deref() == Some(binding.blob_name())
                        }),
                        binding.asm_body_key,
                        binding.selector_ordinal,
                    )
                    .ok()??;
                    let slot = super::body_closures::stable_ref(selected.as_str())?;
                    let source = binding.blob_name().strip_prefix("BREP.")?;
                    let bodies = stored_active.resolve(&[slot], Some(source))?;
                    bodies
                        .as_slice()
                        .first()
                        .filter(|body| *body == selected)
                        .cloned()
                })
                .collect::<Option<Vec<_>>>()
                .and_then(|bodies| cadmpeg_ir::members::DistinctMembers::try_from(bodies).ok());
            if let Some(bodies) = resolved {
                Some(ProducerOutputs {
                    bodies,
                    inactive: false,
                })
            } else {
                losses.push(crate::loss::F3dLossCode::FeatureOutputBodyUnbound.note(format!(
                    "{} has a Base Feature body binding without a unique active body in its BREP namespace.", producer.id
                )));
                None
            }
        } else {
            match placements[index] {
                Some(placement) if !holds_snapshot(producer) => producer_outputs(
                    producer,
                    placement,
                    (feature_sources[index].is_some(), chain),
                    &state_outputs,
                    (&*histories, &stored_active),
                    &mut losses,
                )?,
                _ => None,
            }
        };
        if let Some(bound) = bound {
            if bound.inactive {
                inactive.insert(producer.scope.id.clone());
            }
            bodies.insert(producer.scope.id.clone(), bound.bodies.as_slice().to_vec());
        }
    }
    let intervals = output_chains
        .iter()
        .map(|chain| {
            chain
                .as_ref()
                .filter(|chain| chain.outputs(&state_outputs).is_some())
                .map(|chain| {
                    chain
                        .states
                        .iter()
                        .map(|&state_id| PlacedState {
                            history: chain.history,
                            state_id,
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect();
    let placements = placements
        .iter()
        .zip(&feature_sources)
        .map(|(placement, source)| {
            let placement = (*placement)?;
            let history = match placement.history {
                HistoryPlacement::Unresolved => (*source)?,
                history => history.index()?,
            };
            Some(PlacedState {
                history,
                state_id: placement.state_id,
            })
        })
        .collect();
    Ok(SourceOutputs {
        losses,
        placements,
        intervals,
        bodies,
        inactive,
    })
}

/// Whether a stored snapshot of the body history states the result.
fn holds_snapshot(producer: &Producer<'_>) -> bool {
    let source = producer.scope.derived_base_source.as_ref();
    source.is_some_and(|source| source.snapshot.is_some())
}

/// The bodies that a producer makes or changes.
struct ProducerOutputs {
    bodies: cadmpeg_ir::members::DistinctMembers<cadmpeg_ir::ids::BodyId>,
    /// Whether the producer makes or changes bodies of which none is active.
    inactive: bool,
}

/// The outputs of `producer` in the history and states of `chain`, where its
/// records do not state its results. `held` is whether a history holds its
/// state interval.
fn producer_outputs(
    producer: &Producer<'_>,
    placement: FeaturePlacement<'_>,
    (held, chain): (bool, Option<(usize, Vec<i64>)>),
    state_outputs: &HashMap<(usize, i64), Option<Vec<i64>>>,
    (histories, active): (&[AsmHistory], &super::stored_bodies::ActiveBodies<'_>),
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<ProducerOutputs>, cadmpeg_core::CodecError> {
    let state_id = placement.state_id;
    if producer.results.is_some() {
        return Ok(None);
    }
    let PreviousState::Linked(previous_state_id, _) = placement.from.previous else {
        if let Some(reason) = unlinked_reason(placement.from.previous) {
            losses.push(
                crate::loss::F3dLossCode::FeatureOutputStateChainUnbound.note(format!(
                    "{} has state {} of scope {} in the body history, and {reason}.",
                    producer.id, placement.from.state_id, placement.scope
                )),
            );
        }
        return Ok(None);
    };
    if held && state_id == previous_state_id {
        return Ok(None);
    }
    let Some((history, mut slots)) = chain else {
        losses.push(crate::loss::F3dLossCode::FeatureOutputStateChainUnbound.note(format!(
            "{} has no complete unique output transition chain from state {previous_state_id} to state {state_id}.",
            producer.id
        )));
        return Ok(None);
    };
    if let Some(group) = &producer.group {
        slots = crate::records::feature::derived_base::derived_base_output_order(
            group,
            history,
            state_outputs,
            slots,
        );
    }
    let source = historical_brep_source(&histories[history].id);
    let mut resolved = Vec::new();
    let mut saved_edges = 0;
    for slot in &slots {
        if let Some(body) = active.resolve(&[*slot], source) {
            resolved.extend(body.iter().cloned());
        } else if active.is_saved_edge(*slot, source) {
            saved_edges += 1;
        }
    }
    let bound = resolved.len() + saved_edges;
    if bound != slots.len() {
        losses.push(
            crate::loss::F3dLossCode::FeatureOutputBodyUnbound.note(format!(
            "{} has {} affected body slot(s) without a unique active body in its BREP namespace.",
            producer.id,
            slots.len() - bound
        )),
        );
    }
    Ok(Some(ProducerOutputs {
        inactive: bound == 0 && !slots.is_empty(),
        bodies: cadmpeg_ir::members::DistinctMembers::try_from(resolved)
            .map_err(cadmpeg_core::CodecError::from)?,
    }))
}

/// Where a feature's scopes place it in the body history.
#[derive(Clone, Copy)]
struct FeaturePlacement<'a> {
    state_id: i64,
    scope: &'a str,
    from: ScopeStates,
    history: HistoryPlacement,
}

impl FeaturePlacement<'_> {
    fn interval_history(self, origin: PredecessorSource) -> HistoryPlacement {
        match (self.from.history, self.history, origin) {
            (HistoryPlacement::Bound(_), _, PredecessorSource::OtherHolders(_)) => {
                HistoryPlacement::Bound(None)
            }
            (_, HistoryPlacement::Unresolved, PredecessorSource::OtherHolders(Some(index))) => {
                HistoryPlacement::Inferred(index)
            }
            (
                _,
                HistoryPlacement::Bound(Some(bound)),
                PredecessorSource::OtherHolders(Some(index)),
            ) if bound != index => HistoryPlacement::Bound(None),
            (_, history, _) => history,
        }
    }
}

/// The history state a producer's scope produces and the states of the scope
/// whose previous state it follows. A derived base group produces the state
/// of its last scope from the previous state of its first.
fn feature_placements<'a>(
    producers: &[Producer<'a>],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Vec<Option<FeaturePlacement<'a>>> {
    let mut states_by_scope = HashMap::new();
    producers
        .iter()
        .map(|producer| {
            let (first, last) = match &producer.group {
                Some(group) => (*group.first()?, *group.last()?),
                None => (producer.scope, producer.scope),
            };
            let state_id = last.history_state_id()?;
            let from = (*states_by_scope
                .entry(first.id.as_str())
                .or_insert_with(|| scope_states(first, scope_histories, histories)))?;
            let history = match scope_histories
                .get(&last.id)
                .filter(|_| first.id != last.id)
            {
                Some(bound) => {
                    let index = bound_history_index(histories, bound);
                    if from
                        .history
                        .index()
                        .is_some_and(|first| Some(first) != index)
                        || matches!(from.history, HistoryPlacement::Bound(None))
                    {
                        HistoryPlacement::Bound(None)
                    } else {
                        HistoryPlacement::Bound(index)
                    }
                }
                None => from.history,
            };
            Some(FeaturePlacement {
                state_id,
                scope: &first.id,
                from,
                history,
            })
        })
        .collect()
}

/// Why the histories give a held scope state no previous state.
fn unlinked_reason(previous: PreviousState) -> Option<String> {
    match previous {
        PreviousState::Linked(..) | PreviousState::Unheld => None,
        PreviousState::Unnamed => {
            Some("no history that holds it links it to a previous state".into())
        }
        PreviousState::Conflicting(StateConflict::Histories(first, second)) => Some(format!(
            "the histories that hold it link it to previous states {first} and {second}"
        )),
        PreviousState::Conflicting(StateConflict::TransitionAndHeader(transition, header)) => {
            Some(format!(
                "a history that holds it links it to previous state {transition} by its transition and to previous state {header} by its header"
            ))
        }
        PreviousState::Conflicting(StateConflict::HeldTwice) => {
            Some("a history holds it twice".into())
        }
    }
}
