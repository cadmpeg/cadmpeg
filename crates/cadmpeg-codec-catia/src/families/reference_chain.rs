// SPDX-License-Identifier: Apache-2.0
//! Chains of records in which each record names the next one.

use std::collections::{hash_map::Entry, HashMap};
use std::ops::ControlFlow;

/// The end of the chain from the record `start`. `step` gives the next record,
/// or the end of the chain. A cycle has no end. `resolved` has the outcome of
/// each record that a chain passed, so that every record is followed once.
pub(in crate::families) fn chain_end(
    start: u32,
    resolved: &mut HashMap<u32, Option<u32>>,
    step: impl Fn(u32) -> ControlFlow<Option<u32>, u32>,
) -> Option<u32> {
    let mut passed = Vec::new();
    let mut current = start;
    let end = loop {
        // A record without an outcome that the chain meets again closes a cycle.
        match resolved.entry(current) {
            Entry::Occupied(known) => break *known.get(),
            Entry::Vacant(place) => place.insert(None),
        };
        passed.push(current);
        match step(current) {
            ControlFlow::Continue(next) => current = next,
            ControlFlow::Break(end) => break end,
        }
    };
    for record in passed {
        resolved.insert(record, end);
    }
    end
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
