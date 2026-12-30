// SPDX-License-Identifier: Apache-2.0
//! History state lookup, state pairs, and state reachability.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use super::fast_map::FastMap;
use crate::history_records::{AsmDeltaState, AsmHistory};

/// The state `state_id` of the one history that holds it, once.
pub fn unique_history_state(
    histories: &[AsmHistory],
    state_id: i64,
) -> Option<(&AsmHistory, &AsmDeltaState)> {
    let mut holders = histories
        .iter()
        .filter(|history| history.links().holds(state_id));
    let history = holders.next()?;
    if holders.next().is_some() {
        return None;
    }
    Some((history, history.state_by_id(state_id)?))
}

/// The states of one history by state id, each with the state that it names
/// as its previous one. `None` stands for an id that more than one state has.
#[derive(Clone, Debug, Default)]
pub struct HistoryLinks(FastMap<i64, Option<StateLink>>);

#[derive(Clone, Copy, Debug)]
struct StateLink {
    index: usize,
    follows: StateFollows,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredecessorRule {
    TransitionOrHeader,
    HeaderOnly,
}

impl AsmHistory {
    pub fn links(&self) -> &HistoryLinks {
        self.links_by(PredecessorRule::TransitionOrHeader)
    }

    pub fn links_by(&self, rule: PredecessorRule) -> &HistoryLinks {
        self.materialized
            .links(rule)
            .get_or_init(|| HistoryLinks::new(self, rule))
    }

