// SPDX-License-Identifier: Apache-2.0
//! Chains of records in which each record names the next one.

use std::collections::{hash_map::Entry, HashMap};
use std::ops::ControlFlow;

pub(in crate::families) fn chain_end(
    start: u32,
    resolved: &mut HashMap<u32, Option<u32>>,
    step: impl Fn(u32) -> ControlFlow<Option<u32>, u32>,
) -> Option<u32> {
    chain_fold(
        start,
        resolved,
        |record| match step(record) {
            ControlFlow::Continue(next) => ControlFlow::Continue((next, ())),
            ControlFlow::Break(end) => ControlFlow::Break(end),
        },
        |(), end| Some(end),
    )
}

/// [`chain_end`] for a chain whose links carry a weight: `fold` adds the weight
/// of a link to the value of the record that it names.
pub(in crate::families) fn chain_fold<K: Copy + Eq + std::hash::Hash, V: Copy, W>(
    start: K,
    resolved: &mut HashMap<K, Option<V>>,
    step: impl Fn(K) -> ControlFlow<Option<V>, (K, W)>,
    fold: impl Fn(W, V) -> Option<V>,
) -> Option<V> {
    let mut passed = Vec::new();
    let mut current = start;
    let mut value = loop {
        match resolved.entry(current) {
            Entry::Occupied(known) => break *known.get(),
            Entry::Vacant(place) => place.insert(None),
        };
        match step(current) {
            ControlFlow::Continue((next, weight)) => {
                passed.push((current, Some(weight)));
                current = next;
            }
            ControlFlow::Break(end) => {
                passed.push((current, None));
                break end;
            }
        }
    };
    for (record, weight) in passed.into_iter().rev() {
        if let Some(weight) = weight {
            value = value.and_then(|value| fold(weight, value));
        }
        resolved.insert(record, value);
    }
    resolved.get(&start).copied().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_record_of_a_chain_has_its_end_and_a_cycle_has_none() {
        let next = HashMap::from([(1, 2), (2, 3), (4, 5), (5, 4), (6, 5)]);
        let mut resolved = HashMap::new();
        let mut end = |start| {
            chain_end(start, &mut resolved, |id| {
                next.get(&id).map_or(ControlFlow::Break(Some(id)), |&next| {
                    ControlFlow::Continue(next)
                })
            })
        };
        assert_eq!([1, 2, 3].map(&mut end), [Some(3); 3]);
        assert_eq!([6, 4, 5].map(&mut end), [None; 3]);
    }
}
