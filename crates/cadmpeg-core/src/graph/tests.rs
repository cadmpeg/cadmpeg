// SPDX-License-Identifier: Apache-2.0

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::ControlFlow;

use super::{cycles, follow, keyed_cycles, Cycles};

fn on_cycles<'a>(edges: &[(&'a str, &'a str)]) -> BTreeSet<&'a str> {
    let mut graph: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for &(from, to) in edges {
        graph.entry(from).or_default().insert(to);
        graph.entry(to).or_default();
    }
    keyed_cycles(graph).members().collect()
}

#[test]
fn a_node_that_enters_a_cycle_already_walked_is_on_it() {
    let edges = [("a", "b"), ("b", "c"), ("c", "a"), ("a", "d"), ("d", "b")];
    assert_eq!(on_cycles(&edges), BTreeSet::from(["a", "b", "c", "d"]));
}

#[test]
fn a_node_that_only_reaches_a_cycle_is_off_it() {
    let edges = [("e", "a"), ("a", "b"), ("b", "a"), ("b", "f")];
    assert_eq!(on_cycles(&edges), BTreeSet::from(["a", "b"]));
}

#[test]
fn paths_that_part_and_meet_again_have_no_cycle_and_a_self_edge_is_one() {
    let rejoined = [("a", "b"), ("a", "c"), ("b", "d"), ("c", "d")];
    assert!(on_cycles(&rejoined).is_empty());
    assert_eq!(on_cycles(&[("a", "a")]), BTreeSet::from(["a"]));
}

#[test]
fn an_edge_to_a_node_the_graph_does_not_hold_is_followed_nowhere() {
    let graph = BTreeMap::from([("a", BTreeSet::from(["missing"]))]);
    assert_eq!(keyed_cycles(graph).members().count(), 0);
    assert_eq!(cycles(1, |_| [7]).members().count(), 0);
}

#[test]
fn a_cycle_names_the_nodes_that_lead_to_it_and_not_those_it_leads_to() {
    let targets: [&[usize]; 7] = [&[1], &[2, 5], &[3], &[2, 6], &[1, 4], &[], &[5]];
    assert_eq!(
        cycles(targets.len(), |node| targets[node].iter().copied()),
        Cycles {
            sets: vec![vec![2, 3], vec![4]],
            dependents: vec![0, 1],
        }
    );
}

#[test]
fn the_first_row_of_a_key_counts() {
    let rows = [("b", ["a"]), ("a", ["b"]), ("a", ["a"])];
    let found = keyed_cycles(rows);
    assert_eq!(found.sets, [["a", "b"]]);
}

#[test]
fn cycles_agree_with_reachability_on_random_graphs() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let limit = u64::try_from(limit).expect("a small limit");
        usize::try_from(state % limit).expect("a value below a usize")
    };
    for _ in 0..2_000 {
        let count = 1 + below(9);
        let mut reaches = vec![vec![false; count]; count];
        let mut targets = vec![Vec::new(); count];
        for _ in 0..below(count * 2 + 1) {
            let (from, to) = (below(count), below(count));
            targets[from].push(to);
            reaches[from][to] = true;
        }
        for through in 0..count {
            for from in 0..count {
                for to in 0..count {
                    reaches[from][to] |= reaches[from][through] && reaches[through][to];
                }
            }
        }
        let mut sets = Vec::new();
        let mut dependents = Vec::new();
        for node in 0..count {
            if reaches[node][node] {
                let set = (0..count)
                    .filter(|&other| reaches[node][other] && reaches[other][node])
                    .collect::<Vec<_>>();
                if set[0] == node {
                    sets.push(set);
                }
            } else if (0..count).any(|other| reaches[node][other] && reaches[other][other]) {
                dependents.push(node);
            }
        }
        assert_eq!(
            cycles(count, |node| targets[node].iter().copied()),
            Cycles { sets, dependents },
            "{targets:?}"
        );
    }
}

#[test]
fn a_chain_of_a_million_nodes_is_walked_without_recursion() {
    let count = 1_000_000;
    let ring = cycles(count, |node| [(node + 1) % count]);
    assert_eq!(ring.sets.len(), 1);
    assert_eq!(ring.members().count(), count);
    let chain = cycles(count, |node| [node + 1]);
    assert_eq!(chain.unordered().count(), 0);
}

#[test]
fn walks_answer_the_first_stop_and_share_it() {
    let steps = Cell::new(0usize);
    let mut known = HashMap::new();
    let mut stop = |start: u32| {
        follow(start, &mut known, |node| {
            steps.set(steps.get() + 1);
            match node {
                0 => ControlFlow::Break(Some(0)),
                9 => ControlFlow::Break(None),
                node => ControlFlow::Continue(node - 1),
            }
        })
    };
    for start in (1..=8).rev() {
        assert_eq!(stop(start), Some(0));
    }
    assert_eq!(steps.get(), 9);
    assert_eq!(stop(9), None);
}

#[test]
fn a_cycle_without_a_stop_answers_none() {
    let mut known = HashMap::new();
    let mut stop = |start: u32| {
        follow(start, &mut known, |node| match node {
            0 => ControlFlow::Break(Some(0)),
            3 => ControlFlow::Continue(1),
            node => ControlFlow::Continue(node + 1),
        })
    };
    assert_eq!(stop(1), None);
    assert_eq!(stop(2), None);
    assert_eq!(stop(0), Some(0));
}
