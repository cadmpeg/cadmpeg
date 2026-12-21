// SPDX-License-Identifier: Apache-2.0
//! The scopes that produce the bodies a feature names in its input state.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::scope_graph::ScopeHistoryGraph;
use crate::history_records::fast_map::FastMap;
use crate::history_records::states::{
    effective_scope_previous_history_state_id, unique_history_state_pair,
};
#[cfg(test)]
use crate::history_records::states::{inserts_body, updates_body};
use crate::history_records::{AsmDeltaState, AsmHistory};
use crate::ids::native_stream;
use crate::native::F3dNative;
use crate::records::feature::combine::DesignCombineForm;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

#[derive(Clone, Copy)]
enum OneOrMany<T> {
    One(T),
    Many,
}

fn push_one_or_many<T: Copy>(slot: &mut Option<OneOrMany<T>>, value: T) {
    *slot = match *slot {
        None => Some(OneOrMany::One(value)),
        Some(OneOrMany::One(_) | OneOrMany::Many) => Some(OneOrMany::Many),
    };
}

fn unique_one<T: Copy>(entry: Option<&OneOrMany<T>>) -> Option<T> {
    match entry {
        Some(OneOrMany::One(value)) => Some(*value),
        None | Some(OneOrMany::Many) => None,
    }
}

