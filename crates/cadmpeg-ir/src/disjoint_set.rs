// SPDX-License-Identifier: Apache-2.0
//! Root lookup and joins in a disjoint-set forest stored as parent indices.

/// The root of `node`, halving each path it walks.
pub fn root(parents: &mut [usize], mut node: usize) -> usize {
    while parents[node] != node {
        parents[node] = parents[parents[node]];
        node = parents[node];
    }
    node
}

/// The root of `node`, pointing each node on the path directly at it.
pub fn compressed_root(parents: &mut [usize], node: usize) -> usize {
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
