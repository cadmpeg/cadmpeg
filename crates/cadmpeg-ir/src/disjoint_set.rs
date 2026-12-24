// SPDX-License-Identifier: Apache-2.0
//! Root lookup and joins in a disjoint-set forest stored as parent indices,
//! and the groups that shared keys join.

use std::collections::HashMap;
use std::hash::Hash;

use crate::index::FastBuildHasher;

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

#[cfg(test)]
mod tests {
    use super::{groups, labels};

    #[test]
    fn a_chain_of_shared_keys_joins_items_and_groups_follow_their_first_items() {
        let uses = [
            (0, "a"),
            (1, "b"),
            (2, "a"),
            (2, "c"),
            (3, "c"),
            (5, "d"),
            (6, "d"),
            (6, "b"),
        ];
        let labels = labels(7, uses);
        assert_eq!(labels, [0, 1, 0, 0, 2, 1, 1]);
        assert_eq!(groups(&labels), [vec![0, 2, 3], vec![1, 5, 6], vec![4]]);
    }

    #[test]
    fn no_item_is_no_group() {
        let labels = labels::<&str>(0, []);
        assert!(groups(&labels).is_empty());
    }

    /// The groups that a search over every pair of items finds.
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
        // Two interleaved strips: face `i` shares an edge with face `i + 2`, and
        // every fourth face also touches one shared hub vertex of its strip. The
        // pairwise search needs about 2^33 set probes for this shell.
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
