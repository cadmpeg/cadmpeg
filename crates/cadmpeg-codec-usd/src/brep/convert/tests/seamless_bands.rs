// SPDX-License-Identifier: Apache-2.0
//! The one-turn domain of a face with a seamless full-turn loop.

use super::super::{add_turns, one_turn, LoopTrace};
use super::{sphere_of_two, unit_cone};
use crate::brep::{AnalyticSurface, SurfaceKind};

const TAU: f64 = std::f64::consts::TAU;

fn unit_cylinder() -> AnalyticSurface {
    AnalyticSurface {
        kind: SurfaceKind::Cylinder,
        params: vec![1.0],
        ..unit_cone()
    }
}

/// A loop of one use whose pcurve runs from `start` to `end`.
fn circle(use_: usize, start: [f64; 2], end: [f64; 2]) -> LoopTrace {
    LoopTrace {
        uses: vec![use_],
        ends: [start, end],
        u_span: [start[0].min(end[0]), start[0].max(end[0])],
        pole: false,
    }
}

#[test]
fn two_circles_in_opposite_directions_share_one_turn() {
    let loops = [
        circle(0, [0.0, 1.0], [-TAU, 1.0]),
        circle(1, [0.0, 0.0], [TAU, 0.0]),
    ];
    let whole = one_turn(&unit_cylinder(), &loops).expect("one turn");
    assert_eq!(whole.domain, [-TAU, 0.0]);
    assert_eq!(whole.shifts, [(1, -TAU)]);
}

#[test]
fn a_loop_inside_the_turn_keeps_its_place() {
    let mut hole = circle(2, [1.0, 0.5], [2.0, 0.5]);
    hole.u_span = [1.0, 2.0];
    let loops = [
        circle(0, [0.0, 1.0], [TAU, 1.0]),
        circle(1, [TAU, 0.0], [0.0, 0.0]),
        hole,
    ];
    let whole = one_turn(&unit_cylinder(), &loops).expect("one turn");
    assert_eq!(whole.domain, [0.0, TAU]);
    assert!(whole.shifts.is_empty());
}

#[test]
fn a_loop_closed_by_a_seam_reads_as_before() {
    let mut seam = circle(0, [0.0, 0.0], [0.0, 0.0]);
    seam.u_span = [0.0, TAU];
    assert!(one_turn(&unit_cylinder(), &[seam]).is_none());
}

#[test]
fn a_partial_turn_reads_as_before() {
    let loops = [circle(0, [0.0, 0.0], [std::f64::consts::PI, 0.0])];
    assert!(one_turn(&unit_cylinder(), &loops).is_none());
}

#[test]
fn a_full_turn_that_changes_v_reads_as_before() {
    let loops = [circle(0, [0.0, 0.0], [TAU, 1.0])];
    assert!(one_turn(&unit_cylinder(), &loops).is_none());
}

#[test]
fn a_face_with_a_pole_reads_as_before() {
    let mut apex = circle(1, [0.0, 0.0], [0.0, 0.0]);
    apex.pole = true;
    let loops = [circle(0, [0.0, 1.0], [TAU, 1.0]), apex];
    assert!(one_turn(&unit_cone(), &loops).is_none());
}

#[test]
fn a_sphere_reads_as_before() {
    let loops = [circle(0, [0.0, 0.5], [TAU, 0.5])];
    assert!(one_turn(&sphere_of_two(), &loops).is_none());
}

#[test]
fn circles_that_start_at_different_angles_read_as_before() {
    let loops = [
        circle(0, [0.0, 1.0], [TAU, 1.0]),
        circle(1, [1.0, 0.0], [1.0 + TAU, 0.0]),
    ];
    assert!(one_turn(&unit_cylinder(), &loops).is_none());
}

#[test]
fn a_hole_across_the_end_of_the_turn_reads_as_before() {
    let mut hole = circle(1, [TAU - 0.5, 0.5], [TAU + 0.5, 0.5]);
    hole.u_span = [TAU - 0.5, TAU + 0.5];
    let loops = [circle(0, [0.0, 1.0], [TAU, 1.0]), hole];
    assert!(one_turn(&unit_cylinder(), &loops).is_none());
}

#[test]
fn a_loop_that_starts_at_the_end_of_the_turn_moves_back_one_turn() {
    let loops = [
        circle(0, [0.0, 1.0], [TAU, 1.0]),
        circle(1, [TAU, 0.0], [2.0 * TAU, 0.0]),
    ];
    let whole = one_turn(&unit_cylinder(), &loops).expect("one turn");
    assert_eq!(whole.domain, [0.0, TAU]);
    assert_eq!(whole.shifts, [(1, -TAU)]);
}

#[test]
fn a_torus_band_shares_one_turn() {
    let torus = AnalyticSurface {
        kind: SurfaceKind::Torus,
        params: vec![3.0, 1.0],
        ..unit_cone()
    };
    let loops = [
        circle(0, [0.0, 1.0], [-TAU, 1.0]),
        circle(1, [0.0, 0.5], [TAU, 0.5]),
    ];
    let whole = one_turn(&torus, &loops).expect("one turn");
    assert_eq!(whole.domain, [-TAU, 0.0]);
    assert_eq!(whole.shifts, [(1, -TAU)]);
}

#[test]
fn a_shift_adds_to_the_turns_that_join_a_use() {
    let mut turns = vec![(4, [TAU, 0.0])];
    add_turns(&mut turns, &[(4, -TAU), (5, -TAU)]);
    assert_eq!(turns, [(4, [0.0, 0.0]), (5, [-TAU, 0.0])]);
}
