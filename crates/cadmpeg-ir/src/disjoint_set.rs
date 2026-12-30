// SPDX-License-Identifier: Apache-2.0
//! Root lookup and joins in a disjoint-set forest stored as parent indices,
//! the groups that shared keys join, and the flips that pairs of items ask of
//! each other.

use std::collections::HashMap;
use std::hash::Hash;

use crate::identity_hash::FastBuildHasher;

/// The root of `node`, pointing each node on the path directly at it.
pub fn root(parents: &mut [usize], node: usize) -> usize {
    let mut root = node;
    while parents[root] != root {
        root = parents[root];
    }
    let mut current = node;
    while parents[current] != root {
        let next = parents[current];
        parents[current] = root;
        current = next;
    }
    root
}

/// Joins the set of `joined` under the root of `kept`.
pub fn union(parents: &mut [usize], kept: usize, joined: usize) {
    let kept = root(parents, kept);
    let joined = root(parents, joined);
    parents[joined] = kept;
}

/// Joins the sets of `first` and `second` under the smaller of their roots.
pub fn union_to_least(parents: &mut [usize], first: usize, second: usize) {
    let first = root(parents, first);
    let second = root(parents, second);
    parents[first.max(second)] = first.min(second);
}

/// The root of each node.
pub fn roots(mut parents: Vec<usize>) -> Vec<usize> {
    (0..parents.len())
        .map(|node| root(&mut parents, node))
        .collect()
}

/// The group of each of `count` items, where `uses` lists the keys that each
/// item, by its position, has. Two items are in one group where a chain of
/// shared keys joins them. The groups are numbered in the order of their first
/// items.
pub fn labels<K: Eq + Hash>(
    count: usize,
    uses: impl IntoIterator<Item = (usize, K)>,
) -> Vec<usize> {
    let mut parents: Vec<usize> = (0..count).collect();
    let mut first = HashMap::<K, usize, FastBuildHasher>::default();
    for (item, key) in uses {
        let other = *first.entry(key).or_insert(item);
        union_to_least(&mut parents, other, item);
    }
    let mut labels = Vec::with_capacity(count);
    let mut groups = 0;
    for item in 0..count {
        let root = root(&mut parents, item);
        if root == item {
            labels.push(groups);
            groups += 1;
        } else {
            labels.push(labels[root]);
        }
    }
    labels
}

/// The positions of the items of each group that [`labels`] numbers.
pub fn groups(labels: &[usize]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (item, &label) in labels.iter().enumerate() {
        if label == groups.len() {
            groups.push(Vec::new());
        }
        groups[label].push(item);
    }
    groups
}

/// Which of a number of items to flip, from pairs that must flip together or
/// apart.
#[derive(Debug, Clone, PartialEq, Eq, cadmpeg_derive::New)]
pub struct Flips {
    /// Whether each item flips.
    pub flipped: Vec<bool>,
    /// The item that names the group of each item: two items are in one group
    /// where a chain of pairs joins them.
    pub groups: Vec<usize>,
    /// The positions of the pairs that contradict the pairs before them.
    pub conflicts: Vec<usize>,
}

/// The pair that an edge with exactly two uses asks of their users for
/// [`flips`]: two uses that run the same way need one of the users flipped.
pub fn opposed_pair(uses: impl IntoIterator<Item = (usize, bool)>) -> Option<(usize, usize, bool)> {
    let mut uses = uses.into_iter();
    match (uses.next(), uses.next(), uses.next()) {
        (Some((first, along)), Some((second, other)), None) => {
            Some((first, second, along == other))
        }
        _ => None,
    }
}

/// The [`Flips`] of the items `0..seeds.len()`. A pair `(first, second, apart)`
/// asks that one of the two flips where `apart` holds, and that both or neither
/// flip where it does not. The first seed of a group fixes the group, and the
/// first item of a group without a seed does not flip. A pair that contradicts
/// the pairs before it changes nothing. A later seed of a group can disagree
/// with [`Flips::flipped`].
pub fn flips(
    seeds: &[Option<bool>],
    pairs: impl IntoIterator<Item = (usize, usize, bool)>,
) -> Flips {
    let mut parents: Vec<usize> = (0..seeds.len()).collect();
    let mut apart = vec![false; seeds.len()];
    let mut conflicts = Vec::new();
    for (position, (first, second, differ)) in pairs.into_iter().enumerate() {
        let (first, first_apart) = root_and_side(&mut parents, &mut apart, first);
        let (second, second_apart) = root_and_side(&mut parents, &mut apart, second);
        let differ = differ ^ first_apart ^ second_apart;
        if first == second {
            if differ {
                conflicts.push(position);
            }
        } else {
            let joined = first.max(second);
            parents[joined] = first.min(second);
            apart[joined] = differ;
        }
    }
    let mut group_flips: Vec<Option<bool>> = vec![None; seeds.len()];
    let mut groups = Vec::with_capacity(seeds.len());
    for (item, seed) in seeds.iter().enumerate() {
        let (group, side) = root_and_side(&mut parents, &mut apart, item);
        groups.push(group);
        if let (Some(seed), None) = (seed, group_flips[group]) {
            group_flips[group] = Some(seed ^ side);
        }
    }
    let flipped = groups
        .iter()
        .enumerate()
        .map(|(item, &group)| {
            let side = item != group && apart[item];
            group_flips[group].unwrap_or(false) ^ side
        })
        .collect();
    Flips {
        flipped,
        groups,
        conflicts,
        ..Flips::new()
    }
}

