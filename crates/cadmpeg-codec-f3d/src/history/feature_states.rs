// SPDX-License-Identifier: Apache-2.0
//! The history states that the features of a Design stream leave, in authored
//! order.

use crate::history::scope_histories::HistoryDraft;
use cadmpeg_f3d_native::history_records::states::StateLookup;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use std::collections::{HashMap, HashSet};

#[cfg(test)]
mod tests;

pub(super) type StateIndex = (usize, usize);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LeftState {
    Known(StateIndex),
    Open(Vec<usize>),
}

impl LeftState {
    pub(super) fn known(&self) -> Option<StateIndex> {
        match self {
            Self::Known(state) => Some(*state),
            Self::Open(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FeatureState {
    pub(super) ordinal: u64,
    pub(super) bound: Option<usize>,
    pub(super) left: LeftState,
}

pub(super) struct FeatureStates<'a> {
    positions: &'a HashMap<(&'a str, u32), u64>,
    lookup: StateLookup<'a>,
    scope_histories: &'a HistoryDraft,
    streams: HashMap<&'a str, Vec<FeatureState>>,
}

impl<'a> FeatureStates<'a> {
    pub(super) fn new(
        scopes: &'a [DesignParameterScope],
        positions: &'a HashMap<(&'a str, u32), u64>,
        histories: &'a [AsmHistory],
        scope_histories: &'a HistoryDraft,
    ) -> Self {
        let mut states = Self {
            positions,
            lookup: StateLookup::new(histories),
            scope_histories,
            streams: HashMap::new(),
        };
        for scope in scopes {
            let Some(stream) = native_stream(&scope.id) else {
                continue;
            };
            let Some(&ordinal) = positions.get(&(stream, scope.record_index)) else {
                continue;
            };
            let Some((bound, left)) = states.left(scope) else {
                continue;
            };
            states
                .streams
                .entry(stream)
                .or_default()
                .push(FeatureState {
                    ordinal,
                    bound,
                    left,
                });
        }
        for features in states.streams.values_mut() {
            features.sort_by_key(|feature| feature.ordinal);
        }
        states
    }

    fn left(&self, scope: &DesignParameterScope) -> Option<(Option<usize>, LeftState)> {
        let id = scope.history_state_id()?;
        let binding = self.scope_histories.of(&scope.id);
        let bound = binding.and_then(|name| self.lookup.named(name));
        let holders = match binding {
            Some(_) => bound.into_iter().collect(),
            None => self.lookup.candidates(id, None),
        };
        let known = match holders.as_slice() {
            &[history] => self.lookup.state(history, id).map(|state| (history, state)),
            _ => None,
        };
        let left = known.map_or(LeftState::Open(holders), LeftState::Known);
        Some((bound, left))
    }

    pub(super) fn known(&self, scope: &DesignParameterScope) -> Option<StateIndex> {
        self.left(scope)?.1.known()
    }

    pub(super) fn before(&self, scope: &DesignParameterScope) -> &[FeatureState] {
        let features = native_stream(&scope.id).and_then(|stream| {
            let ordinal = *self.positions.get(&(stream, scope.record_index))?;
            let features = self.streams.get(stream)?;
            let end = features.partition_point(|feature| feature.ordinal < ordinal);
            features.get(..end)
        });
        features.unwrap_or_default()
    }
}

pub(super) fn last_states(features: &[FeatureState]) -> Vec<StateIndex> {
    let mut histories = HashSet::new();
    let known = features
        .iter()
        .rev()
        .filter_map(|feature| feature.left.known());
    known
        .filter(|(history, _)| histories.insert(*history))
        .collect()
}

pub(super) fn last_state_in(features: &[FeatureState], history: usize) -> Option<StateIndex> {
    features
        .iter()
        .rev()
        .find_map(|feature| match &feature.left {
            LeftState::Known(state) => (state.0 == history).then_some(Some(*state)),
            LeftState::Open(holders) => holders.contains(&history).then_some(None),
        })?
}
