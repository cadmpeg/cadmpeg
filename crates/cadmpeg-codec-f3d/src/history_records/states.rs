// SPDX-License-Identifier: Apache-2.0
//! History state lookup, state pairs, and state reachability.

use super::fast_map::FastMap;
use crate::history_records::{AsmDeltaState, AsmHistory};
use std::collections::HashMap;

pub(crate) fn unique_history_state(
    histories: &[AsmHistory],
    state_id: i64,
) -> Option<(&AsmHistory, &AsmDeltaState)> {
    let mut matches = histories.iter().filter_map(|history| {
        let mut states = history
            .states()
            .iter()
            .filter(|state| state.state_id == state_id);
        let state = states.next()?;
        states.next().is_none().then_some((history, state))
    });
    let state = matches.next()?;
    matches.next().is_none().then_some(state)
}

/// State ids are local to a history. Only unique states participate in pairs,
/// and a direct link in any history takes priority over longer chains.
pub(crate) struct StateLookup<'a> {
    names: FastMap<&'a str, Option<usize>>,
    holders: FastMap<i64, Vec<usize>>,
    states: Vec<FastMap<i64, StateLink>>,
}

struct StateLink {
    index: usize,
    previous: Option<i64>,
}

impl<'a> StateLookup<'a> {
    pub(crate) fn new(histories: &'a [AsmHistory]) -> Self {
        let mut names = FastMap::default();
        let mut holders = FastMap::<_, Vec<_>>::default();
        let mut states = Vec::new();
        for (h, history) in histories.iter().enumerate() {
            names
                .entry(history.id.as_str())
                .and_modify(|v| *v = None)
                .or_insert(Some(h));
            let mut nodes = FastMap::default();
            let mut ids = FastMap::default();
            for (index, state) in history.states().iter().enumerate() {
                nodes
                    .entry(state.node_index)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(state.state_id));
                ids.entry(state.state_id)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(index));
            }
            let mut links = FastMap::default();
            for (id, index) in ids {
                let Some(index) = index else { continue };
                let state = &history.states()[index];
                let linked = state
                    .next_ref
                    .and_then(|node| nodes.get(&node).copied().flatten());
                let previous = reconcile_previous(state, linked);
                links.insert(id, StateLink { index, previous });
                holders.entry(id).or_default().push(h);
            }
            states.push(links);
        }
        Self {
            names,
            holders,
            states,
        }
    }

    pub(crate) fn named(&self, name: &str) -> Option<usize> {
        self.names.get(name).copied().flatten()
    }

    pub(crate) fn previous(&self, history: Option<usize>, id: i64) -> Option<i64> {
        let h = match history {
            Some(h) => h,
            None => {
                let &[h] = self.holders.get(&id)?.as_slice() else {
                    return None;
                };
                h
            }
        };
        self.states[h].get(&id)?.previous
    }

    fn reaches(&self, h: usize, mut id: i64, previous: i64) -> bool {
        let states = &self.states[h];
        if !states.contains_key(&previous) {
            return false;
        }
        for _ in 0..states.len() {
            if id == previous {
                return true;
            }
            let Some(next) = states.get(&id).and_then(|link| link.previous) else {
                return false;
            };
            id = next;
        }
        false
    }

    pub(crate) fn candidates(&self, id: i64, previous: Option<i64>) -> Vec<usize> {
        let Some(holders) = self.holders.get(&id) else {
            return Vec::new();
        };
        let Some(previous) = previous else {
            return holders.clone();
        };
        let direct = holders
            .iter()
            .copied()
            .filter(|&h| {
                self.states[h][&id].previous == Some(previous)
                    && self.states[h].contains_key(&previous)
            })
            .collect::<Vec<_>>();
        if direct.is_empty() {
            holders
                .iter()
                .copied()
                .filter(|&h| self.reaches(h, id, previous))
                .collect()
        } else {
            direct
        }
    }

    pub(crate) fn pair(
        &self,
        history: Option<usize>,
        id: i64,
        previous: i64,
    ) -> Option<(usize, usize, usize)> {
        let h = match history {
            Some(h) => {
                if !self.reaches(h, id, previous) {
                    return None;
                }
                h
            }
            None => {
                let candidates = self.candidates(id, Some(previous));
                let &[h] = candidates.as_slice() else {
                    return None;
                };
                h
            }
        };
        let states = &self.states[h];
        Some((h, states[&id].index, states[&previous].index))
    }
}

