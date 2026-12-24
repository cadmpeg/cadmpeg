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

/// The states that a history holds once, by their id, each with the state that
/// it follows.
#[derive(Clone, Debug, Default)]
pub(crate) struct HistoryLinks(FastMap<i64, StateLink>);

#[derive(Clone, Copy, Debug)]
struct StateLink {
    index: usize,
    previous: Option<i64>,
}

impl HistoryLinks {
    pub(crate) fn new(history: &AsmHistory) -> Self {
        let states = history.states();
        let mut nodes = FastMap::with_capacity_and_hasher(
            states.len(),
            std::hash::BuildHasherDefault::default(),
        );
        let mut ids = nodes.clone();
        for (index, state) in states.iter().enumerate() {
            nodes
                .entry(state.node_index)
                .and_modify(|held| *held = None)
                .or_insert(Some(index));
            ids.entry(state.state_id)
                .and_modify(|held| *held = None)
                .or_insert(Some(index));
        }
        let links = ids.into_iter().filter_map(|(id, index)| {
            let state = &states[index?];
            let linked = state
                .next_ref
                .and_then(|node| nodes.get(&node).copied().flatten());
            let header = linked.map(|index| states[index].state_id);
            let previous = StateFollows::of(state, header).state();
            Some((
                id,
                StateLink {
                    index: index?,
                    previous,
                },
            ))
        });
        Self(links.collect())
    }

    /// The index of the state `id` in the history.
    pub(crate) fn state(&self, id: i64) -> Option<usize> {
        self.0.get(&id).map(|link| link.index)
    }

    /// The state that the state `id` follows.
    pub(crate) fn previous(&self, id: i64) -> Option<i64> {
        self.0.get(&id)?.previous
    }

    /// The indexes of the state `id` and of the state `previous`, from which
    /// a chain of states leads to `id`.
    pub(crate) fn pair(&self, id: i64, previous: i64) -> Option<(usize, usize)> {
        let pair = (self.state(id)?, self.state(previous)?);
        let mut current = id;
        for _ in 0..self.0.len() {
            if current == previous {
                return Some(pair);
            }
            current = self.previous(current)?;
        }
        None
    }

    fn follows(&self, id: i64, previous: i64) -> bool {
        self.previous(id) == Some(previous) && self.0.contains_key(&previous)
    }
}

/// The histories in which the state `id` follows the state `previous`, else
/// those in which a chain of states leads from `previous` to `id`.
pub(crate) fn pair_holders<'l>(
    histories: impl Iterator<Item = (usize, &'l HistoryLinks)> + Clone,
    id: i64,
    previous: i64,
) -> Vec<usize> {
    let direct = histories
        .clone()
        .filter(|(_, links)| links.follows(id, previous))
        .map(|(history, _)| history)
        .collect::<Vec<_>>();
    if !direct.is_empty() {
        return direct;
    }
    histories
        .filter(|(_, links)| links.pair(id, previous).is_some())
        .map(|(history, _)| history)
        .collect()
}

/// State ids are local to a history. Only unique states participate in pairs,
/// and a direct link in any history takes priority over longer chains.
pub(crate) struct StateLookup<'a> {
    names: FastMap<&'a str, Option<usize>>,
    holders: FastMap<i64, Vec<usize>>,
    histories: Vec<HistoryLinks>,
}

impl<'a> StateLookup<'a> {
    pub(crate) fn new(histories: &'a [AsmHistory]) -> Self {
        let mut names = FastMap::default();
        let mut holders = FastMap::<_, Vec<_>>::default();
        let mut links = Vec::new();
        for (h, history) in histories.iter().enumerate() {
            names
                .entry(history.id.as_str())
                .and_modify(|v| *v = None)
                .or_insert(Some(h));
            let held = HistoryLinks::new(history);
            for &id in held.0.keys() {
                holders.entry(id).or_default().push(h);
            }
            links.push(held);
        }
        Self {
            names,
            holders,
            histories: links,
        }
    }

    pub(crate) fn named(&self, name: &str) -> Option<usize> {
        self.names.get(name).copied().flatten()
    }

    /// The index in `history` of the state `id` that it holds once.
    pub(crate) fn state(&self, history: usize, id: i64) -> Option<usize> {
        self.histories.get(history)?.state(id)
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
        self.histories[h].previous(id)
    }

    pub(crate) fn candidates(&self, id: i64, previous: Option<i64>) -> Vec<usize> {
        let Some(holders) = self.holders.get(&id) else {
            return Vec::new();
        };
        let Some(previous) = previous else {
            return holders.clone();
        };
        let histories = holders.iter().map(|&h| (h, &self.histories[h]));
        pair_holders(histories, id, previous)
    }

