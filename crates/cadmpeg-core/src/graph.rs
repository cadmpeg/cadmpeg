// SPDX-License-Identifier: Apache-2.0
//! Walks of directed graphs of records, without recursion.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap, HashSet};
use std::hash::{BuildHasher, Hash};
use std::ops::ControlFlow;

/// The cycles of a directed graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cycles<N> {
    /// The sets of nodes that reach each other, and each node with an edge to
    /// itself. A set is in increasing order, and the sets are in the order of
    /// their first nodes.
    pub sets: Vec<Vec<N>>,
    /// The nodes on no cycle from which an edge path leads to one, in
    /// increasing order.
    pub dependents: Vec<N>,
}

impl<N> Cycles<N> {
    /// The nodes that lie on a cycle.
    pub fn members(self) -> impl Iterator<Item = N> {
        self.sets.into_iter().flatten()
    }

    /// The nodes that lie on a cycle or lead to one: those that no order of
    /// the graph can put after everything they need.
    pub fn unordered(self) -> impl Iterator<Item = N> {
        self.sets.into_iter().flatten().chain(self.dependents)
    }
}

/// The order number of a node whose set is complete.
const COMPLETE: usize = usize::MAX;

/// A node on the path of the walk.
struct Visit<T> {
    node: usize,
    targets: T,
    /// The lowest order number that the walk from here reached.
    lowest: usize,
    /// The number of nodes in incomplete sets before this one.
    below: usize,
    /// Whether an edge of the node leads to itself.
    to_itself: bool,
    /// Whether an edge path from the node leads to a complete cycle.
    to_cycle: bool,
}

/// The cycles of the graph of the nodes below `count`, whose edges `targets`
/// gives. `targets` runs once for each node. An edge to a node at or past
/// `count` leads nowhere.
pub fn cycles<T: IntoIterator<Item = usize>>(
    count: usize,
    mut targets: impl FnMut(usize) -> T,
) -> Cycles<usize> {
    // Order numbers start at 1; 0 marks a node that the walk did not reach.
    let mut order: Vec<usize> = std::iter::repeat_n(0, count).collect();
    let mut to_cycle = Vec::new();
    let mut reached = 0;
    let mut incomplete = Vec::new();
    let mut path = Vec::new();
    let mut sets = Vec::new();
    let mut dependents = Vec::new();
    for start in 0..count {
        let mut next = (order[start] == 0).then_some(start);
        loop {
            if let Some(node) = next.take() {
                reached += 1;
                order[node] = reached;
                path.push(Visit {
                    node,
                    targets: targets(node).into_iter(),
                    lowest: reached,
                    below: incomplete.len(),
                    to_itself: false,
                    to_cycle: false,
                });
                incomplete.push(node);
            }
            let Some(visit) = path.last_mut() else {
                break;
            };
            if let Some(target) = visit.targets.next() {
                match order.get(target) {
                    None => {}
                    Some(0) => next = Some(target),
                    Some(&COMPLETE) => {
                        visit.to_cycle |= to_cycle.get(target) == Some(&true);
                    }
                    Some(&number) => {
                        visit.lowest = visit.lowest.min(number);
                        visit.to_itself |= target == visit.node;
                    }
                }
                continue;
            }
            let Some(Visit {
                node,
                lowest,
                below,
                to_itself,
                to_cycle: mut leads,
                ..
            }) = path.pop()
            else {
                break;
            };
            if lowest == order[node] {
                let cyclic = to_itself || incomplete.len() - below > 1;
                if cyclic {
                    let mut set = incomplete.split_off(below);
                    set.sort_unstable();
                    to_cycle.resize(count, false);
                    for &member in &set {
                        order[member] = COMPLETE;
                        to_cycle[member] = true;
                    }
                    sets.push(set);
                    leads = true;
                } else {
                    incomplete.pop();
                    order[node] = COMPLETE;
                    if leads {
                        to_cycle[node] = true;
                        dependents.push(node);
                    }
                }
            }
            if let Some(parent) = path.last_mut() {
                parent.lowest = parent.lowest.min(lowest);
                parent.to_cycle |= leads;
            }
        }
    }
    sets.sort_unstable();
    dependents.sort_unstable();
    Cycles { sets, dependents }
}