/// Read the scope's predecessor, else the bound transition predecessor, else
/// the raw `next` link. Reject disagreement between the transition and link.
pub(crate) fn effective_scope_previous_history_state_id(
    scope: &crate::records::feature::scope::DesignParameterScope,
    histories: &[AsmHistory],
) -> Option<i64> {
    scope.previous_history_state_id().or_else(|| {
        let state_id = scope.history_state_id()?;
        let (history, state) = unique_history_state(histories, state_id)?;
        transition_or_header_previous_state_id(history, state)
    })
}

/// The history state a scope produces and the state it follows.
#[derive(Clone, Copy)]
pub(crate) struct ScopeStates {
    pub(crate) state_id: i64,
    pub(crate) history: HistoryPlacement,
    pub(crate) previous: PreviousState,
}

#[derive(Clone, Copy)]
pub(crate) enum HistoryPlacement {
    Bound(Option<usize>),
    Inferred(usize),
    Unresolved,
}

impl HistoryPlacement {
    pub(crate) fn index(self) -> Option<usize> {
        match self {
            Self::Bound(index) => index,
            Self::Inferred(index) => Some(index),
            Self::Unresolved => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PlacedState {
    pub(crate) history: usize,
    pub(crate) state_id: i64,
}

/// The state that a scope's history state follows.
#[derive(Clone, Copy)]
pub(crate) enum PreviousState {
    Linked(i64, PredecessorSource),
    /// No history holds the history state.
    Unheld,
    /// The histories that hold the history state link it to no state.
    Unnamed,
    /// The histories link the history state to more than one state.
    Conflicting(StateConflict),
}

#[derive(Clone, Copy)]
pub(crate) enum PredecessorSource {
    Stored,
    BoundHistory,
    OtherHolders(Option<usize>),
}

#[derive(Clone, Copy)]
pub(crate) enum StateConflict {
    /// Two histories link the state to these two states.
    Histories(i64, i64),
    /// One history links the state to the first state by its transition and
    /// to the second by its header.
    TransitionAndHeader(i64, i64),
    /// One history holds the state twice.
    HeldTwice,
}

/// What one history that holds a state links it to.
enum HistoryLink {
    Names(i64),
    Abstains,
    Contradicts(StateConflict),
}

fn history_link(history: &AsmHistory, state_id: i64) -> Option<HistoryLink> {
    let mut states = history
        .states()
        .iter()
        .filter(|state| state.state_id == state_id);
    let state = states.next()?;
    if states.next().is_some() {
        return Some(HistoryLink::Contradicts(StateConflict::HeldTwice));
    }
    let transition = state
        .transition
        .as_ref()
        .and_then(|transition| transition.previous_state_id);
    Some(
        match (transition, header_previous_state_id(history, state)) {
            (Some(transition), Some(header)) if transition != header => {
                HistoryLink::Contradicts(StateConflict::TransitionAndHeader(transition, header))
            }
            (Some(previous_state_id), _) | (None, Some(previous_state_id)) => {
                HistoryLink::Names(previous_state_id)
            }
            (None, None) => HistoryLink::Abstains,
        },
    )
}

/// The state to which `histories` link `state_id`. A history that links it
/// to no state abstains.
fn linked_previous_state<'h>(
    histories: impl Iterator<Item = (usize, &'h AsmHistory)>,
    state_id: i64,
    mut previous: PreviousState,
    bound: bool,
) -> (PreviousState, Option<usize>) {
    let mut holder = None;
    let mut multiple = false;
    for (index, history) in histories {
        if matches!(previous, PreviousState::Conflicting(_)) {
            if bound || multiple {
                break;
            }
            if history
                .states()
                .iter()
                .any(|state| state.state_id == state_id)
            {
                multiple = true;
                break;
            }
            continue;
        }
        let Some(link) = history_link(history, state_id) else {
            continue;
        };
        multiple |= holder.replace(index).is_some();
        previous = match (previous, link) {
            (_, HistoryLink::Contradicts(conflict)) => PreviousState::Conflicting(conflict),
            (PreviousState::Conflicting(_), _) => previous,
            (PreviousState::Linked(first, _), HistoryLink::Names(second)) if first != second => {
                PreviousState::Conflicting(StateConflict::Histories(first, second))
            }
            (
                PreviousState::Linked(state, PredecessorSource::OtherHolders(_)),
                HistoryLink::Names(_),
            ) => PreviousState::Linked(state, PredecessorSource::OtherHolders(None)),
            (PreviousState::Linked(..), _) => previous,
            (PreviousState::Unheld | PreviousState::Unnamed, HistoryLink::Names(state)) => {
                let source = if bound {
                    PredecessorSource::BoundHistory
                } else {
                    PredecessorSource::OtherHolders(Some(index))
                };
                PreviousState::Linked(state, source)
            }
            (PreviousState::Unheld | PreviousState::Unnamed, HistoryLink::Abstains) => {
                PreviousState::Unnamed
            }
        };
    }
    (previous, holder.filter(|_| !multiple))
}

/// Read the scope's states. Its previous state is the stored one, else the
/// state to which the histories with the scope's bound history id link its
/// state, else the state to which every history that holds its state links
/// it.
pub(crate) fn scope_states(
    scope: &crate::records::feature::scope::DesignParameterScope,
    scope_histories: &HashMap<String, String>,
    histories: &[AsmHistory],
) -> Option<ScopeStates> {
    let state_id = scope.history_state_id()?;
    let named = scope.previous_history_state_id();
    let indexed = || histories.iter().enumerate();
    let (history, previous) = if let Some(bound) = scope_histories.get(&scope.id) {
        let bound_histories = || indexed().filter(|(_, history)| &history.id == bound);
        let history = bound_history_index(histories, bound);
        let previous = if let Some(previous) = named {
            PreviousState::Linked(previous, PredecessorSource::Stored)
        } else {
            let (previous, _) =
                linked_previous_state(bound_histories(), state_id, PreviousState::Unheld, true);
            match previous {
                PreviousState::Linked(..) | PreviousState::Conflicting(_) => previous,
                PreviousState::Unheld | PreviousState::Unnamed => {
                    linked_previous_state(
                        indexed().filter(|(_, history)| &history.id != bound),
                        state_id,
                        previous,
                        false,
                    )
                    .0
                }
            }
        };
        (HistoryPlacement::Bound(history), previous)
    } else if let Some(previous) = named {
        let mut holders = indexed().filter(|(_, history)| {
            history
                .states()
                .iter()
                .any(|state| state.state_id == state_id)
        });
        let history = holders
            .next()
            .filter(|_| holders.next().is_none())
            .map_or(HistoryPlacement::Unresolved, |(index, _)| {
                HistoryPlacement::Inferred(index)
            });
        (
            history,
            PreviousState::Linked(previous, PredecessorSource::Stored),
        )
    } else {
        let (previous, holder) =
            linked_previous_state(indexed(), state_id, PreviousState::Unheld, false);
        (
            holder.map_or(HistoryPlacement::Unresolved, HistoryPlacement::Inferred),
            previous,
        )
    };
    Some(ScopeStates {
        state_id,
        history,
        previous,
    })
}

pub(crate) fn bound_history_index(histories: &[AsmHistory], id: &str) -> Option<usize> {
    let mut matching = histories
        .iter()
        .enumerate()
        .filter(|(_, history)| history.id == id);
    let (index, _) = matching.next()?;
    matching.next().is_none().then_some(index)
}

/// Read the scope's predecessor, else its history header predecessor.
/// History reads use only `state_id`, `node_index`, and `next_ref`, so the
/// result does not depend on history binding.
pub(crate) fn header_scope_previous_history_state_id(
    scope: &crate::records::feature::scope::DesignParameterScope,
    histories: &[AsmHistory],
) -> Option<i64> {
    scope.previous_history_state_id().or_else(|| {
        let (history, state) = unique_history_state(histories, scope.history_state_id()?)?;
        header_previous_state_id(history, state)
    })
}

pub(crate) fn unique_history_state_pair(
    histories: &[AsmHistory],
    state_id: i64,
    previous_state_id: i64,
) -> Option<(&AsmHistory, &AsmDeltaState, &AsmDeltaState)> {
    unique_state_pair_by(
        histories,
        state_id,
        previous_state_id,
        transition_or_header_previous_state_id,
    )
}

/// Resolve one state pair through history header links.
/// Read only `state_id`, `node_index`, and `next_ref`, so the result does not
/// depend on history binding.
pub(crate) fn unique_header_history_state_pair(
    histories: &[AsmHistory],
    state_id: i64,
    previous_state_id: i64,
) -> Option<(&AsmHistory, &AsmDeltaState, &AsmDeltaState)> {
    unique_state_pair_by(
        histories,
        state_id,
        previous_state_id,
        header_previous_state_id,
    )
}

pub(crate) fn unique_state_pair_by(
    histories: &[AsmHistory],
    state_id: i64,
    previous_state_id: i64,
    predecessor: fn(&AsmHistory, &AsmDeltaState) -> Option<i64>,
) -> Option<(&AsmHistory, &AsmDeltaState, &AsmDeltaState)> {
    let mut direct = histories.iter().filter_map(|history| {
        state_pair_by(history, state_id, previous_state_id, true, predecessor)
    });
    if let Some(pair) = direct.next() {
        return direct.next().is_none().then_some(pair);
    }
    let mut matches = histories.iter().filter_map(|history| {
        state_pair_by(history, state_id, previous_state_id, false, predecessor)
    });
    let pair = matches.next()?;
    matches.next().is_none().then_some(pair)
}

pub(crate) fn history_state_pair(
    history: &AsmHistory,
    state_id: i64,
    previous_state_id: i64,
    require_direct: bool,
) -> Option<(&AsmHistory, &AsmDeltaState, &AsmDeltaState)> {
    state_pair_by(
        history,
        state_id,
        previous_state_id,
        require_direct,
        transition_or_header_previous_state_id,
    )
}

pub(crate) fn state_pair_by(
    history: &AsmHistory,
    state_id: i64,
    previous_state_id: i64,
    require_direct: bool,
    predecessor: fn(&AsmHistory, &AsmDeltaState) -> Option<i64>,
) -> Option<(&AsmHistory, &AsmDeltaState, &AsmDeltaState)> {
    let mut states = history
        .states()
        .iter()
        .filter(|state| state.state_id == state_id);
    let state = states.next()?;
    if states.next().is_some()
        || (require_direct && predecessor(history, state) != Some(previous_state_id))
    {
        return None;
    }
    let mut previous_states = history
        .states()
        .iter()
        .filter(|state| state.state_id == previous_state_id);
    let previous = previous_states.next()?;
    if previous_states.next().is_some()
        || (!require_direct && !state_reaches_by(history, state, previous_state_id, predecessor))
    {
        return None;
    }
    Some((history, state, previous))
}

/// Return the one ASM history bound to a Design scope.
pub(crate) fn bound_scope_history<'a>(
    scope_id: &str,
    scope_histories: &HashMap<String, String>,
    histories: &'a [AsmHistory],
) -> Option<&'a AsmHistory> {
    let history_id = scope_histories.get(scope_id)?;
    let mut matches = histories.iter().filter(|history| &history.id == history_id);
    let history = matches.next()?;
    matches.next().is_none().then_some(history)
}

pub(crate) fn bound_history_state_pair<'a>(
    scope_id: &str,
    state_id: i64,
    previous_state_id: i64,
    scope_histories: &HashMap<String, String>,
    histories: &'a [AsmHistory],
) -> Option<(&'a AsmHistory, &'a AsmDeltaState, &'a AsmDeltaState)> {
    history_state_pair(
        bound_scope_history(scope_id, scope_histories, histories)?,
        state_id,
        previous_state_id,
        false,
    )
}

