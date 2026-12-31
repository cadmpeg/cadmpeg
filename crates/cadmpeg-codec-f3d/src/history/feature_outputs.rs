// SPDX-License-Identifier: Apache-2.0
//! Feature output binding, history states, and sweep result modes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::brep_source::historical_brep_source;
use crate::design::scope_histories::ScopeHistories;
use crate::design::stored_results::Producer;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_f3d_native::history_records::body_index::{inserted_bodies_kind, CompleteBodyIndex};
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::states::{
    bound_history_index, history_state_pair, scope_states, unique_history_state_pair,
    HistoryPlacement, PlacedState, PredecessorSource, PreviousState, ScopeStates, StateConflict,
};
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::DesignStoredFlag;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignParameterScope, DesignScopePayload, DesignSweepScope,
};
use cadmpeg_ir::topology::BodyKind;
use output_steps::output_bodies;
use std::collections::{BTreeSet, HashMap};

mod output_steps;

/// What `feature.output-body-unbound` reports of a Base Feature.
const UNBOUND_BINDING: &str =
    "a Base Feature body binding without a unique active body in its BREP namespace.";
/// What `feature.output-body-unbound` reports of `slots` slots of any other
/// feature. `without_stored_body` states that no stored state after the feature
/// gives their bodies either.
pub(crate) fn unbound_slots_text(feature: &str, slots: usize, without_stored_body: bool) -> String {
    let stored = if without_stored_body {
        " and without a body in the stored state after the feature"
    } else {
        ""
    };
    format!("{feature} has {slots} affected body slot(s) without a unique active body in its BREP namespace{stored}.")
}

pub(crate) fn combine_deletes_solid(
    scope: &DesignParameterScope,
    histories: &[AsmHistory],
    scope_histories: &ScopeHistories,
) -> Option<bool> {
    let state = super::face_selections::scope_selection_state(
        scope,
        scope_histories.of(&scope.id),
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
    let bodies = CompleteBodyIndex::new(&before);
    if deleted
        .iter()
        .any(|body| bodies.complete_solid_kind(*body) == Some(BodyKind::Solid))
    {
        return Some(true);
    }
    deleted
        .iter()
        .all(|body| bodies.complete_solid_kind(*body).is_some())
        .then_some(false)
}

pub(crate) fn state_inserted_body_kinds(
    scopes: &mut [DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &ScopeHistories,
) {
    for scope in scopes {
        scope.inserted_body_kind = makes_bodies_of_unstated_form(scope)
            .then(|| inserted_body_kind(scope, histories, scope_histories))
            .flatten();
    }
}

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

fn inserted_body_kind(
    scope: &DesignParameterScope,
    histories: &[AsmHistory],
    scope_histories: &ScopeHistories,
) -> Option<BodyKind> {
    let state = super::face_selections::extrude_selection_state(
        scope,
        scope_histories.of(&scope.id),
        histories,
    )?;
    let history = &histories[state.history];
    let before = history.topology(&history.states()[state.previous])?;
    let after = history.topology(&history.states()[state.state])?;
    match inserted_bodies_kind(&before, &after)? {
        cadmpeg_ir::design::options::BodyForm::Solid => Some(BodyKind::Solid),
        cadmpeg_ir::design::options::BodyForm::Sheet => Some(BodyKind::Sheet),
        cadmpeg_ir::design::options::BodyForm::Thin(_) => None,
    }
}

pub(crate) struct SourceOutputs {
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) placements: Vec<Option<PlacedState>>,
    pub(crate) intervals: Vec<Vec<PlacedState>>,
    pub(crate) bodies: HashMap<String, Vec<cadmpeg_ir::ids::BodyId>>,
    /// The ids of the changed bodies of each scope that no active body has.
    pub(crate) unbound: HashMap<String, Vec<cadmpeg_ir::ids::BodyId>>,
    pub(crate) inactive: BTreeSet<String>,
}

pub(crate) fn bind_source_outputs(
    producers: &[Producer<'_>],
    histories: &mut [AsmHistory],
    active_bodies: &[cadmpeg_ir::topology::Body],
    scope_histories: &ScopeHistories,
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
                            super::brep_source::output_state_pair(
                                producer.results.as_deref()?,
                                (state_id, previous_state_id),
                                histories,
                                primary_brep,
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
    let state_outputs = Schedule::at_once(workers)
        .map(active_len, |i| {
            let (history_index, history, output_states) = &active[i];
            let mut history = history
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let history_workers = if active_len < workers { workers } else { 1 };
            let mut state_outputs =
                FastMap::<(usize, i64), Option<Vec<i64>>>::with_capacity_and_hasher(
                    output_states.len(),
                    std::hash::BuildHasherDefault::default(),
                );
            for (state_id, outputs) in output_bodies(&mut history, output_states, history_workers) {
                cadmpeg_core::decode::insert_unique_with(
                    &mut state_outputs,
                    (*history_index, state_id),
                    || Some(outputs),
                );
            }
            state_outputs
        })
        .into_iter()
        .flatten()
        .collect::<FastMap<_, _>>();
    let stored_active = super::stored_bodies::ActiveBodies::new(active_bodies, primary_brep);
    let mut losses = Vec::new();
    let mut bodies = HashMap::new();
    let mut unbound = HashMap::new();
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
                            cadmpeg_f3d_native::ids::same_native_occurrence(
                                key.source_namespace.as_str(),
                                binding.id(),
                            ) && key.source_brep.as_deref() == Some(binding.blob_name())
                        }),
                        binding.asm_body_key,
                        binding.selector_ordinal,
                    )?
                    .value;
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
                    unbound: Vec::new(),
                    inactive: false,
                })
            } else {
                losses.push(
                    crate::loss::F3dLossCode::FeatureOutputBodyUnbound
                        .note(format!("{} has {UNBOUND_BINDING}", producer.id))
                        .with_entity(producer.id.as_str()),
                );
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
            if !bound.unbound.is_empty() {
                unbound.insert(producer.scope.id.clone(), bound.unbound);
            }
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
        unbound,
        inactive,
    })
}