/// The cycles of the graph whose rows are a node and the targets of its
/// edges. The first row of a node counts. An edge to a target that has no row
/// leads nowhere.
pub fn keyed_cycles<K: Copy + Ord, T: IntoIterator<Item = K>>(
    rows: impl IntoIterator<Item = (K, T)>,
) -> Cycles<K> {
    let mut rows = rows
        .into_iter()
        .map(|(key, targets)| (key, Some(targets)))
        .collect::<Vec<_>>();
    rows.sort_by_key(|(key, _)| *key);
    rows.dedup_by(|(later, _), (first, _)| later == first);
    let (keys, mut targets): (Vec<K>, Vec<Option<T>>) = rows.into_iter().unzip();
    let found = cycles(keys.len(), |node| {
        targets[node]
            .take()
            .into_iter()
            .flatten()
            .filter_map(|target| keys.binary_search(&target).ok())
    });
    let keyed = |nodes: Vec<usize>| nodes.into_iter().map(|node| keys[node]).collect();
    Cycles {
        sets: found.sets.into_iter().map(keyed).collect(),
        dependents: keyed(found.dependents),
    }
}

/// The nodes below `count` in an order that puts each node after the nodes that
/// its edges lead to. Of the nodes that can come next, the one of the lowest
/// `place` does. `targets` and `place` run once for each node. An edge to a
/// node at or past `count` leads nowhere.
///
/// A node that lies on a cycle or leads to one is not in the order, so the
/// order is shorter than `count` exactly where the graph has a cycle.
pub fn dependency_order<T: IntoIterator<Item = usize>, P: Ord>(
    count: usize,
    mut targets: impl FnMut(usize) -> T,
    mut place: impl FnMut(usize) -> P,
) -> Vec<usize> {
    let mut readers: Vec<Vec<usize>> = Vec::new();
    readers.resize_with(count, Vec::new);
    let mut waiting = Vec::new();
    let mut ready = BinaryHeap::new();
    for node in 0..count {
        let mut edges = 0_usize;
        for target in targets(node) {
            if let Some(readers) = readers.get_mut(target) {
                readers.push(node);
                edges += 1;
            }
        }
        let place = place(node);
        if edges == 0 {
            ready.push(Reverse((place, node)));
            waiting.push((0, None));
        } else {
            waiting.push((edges, Some(place)));
        }
    }
    let mut order = Vec::new();
    while let Some(Reverse((_, node))) = ready.pop() {
        order.push(node);
        for reader in std::mem::take(&mut readers[node]) {
            let (edges, place) = &mut waiting[reader];
            *edges -= 1;
            if *edges == 0 {
                ready.extend(place.take().map(|place| Reverse((place, reader))));
            }
        }
    }
    order
}

/// Edges, each as a node and its target, without which the graph of the nodes
/// below `count` has no cycle.
///
/// In each set of nodes that reach each other, the node of the lowest `place`
/// loses its edges into the set. A cycle that the rest of the set still holds
/// loses the edge that leads back to a node of the path that reaches it, on a
/// walk of the set from that lowest node against the edges, lowest `place`
/// first. The work is linear in the edges.
pub fn closing_edges<T: IntoIterator<Item = usize>, P: Ord>(
    count: usize,
    targets: impl Fn(usize) -> T,
    place: impl Fn(usize) -> P,
) -> BTreeSet<(usize, usize)> {
    #[derive(Clone, Copy, PartialEq)]
    enum Walked {
        OnPath,
        Left,
    }
    let mut closing = BTreeSet::new();
    let mut walked = HashMap::new();
    for mut set in cycles(count, &targets).sets {
        let mut readers = set
            .iter()
            .map(|&node| (node, Vec::new()))
            .collect::<HashMap<_, _>>();
        set.sort_by_key(|&node| Reverse(place(node)));
        for &node in &set {
            for target in targets(node) {
                if let Some(readers) = readers.get_mut(&target) {
                    readers.push(node);
                }
            }
        }
        let mut path = Vec::new();
        let mut next = set.last().copied();
        loop {
            if let Some(node) = next.take() {
                walked.insert(node, Walked::OnPath);
                path.push(node);
            }
            let Some(&node) = path.last() else {
                break;
            };
            match readers.get_mut(&node).and_then(Vec::pop) {
                Some(reader) => match walked.get(&reader) {
                    None => next = Some(reader),
                    Some(Walked::OnPath) => {
                        closing.insert((reader, node));
                    }
                    Some(Walked::Left) => {}
                },
                None => {
                    walked.insert(node, Walked::Left);
                    path.pop();
                }
            }
        }
    }
    closing
}