pub(crate) fn insert_scope_history_binding(
    resolved: &mut HashMap<String, String>,
    scope_id: &str,
    history_id: &str,
) {
    let scope = scope_id.to_owned();
    let history = history_id.to_owned();
    resolved.insert(scope, history);
}

pub(crate) fn history_state_reaches(
    history: &AsmHistory,
    state: &AsmDeltaState,
    previous_state_id: i64,
) -> bool {
    if state.state_id == previous_state_id {
        return true;
    }
    let Some(next) = transition_or_header_previous_state_id(history, state) else {
        return false;
    };
    StateLookup::new(std::slice::from_ref(history)).reaches(0, next, previous_state_id)
}

pub(crate) fn state_reaches_by(
    history: &AsmHistory,
    state: &AsmDeltaState,
    previous_state_id: i64,
    predecessor: fn(&AsmHistory, &AsmDeltaState) -> Option<i64>,
) -> bool {
    let mut current = state;
    let mut states = None;
    for _ in 0..=history.states().len() {
        if current.state_id == previous_state_id {
            return true;
        }
        let Some(previous_state_id) = predecessor(history, current) else {
            return false;
        };
        let index = states.get_or_insert_with(|| history_state_index(history));
        let Some(Some(previous)) = index.remove(&previous_state_id) else {
            return false;
        };
        current = previous;
    }
    false
}