/// Precomputed indexes for repeated [`BodyProducerIndex::read`] queries in one
/// ownership pass.
pub(super) struct BodyProducerIndex<'a> {
    histories_by_id: FastMap<&'a str, &'a AsmHistory>,
    oldest_first: FastMap<&'a str, Vec<&'a AsmDeltaState>>,
    state_pos: FastMap<(&'a str, i64), usize>,
    unique_states: FastMap<&'a str, HashMap<i64, Option<&'a AsmDeltaState>>>,
    creators: FastMap<(Option<&'a str>, u32), &'a DesignParameterScope>,
    operands_by_scope: FastMap<(Option<&'a str>, u32), Vec<i64>>,
    inserters_all: FastMap<i64, Option<(&'a str, i64)>>,
    inserters_in_history: FastMap<(&'a str, i64), Option<i64>>,
    writers_in_history: FastMap<(&'a str, i64), Vec<usize>>,
    exact_by_history_state: FastMap<(&'a str, i64), OneOrMany<&'a DesignParameterScope>>,
    owned_by_history_state: FastMap<(&'a str, i64), OneOrMany<&'a DesignParameterScope>>,
    exact_by_stream_history_state:
        FastMap<(Option<&'a str>, &'a str, i64), OneOrMany<&'a DesignParameterScope>>,
    owned_by_stream_history_state:
        FastMap<(Option<&'a str>, &'a str, i64), OneOrMany<&'a DesignParameterScope>>,
    unbound_by_stream_state: FastMap<(Option<&'a str>, i64), OneOrMany<&'a DesignParameterScope>>,
}

impl<'a> BodyProducerIndex<'a> {
    pub(super) fn new(native: &'a F3dNative, graph: &ScopeHistoryGraph<'_>) -> Self {
        let mut histories_by_id = FastMap::default();
        let mut oldest_first = FastMap::default();
        let mut state_pos = FastMap::default();
        let mut unique_states = FastMap::default();
        let mut inserters_all: FastMap<i64, Option<(&'a str, i64)>> = FastMap::default();
        let mut inserters_in_history: FastMap<(&'a str, i64), Option<i64>> = FastMap::default();
        let mut writers_in_history: FastMap<(&'a str, i64), Vec<usize>> = FastMap::default();
        let mut inserted_seen: FastMap<i64, usize> = FastMap::default();
        let mut inserted_hist_seen: FastMap<(&'a str, i64), usize> = FastMap::default();

        for history in &native.asm_histories {
            let hid = history.id.as_str();
            let is_first = !histories_by_id.contains_key(hid);
            histories_by_id.entry(hid).or_insert(history);
            if is_first {
                unique_states.insert(hid, unique_feature_history_states(history));
                if let Some(order) = history.states_oldest_first() {
                    let states: Vec<&'a AsmDeltaState> = order
                        .into_iter()
                        .filter_map(|idx| history.states().get(idx))
                        .collect();
                    for (pos, state) in states.iter().enumerate() {
                        state_pos.insert((hid, state.state_id), pos);
                        if let Some(transition) = state.transition.as_ref() {
                            let bodies = &transition.topology.bodies;
                            for &slot in &bodies.inserted {
                                writers_in_history.entry((hid, slot)).or_default().push(pos);
                            }
                            for &slot in &bodies.updated {
                                if bodies.inserted.binary_search(&slot).is_err() {
                                    writers_in_history.entry((hid, slot)).or_default().push(pos);
                                }
                            }
                        }
                    }
                    oldest_first.insert(hid, states);
                }
            }
            for state in history.states() {
                let Some(transition) = state.transition.as_ref() else {
                    continue;
                };
                for &slot in &transition.topology.bodies.inserted {
                    let count = inserted_seen.entry(slot).or_insert(0);
                    *count += 1;
                    if *count == 1 {
                        inserters_all.insert(slot, Some((hid, state.state_id)));
                    } else {
                        inserters_all.insert(slot, None);
                    }
                    let hcount = inserted_hist_seen.entry((hid, slot)).or_insert(0);
                    *hcount += 1;
                    if *hcount == 1 {
                        inserters_in_history.insert((hid, slot), Some(state.state_id));
                    } else {
                        inserters_in_history.insert((hid, slot), None);
                    }
                }
            }
        }

        let mut creators = FastMap::default();
        let mut exact_by_history_state: FastMap<
            (&'a str, i64),
            OneOrMany<&'a DesignParameterScope>,
        > = FastMap::default();
        let mut owned_by_history_state: FastMap<
            (&'a str, i64),
            OneOrMany<&'a DesignParameterScope>,
        > = FastMap::default();
        let mut exact_by_stream_history_state: FastMap<
            (Option<&'a str>, &'a str, i64),
            OneOrMany<&'a DesignParameterScope>,
        > = FastMap::default();
        let mut owned_by_stream_history_state: FastMap<
            (Option<&'a str>, &'a str, i64),
            OneOrMany<&'a DesignParameterScope>,
        > = FastMap::default();
        let mut unbound_by_stream_state: FastMap<
            (Option<&'a str>, i64),
            OneOrMany<&'a DesignParameterScope>,
        > = FastMap::default();

        for scope in &native.design_parameter_scopes {
            let stream = native_stream(&scope.id);
            creators
                .entry((stream, scope.record_index))
                .or_insert(scope);
            let Some(result) = scope.history_state_id() else {
                continue;
            };
            let Some(hid) = graph.history_id(scope) else {
                let mut slot = unbound_by_stream_state.get(&(stream, result)).copied();
                push_one_or_many(&mut slot, scope);
                if let Some(value) = slot {
                    unbound_by_stream_state.insert((stream, result), value);
                }
                continue;
            };
            let Some(&history) = histories_by_id.get(hid) else {
                continue;
            };
            let hid = history.id.as_str();
            let mut ex = exact_by_history_state.get(&(hid, result)).copied();
            push_one_or_many(&mut ex, scope);
            if let Some(value) = ex {
                exact_by_history_state.insert((hid, result), value);
            }
            let mut sex = exact_by_stream_history_state
                .get(&(stream, hid, result))
                .copied();
            push_one_or_many(&mut sex, scope);
            if let Some(value) = sex {
                exact_by_stream_history_state.insert((stream, hid, result), value);
            }
            let mut ow = owned_by_history_state.get(&(hid, result)).copied();
            push_one_or_many(&mut ow, scope);
            if let Some(value) = ow {
                owned_by_history_state.insert((hid, result), value);
            }
            let mut sow = owned_by_stream_history_state
                .get(&(stream, hid, result))
                .copied();
            push_one_or_many(&mut sow, scope);
            if let Some(value) = sow {
                owned_by_stream_history_state.insert((stream, hid, result), value);
            }
            if let Some(previous) =
                effective_scope_previous_history_state_id(scope, std::slice::from_ref(history))
            {
                if let Some(chain) = super::output_chain::OutputChain::resolve(
                    std::slice::from_ref(history),
                    result,
                    previous,
                    Some(&history.id),
                ) {
                    let mut seen_states = HashSet::new();
                    seen_states.insert(result);
                    for owned_state in chain.states {
                        if !seen_states.insert(owned_state) {
                            continue;
                        }
                        let mut ow = owned_by_history_state.get(&(hid, owned_state)).copied();
                        push_one_or_many(&mut ow, scope);
                        if let Some(value) = ow {
                            owned_by_history_state.insert((hid, owned_state), value);
                        }
                        let mut sow = owned_by_stream_history_state
                            .get(&(stream, hid, owned_state))
                            .copied();
                        push_one_or_many(&mut sow, scope);
                        if let Some(value) = sow {
                            owned_by_stream_history_state.insert((stream, hid, owned_state), value);
                        }
                    }
                }
            }
        }

        let mut operands_by_scope: FastMap<(Option<&'a str>, u32), Vec<i64>> = FastMap::default();
        for operand in &native.design_body_recipe_operands {
            if let Some(slot) = operand.resolved_body_slot {
                operands_by_scope
                    .entry((native_stream(&operand.id), operand.scope_record_index))
                    .or_default()
                    .push(slot);
            }
        }

        Self {
            histories_by_id,
            oldest_first,
            state_pos,
            unique_states,
            creators,
            operands_by_scope,
            inserters_all,
            inserters_in_history,
            writers_in_history,
            exact_by_history_state,
            owned_by_history_state,
            exact_by_stream_history_state,
            owned_by_stream_history_state,
            unbound_by_stream_state,
        }
    }

    fn state_scope(&self, history_id: &str, state: i64) -> Option<&'a DesignParameterScope> {
        match self.exact_by_history_state.get(&(history_id, state)) {
            Some(entry) => unique_one(Some(entry)),
            None => unique_one(self.owned_by_history_state.get(&(history_id, state))),
        }
    }

    fn last_writer(
        &self,
        history: &'a AsmHistory,
        scope: &DesignParameterScope,
        slot: i64,
    ) -> Option<i64> {
        let result = scope.history_state_id()?;
        let hid = history.id.as_str();
        let states = self.oldest_first.get(hid)?;
        let end = effective_scope_previous_history_state_id(scope, std::slice::from_ref(history))
            .and_then(|previous| self.state_pos.get(&(hid, previous)).map(|&pos| pos + 1))
            .or_else(|| self.state_pos.get(&(hid, result)).copied())?;
        let writers = self.writers_in_history.get(&(hid, slot))?;
        let idx = writers.partition_point(|&pos| pos < end);
        let pos = *writers.get(idx.checked_sub(1)?)?;
        Some(states[pos].state_id)
    }

    fn anywhere(&self, stream: Option<&'a str>, slot: i64) -> Option<&'a DesignParameterScope> {
        let (ins_hid, state) = self.inserters_all.get(&slot).copied().flatten()?;
        let exact_bound = self
            .exact_by_stream_history_state
            .get(&(stream, ins_hid, state));
        let exact_unbound = self.unbound_by_stream_state.get(&(stream, state));
        match (exact_bound, exact_unbound) {
            (Some(entry), None) => return unique_one(Some(entry)),
            (None, Some(entry)) => return unique_one(Some(entry)),
            (Some(_), Some(_)) => return None,
            (None, None) => {}
        }
        unique_one(
            self.owned_by_stream_history_state
                .get(&(stream, ins_hid, state)),
        )
    }

    pub(super) fn read(
        &self,
        native: &'a F3dNative,
        graph: &ScopeHistoryGraph<'_>,
        scope: &'a DesignParameterScope,
    ) -> Vec<&'a DesignParameterScope> {
        let stream = native_stream(&scope.id);
        let kind = scope.kind();
        let history = graph
            .history_id(scope)
            .and_then(|id| self.histories_by_id.get(id).copied());
        let mut produced = Vec::new();
        for slot in self.slots(native, graph, scope, history) {
            let written = history.and_then(|history| {
                self.state_scope(history.id.as_str(), self.last_writer(history, scope, slot)?)
            });
            let inserted = history.and_then(|history| {
                let state = self
                    .inserters_in_history
                    .get(&(history.id.as_str(), slot))
                    .copied()
                    .flatten()?;
                self.state_scope(history.id.as_str(), state)
            });
            match kind {
                DesignFeatureKind::Combine => produced.extend(written.or(inserted)),
                DesignFeatureKind::Move | DesignFeatureKind::ReverseNormal => {
                    produced.extend(written.into_iter().chain(inserted));
                }
                _ => produced.extend(
                    written
                        .into_iter()
                        .chain(inserted.or_else(|| self.anywhere(stream, slot))),
                ),
            }
        }
        let created = scope
            .combine_operation()
            .into_iter()
            .flat_map(|operation| operation.tools.iter())
            .filter_map(|tool| {
                self.creators
                    .get(&(stream, tool.body_node?.creating_scope_record_index))
                    .copied()
            });
        produced.extend(created);
        produced
    }

    fn slots(
        &self,
        native: &'a F3dNative,
        graph: &ScopeHistoryGraph<'_>,
        scope: &'a DesignParameterScope,
        history: Option<&'a AsmHistory>,
    ) -> BTreeSet<i64> {
        let stream = native_stream(&scope.id);
        let mut slots = self
            .operands_by_scope
            .get(&(stream, scope.record_index))
            .into_iter()
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>();
        let combine = scope.combine_operation();
        if let Some((operation, history)) = combine
            .filter(|operation| operation.form == DesignCombineForm::OperandLists)
            .zip(history)
        {
            let nodes = operation.tools.iter().map(|tool| tool.body_node);
            let nodes = nodes.chain([operation.target_body_node]).flatten();
            slots.extend(nodes.filter_map(|node| {
                let creator = self
                    .creators
                    .get(&(stream, node.creating_scope_record_index))
                    .copied()?;
                (graph.history_id(creator) == Some(history.id.as_str())).then_some(())?;
                created_body(
                    history,
                    creator.history_state_id()?,
                    effective_scope_previous_history_state_id(creator, &native.asm_histories),
                )
            }));
        }
        if combine.is_none() && scope.kind() != DesignFeatureKind::Move {
            return slots;
        }
        let histories = &native.asm_histories;
        let pair = scope.history_state_id().and_then(|state| {
            let previous = effective_scope_previous_history_state_id(scope, histories)?;
            Some((
                previous,
                unique_history_state_pair(histories, state, previous)?,
            ))
        });
        let Some((previous, (history, state, _))) = pair else {
            return slots;
        };
        let states_owned;
        let states = match self.unique_states.get(history.id.as_str()) {
            Some(cached) => cached,
            None => {
                states_owned = unique_feature_history_states(history);
                &states_owned
            }
        };
        let Some(operation) = combine else {
            slots.extend(singleton_body_revision_across_state_chain(
                history, state, previous, states,
            ));
            return slots;
        };
        let target =
            singleton_revised_input_body_across_state_chain(history, state, previous, states);
        slots.extend(target);
        let tools = operation
            .tools
            .iter()
            .map(|tool| tool.record_index)
            .collect::<Vec<_>>();
        let family = stream.zip(target).and_then(|(stream, target)| {
            combine_recipe_family_tool_slots(
                (stream, scope.record_index),
                &tools,
                previous,
                target,
                &native.design_body_recipe_operands,
                &native.construction_recipes,
            )
        });
        slots.extend(family.into_iter().flatten());
        slots
    }
}

/// The scopes of the features that produce the bodies that `scope` names.
///
/// The state of the history of `scope` that inserts a body produces it, and so
/// does the last state before the result of `scope` that inserts or updates
/// it. A `Combine` takes a body as that last state left it. It names a tool of
/// another history by the scope that creates the tool. A pattern or a removal
/// of a body that its history does not insert takes the one state of any
/// history that inserts it.
#[cfg(test)]
pub(crate) fn read<'a>(
    native: &'a F3dNative,
    graph: &ScopeHistoryGraph<'_>,
    scope: &DesignParameterScope,
) -> Vec<&'a DesignParameterScope> {
    let stream = native_stream(&scope.id);
    let kind = scope.kind();
    let history = graph
        .history_id(scope)
        .and_then(|id| native.asm_histories.iter().find(|history| history.id == id));
    let mut produced = Vec::new();
    for slot in slots(native, graph, scope, history) {
        let written = history.and_then(|history| {
            state_scope(native, graph, history, last_writer(history, scope, slot)?)
        });
        let inserted = history
            .and_then(|history| state_scope(native, graph, history, inserter([history], slot)?));
        let anywhere = || {
            let state = inserter(&native.asm_histories, slot)?;
            let mut scopes = native.design_parameter_scopes.iter().filter(|scope| {
                native_stream(&scope.id) == stream
                    && graph.history_id(scope).map_or_else(
                        || scope.history_state_id() == Some(state),
                        |id| {
                            native.asm_histories.iter().any(|history| {
                                history.id == id
                                    && history
                                        .states()
                                        .iter()
                                        .any(|row| row.state_id == state && inserts_body(row, slot))
                                    && scope_owns_state(scope, history, state)
                            })
                        },
                    )
            });
            let mut exact = scopes
                .clone()
                .filter(|scope| scope.history_state_id() == Some(state));
            if let Some(found) = exact.next() {
                return exact.next().is_none().then_some(found);
            }
            let found = scopes.next()?;
            scopes.next().is_none().then_some(found)
        };
        match kind {
            DesignFeatureKind::Combine => produced.extend(written.or(inserted)),
            DesignFeatureKind::Move | DesignFeatureKind::ReverseNormal => {
                produced.extend(written.into_iter().chain(inserted));
            }
            _ => produced.extend(written.into_iter().chain(inserted.or_else(anywhere))),
        }
    }
    let created = scope
        .combine_operation()
        .into_iter()
        .flat_map(|operation| operation.tools.iter())
        .filter_map(|tool| creator(native, stream, tool.body_node?.creating_scope_record_index));
    produced.extend(created);
    produced
}

/// The scope of `stream` that the browser node of a body names as its creator.
#[cfg(test)]
fn creator<'a>(
    native: &'a F3dNative,
    stream: Option<&str>,
    record: u32,
) -> Option<&'a DesignParameterScope> {
    native
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.record_index == record && native_stream(&scope.id) == stream)
}

/// The bodies that `scope` names: those that its operands resolve, the one
/// body that a `Move` or a `Combine` revises, and those that the browser nodes
/// or the recipe families of a `Combine` name.
#[cfg(test)]
fn slots(
    native: &F3dNative,
    graph: &ScopeHistoryGraph<'_>,
    scope: &DesignParameterScope,
    history: Option<&AsmHistory>,
) -> BTreeSet<i64> {
    let stream = native_stream(&scope.id);
    let mut slots = native
        .design_body_recipe_operands
        .iter()
        .filter(|operand| {
            operand.scope_record_index == scope.record_index && native_stream(&operand.id) == stream
        })
        .filter_map(|operand| operand.resolved_body_slot)
        .collect::<BTreeSet<_>>();
    let combine = scope.combine_operation();
    if let Some((operation, history)) = combine
        .filter(|operation| operation.form == DesignCombineForm::OperandLists)
        .zip(history)
    {
        let nodes = operation.tools.iter().map(|tool| tool.body_node);
        let nodes = nodes.chain([operation.target_body_node]).flatten();
        slots.extend(nodes.filter_map(|node| {
            let creator = creator(native, stream, node.creating_scope_record_index)?;
            (graph.history_id(creator) == Some(history.id.as_str())).then_some(())?;
            created_body(
                history,
                creator.history_state_id()?,
                effective_scope_previous_history_state_id(creator, &native.asm_histories),
            )
        }));
    }
    if combine.is_none() && scope.kind() != DesignFeatureKind::Move {
        return slots;
    }
    let histories = &native.asm_histories;
    let pair = scope.history_state_id().and_then(|state| {
        let previous = effective_scope_previous_history_state_id(scope, histories)?;
        Some((
            previous,
            unique_history_state_pair(histories, state, previous)?,
        ))
    });
    let Some((previous, (history, state, _))) = pair else {
        return slots;
    };
    let states = unique_feature_history_states(history);
    let Some(operation) = combine else {
        slots.extend(singleton_body_revision_across_state_chain(
            history, state, previous, &states,
        ));
        return slots;
    };
    let target = singleton_revised_input_body_across_state_chain(history, state, previous, &states);
    slots.extend(target);
    let tools = operation
        .tools
        .iter()
        .map(|tool| tool.record_index)
        .collect::<Vec<_>>();
    let family = stream.zip(target).and_then(|(stream, target)| {
        combine_recipe_family_tool_slots(
            (stream, scope.record_index),
            &tools,
            previous,
            target,
            &native.design_body_recipe_operands,
            &native.construction_recipes,
        )
    });
    slots.extend(family.into_iter().flatten());
    slots
}

/// The one surviving body inserted by the feature interval.
fn created_body(history: &AsmHistory, state: i64, previous: Option<i64>) -> Option<i64> {
    let chain = previous.and_then(|previous| {
        super::output_chain::OutputChain::resolve(
            std::slice::from_ref(history),
            state,
            previous,
            Some(&history.id),
        )
    });
    let Some(chain) = chain else {
        let mut matches = history.states().iter().filter(|row| row.state_id == state);
        let row = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        return match row.transition.as_ref()?.topology.bodies.inserted.as_slice() {
            [slot] => Some(*slot),
            _ => None,
        };
    };
    let outputs = history
        .states()
        .iter()
        .map(|row| {
            (
                (0, row.state_id),
                row.transition
                    .as_ref()
                    .map(|transition| transition.topology.bodies.inserted.clone()),
            )
        })
        .collect();
    match chain.outputs(&outputs)?.as_slice() {
        [slot] => Some(*slot),
        _ => None,
    }
}

/// The one state of `histories` that inserts the body `slot`.
#[cfg(test)]
fn inserter<'a>(histories: impl IntoIterator<Item = &'a AsmHistory>, slot: i64) -> Option<i64> {
    let mut states = histories
        .into_iter()
        .flat_map(AsmHistory::states)
        .filter(|state| inserts_body(state, slot));
    let state = states.next()?;
    states.next().is_none().then_some(state.state_id)
}

/// The last state before the interval of `scope` that inserts or updates the
/// body `slot`.
#[cfg(test)]
fn last_writer(history: &AsmHistory, scope: &DesignParameterScope, slot: i64) -> Option<i64> {
    let result = scope.history_state_id()?;
    let states = history
        .states_oldest_first()?
        .into_iter()
        .filter_map(|state| history.states().get(state))
        .collect::<Vec<_>>();
    let end = effective_scope_previous_history_state_id(scope, std::slice::from_ref(history))
        .and_then(|previous| {
            states
                .iter()
                .position(|state| state.state_id == previous)
                .map(|index| index + 1)
        })
        .or_else(|| states.iter().position(|state| state.state_id == result))?;
    states[..end]
        .iter()
        .rev()
        .find(|state| inserts_body(state, slot) || updates_body(state, slot))
        .map(|state| state.state_id)
}

#[cfg(test)]
fn scope_owns_state(scope: &DesignParameterScope, history: &AsmHistory, state: i64) -> bool {
    let Some(result) = scope.history_state_id() else {
        return false;
    };
    if result == state {
        return true;
    }
    effective_scope_previous_history_state_id(scope, std::slice::from_ref(history))
        .and_then(|previous| {
            super::output_chain::OutputChain::resolve(
                std::slice::from_ref(history),
                result,
                previous,
                Some(&history.id),
            )
        })
        .is_some_and(|chain| chain.states.contains(&state))
}

/// The one scope whose stored interval owns `state` of `history`.
#[cfg(test)]
fn state_scope<'a>(
    native: &'a F3dNative,
    graph: &ScopeHistoryGraph<'_>,
    history: &AsmHistory,
    state: i64,
) -> Option<&'a DesignParameterScope> {
    let mut scopes = native.design_parameter_scopes.iter().filter(|scope| {
        graph.history_id(scope) == Some(history.id.as_str())
            && scope_owns_state(scope, history, state)
    });
    let mut exact = scopes
        .clone()
        .filter(|scope| scope.history_state_id() == Some(state));
    if let Some(scope) = exact.next() {
        return exact.next().is_none().then_some(scope);
    }
    let scope = scopes.next()?;
    scopes.next().is_none().then_some(scope)
}

pub(super) fn combine_recipe_family_tool_slots(
    scope_key: (&str, u32),
    tool_record_indices: &[u32],
    previous_state_id: i64,
    target_body: i64,
    operands: &[crate::records::topology::body_recipe::DesignBodyRecipeOperand],
    recipes: &[crate::records::recipes::ConstructionRecipe],
) -> Option<Vec<i64>> {
    macro_rules! required {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return None,
            }
        };
    }
    type FamilyKey<'a> = (
        &'a crate::records::mesh::DesignRelaxedGuidText,
        &'a crate::records::mesh::DesignRelaxedGuidText,
        u64,
        u32,
        &'a str,
    );
    type FamilyMember<'a> = (u32, Option<i64>, &'a [i64]);
    let (stream, scope_record_index) = scope_key;

    if tool_record_indices.is_empty() {
        return None;
    }
    let mut seen = HashSet::new();
    for index in tool_record_indices {
        if !seen.insert(*index) {
            return None;
        }
    }
    let mut recipes_by_id =
        HashMap::<&str, Option<&crate::records::recipes::ConstructionRecipe>>::new();
    for recipe in recipes.iter().filter(|recipe| {
        recipe.kind == crate::records::recipes::ConstructionRecipeKind::Body
            && crate::ids::native_stream(&recipe.id) == Some(stream)
    }) {
        recipes_by_id
            .entry(recipe.id.as_str())
            .and_modify(|entry| *entry = None)
            .or_insert(Some(recipe));
    }
    let mut families = BTreeMap::<FamilyKey<'_>, Vec<FamilyMember<'_>>>::new();
    for record_index in tool_record_indices {
        let mut matching = operands.iter().filter(|operand| {
            crate::ids::native_stream(&operand.id) == Some(stream)
                && operand.scope_record_index == scope_record_index
                && matches!(
                    operand.owner,
                    crate::records::topology::body_recipe::DesignOperandOwner::ScopeReference { .. }
                )
                && operand.record_index() == *record_index
        });
        let operand = required!(matching.next());
        if matching.next().is_some() || operand.references().len() != 1 {
            return None;
        }
        let recipe = required!(required!(recipes_by_id.get(operand.recipe_id.as_str())).as_ref());
        let design = required!(recipe.design.as_ref());
        let selector = required!(design.selector).value;
        if selector == 0 {
            return None;
        }
        let resolved = match (operand.resolved_body_state_id, operand.resolved_body_slot) {
            (Some(state), Some(body)) if state == previous_state_id => Some(body),
            (None, None) => None,
            _ => return None,
        };
        let reference = &operand.references()[0];
        let key = (
            &operand.asset_id,
            &operand.context_id,
            reference.design_reference,
            reference.form,
            design.id.value.as_str(),
        );
        families.entry(key).or_default().push((
            selector,
            resolved,
            reference.preceding_body_slots.as_slice(),
        ));
    }

    let mut selected = BTreeSet::new();
    for family in families.into_values() {
        let mut exact = BTreeSet::new();
        for body in family.iter().filter_map(|(_, body, _)| *body) {
            exact.insert(body);
        }
        if family.iter().all(|(_, body, _)| body.is_some()) {
            if exact.len() != family.len() {
                return None;
            }
            for body in exact {
                selected.insert(body);
            }
            continue;
        }
        let mut selectors = BTreeSet::new();
        for (selector, _, _) in &family {
            selectors.insert(*selector);
        }
        let count = required!(u32::try_from(family.len()).ok());
        if selectors.len() != family.len()
            || !(1..=count).all(|selector| selectors.contains(&selector))
        {
            return None;
        }
        let mut candidate_sets = family
            .iter()
            .map(|(_, _, candidates)| candidates)
            .filter(|candidates| !candidates.is_empty());
        let candidate_slice = required!(candidate_sets.next());
        let mut candidates = BTreeSet::new();
        for candidate in *candidate_slice {
            candidates.insert(*candidate);
        }
        if candidates.len() != family.len()
            || candidates.contains(&target_body)
            || !exact.is_subset(&candidates)
            || candidate_sets.any(|other| {
                other.iter().any(|body| !candidates.contains(body))
                    || candidates.iter().any(|body| !other.contains(body))
            })
        {
            return None;
        }
        for body in candidates {
            selected.insert(body);
        }
    }
    if selected.len() != tool_record_indices.len() || selected.contains(&target_body) {
        return None;
    }
    Some(selected.into_iter().collect::<Vec<_>>())
}

pub(super) fn unique_feature_history_states(
    history: &AsmHistory,
) -> HashMap<i64, Option<&AsmDeltaState>> {
    let mut states = HashMap::new();
    for state in history.states() {
        states
            .entry(state.state_id)
            .and_modify(|existing| *existing = None)
            .or_insert(Some(state));
    }
    states
}

pub(super) fn singleton_revised_input_body_across_state_chain<'a>(
    history: &AsmHistory,
    state: &'a AsmDeltaState,
    previous_state_id: i64,
    states: &HashMap<i64, Option<&'a AsmDeltaState>>,
) -> Option<i64> {
    let mut current = state;
    let mut visited = HashSet::new();
    let mut revised = BTreeSet::new();
    while current.state_id != previous_state_id {
        if !visited.insert(current.state_id) {
            return None;
        }
        let transition = current.transition.as_ref()?;
        for &body in transition
            .topology
            .bodies
            .updated
            .iter()
            .chain(&transition.topology.bodies.deleted)
        {
            revised.insert(body);
        }
        let previous_id = transition.previous_state_id?;
        let Some(Some(previous)) = states.get(&previous_id) else {
            return None;
        };
        current = previous;
    }
    let input = history.body_slots(current)?;
    let mut candidates = input.iter().filter(|body| revised.contains(body));
    let body = candidates.next().copied()?;
    candidates.next().is_none().then_some(body)
}

pub(super) fn singleton_body_revision_across_state_chain<'a>(
    history: &AsmHistory,
    state: &'a AsmDeltaState,
    previous_state_id: i64,
    states: &HashMap<i64, Option<&'a AsmDeltaState>>,
) -> Option<i64> {
    let result_bodies = history.body_slots(state)?;
    let mut current = state;
    let mut visited = HashSet::new();
    let mut selected = None;
    while current.state_id != previous_state_id {
        if !visited.insert(current.state_id) {
            return None;
        }
        let revision = body_revision_without_topology_change(current)?;
        if let TopologyStableBodyRevision::Revised(body) = revision {
            match selected {
                None => selected = Some(body),
                Some(selected) if selected == body => {}
                Some(_) => return None,
            }
        }
        let previous = current
            .transition
            .as_ref()
            .and_then(|transition| transition.previous_state_id)?;
        let Some(Some(previous)) = states.get(&previous) else {
            return None;
        };
        current = previous;
    }
    let body = selected?;
    let input_bodies = history.body_slots(current)?;
    (result_bodies.contains(&body) && input_bodies.contains(&body)).then_some(body)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TopologyStableBodyRevision {
    Unchanged,
    Revised(i64),
}

pub(super) fn body_revision_without_topology_change(
    current: &AsmDeltaState,
) -> Option<TopologyStableBodyRevision> {
    let transition = current.transition.as_ref()?;
    let delta = &transition.topology;
    let body = match delta.bodies.updated.as_slice() {
        [] => TopologyStableBodyRevision::Unchanged,
        [body] => TopologyStableBodyRevision::Revised(*body),
        _ => return None,
    };
    if !delta.bodies.inserted.is_empty()
        || !delta.bodies.deleted.is_empty()
        || [
            &delta.regions,
            &delta.shells,
            &delta.faces,
            &delta.loops,
            &delta.coedges,
            &delta.edges,
            &delta.vertices,
        ]
        .into_iter()
        .any(|family| {
            !family.inserted.is_empty() || !family.deleted.is_empty() || !family.updated.is_empty()
        })
    {
        return None;
    }
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::{created_body, last_writer, state_scope};
    use crate::history::scope_graph::{ScopeHistoryBinding, ScopeHistoryGraph};
    use crate::native::F3dNative;
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::test_support::history::{history, linked_state};
    use std::collections::HashMap;

    fn scope(record: u32, current: i64, previous: i64) -> DesignParameterScope {
        let mut scope = DesignParameterScope::empty(
            &format!("f3d:Design1:design-parameter-scope#{record}"),
            DesignFeatureKind::Move,
            record,
        );
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(current);
                draft.previous_history_state_id = Some(previous);
                draft.layout_fixture_tail();
            })
            .unwrap();
        scope
    }

    #[test]
    fn an_intermediate_writer_belongs_to_the_unique_bound_interval() {
        let history = history(
            "history".into(),
            0,
            None,
            false,
            vec![
                linked_state(3, Some(2)),
                linked_state(2, Some(1)),
                linked_state(1, None),
            ],
        );
        let mut native = F3dNative {
            design_parameter_scopes: vec![scope(1, 3, 1), scope(2, 3, 1)],
            ..Default::default()
        };
        let mut graph = ScopeHistoryGraph {
            binding: ScopeHistoryBinding::Bound(HashMap::from([
                (
                    native.design_parameter_scopes[0].id.clone(),
                    "history".into(),
                ),
                (native.design_parameter_scopes[1].id.clone(), "other".into()),
            ])),
            component_namespaces: HashMap::new(),
            scopes_by_state: HashMap::new(),
        };
        for state in [2, 3] {
            assert_eq!(
                state_scope(&native, &graph, &history, state)
                    .unwrap()
                    .record_index,
                1
            );
        }
        assert!(state_scope(&native, &graph, &history, 1).is_none());
        let ScopeHistoryBinding::Bound(bindings) = &mut graph.binding else {
            panic!("unexpected branch")
        };
        bindings.insert(
            native.design_parameter_scopes[1].id.clone(),
            "history".into(),
        );
        assert!(state_scope(&native, &graph, &history, 2).is_none());
        native.design_parameter_scopes[1] = scope(2, 2, 1);
        assert_eq!(
            state_scope(&native, &graph, &history, 2)
                .unwrap()
                .record_index,
            2
        );
    }

    #[test]
    fn an_input_writer_precedes_the_whole_feature_interval() {
        let mut end = linked_state(3, Some(2));
        let mut middle = linked_state(2, Some(1));
        let mut start = linked_state(1, None);
        for row in [&mut end, &mut middle, &mut start] {
            row.1.as_mut().unwrap().bodies = vec![7];
        }
        let mut history = history("history".into(), 0, None, false, vec![end, middle, start]);
        history.states_mut()[1]
            .transition
            .as_mut()
            .unwrap()
            .topology
            .bodies
            .updated = vec![7];
        assert_eq!(last_writer(&history, &scope(1, 3, 1), 7), Some(1));
    }

    #[test]
    fn a_creator_interval_keeps_an_intermediate_insertion() {
        let mut end = linked_state(3, Some(2));
        let mut middle = linked_state(2, Some(1));
        end.1.as_mut().unwrap().bodies = vec![7];
        middle.1.as_mut().unwrap().bodies = vec![7];
        let history = history(
            "history".into(),
            0,
            None,
            false,
            vec![end, middle, linked_state(1, None)],
        );
        assert_eq!(created_body(&history, 3, Some(1)), Some(7));
        assert_eq!(created_body(&history, 3, Some(2)), None);
    }

    #[test]
    fn a_creator_interval_omits_transient_and_ambiguous_insertions() {
        for (final_bodies, expected) in [(vec![], None), (vec![7, 8], None), (vec![8], Some(8))] {
            let mut end = linked_state(3, Some(2));
            let mut middle = linked_state(2, Some(1));
            end.1.as_mut().unwrap().bodies = final_bodies;
            middle.1.as_mut().unwrap().bodies = vec![7];
            let history = history(
                "history".into(),
                0,
                None,
                false,
                vec![end, middle, linked_state(1, None)],
            );
            assert_eq!(created_body(&history, 3, Some(1)), expected);
        }
    }
}
