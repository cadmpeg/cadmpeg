// SPDX-License-Identifier: Apache-2.0

use super::{loop_order, loop_order_within, open_joints, LoopOrderError};

#[test]
fn a_continuous_listed_order_is_the_walking_order() {
    let ends = [("a", "b"), ("b", "c"), ("c", "a")];
    assert_eq!(loop_order(&ends), Ok(vec![0, 1, 2]));
}

#[test]
fn an_open_joint_is_a_coedge_that_ends_off_the_next_start() {
    let joints = |ends: &[(char, char)]| open_joints(ends.iter().copied()).collect::<Vec<_>>();
    assert_eq!(joints(&[]), Vec::<usize>::new());
    assert_eq!(joints(&[('a', 'a')]), Vec::<usize>::new());
    assert_eq!(joints(&[('a', 'b')]), [0]);
    assert_eq!(
        joints(&[('a', 'b'), ('b', 'c'), ('c', 'a')]),
        Vec::<usize>::new()
    );
    assert_eq!(joints(&[('a', 'b'), ('c', 'a'), ('b', 'c')]), [0, 1, 2]);
    assert_eq!(joints(&[('a', 'b'), ('b', 'c'), ('d', 'a')]), [1]);
}

#[test]
fn a_reversed_listed_order_chains_from_its_first_coedge() {
    let ends = [("a", "b"), ("d", "a"), ("c", "d"), ("b", "c")];
    assert_eq!(loop_order(&ends), Ok(vec![0, 3, 2, 1]));
}

#[test]
fn a_permuted_listed_order_chains_from_its_first_coedge() {
    let ends = [("b", "a"), ("c", "b"), ("a", "d"), ("d", "c")];
    assert_eq!(loop_order(&ends), Ok(vec![0, 2, 3, 1]));
}

#[test]
fn a_seam_loop_chains_through_its_closed_edges_from_any_listing() {
    // Bottom circle v→v, seam v→w, top circle w→w, seam w→v.
    let listings = [
        [("v", "v"), ("v", "w"), ("w", "w"), ("w", "v")],
        [("w", "v"), ("v", "v"), ("v", "w"), ("w", "w")],
        [("w", "v"), ("w", "w"), ("v", "w"), ("v", "v")],
    ];
    for ends in listings {
        let order = loop_order(&ends).expect("one closed chain");
        assert_eq!(order.len(), 4);
        for pair in order.windows(2) {
            assert_eq!(ends[pair[0]].1, ends[pair[1]].0);
        }
    }
}

#[test]
fn a_continuous_loop_with_several_orders_keeps_the_listed_order() {
    let ends = [("v", "v"); 4];
    assert_eq!(loop_order(&ends), Ok(vec![0, 1, 2, 3]));
}

#[test]
fn several_closed_chains_are_ambiguous() {
    let ends = [("x", "y"), ("x", "y"), ("y", "x"), ("y", "x")];
    assert_eq!(loop_order(&ends), Err(LoopOrderError::Ambiguous));
}

#[test]
fn coedges_without_a_closed_chain_have_no_order() {
    let open = [("a", "b"), ("b", "c"), ("c", "d")];
    assert_eq!(loop_order(&open), Err(LoopOrderError::Failed));
    let none: [(&str, &str); 0] = [];
    assert_eq!(loop_order(&none), Err(LoopOrderError::Failed));
}

#[test]
fn a_long_reversed_listed_order_chains_from_its_first_coedge() {
    const COEDGES: usize = 16_000;
    let ends: Vec<(usize, usize)> = std::iter::once((0, 1))
        .chain((1..COEDGES).map(|at| (COEDGES - at, (COEDGES - at + 1) % COEDGES)))
        .collect();
    let order: Vec<usize> = std::iter::once(0).chain((1..COEDGES).rev()).collect();
    assert!(
        loop_order(&ends) == Ok(order),
        "the reversed loop has one order"
    );
}

#[test]
fn the_search_stops_at_its_step_limit_and_counts_its_steps() {
    let ends = [("x", "y"), ("x", "y"), ("y", "x"), ("y", "x")];
    assert_eq!(
        loop_order_within(&ends, 2),
        (Err(LoopOrderError::Exhausted), 3)
    );
    let reversed = [("a", "b"), ("d", "a"), ("c", "d"), ("b", "c")];
    assert_eq!(loop_order_within(&reversed, usize::MAX).1, 3);
    let continuous = [("a", "b"), ("b", "c"), ("c", "a")];
    assert_eq!(loop_order_within(&continuous, 0), (Ok(vec![0, 1, 2]), 0));
}
