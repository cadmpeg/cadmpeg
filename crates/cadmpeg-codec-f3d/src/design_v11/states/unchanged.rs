// SPDX-License-Identifier: Apache-2.0
//! The proof from the stored state ids that a timeline item changes no history
//! (f3d.md §3.1, "**States of a document.**").

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeSet, HashMap, HashSet};

use super::{scope_history, Entry, History, Kind, StateOf, Tails};
use crate::design_v11::records::Records;
use cadmpeg_f3d_native::ids::native_stream;

/// What the stored data of a document tells of its items and histories.
#[derive(Default)]
pub(super) struct Evidence<'a> {
    /// The items whose stored data names the history of the state after them and
    /// of the state before them.
    pub(super) settled: HashSet<(&'a str, u64)>,
    /// The native ids of the first states that hold no body.
    pub(super) bodiless_starts: BTreeSet<&'a str>,
}

impl<'a> Evidence<'a> {
    pub(super) fn new(records: &'a Records, tails: &'a Tails<'a>) -> Self {
        let facts = &records.item_histories;
        let mut named = HashMap::new();
        let mut states = HashSet::new();
        for scope in &records.design_parameter_scopes {
            let (Some(stream), Some(history)) = (native_stream(&scope.id), facts.named(&scope.id))
            else {
                continue;
            };
            named.insert((stream, u64::from(scope.record_index)), history);
            states.extend(
                scope
                    .history_state_id()
                    .map(|state| (stream, state, history)),
            );
        }
        Self {
            settled: tails
                .iter()
                .filter(|(item, tail)| {
                    tail.history
                        .zip(tail.state)
                        .is_some_and(|(history, state)| {
                            named.get(*item) == Some(&history)
                                && states.contains(&(item.0, state, history))
                        })
                })
                .map(|(item, _)| *item)
                .collect(),
            bodiless_starts: facts.bodiless_starts.iter().map(String::as_str).collect(),
        }
    }
}

pub(super) struct Proof<'a, 'e> {
    entries: &'a [Entry<'e>],
    histories: &'a [History<'a>],
    /// The entries whose state the walk places, with why.
    inferred: &'a [(usize, String)],
    tails: &'a Tails<'a>,
    evidence: &'a Evidence<'a>,
    /// The entries that give a state of each history, in timeline order.
    bound: Vec<Vec<usize>>,
}

impl<'a, 'e> Proof<'a, 'e> {
    pub(super) fn new(
        entries: &'a [Entry<'e>],
        histories: &'a [History<'a>],
        inferred: &'a [(usize, String)],
        (tails, evidence): (&'a Tails<'a>, &'a Evidence<'a>),
    ) -> Self {
        let mut bound = vec![Vec::<usize>::new(); histories.len()];
        for (index, entry) in entries.iter().enumerate() {
            for part in entry.kind.parts() {
                // An item after the scopes that it links repeats the state of
                // one of them.
                let last = bound[part.history].last();
                if entry.state_of == StateOf::Scope
                    || last.is_none_or(|last| entries[*last].position != entry.position)
                {
                    bound[part.history].push(index);
                }
            }
        }
        Self {
            entries,
            histories,
            inferred,
            tails,
            evidence,
            bound,
        }
    }

    /// The preceding state id that the scope tail of the item `at` stores.
    fn previous(&self, at: usize) -> Option<i64> {
        let entry = &self.entries[at];
        self.tails.get(&(entry.stream, entry.record))?.previous
    }

    /// The state in `history` that the stored data of the item `at` gives.
    fn stored_state(&self, at: usize, history: usize) -> Option<i64> {
        let entry = &self.entries[at];
        let Kind::Bound { state, .. } = entry.kind else {
            return None;
        };
        let item = (entry.stream, entry.record);
        let settled = self.evidence.settled.contains(&item)
            && self.inferred.iter().all(|(placed, _)| *placed != at);
        let tail = self.tails.get(&item).filter(|_| settled)?;
        scope_history(self.histories, tail, std::iter::once(history)).map(|_| state)
    }

    /// Whether the stored state ids show that the item `at` changes no history.
    /// In each history, the preceding state id of the next item is the state of
    /// the last item before `at`, or the first state where no item precedes `at`
    /// and that state holds no body. Where no item follows, the state of the
    /// last item before `at` is the head. A preceding state id that `at` stores
    /// is the state of one history at it.
    pub(super) fn is_unchanged_at(&self, at: usize) -> bool {
        let own = self.previous(at);
        let mut follows = own.is_none();
        for (history, (stored, bound)) in self.histories.iter().zip(&self.bound).enumerate() {
            let next = bound.partition_point(|index| *index < at);
            let state = match next.checked_sub(1) {
                Some(last) => self.stored_state(bound[last], history),
                None => stored
                    .states
                    .first_key_value()
                    .filter(|(_, id)| self.evidence.bodiless_starts.contains(id.as_str()))
                    .map(|(state, _)| *state),
            };
            let shown = match bound.get(next) {
                Some(&later) => self
                    .stored_state(later, history)
                    .and_then(|_| self.previous(later)),
                None if next > 0 => stored.states.keys().next_back().copied(),
                None => None,
            };
            if state.is_none() || state != shown {
                return false;
            }
            follows |= own == state;
        }
        follows
    }
}