fn holds_snapshot(producer: &Producer<'_>) -> bool {
    let source = producer.scope.derived_base_source.as_ref();
    source.is_some_and(|source| source.snapshot.is_some())
}

struct ProducerOutputs {
    bodies: cadmpeg_ir::members::DistinctMembers<cadmpeg_ir::ids::BodyId>,
    /// The ids of the changed bodies that no active body has.
    unbound: Vec<cadmpeg_ir::ids::BodyId>,
    inactive: bool,
}

fn producer_outputs(
    producer: &Producer<'_>,
    placement: FeaturePlacement<'_>,
    (held, chain): (bool, Option<(usize, Vec<i64>)>),
    state_outputs: &FastMap<(usize, i64), Option<Vec<i64>>>,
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
        slots = cadmpeg_f3d_native::records::feature::derived_base::derived_base_output_order(
            group,
            history,
            state_outputs,
            slots,
        );
    }
    let source = historical_brep_source(&histories[history].id);
    let mut resolved = Vec::new();
    let mut unbound = Vec::new();
    let mut saved_edges = 0_usize;
    for slot in &slots {
        if let Some(body) = active.resolve(&[*slot], source) {
            resolved.extend(body.iter().cloned());
        } else if active.is_saved_edge(*slot, source) {
            saved_edges = saved_edges.checked_add(1).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("saved edge count overflows usize")
            })?;
        } else {
            unbound.extend(active.stored(*slot, source));
        }
    }
    let bound = resolved
        .len()
        .checked_add(saved_edges)
        .ok_or_else(|| cadmpeg_core::CodecError::malformed("bound body count overflows usize"))?;
    if bound != slots.len() {
        let missing = slots.len().checked_sub(bound).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("bound body count exceeds output slots")
        })?;
        losses.push(
            crate::loss::F3dLossCode::FeatureOutputBodyUnbound
                .note(unbound_slots_text(producer.id.as_str(), missing, false))
                .with_entity(producer.id.as_str())
                .with_tally(missing),
        );
    }
    Ok(Some(ProducerOutputs {
        unbound,
        inactive: bound == 0 && !slots.is_empty(),
        bodies: cadmpeg_ir::members::DistinctMembers::try_from(resolved)
            .map_err(cadmpeg_core::CodecError::from)?,
    }))
}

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

fn feature_placements<'a>(
    producers: &[Producer<'a>],
    histories: &[AsmHistory],
    scope_histories: &ScopeHistories,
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
                .or_insert_with(|| scope_states(first, scope_histories.of(&first.id), histories)))?;
            let history = match scope_histories.of(&last.id).filter(|_| first.id != last.id) {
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