    /// The one state of this history with the id `state_id`.
    pub fn state_by_id(&self, state_id: i64) -> Option<&AsmDeltaState> {
        self.states().get(self.links().state(state_id)?)
    }
}

impl HistoryLinks {
    fn new(history: &AsmHistory, rule: PredecessorRule) -> Self {
        let states = history.states();
        let mut nodes = FastMap::with_capacity_and_hasher(
            states.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for state in states {
            cadmpeg_core::decode::insert_unique(&mut nodes, state.node_index, state.state_id);
        }
        let mut links = FastMap::with_capacity_and_hasher(
            states.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for (index, state) in states.iter().enumerate() {
            let header = state
                .next_ref
                .and_then(|node| nodes.get(&node).copied().flatten());
            let transition = state
                .transition
                .as_ref()
                .filter(|_| rule == PredecessorRule::TransitionOrHeader)
                .and_then(|transition| transition.previous_state_id);
            let link = StateLink {
                index,
                follows: StateFollows::of(transition, header),
            };
            cadmpeg_core::decode::insert_unique(&mut links, state.state_id, link);
        }
        Self(links)
    }

    /// Whether one or more states have the id.
    pub fn holds(&self, id: i64) -> bool {
        self.0.contains_key(&id)
    }

    /// Whether more than one state has the id.
    pub fn repeats(&self, id: i64) -> bool {
        matches!(self.0.get(&id), Some(None))
    }

    fn link(&self, id: i64) -> Option<StateLink> {
        self.0.get(&id).copied().flatten()
    }

    pub fn state(&self, id: i64) -> Option<usize> {
        self.link(id).map(|link| link.index)
    }

    pub fn previous(&self, id: i64) -> Option<i64> {
        self.link(id)?.follows.state()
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
        self.previous(id) == Some(previous) && self.state(previous).is_some()
    }
}

/// The previous state that the histories which hold the state `id` agree on.
pub fn agreed_previous<'l>(
    histories: impl Iterator<Item = &'l HistoryLinks>,
    id: i64,
) -> Option<i64> {
    match linked_previous_state(histories.enumerate(), id, PreviousState::Unheld, false).0 {
        PreviousState::Linked(previous, _) => Some(previous),
        PreviousState::Unheld | PreviousState::Unnamed | PreviousState::Conflicting(_) => None,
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
    /// Whether a state id is stored more than once (`false` = once, `true` = multiple).
    stores: FastMap<i64, bool>,
    histories: &'a [AsmHistory],
}

impl<'a> StateLookup<'a> {
    pub fn new(histories: &'a [AsmHistory]) -> Self {
        let mut names = FastMap::default();
        let mut holders = FastMap::<_, Vec<_>>::default();
        let mut stores = FastMap::<_, bool>::default();
        for (h, history) in histories.iter().enumerate() {
            cadmpeg_core::decode::insert_unique(&mut names, history.id.as_str(), h);
            for (&id, link) in &history.links().0 {
                stores
                    .entry(id)
                    .and_modify(|multiple| *multiple = true)
                    .or_insert(false);
                if link.is_some() {
                    holders.entry(id).or_default().push(h);
                }
            }
        }
        Self {
            names,
            holders,
            stores,
            histories,
        }
    }

    pub fn named(&self, name: &str) -> Option<usize> {
        self.names.get(name).copied().flatten()
    }

    pub fn state(&self, history: usize, id: i64) -> Option<usize> {
        self.histories.get(history)?.links().state(id)
    }

    pub fn previous(&self, history: Option<usize>, id: i64) -> Option<i64> {
        match history {
            Some(history) => self.histories[history].links().previous(id),
            None => agreed_previous(self.histories.iter().map(AsmHistory::links), id),
        }
    }

    /// Whether one history alone stores a state `id`.
    pub fn is_in_one_history(&self, id: i64) -> bool {
        self.stores.get(&id) == Some(&false)
    }

    pub fn candidates(&self, id: i64, previous: Option<i64>) -> Vec<usize> {
        let Some(holders) = self.holders.get(&id) else {
            return Vec::new();
        };
        let Some(previous) = previous else {
            return holders.clone();
        };
        let histories = holders.iter().map(|&h| (h, self.histories[h].links()));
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
        let (state, previous) = self.histories[h].links().pair(id, previous)?;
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
    rule: PredecessorRule,
) -> Option<i64> {
    scope.previous_history_state_id().or_else(|| {
        let links = histories.iter().map(|history| history.links_by(rule));
        agreed_previous(links, scope.history_state_id()?)
    })
}

pub fn effective_scope_previous_history_state_id(
    scope: &crate::records::feature::scope::DesignParameterScope,
    histories: &[AsmHistory],
) -> Option<i64> {
    scope_previous_history_state_id_by(scope, histories, PredecessorRule::TransitionOrHeader)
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

#[derive(Clone, Copy, Debug)]
pub enum StateConflict {
    Histories(i64, i64),
    TransitionAndHeader(i64, i64),
    HeldTwice,
}

#[derive(Clone, Copy, Debug)]
enum StateFollows {
    Names(i64),
    Abstains,
    Contradicts(StateConflict),
}

impl StateFollows {
    fn of(transition: Option<i64>, header: Option<i64>) -> Self {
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

fn linked_previous_state<'h>(
    histories: impl Iterator<Item = (usize, &'h HistoryLinks)>,
    state_id: i64,
    mut previous: PreviousState,
    bound: bool,
) -> (PreviousState, Option<usize>) {
    let mut holder = None;
    let mut multiple = false;
    for (index, history) in histories {
        let Some(link) = history.0.get(&state_id) else {
            continue;
        };
        multiple |= holder.replace(index).is_some();
        if matches!(previous, PreviousState::Conflicting(_)) {
            break;
        }
        let link = link.map_or(
            StateFollows::Contradicts(StateConflict::HeldTwice),
            |link| link.follows,
        );
        previous = match (previous, link) {
            (_, StateFollows::Contradicts(conflict)) => PreviousState::Conflicting(conflict),
            (PreviousState::Linked(first, _), StateFollows::Names(second)) if first != second => {
                PreviousState::Conflicting(StateConflict::Histories(first, second))
            }
            (
                PreviousState::Linked(state, PredecessorSource::OtherHolders(_)),
                StateFollows::Names(_),
            ) => PreviousState::Linked(state, PredecessorSource::OtherHolders(None)),
            (PreviousState::Linked(..) | PreviousState::Conflicting(_), _) => previous,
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

pub fn scope_states<'h, S: ::std::hash::BuildHasher>(
    scope: &crate::records::feature::scope::DesignParameterScope,
    scope_histories: &HashMap<String, String, S>,
    histories: &'h [AsmHistory],
) -> Option<ScopeStates> {
    let state_id = scope.history_state_id()?;
    let named = scope.previous_history_state_id();
    let indexed = || histories.iter().enumerate();
    let links = |(index, history): (usize, &'h AsmHistory)| (index, history.links());
    let (history, previous) = if let Some(bound) = scope_histories.get(&scope.id) {
        let history = bound_history_index(histories, bound);
        let previous = if let Some(previous) = named {
            PreviousState::Linked(previous, PredecessorSource::Stored)
        } else {
            let bound_histories = indexed().filter(|(_, history)| &history.id == bound);
            let (previous, _) = linked_previous_state(
                bound_histories.map(links),
                state_id,
                PreviousState::Unheld,
                true,
            );
            match previous {
                PreviousState::Linked(..) | PreviousState::Conflicting(_) => previous,
                PreviousState::Unheld | PreviousState::Unnamed => {
                    linked_previous_state(
                        indexed()
                            .filter(|(_, history)| &history.id != bound)
                            .map(links),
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
        let mut holders = indexed().filter(|(_, history)| history.links().holds(state_id));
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
            linked_previous_state(indexed().map(links), state_id, PreviousState::Unheld, false);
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
    scope_previous_history_state_id_by(scope, histories, PredecessorRule::HeaderOnly)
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

fn unique_state_pair_by(
    histories: &[AsmHistory],
    state_id: i64,
    previous_state_id: i64,
    rule: PredecessorRule,
) -> Option<(&AsmHistory, &AsmDeltaState, &AsmDeltaState)> {
    let links = histories.iter().map(|history| history.links_by(rule));
    let &[holder] = pair_holders(links.enumerate(), state_id, previous_state_id).as_slice() else {
        return None;
    };
    let history = &histories[holder];
    let (state, previous) = history.links_by(rule).pair(state_id, previous_state_id)?;
    Some((
        history,
        &history.states()[state],
        &history.states()[previous],
    ))
}

pub fn history_state_pair(
    history: &AsmHistory,
    state_id: i64,
    previous_state_id: i64,
    require_direct: bool,
) -> Option<(&AsmHistory, &AsmDeltaState, &AsmDeltaState)> {
    let links = history.links();
    if require_direct && !links.follows(state_id, previous_state_id) {
        return None;
    }
    let (state, previous) = links.pair(state_id, previous_state_id)?;
    Some((
        history,
        &history.states()[state],
        &history.states()[previous],
    ))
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

#[cfg(test)]
mod tests;
