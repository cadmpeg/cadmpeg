// SPDX-License-Identifier: Apache-2.0
//! History state lookup, state pairs, and state reachability.

use std::collections::HashMap;

use super::fast_map::{FastMap, FastSet};
use crate::history_records::{AsmDeltaState, AsmHistory};

pub fn unique_history_state(
    histories: &[AsmHistory],
    state_id: i64,
) -> Option<(&AsmHistory, &AsmDeltaState)> {
    let mut matches = histories.iter().flat_map(|history| {
        let states = history.states().iter();
        states
            .filter(|state| state.state_id == state_id)
            .map(move |state| (history, state))
    });
    let state = matches.next()?;
    matches.next().is_none().then_some(state)
}

#[derive(Clone, Debug, Default)]
pub struct HistoryLinks(FastMap<i64, StateLink>);

#[derive(Clone, Copy, Debug)]
struct StateLink {
    index: usize,
    previous: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredecessorRule {
    TransitionOrHeader,
    HeaderOnly,
}

impl PredecessorRule {
    fn select(self, state: &AsmDeltaState, header: Option<i64>) -> Option<i64> {
        match self {
            Self::TransitionOrHeader => StateFollows::of(state, header).state(),
            Self::HeaderOnly => header,
        }
    }

    fn previous(self, history: &AsmHistory, state: &AsmDeltaState) -> Option<i64> {
        match self {
            Self::TransitionOrHeader => transition_or_header_previous_state_id(history, state),
            Self::HeaderOnly => header_previous_state_id(history, state),
        }
    }
}

impl HistoryLinks {
    pub fn new(history: &AsmHistory) -> Self {
        Self::new_with(history, PredecessorRule::TransitionOrHeader)
    }