/// Read the unique predecessor through the history header's `next` link.
/// Read only `state_id`, `node_index`, and `next_ref`, so the result does not
/// depend on history binding.
pub(crate) fn header_previous_state_id(history: &AsmHistory, state: &AsmDeltaState) -> Option<i64> {
    state.next_ref.and_then(|node_index| {
        let mut states = history
            .states()
            .iter()
            .filter(|candidate| candidate.node_index == node_index);
        let previous = states.next()?;
        states.next().is_none().then_some(previous.state_id)
    })
}

/// Read the bound transition predecessor, else the raw `next` link.
/// Reject disagreement between the transition predecessor and the header link.
pub(crate) fn transition_or_header_previous_state_id(
    history: &AsmHistory,
    state: &AsmDeltaState,
) -> Option<i64> {
    let linked = header_previous_state_id(history, state);
    reconcile_previous(state, linked)
}

fn reconcile_previous(state: &AsmDeltaState, linked: Option<i64>) -> Option<i64> {
    let derived = state
        .transition
        .as_ref()
        .and_then(|transition| transition.previous_state_id);
    match (derived, linked) {
        (Some(derived), Some(linked)) if derived != linked => None,
        (Some(derived), _) => Some(derived),
        (None, Some(linked)) => Some(linked),
        (None, None) => None,
    }
}

pub(crate) fn history_state_index(history: &AsmHistory) -> HashMap<i64, Option<&AsmDeltaState>> {
    let mut states = HashMap::new();
    for state in history.states() {
        states
            .entry(state.state_id)
            .and_modify(|state| *state = None)
            .or_insert(Some(state));
    }
    states
}

#[cfg(test)]
pub(crate) fn inserts_body(state: &crate::history_records::AsmDeltaState, slot: i64) -> bool {
    state
        .transition
        .as_ref()
        .is_some_and(|transition| transition.topology.bodies.inserted.contains(&slot))
}

#[cfg(test)]
pub(crate) fn updates_body(state: &crate::history_records::AsmDeltaState, slot: i64) -> bool {
    state
        .transition
        .as_ref()
        .is_some_and(|transition| transition.topology.bodies.updated.contains(&slot))
}