/// The answer that the chain of single links from `start` ends in. `step`
/// gives the answer of a link or the next link. `known` keeps the answer of
/// each link that a walk passed, so that `step` runs once for each. A chain
/// that returns to one of its links has no answer.
pub fn follow<K: Copy + Eq + Hash, A: Clone, S: BuildHasher>(
    start: K,
    known: &mut HashMap<K, Option<A>, S>,
    mut step: impl FnMut(K) -> ControlFlow<Option<A>, K>,
) -> Option<A> {
    if let Some(answer) = known.get(&start) {
        return answer.clone();
    }
    let mut passed = Vec::new();
    let mut link = start;
    let answer = loop {
        known.insert(link, None);
        match step(link) {
            ControlFlow::Break(answer) => break answer,
            ControlFlow::Continue(next) => {
                passed.push(link);
                link = next;
            }
        }
        if let Some(answer) = known.get(&link) {
            break answer.clone();
        }
    };
    if answer.is_some() {
        for link in passed.into_iter().chain([link]) {
            known.insert(link, answer.clone());
        }
    }
    answer
}

/// The nodes that a path from one of `roots` reaches, the roots included.
/// `edges` gives the targets of the edges of a node.
pub fn reached<K: Copy + Eq + Hash, T: IntoIterator<Item = K>>(
    roots: impl IntoIterator<Item = K>,
    edges: impl Fn(K) -> T,
) -> HashSet<K> {
    let mut reached = HashSet::new();
    let mut pending: Vec<K> = roots.into_iter().collect();
    while let Some(node) = pending.pop() {
        if reached.insert(node) {
            pending.extend(edges(node));
        }
    }
    reached
}

/// Why a walk does not go down an edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The edge leads to a node on the path from the root, so it closes a
    /// cycle.
    Cycle,
    /// The edge leaves a node at the depth limit.
    Depth,
}

/// A walk down a directed graph, depth first, that passes each edge once. The
/// walk stands at the last node of a path from a root. A node is on the path
/// from the first edge that enters it until the walk has passed all its edges,
/// and a later edge to the node does not walk its edges again.
#[derive(Debug)]
pub struct Descent<K> {
    /// The nodes from the root to the node where the walk stands, each with
    /// the number of edges that the walk passed.
    path: Vec<(K, usize)>,
    /// The nodes that the walk reached, and whether each is on the path.
    reached: HashMap<K, bool>,
    limit: u64,
}

impl<K: Copy + Eq + Hash> Descent<K> {
    /// A walk whose paths hold at most `limit` nodes.
    #[must_use]
    pub fn new(limit: u64) -> Self {
        Self {
            path: Vec::new(),
            reached: HashMap::new(),
            limit,
        }
    }

    /// Puts the walk at `root`, where it did not reach it.
    pub fn start(&mut self, root: K) {
        if !self.reached.contains_key(&root) {
            self.push(root);
        }
    }

    /// The node where the walk stands and the number of its next edge, or
    /// `None` at the end of the walk. `edges` gives the number of edges of a
    /// node.
    pub fn next_edge(&mut self, edges: impl Fn(K) -> usize) -> Option<(K, usize)> {
        while let Some((node, passed)) = self.path.last_mut() {
            if *passed < edges(*node) {
                let edge = (*node, *passed);
                *passed += 1;
                return Some(edge);
            }
            self.reached.insert(*node, false);
            self.path.pop();
        }
        None
    }

    /// Goes down an edge from the node where the walk stands to `target`. The
    /// walk stands at `target` where this edge is the first that reaches it.
    ///
    /// # Errors
    ///
    /// The reason why the walk does not go down the edge.
    pub fn enter(&mut self, target: K) -> Result<(), Refusal> {
        match self.reached.get(&target) {
            Some(true) => Err(Refusal::Cycle),
            _ if crate::decode::u64_from_index(self.path.len()) >= self.limit => {
                Err(Refusal::Depth)
            }
            Some(false) => Ok(()),
            None => {
                self.push(target);
                Ok(())
            }
        }
    }

    /// Whether the walk reached `node`.
    pub fn has_reached(&self, node: K) -> bool {
        self.reached.contains_key(&node)
    }

    fn push(&mut self, node: K) {
        self.reached.insert(node, true);
        self.path.push((node, 0));
    }
}

#[cfg(test)]
mod tests;