    pub(crate) fn pair(
        &self,
        history: Option<usize>,
        id: i64,
        previous: i64,
    ) -> Option<(usize, usize, usize)> {
        let h = match history {
            Some(h) => h,
            None => {
                let candidates = self.candidates(id, Some(previous));
                let &[h] = candidates.as_slice() else {
                    return None;
                };
                h
            }
        };
        let (state, previous) = self.histories[h].pair(id, previous)?;
        Some((h, state, previous))
    }
}

/// The histories that can hold the states of the scope `scope_id`: the one
/// that it is bound to, or each one where it is bound to none. None where its
/// binding does not name one history.
pub(crate) fn histories_of_scope<'a>(
    scope_id: &str,
    scope_histories: &HashMap<String, String>,
    histories: &'a [AsmHistory],
) -> &'a [AsmHistory] {
    let Some(bound) = scope_histories.get(scope_id) else {
        return histories;
    };
    bound_history_index(histories, bound)
        .map_or(&[], |index| std::slice::from_ref(&histories[index]))
}

/// The state of a scope and the state that it follows, in the one history of
/// `histories` that links them. `histories` are those of [`histories_of_scope`].
pub(crate) fn scope_state_pair<'a>(
    scope: &crate::records::feature::scope::DesignParameterScope,
    histories: &'a [AsmHistory],
) -> Option<(&'a AsmHistory, &'a AsmDeltaState, &'a AsmDeltaState)> {
    unique_history_state_pair(
        histories,
        scope.history_state_id()?,
        effective_scope_previous_history_state_id(scope, histories)?,
    )
}

/// Read the scope's predecessor, else the bound transition predecessor, else
/// the raw `next` link. Reject disagreement between the transition and link.
/// `histories` are those of [`histories_of_scope`].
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

/// The state that the transition and the header of a state say it follows.
enum StateFollows {
    Names(i64),
    Abstains,
    Contradicts(StateConflict),
}

impl StateFollows {
    /// `header` is the state that the header of `state` links it to.
    fn of(state: &AsmDeltaState, header: Option<i64>) -> Self {
        let transition = state
            .transition
            .as_ref()
            .and_then(|transition| transition.previous_state_id);
        match (transition, header) {
            (Some(transition), Some(header)) if transition != header => {
                Self::Contradicts(StateConflict::TransitionAndHeader(transition, header))
            }
            (Some(previous), _) | (None, Some(previous)) => Self::Names(previous),
            (None, None) => Self::Abstains,
        }
    }

    fn state(self) -> Option<i64> {
        match self {
            Self::Names(previous) => Some(previous),
            Self::Abstains | Self::Contradicts(_) => None,
        }
    }
}

fn state_follows(history: &AsmHistory, state_id: i64) -> Option<StateFollows> {
    let mut states = history
        .states()
        .iter()
        .filter(|state| state.state_id == state_id);
    let state = states.next()?;
    if states.next().is_some() {
        return Some(StateFollows::Contradicts(StateConflict::HeldTwice));
    }
    Some(StateFollows::of(
        state,
        header_previous_state_id(history, state),
    ))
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
        let Some(link) = state_follows(history, state_id) else {
            continue;
        };
        multiple |= holder.replace(index).is_some();
        previous = match (previous, link) {
            (_, StateFollows::Contradicts(conflict)) => PreviousState::Conflicting(conflict),
            (PreviousState::Conflicting(_), _) => previous,
            (PreviousState::Linked(first, _), StateFollows::Names(second)) if first != second => {
                PreviousState::Conflicting(StateConflict::Histories(first, second))
            }
            (
                PreviousState::Linked(state, PredecessorSource::OtherHolders(_)),
                StateFollows::Names(_),
            ) => PreviousState::Linked(state, PredecessorSource::OtherHolders(None)),
            (PreviousState::Linked(..), _) => previous,
            (PreviousState::Unheld | PreviousState::Unnamed, StateFollows::Names(state)) => {
                let source = if bound {
                    PredecessorSource::BoundHistory
                } else {
                    PredecessorSource::OtherHolders(Some(index))
                };
                PreviousState::Linked(state, source)
            }
            (PreviousState::Unheld | PreviousState::Unnamed, StateFollows::Abstains) => {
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
    HistoryLinks::new(history)
        .pair(next, previous_state_id)
        .is_some()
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
    StateFollows::of(state, header_previous_state_id(history, state)).state()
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
