// SPDX-License-Identifier: Apache-2.0
//! The history of a scope from the persistent identities that it owns
//! (f3d.md §3.1, "Persistent-id table").
//!
//! The tags of the faces and edges that a feature makes store an identity of
//! its scope. The oldest state of a history whose tags store that identity
//! is thus a state that the feature commits: it follows the state before the
//! feature and is not above the state after it.

use std::collections::{BTreeSet, HashMap};

use super::brep_source::{historical_brep_source, sole_history};
use crate::design::decode::scope_tables::PersistentIdentities;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::states::StateLookup;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

struct Ages {
    states: FastMap<i64, usize>,
    identities: FastMap<u64, usize>,
}

impl Ages {
    fn of(history: &AsmHistory) -> Option<Self> {
        let mut out = Self {
            states: FastMap::default(),
            identities: FastMap::default(),
        };
        let order = history.states_oldest_first()?;
        if order.len() != history.states().len() {
            return None;
        }
        for (age, index) in order.into_iter().enumerate() {
            let state = &history.states()[index];
            if out.states.insert(state.state_id, age).is_some() {
                return None;
            }
            let rows = &state.transition.as_ref()?.rows.persistent_subentity_tags;
            for tag in rows.set.iter().flat_map(|row| &row.tags) {
                for reference in tag.design_references.as_ref() {
                    out.identities
                        .entry(reference.unsigned_abs())
                        .or_insert(age);
                }
            }
        }
        Some(out)
    }

    fn commits(&self, identities: &[u64], previous: i64, state: i64) -> bool {
        let (Some(previous), Some(state)) = (self.states.get(&previous), self.states.get(&state))
        else {
            return false;
        };
        identities
            .iter()
            .filter_map(|identity| self.identities.get(identity))
            .any(|first| previous < first && first <= state)
    }
}

pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    identities: &HashMap<String, PersistentIdentities>,
    histories: &[AsmHistory],
) {
    if histories.len() < 2 || identities.values().all(PersistentIdentities::is_empty) {
        return;
    }
    let mut owned = HashMap::<(&str, u32), Vec<u64>>::new();
    for (stream, identities) in identities {
        for (identity, scope) in identities {
            owned
                .entry((stream.as_str(), *scope))
                .or_default()
                .push(*identity);
        }
    }
    let lookup = StateLookup::new(histories);
    let mut ages = histories.iter().map(|_| None).collect::<Vec<_>>();
    let mut open = Vec::<(usize, i64, Vec<usize>)>::new();
    for (index, scope) in scopes.iter().enumerate() {
        let (Some(stream), Some(state)) = (
            cadmpeg_f3d_native::ids::native_stream(&scope.id),
            scope.history_state_id(),
        ) else {
            continue;
        };
        let Some(identities) = owned.get(&(stream, scope.record_index)) else {
            continue;
        };
        let document = cadmpeg_f3d_native::ids::document_prefix(&scope.id);
        let candidates = lookup
            .candidates(state, scope.previous_history_state_id())
            .into_iter()
            .filter(|&history| {
                cadmpeg_f3d_native::ids::document_prefix(&histories[history].id) == document
            })
            .collect::<Vec<_>>();
        if candidates.len() < 2 {
            continue;
        }
        let mut selected = Vec::new();
        let mut read = true;
        for history in candidates {
            let Some(ages) = ages[history].get_or_insert_with(|| Ages::of(&histories[history]))
            else {
                read = false;
                break;
            };
            let previous = super::binding_histories::previous_state(scope, &lookup, Some(history));
            if previous.is_some_and(|previous| ages.commits(identities, previous, state)) {
                selected.push(history);
            }
        }
        if read && !selected.is_empty() {
            open.push((index, state, selected));
        }
    }
    let mut selected = open
        .iter()
        .map(|(_, state, candidates)| candidates.iter().map(|&h| (h, *state)).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    settle(&mut selected);
    for ((index, _, _), selected) in open.into_iter().zip(selected) {
        if let [(history, _)] = selected.as_slice() {
            scopes[index].identity_history =
                historical_brep_source(&histories[*history].id).map(str::to_owned);
        }
    }
}

/// Remove every candidate that another entry already holds alone, repeating
/// until no list shrinks.
pub(super) fn settle<K: Ord + Copy>(open: &mut [Vec<K>]) {
    let mut taken = BTreeSet::new();
    loop {
        let before = taken.len();
        for candidates in open.iter() {
            if let [only] = candidates.as_slice() {
                taken.insert(*only);
            }
        }
        if taken.len() == before {
            break;
        }
        for candidates in open.iter_mut() {
            if candidates.len() > 1 {
                candidates.retain(|candidate| !taken.contains(candidate));
            }
        }
    }
}

pub(crate) fn history<'h>(
    scope: &DesignParameterScope,
    histories: impl IntoIterator<Item = &'h AsmHistory>,
) -> Option<&'h AsmHistory> {
    let source = scope.identity_history.as_deref()?;
    let document = cadmpeg_f3d_native::ids::document_prefix(&scope.id);
    sole_history(
        histories
            .into_iter()
            .filter(|history| cadmpeg_f3d_native::ids::document_prefix(&history.id) == document),
        |held| held == source,
    )
}

#[cfg(test)]
mod tests;