fn root_and_side(parents: &mut [usize], apart: &mut [bool], item: usize) -> (usize, bool) {
    let mut root = item;
    let mut side = false;
    while parents[root] != root {
        side ^= apart[root];
        root = parents[root];
    }
    let mut current = item;
    let mut rest = side;
    while parents[current] != current {
        let next = std::mem::replace(&mut parents[current], root);
        let step = std::mem::replace(&mut apart[current], rest);
        rest ^= step;
        current = next;
    }
    (root, side)
}

#[cfg(test)]
mod tests {
    use super::{flips, groups, labels, opposed_pair, Flips};

    #[test]
    fn pairs_flip_their_items_together_or_apart_from_the_first() {
        let pairs = [(3, 2, true), (2, 0, false), (4, 5, true)];
        let Flips {
            flipped,
            groups,
            conflicts,
        } = flips(&[None; 7], pairs);
        assert_eq!(flipped, [false, false, false, true, false, true, false]);
        assert_eq!(groups, [0, 1, 0, 0, 4, 4, 6]);
        assert!(conflicts.is_empty());
    }

    #[test]
    fn only_an_edge_with_two_uses_binds_its_users() {
        assert_eq!(opposed_pair([(3, true), (1, true)]), Some((3, 1, true)));
        assert_eq!(opposed_pair([(3, true), (1, false)]), Some((3, 1, false)));
        assert_eq!(opposed_pair([(3, true)]), None);
        assert_eq!(opposed_pair([(0, true), (1, true), (2, true)]), None);
    }

    #[test]
    fn the_first_seed_of_a_group_fixes_the_group() {
        let seeds = [None, None, Some(true), Some(true), None];
        let flips = flips(&seeds, [(0, 1, true), (1, 2, false), (2, 3, true)]);
        assert_eq!(flips.flipped, [false, true, true, false, false]);
        assert!(flips.conflicts.is_empty());
    }

    #[test]
    fn a_contradiction_names_its_pair_and_leaves_the_other_groups_alone() {
        let ring = [(0, 1, true), (1, 2, true), (2, 0, true)];
        let flips = flips(
            &[None; 5],
            ring.into_iter().chain([(3, 4, true), (3, 3, true)]),
        );
        assert_eq!(flips.conflicts, [2, 4]);
        assert_eq!(flips.groups, [0, 0, 0, 3, 3]);
        assert_eq!(flips.flipped, [false, true, false, false, true]);
    }

    #[test]
    fn flips_hold_every_pair_that_does_not_conflict() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state % bound).expect("a small value")
        };
        for (items, count) in [(1_u64, 3), (6, 4), (40, 30), (40, 90)] {
            let pairs: Vec<_> = (0..count)
                .map(|_| (next(items), next(items), next(2) == 1))
                .collect();
            let seeds = vec![None; usize::try_from(items).expect("a small value")];
            let flips = flips(&seeds, pairs.iter().copied());
            for (position, (first, second, apart)) in pairs.into_iter().enumerate() {
                assert_eq!(flips.groups[first], flips.groups[second]);
                assert_eq!(
                    flips.flipped[first] ^ flips.flipped[second] == apart,
                    !flips.conflicts.contains(&position)
                );
            }
        }
    }

    fn pairwise(keys: &[Vec<usize>]) -> Vec<usize> {
        let mut labels = vec![usize::MAX; keys.len()];
        let mut next = 0;
        for seed in 0..keys.len() {
            if labels[seed] != usize::MAX {
                continue;
            }
            labels[seed] = next;
            let mut pending = vec![seed];
            while let Some(item) = pending.pop() {
                for other in 0..keys.len() {
                    if labels[other] == usize::MAX
                        && keys[item].iter().any(|key| keys[other].contains(key))
                    {
                        labels[other] = next;
                        pending.push(other);
                    }
                }
            }
            next += 1;
        }
        labels
    }

    #[test]
    fn the_groups_are_those_of_a_pairwise_search() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state % bound).expect("a small value")
        };
        for (items, pool) in [(1, 1), (8, 4), (40, 30), (200, 150), (200, 400), (300, 60)] {
            let keys: Vec<Vec<usize>> = (0..items)
                .map(|_| (0..next(4)).map(|_| next(pool)).collect())
                .collect();
            let uses = keys
                .iter()
                .enumerate()
                .flat_map(|(item, keys)| keys.iter().map(move |&key| (item, key)));
            assert_eq!(
                labels(items, uses),
                pairwise(&keys),
                "{items} items over {pool} keys"
            );
        }
    }

    #[test]
    fn mesh_scale_face_connectivity_is_linear() {
        const FACES: usize = 1 << 17;
        let uses = (0..FACES).flat_map(|face| {
            let hub = (face % 4 < 2).then(|| format!("vertex:hub-{}", face % 2));
            [format!("edge:{face}"), format!("edge:{}", face + 2)]
                .into_iter()
                .chain(hub)
                .map(move |key| (face, key))
        });
        assert_eq!(
            groups(&labels(FACES, uses)),
            [
                (0..FACES).step_by(2).collect::<Vec<_>>(),
                (1..FACES).step_by(2).collect::<Vec<_>>(),
            ]
        );
    }
}
