// SPDX-License-Identifier: Apache-2.0

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::ControlFlow;

use super::{
    closing_edges, cycles, dependency_order, follow, keyed_cycles, Cycles, Descent, Refusal,
};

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

/// What a walk of `graph` from `roots` does with each edge, in its order.
fn descended(
    graph: &[&[usize]],
    roots: &[usize],
    limit: u64,
) -> Vec<(usize, usize, Result<(), Refusal>)> {
    let mut walk = Descent::new(limit);
    let mut passed = Vec::new();
    for &root in roots {
        walk.start(root);
        while let Some((node, edge)) = walk.next_edge(|node| graph[node].len()) {
            let target = graph[node][edge];
            passed.push((node, target, walk.enter(target)));
        }
    }
    passed
}

#[test]
fn a_descent_passes_each_edge_once_and_depth_first() {
    let graph: [&[usize]; 5] = [&[1, 2], &[3], &[3, 1], &[4], &[]];
    assert_eq!(
        descended(&graph, &[0], 9),
        [
            (0, 1, Ok(())),
            (1, 3, Ok(())),
            (3, 4, Ok(())),
            (0, 2, Ok(())),
            (2, 3, Ok(())),
            (2, 1, Ok(())),
        ]
    );
}

#[test]
fn a_descent_refuses_an_edge_to_a_node_on_the_path_whichever_edge_entered_it() {
    let graph: [&[usize]; 3] = [&[1, 2], &[2, 1], &[1]];
    let cycle = Err(Refusal::Cycle);
    assert_eq!(
        descended(&graph, &[0], 9),
        [
            (0, 1, Ok(())),
            (1, 2, Ok(())),
            (2, 1, cycle),
            (1, 1, cycle),
            (0, 2, Ok(())),
        ]
    );
}

#[test]
fn a_descent_goes_no_deeper_than_its_limit() {
    let graph: [&[usize]; 4] = [&[1], &[2, 0], &[3], &[]];
    assert_eq!(
        descended(&graph, &[0, 2], 2),
        [
            (0, 1, Ok(())),
            (1, 2, Err(Refusal::Depth)),
            (1, 0, Err(Refusal::Cycle)),
            (2, 3, Ok(())),
        ]
    );
}

#[test]
fn a_descent_starts_once_at_a_root_that_it_reached() {
    let graph: [&[usize]; 2] = [&[1], &[]];
    assert_eq!(descended(&graph, &[0, 1, 0], 9), [(0, 1, Ok(()))]);
}

#[test]
fn an_order_puts_each_node_after_its_targets_and_takes_the_lowest_place_first() {
    let targets: [&[usize]; 6] = [&[3], &[], &[1, 1], &[9], &[2], &[]];
    let place = [0, 5, 1, 4, 0, 3];
    let order = dependency_order(6, |node| targets[node].iter().copied(), |node| place[node]);
    // 5 (3), then 3 (4), which frees 0, then 1 (5), which frees 2 and then 4.
    assert_eq!(order, [5, 3, 0, 1, 2, 4]);
}

#[test]
fn an_order_leaves_out_the_nodes_on_a_cycle_and_those_that_lead_to_one() {
    let targets: [&[usize]; 5] = [&[1], &[2, 3], &[1], &[], &[4]];
    let order = dependency_order(5, |node| targets[node].iter().copied(), |node| node);
    assert_eq!(order, [3]);
    assert_eq!(
        cycles(5, |node| targets[node].iter().copied())
            .unordered()
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([0, 1, 2, 4])
    );
}

fn closing(targets: &[&[usize]], place: &[usize]) -> Vec<(usize, usize)> {
    let edges = |node: usize| targets[node].iter().copied();
    let closing = closing_edges(targets.len(), edges, |node| place[node]);
    let cut = &closing;
    let order = dependency_order(
        targets.len(),
        |node| edges(node).filter(move |target| !cut.contains(&(node, *target))),
        |node| place[node],
    );
    assert_eq!(order.len(), targets.len(), "a cycle is left");
    closing.into_iter().collect()
}

#[test]
fn the_lowest_node_of_a_cycle_loses_its_edges_into_it() {
    // 0 leads to the cycle of 1, 2, 3, and 2 leads out of it.
    let targets: [&[usize]; 5] = [&[2], &[2, 3, 4], &[3, 4], &[1], &[]];
    assert_eq!(closing(&targets, &[0, 1, 2, 3, 4]), [(1, 2), (1, 3)]);
    assert_eq!(closing(&targets, &[0, 3, 2, 1, 4]), [(3, 1)]);
    assert_eq!(closing(&[&[0], &[0]], &[1, 0]), [(0, 0)]);
    assert_eq!(closing(&[&[1], &[]], &[1, 0]), []);
}

#[test]
fn each_cycle_left_in_a_set_loses_one_more_edge() {
    let targets: [&[usize]; 5] = [&[1], &[0, 2], &[1, 3], &[2], &[3, 4]];
    assert_eq!(
        closing(&targets, &[0, 1, 2, 3, 4]),
        [(0, 1), (1, 2), (2, 3), (4, 4)]
    );
}

#[test]
fn a_long_chain_orders_and_a_long_cycle_loses_one_edge() {
    let count = 100_000;
    let order = dependency_order(count, |node| node.checked_sub(1), |node| count - node);
    assert_eq!(order, (0..count).collect::<Vec<_>>());
    let ring = |node: usize| [(node + 1) % count];
    let closing = closing_edges(count, ring, |node| node.abs_diff(7));
    assert_eq!(closing, BTreeSet::from([(7, 8)]));
}
