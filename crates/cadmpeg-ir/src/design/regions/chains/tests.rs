// SPDX-License-Identifier: Apache-2.0
use super::{begun_by_least, bounds_area, chains, loops, path, Chain, Link};

/// Links by position, negative and less one for a reversed curve.
fn signed(links: &[Link]) -> Vec<i32> {
    links
        .iter()
        .map(|link| {
            let curve = i32::try_from(link.curve).expect("a small position");
            if link.reversed {
                -curve - 1
            } else {
                curve
            }
        })
        .collect()
}

fn walked(chain: &Chain) -> (&'static str, Vec<i32>) {
    match chain {
        Chain::Closed(links) => ("closed", signed(links)),
        Chain::Open(links) => ("open", signed(links)),
        Chain::Branched(curves) => (
            "branched",
            curves
                .iter()
                .map(|curve| i32::try_from(*curve).expect("a small position"))
                .collect(),
        ),
    }
}

fn parts(ends: &[[&str; 2]]) -> Vec<(&'static str, Vec<i32>)> {
    chains(ends).iter().map(walked).collect()
}

#[test]
fn a_loop_starts_forward_with_its_first_curve() {
    // Curve 1 is apart and open; the others are one square, drawn at random.
    let square = [["c", "b"], ["x", "y"], ["c", "d"], ["a", "b"], ["a", "d"]];
    assert_eq!(
        parts(&square),
        [("closed", vec![0, -4, 4, -3]), ("open", vec![1])]
    );
}

#[test]
fn a_loop_can_start_with_the_curve_of_the_least_key() {
    let Some(Chain::Closed(links)) = chains(&[["a", "b"], ["c", "b"], ["c", "a"]]).pop() else {
        panic!("a triangle");
    };
    assert_eq!(signed(&links), [0, -2, 2]);
    let begun = |least: usize| signed(&begun_by_least(links.clone(), |curve| curve != least));
    assert_eq!(begun(0), [0, -2, 2]);
    assert_eq!(begun(1), [1, -1, -3]);
    assert_eq!(begun(2), [2, 0, -2]);
}

#[test]
fn an_open_chain_runs_from_its_lesser_free_joint() {
    assert_eq!(
        parts(&[["d", "c"], ["a", "b"], ["c", "b"]]),
        [("open", vec![1, -3, -1])]
    );
}

#[test]
fn a_curve_can_close_alone_and_two_curves_can_close_together() {
    assert_eq!(
        parts(&[["a", "a"], ["b", "c"], ["b", "c"]]),
        [("closed", vec![0]), ("closed", vec![1, -3])]
    );
}

#[test]
fn a_joint_of_more_than_two_ends_branches_its_part() {
    let hanging = [["a", "b"], ["b", "c"], ["c", "a"], ["a", "x"], ["x", "y"]];
    assert_eq!(parts(&hanging), [("branched", vec![0, 1, 2, 3, 4])]);
    let found = loops(&hanging);
    assert_eq!(
        found
            .closed
            .iter()
            .map(|links| signed(links))
            .collect::<Vec<_>>(),
        [[0, 1, 2]]
    );
    assert_eq!(found.loose, [3, 4]);
    assert!(found.branched.is_empty());
    // A curve that closes at a joint of another loop.
    assert_eq!(
        parts(&[["a", "b"], ["b", "a"], ["a", "a"]]),
        [("branched", vec![0, 1, 2])]
    );
}

#[test]
fn a_curve_between_two_loops_or_across_one_has_no_free_end() {
    let across = [["a", "b"], ["b", "c"], ["c", "d"], ["d", "a"], ["a", "c"]];
    let found = loops(&across);
    assert_eq!(found.branched, [[0, 1, 2, 3, 4]]);
    assert!(found.closed.is_empty() && found.loose.is_empty());
}

#[test]
fn many_curves_at_one_joint_are_one_part() {
    let ends = (1..1 << 14).map(|tip| [0, tip]).collect::<Vec<_>>();
    assert_eq!(chains(&ends), [Chain::Branched((0..ends.len()).collect())]);
    assert_eq!(loops(&ends).loose.len(), ends.len());
}

#[test]
fn two_lines_bound_no_area_and_an_arc_with_its_chord_does() {
    let pair = |curves: &[usize]| {
        curves
            .iter()
            .map(|curve| Link {
                curve: *curve,
                reversed: false,
            })
            .collect::<Vec<_>>()
    };
    let is_line = |curve: usize| curve < 3;
    assert!(!bounds_area(&pair(&[0]), is_line));
    assert!(!bounds_area(&pair(&[0, 1]), is_line));
    assert!(bounds_area(&pair(&[0, 3]), is_line));
    assert!(bounds_area(&pair(&[3]), is_line));
    assert!(bounds_area(&pair(&[0, 1, 2]), is_line));
}

/// The path as its signed curves, whether it closes and whether it is stated.
fn run(ends: &[[&str; 2]], key: impl Fn(usize) -> usize) -> Option<(Vec<i32>, bool, bool)> {
    path(ends, key).map(|path| (signed(&path.links), path.closed, path.stated()))
}

#[test]
fn a_path_runs_the_way_of_more_of_its_curves() {
    let stored = |curve| curve;
    let forward = [["b", "c"], ["a", "b"], ["c", "d"]];
    assert_eq!(run(&forward, stored), Some((vec![1, 0, 2], false, true)));
    let mixed = [["b", "a"], ["c", "b"], ["c", "d"]];
    assert_eq!(run(&mixed, stored), Some((vec![-3, 1, 0], false, false)));
    // Curves 1 and 2 outvote the first curve, which still starts the ring.
    let ring = [["a", "b"], ["c", "b"], ["a", "c"]];
    assert_eq!(run(&ring, stored), Some((vec![-1, 2, 1], true, false)));
}

#[test]
fn the_key_settles_a_path_that_both_ways_run_alike() {
    let open = [["b", "a"], ["b", "c"]];
    assert_eq!(run(&open, |at| at), Some((vec![-1, 1], false, false)));
    assert_eq!(run(&open, |at| 1 - at), Some((vec![-2, 0], false, false)));
    let ring = [["a", "b"], ["a", "b"]];
    assert_eq!(run(&ring, |at| at), Some((vec![0, -2], true, false)));
    assert_eq!(run(&ring, |at| 1 - at), Some((vec![1, -1], true, false)));
}

#[test]
fn curves_that_part_or_branch_make_no_path() {
    assert_eq!(run(&[], |at| at), None);
    assert_eq!(run(&[["a", "b"], ["c", "d"]], |at| at), None);
    assert_eq!(run(&[["a", "b"], ["b", "c"], ["b", "d"]], |at| at), None);
    assert_eq!(run(&[["a", "a"]], |at| at), Some((vec![0], true, false)));
}
