// SPDX-License-Identifier: Apache-2.0
//! The walking order of the coedges of a loop, from the ends of each.

use std::collections::HashMap;
use std::hash::Hash;

use crate::index::FastBuildHasher;

/// Candidate coedges that the search for one order looks at.
// resource-cap: MAX_LOOP_ORDER_STEPS = 4
const MAX_LOOP_ORDER_STEPS: usize = 1 << 16;

/// Why the coedges of a loop have no walking order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopOrderError {
    /// No closed chain uses every coedge once.
    Failed,
    /// Several closed chains use every coedge once.
    Ambiguous,
    /// The search ran out of steps.
    Exhausted,
}

/// The positions of the coedges that do not end where the next coedge of their
/// loop starts. `ends` gives the start and the end of each coedge in the order
/// of the loop, and the first coedge follows the last.
pub fn open_joints<K: PartialEq>(
    ends: impl Iterator<Item = (K, K)> + Clone,
) -> impl Iterator<Item = usize> {
    ends.clone()
        .zip(ends.cycle().skip(1))
        .enumerate()
        .filter(|(_, (current, next))| current.1 != next.0)
        .map(|(position, _)| position)
}

/// The positions in walking order of coedges that are listed in any order,
/// where coedge `i` runs from `ends[i].0` to `ends[i].1`.
///
/// The walk starts at position 0. A listed order in which each coedge ends
/// where the next one starts is the walking order. Otherwise the order is the
/// one closed chain that uses each coedge once.
///
/// # Errors
///
/// [`LoopOrderError`] when there is no such chain, when there are several, or
/// when the search looks at more candidate coedges than its limit.
pub fn loop_order<K: Eq + Hash>(ends: &[(K, K)]) -> Result<Vec<usize>, LoopOrderError> {
    loop_order_within(ends, MAX_LOOP_ORDER_STEPS).0
}

/// [`loop_order`] with a search of at most `steps` candidate coedges, and the
/// number that it looked at.
pub fn loop_order_within<K: Eq + Hash>(
    ends: &[(K, K)],
    steps: usize,
) -> (Result<Vec<usize>, LoopOrderError>, usize) {
    if ends.is_empty() {
        return (Err(LoopOrderError::Failed), 0);
    }
    let listed = ends.iter().map(|(start, end)| (start, end));
    if open_joints(listed).next().is_none() {
        return (Ok((0..ends.len()).collect()), 0);
    }
    let mut taken = 0;
    let order = one_closed_chain(ends, steps.min(MAX_LOOP_ORDER_STEPS), &mut taken);
    (order, taken)
}

fn one_closed_chain<K: Eq + Hash>(
    ends: &[(K, K)],
    max_steps: usize,
    steps: &mut usize,
) -> Result<Vec<usize>, LoopOrderError> {
    let count = ends.len();
    let mut starting_at: HashMap<&K, Vec<usize>, FastBuildHasher> = HashMap::default();
    for (position, (start, _)) in ends.iter().enumerate() {
        starting_at.entry(start).or_default().push(position);
    }
    let candidates = |tip: usize| starting_at.get(&ends[tip].1).map_or(&[][..], Vec::as_slice);
    let mut used = vec![false; ends.len()];
    used[0] = true;
    let mut path = vec![0_usize];
    let mut cursors = vec![0_usize];
    let mut found = None;
    while let (Some(&tip), Some(cursor)) = (path.last(), cursors.last_mut()) {
        let mut next = None;
        if path.len() == count {
            if ends[tip].1 == ends[0].0 && found.replace(path.clone()).is_some() {
                return Err(LoopOrderError::Ambiguous);
            }
        } else {
            for &candidate in &candidates(tip)[*cursor..] {
                *steps += 1;
                if *steps > max_steps {
                    return Err(LoopOrderError::Exhausted);
                }
                *cursor += 1;
                if !used[candidate] {
                    next = Some(candidate);
                    break;
                }
            }
        }
        if let Some(candidate) = next {
            used[candidate] = true;
            path.push(candidate);
            cursors.push(0);
        } else {
            used[tip] = false;
            path.pop();
            cursors.pop();
        }
    }
    found.ok_or(LoopOrderError::Failed)
}

#[cfg(test)]
mod tests;
