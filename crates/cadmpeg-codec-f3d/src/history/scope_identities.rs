// SPDX-License-Identifier: Apache-2.0
//! The history of a scope from the persistent identities that it owns
//! (f3d.md §3.1, "Persistent-id table").
//!
//! The tags of the faces and edges that a feature makes store an identity of
//! its scope. The oldest state of a history whose tags store that identity
//! is thus a state that the feature commits: it follows the state before the
//! feature and is not above the state after it.

use std::collections::{BTreeSet, HashMap};

use super::face_resolution::historical_brep_source;
use crate::design::decode::scope_tables::PersistentIdentities;
use crate::history_records::fast_map::FastMap;
use crate::history_records::states::StateLookup;
use crate::history_records::AsmHistory;
use crate::records::feature::scope::DesignParameterScope;

/// The states of one history in chain order, oldest first.
struct Ages {
    /// The place of each state id in the chain.
    states: FastMap<i64, usize>,
    /// The place of the oldest state whose tags store each identity.
    identities: FastMap<u64, usize>,
}

impl Ages {
    /// `None` where the chain of `history` or the rows of one of its states
    /// are not read.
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

    /// Whether one of `identities` first occurs after the state `previous`
    /// and not after the state `state`.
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

/// Give each of `scopes` whose state several of `histories` store the one of
/// them that its persistent identities select. `identities` holds the scope of
/// each identity, by Design stream.
///
/// A body that a later feature copies into another history takes its tags
/// along, so the identities of a scope can select several histories. A
/// history whose state another scope of the document selects alone is then no
/// history of this scope.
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
    // The scope, its state and the histories that its identities select.
    let mut open = Vec::<(usize, i64, Vec<usize>)>::new();
    for (index, scope) in scopes.iter().enumerate() {
        let (Some(stream), Some(state)) = (
            crate::ids::native_stream(&scope.id),
            scope.history_state_id(),
        ) else {
            continue;
        };
        let Some(identities) = owned.get(&(stream, scope.record_index)) else {
            continue;
        };
        let document = crate::ids::document_prefix(&scope.id);
        let candidates = lookup
            .candidates(state, scope.previous_history_state_id())
            .into_iter()
            .filter(|&history| crate::ids::document_prefix(&histories[history].id) == document)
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
            let previous = scope
                .previous_history_state_id()
                .or_else(|| lookup.previous(Some(history), state));
            if previous.is_some_and(|previous| ages.commits(identities, previous, state)) {
                selected.push(history);
            }
        }
        if read && !selected.is_empty() {
            open.push((index, state, selected));
        }
    }
    let mut taken = BTreeSet::new();
    loop {
        let before = taken.len();
        for (_, state, selected) in &open {
            if let [history] = selected.as_slice() {
                taken.insert((*history, *state));
            }
        }
        if taken.len() == before {
            break;
        }
        for (_, state, selected) in &mut open {
            if selected.len() > 1 {
                selected.retain(|history| !taken.contains(&(*history, *state)));
            }
        }
    }
    for (index, _, selected) in open {
        if let [history] = selected.as_slice() {
            scopes[index].identity_history =
                historical_brep_source(&histories[*history].id).map(str::to_owned);
        }
    }
}

/// The one of `histories` of the document of `scope` that its persistent
/// identities select.
pub(crate) fn history<'h>(
    scope: &DesignParameterScope,
    histories: impl IntoIterator<Item = &'h AsmHistory>,
) -> Option<&'h AsmHistory> {
    let source = scope.identity_history.as_deref()?;
    let document = crate::ids::document_prefix(&scope.id);
    let mut found = histories.into_iter().filter(|history| {
        historical_brep_source(&history.id) == Some(source)
            && crate::ids::document_prefix(&history.id) == document
    });
    let history = found.next()?;
    found.next().is_none().then_some(history)
}

#[cfg(test)]
mod tests;