    pub fn new_with(history: &AsmHistory, rule: PredecessorRule) -> Self {
        let states = history.states();
        let mut nodes = FastMap::with_capacity_and_hasher(
            states.len(),
            std::hash::BuildHasherDefault::default(),
        );
        let mut ids = nodes.clone();
        for (index, state) in states.iter().enumerate() {
            cadmpeg_core::decode::insert_unique(&mut nodes, state.node_index, index);
            cadmpeg_core::decode::insert_unique(&mut ids, state.state_id, index);
        }
        let links = ids.into_iter().filter_map(|(id, index)| {
            let state = &states[index?];
            let linked = state
                .next_ref
                .and_then(|node| nodes.get(&node).copied().flatten());
            let header = linked.map(|index| states[index].state_id);
            let previous = rule.select(state, header);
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

    pub fn state(&self, id: i64) -> Option<usize> {
        self.0.get(&id).map(|link| link.index)
    }

    pub fn previous(&self, id: i64) -> Option<i64> {
        self.0.get(&id)?.previous
    }

    pub fn pair(&self, id: i64, previous: i64) -> Option<(usize, usize)> {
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

pub fn pair_holders<'l>(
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

pub struct StateLookup<'a> {
    names: FastMap<&'a str, Option<usize>>,
    holders: FastMap<i64, Vec<usize>>,
    /// The number of histories that store each state id, once or more often.
    stores: FastMap<i64, usize>,
    histories: Vec<HistoryLinks>,
}

impl<'a> StateLookup<'a> {
    pub fn new(histories: &'a [AsmHistory]) -> Self {
        let mut names = FastMap::default();
        let mut holders = FastMap::<_, Vec<_>>::default();
        let mut stores = FastMap::<_, usize>::default();
        let mut links = Vec::new();
        for (h, history) in histories.iter().enumerate() {
            cadmpeg_core::decode::insert_unique(&mut names, history.id.as_str(), h);
            let held = HistoryLinks::new(history);
            for &id in held.0.keys() {
                holders.entry(id).or_default().push(h);
            }
            let ids = history.states().iter().map(|state| state.state_id);
            for id in ids.collect::<FastSet<_>>() {
                *stores.entry(id).or_default() += 1;
            }
            links.push(held);
        }
        Self {
            names,
            holders,
            stores,
            histories: links,
        }
    }

    pub fn named(&self, name: &str) -> Option<usize> {
        self.names.get(name).copied().flatten()
    }

    pub fn state(&self, history: usize, id: i64) -> Option<usize> {
        self.histories.get(history)?.state(id)
    }

    pub fn previous(&self, history: Option<usize>, id: i64) -> Option<i64> {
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

    /// Whether one history alone stores a state `id`.
    pub fn is_in_one_history(&self, id: i64) -> bool {
        self.stores.get(&id) == Some(&1)
    }

    pub fn candidates(&self, id: i64, previous: Option<i64>) -> Vec<usize> {
        let Some(holders) = self.holders.get(&id) else {
            return Vec::new();
        };
        let Some(previous) = previous else {
            return holders.clone();
        };
        let histories = holders.iter().map(|&h| (h, &self.histories[h]));
        pair_holders(histories, id, previous)
    }

    pub fn pair(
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

pub fn histories_of_scope<'a, S: ::std::hash::BuildHasher>(
    scope_id: &str,
    scope_histories: &HashMap<String, String, S>,
    histories: &'a [AsmHistory],
) -> &'a [AsmHistory] {
    let Some(bound) = scope_histories.get(scope_id) else {
        return histories;
    };
    bound_history_index(histories, bound)
        .map_or(&[], |index| std::slice::from_ref(&histories[index]))
}

pub fn scope_state_pair<'a>(
    scope: &crate::records::feature::scope::DesignParameterScope,
    histories: &'a [AsmHistory],
) -> Option<(&'a AsmHistory, &'a AsmDeltaState, &'a AsmDeltaState)> {
    unique_history_state_pair(
        histories,
        scope.history_state_id()?,
        effective_scope_previous_history_state_id(scope, histories)?,
    )
}

fn scope_previous_history_state_id_by(
    scope: &crate::records::feature::scope::DesignParameterScope,
    histories: &[AsmHistory],
    previous_id: fn(&AsmHistory, &AsmDeltaState) -> Option<i64>,
) -> Option<i64> {
    scope.previous_history_state_id().or_else(|| {
        let state_id = scope.history_state_id()?;
        let (history, state) = unique_history_state(histories, state_id)?;
        previous_id(history, state)
    })
}

pub fn effective_scope_previous_history_state_id(
    scope: &crate::records::feature::scope::DesignParameterScope,
    histories: &[AsmHistory],
) -> Option<i64> {
    scope_previous_history_state_id_by(scope, histories, transition_or_header_previous_state_id)
}

#[derive(Clone, Copy)]
pub struct ScopeStates {
    pub state_id: i64,
    pub history: HistoryPlacement,
    pub previous: PreviousState,
}

#[derive(Clone, Copy)]
pub enum HistoryPlacement {
    Bound(Option<usize>),
    Inferred(usize),
    Unresolved,
}

impl HistoryPlacement {
    pub fn index(self) -> Option<usize> {
        match self {
            Self::Bound(index) => index,
            Self::Inferred(index) => Some(index),
            Self::Unresolved => None,
        }
    }
}

#[derive(Clone, Copy)]
pub struct PlacedState {
    pub history: usize,
    pub state_id: i64,
}

#[derive(Clone, Copy)]
pub enum PreviousState {
    Linked(i64, PredecessorSource),
    Unheld,
    Unnamed,
    Conflicting(StateConflict),
}

#[derive(Clone, Copy)]
pub enum PredecessorSource {
    Stored,
    BoundHistory,
    OtherHolders(Option<usize>),
}

#[derive(Clone, Copy)]
pub enum StateConflict {
    Histories(i64, i64),
    TransitionAndHeader(i64, i64),
    HeldTwice,
}

enum StateFollows {
    Names(i64),
    Abstains,
    Contradicts(StateConflict),
}

impl StateFollows {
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

pub fn scope_states<S: ::std::hash::BuildHasher>(
    scope: &crate::records::feature::scope::DesignParameterScope,
    scope_histories: &HashMap<String, String, S>,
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

pub fn bound_history_index(histories: &[AsmHistory], id: &str) -> Option<usize> {
    crate::sole_position(histories, |history| history.id == id)
}

pub fn header_scope_previous_history_state_id(
    scope: &crate::records::feature::scope::DesignParameterScope,
    histories: &[AsmHistory],
) -> Option<i64> {
    scope_previous_history_state_id_by(scope, histories, header_previous_state_id)
}

pub fn unique_history_state_pair(
    histories: &[AsmHistory],
    state_id: i64,
    previous_state_id: i64,
) -> Option<(&AsmHistory, &AsmDeltaState, &AsmDeltaState)> {
    unique_state_pair_by(
        histories,
        state_id,
        previous_state_id,
        PredecessorRule::TransitionOrHeader,
    )
}

pub fn unique_header_history_state_pair(
    histories: &[AsmHistory],
    state_id: i64,
    previous_state_id: i64,
) -> Option<(&AsmHistory, &AsmDeltaState, &AsmDeltaState)> {
    unique_state_pair_by(
        histories,
        state_id,
        previous_state_id,
        PredecessorRule::HeaderOnly,
    )
}

pub fn unique_state_pair_by(
    histories: &[AsmHistory],
    state_id: i64,
    previous_state_id: i64,
    rule: PredecessorRule,
) -> Option<(&AsmHistory, &AsmDeltaState, &AsmDeltaState)> {
    let mut direct = histories
        .iter()
        .filter_map(|history| state_pair_by(history, state_id, previous_state_id, true, rule));
    if let Some(pair) = direct.next() {
        return direct.next().is_none().then_some(pair);
    }
    let mut matches = histories
        .iter()
        .filter_map(|history| state_pair_by(history, state_id, previous_state_id, false, rule));
    let pair = matches.next()?;
    matches.next().is_none().then_some(pair)
}

pub fn history_state_pair(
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
        PredecessorRule::TransitionOrHeader,
    )
}

pub fn state_pair_by(
    history: &AsmHistory,
    state_id: i64,
    previous_state_id: i64,
    require_direct: bool,
    rule: PredecessorRule,
) -> Option<(&AsmHistory, &AsmDeltaState, &AsmDeltaState)> {
    let states = history.states();
    let state = &states[crate::sole_position(states, |state| state.state_id == state_id)?];
    let is_direct = rule.previous(history, state) == Some(previous_state_id);
    if require_direct && !is_direct {
        return None;
    }
    let previous =
        &states[crate::sole_position(states, |state| state.state_id == previous_state_id)?];
    if !require_direct && !is_direct && !state_reaches_by(history, state, previous_state_id, rule) {
        return None;
    }
    Some((history, state, previous))
}

pub fn insert_scope_history_binding<S: ::std::hash::BuildHasher>(
    resolved: &mut HashMap<String, String, S>,
    scope_id: &str,
    history_id: &str,
) {
    let scope = scope_id.to_owned();
    let history = history_id.to_owned();
    resolved.insert(scope, history);
}

pub fn history_state_reaches(
    history: &AsmHistory,
    state: &AsmDeltaState,
    previous_state_id: i64,
) -> bool {
    state_reaches_by(
        history,
        state,
        previous_state_id,
        PredecessorRule::TransitionOrHeader,
    )
}

pub fn state_reaches_by(
    history: &AsmHistory,
    state: &AsmDeltaState,
    previous_state_id: i64,
    rule: PredecessorRule,
) -> bool {
    if state.state_id == previous_state_id {
        return true;
    }
    let Some(next) = rule.previous(history, state) else {
        return false;
    };
    if next == previous_state_id {
        return crate::sole_position(history.states(), |s| s.state_id == previous_state_id)
            .is_some();
    }
    HistoryLinks::new_with(history, rule)
        .pair(next, previous_state_id)
        .is_some()
}

pub fn header_previous_state_id(history: &AsmHistory, state: &AsmDeltaState) -> Option<i64> {
    state.next_ref.and_then(|node_index| {
        let mut states = history
            .states()
            .iter()
            .filter(|candidate| candidate.node_index == node_index);
        let previous = states.next()?;
        states.next().is_none().then_some(previous.state_id)
    })
}

pub fn transition_or_header_previous_state_id(
    history: &AsmHistory,
    state: &AsmDeltaState,
) -> Option<i64> {
    StateFollows::of(state, header_previous_state_id(history, state)).state()
}

pub fn history_state_index(history: &AsmHistory) -> FastMap<i64, Option<&AsmDeltaState>> {
    let mut states = FastMap::with_capacity_and_hasher(
        history.states().len(),
        cadmpeg_ir::identity_hash::FastBuildHasher::default(),
    );
    for state in history.states() {
        cadmpeg_core::decode::insert_unique(&mut states, state.state_id, state);
    }
    states
}

pub fn inserts_body(state: &crate::history_records::AsmDeltaState, slot: i64) -> bool {
    state
        .transition
        .as_ref()
        .is_some_and(|transition| transition.topology.bodies.inserted.contains(&slot))
}

pub fn updates_body(state: &crate::history_records::AsmDeltaState, slot: i64) -> bool {
    state
        .transition
        .as_ref()
        .is_some_and(|transition| transition.topology.bodies.updated.contains(&slot))
}
