// SPDX-License-Identifier: Apache-2.0
//! The radial rings that `Coedge::radial_next` states.

use std::collections::hash_map::Entry;
use std::collections::HashMap;

use super::Coedge;
use crate::ids::{CoedgeId, EdgeId};
use crate::index::FastBuildHasher;

/// Links the uses of each edge into one ring in the order of `coedges`, the
/// last use to the first. The only use of an edge names itself.
///
/// The coedges of an edge must all be in `coedges`.
pub fn link(coedges: &mut [Coedge]) {
    let mut next: Vec<usize> = (0..coedges.len()).collect();
    let mut ends = HashMap::<&EdgeId, [usize; 2], _>::with_hasher(FastBuildHasher::default());
    for (index, coedge) in coedges.iter().enumerate() {
        match ends.entry(&coedge.edge) {
            Entry::Vacant(entry) => {
                entry.insert([index; 2]);
            }
            Entry::Occupied(mut entry) => {
                let [first, last] = entry.get_mut();
                next[*last] = index;
                next[index] = *first;
                *last = index;
            }
        }
    }
    for (index, next) in next.into_iter().enumerate() {
        if coedges[index].radial_next != coedges[next].id {
            coedges[index].radial_next = coedges[next].id.clone();
        }
    }
}

/// The ring of `count` uses from `first`, where `next` gives the use after
/// another. `None` where `next` gives none for a use of the ring, or where the
/// walk is back at `first` after fewer or more steps.
pub fn ring<K: Copy + PartialEq>(
    first: K,
    count: usize,
    next: impl Fn(K) -> Option<K>,
) -> Option<Vec<K>> {
    let mut ring = vec![first];
    let mut current = next(first)?;
    while current != first {
        if ring.len() >= count {
            return None;
        }
        ring.push(current);
        current = next(current)?;
    }
    (ring.len() == count).then_some(ring)
}

/// Closes the radial rings of `coedges` past the coedges of `removed`, each
/// given with the next coedge of its ring.
pub(crate) fn close<'a>(
    coedges: &mut [Coedge],
    removed: impl IntoIterator<Item = (&'a str, &'a CoedgeId)>,
) {
    // Each round doubles the distance that a jump covers. The rounds apply as
    // many steps as there are removed coedges, so a malformed cycle ends too.
    let mut jumps: HashMap<&str, &CoedgeId, FastBuildHasher> = removed.into_iter().collect();
    let mut steps = jumps.len();
    if steps == 0 || coedges.is_empty() {
        return;
    }
    loop {
        if steps & 1 != 0 {
            for coedge in &mut *coedges {
                if let Some(&next) = jumps.get(coedge.radial_next.as_str()) {
                    coedge.radial_next = next.clone();
                }
            }
        }
        steps >>= 1;
        if steps == 0 {
            break;
        }
        jumps = jumps
            .iter()
            .map(|(&id, &next)| (id, jumps.get(next.as_str()).copied().unwrap_or(next)))
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::{link, ring};
    use crate::ids::{CoedgeId, EdgeId, LoopId};
    use crate::topology::{Coedge, Sense};

    fn coedge(index: usize, edge: usize) -> Coedge {
        let id = CoedgeId::mint(format!("test:model:coedge#{index}")).expect("identity grammar");
        Coedge {
            id: id.clone(),
            owner_loop: LoopId::mint(format!("test:model:loop#{index}")).expect("identity grammar"),
            edge: EdgeId::mint(format!("test:model:edge#{edge}")).expect("identity grammar"),
            radial_next: id,
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        }
    }

    fn linked(edges: &[usize]) -> Vec<usize> {
        let mut coedges: Vec<Coedge> = edges
            .iter()
            .enumerate()
            .map(|(index, edge)| coedge(index, *edge))
            .collect();
        link(&mut coedges);
        coedges
            .iter()
            .map(|coedge| {
                coedges
                    .iter()
                    .position(|other| other.id == coedge.radial_next)
                    .expect("a ring names a coedge of the arena")
            })
            .collect()
    }

    #[test]
    fn every_use_of_an_edge_joins_one_ring_in_arena_order() {
        assert_eq!(linked(&[]), Vec::<usize>::new());
        assert_eq!(linked(&[7]), [0]);
        assert_eq!(linked(&[7, 7]), [1, 0]);
        assert_eq!(linked(&[1, 2, 1, 3, 1, 2, 1]), [2, 5, 4, 3, 6, 1, 0]);
    }

    #[test]
    fn a_ring_uses_each_coedge_once_and_closes_on_its_first() {
        let walk = |next: &[usize], count| ring(0, count, |at| next.get(at).copied());
        assert_eq!(walk(&[0], 1), Some(vec![0]));
        assert_eq!(walk(&[2, 0, 1], 3), Some(vec![0, 2, 1]));
        // Closes early, closes late, closes on another use, and leaves the ring.
        assert_eq!(walk(&[1, 0, 2], 3), None);
        assert_eq!(walk(&[1, 2, 0], 2), None);
        assert_eq!(walk(&[1, 2, 1], 3), None);
        assert_eq!(walk(&[1, 9], 3), None);
    }

    #[test]
    fn linking_replaces_the_ring_that_the_coedges_state() {
        let mut coedges = vec![coedge(0, 1), coedge(1, 1), coedge(2, 2)];
        coedges[2].radial_next = coedges[0].id.clone();
        link(&mut coedges);
        assert_eq!(coedges[2].radial_next, coedges[2].id);
        assert_eq!(coedges[0].radial_next, coedges[1].id);
        assert_eq!(coedges[1].radial_next, coedges[0].id);
    }
}
