// SPDX-License-Identifier: Apache-2.0
//! Points of a flat wall folded back, against points worked by hand: a sheet 2
//! mm thick, a bend of 90 degrees about an inside radius of 1 mm that starts 57
//! mm along the sheet, and a K-factor of 0.44.

use std::f64::consts::FRAC_PI_2;

use super::*;

const EPS: f64 = 1.0e-12;

fn state() -> FlatState {
    FlatState {
        start: Point3::new(0.0, 57.0, 2.0),
        along: Vector3::new(1.0, 0.0, 0.0),
        outward: Vector3::new(0.0, 1.0, 0.0),
        towards: Vector3::new(0.0, 0.0, 1.0),
        thickness: 2.0,
        radius: 1.0,
        angle: FRAC_PI_2,
        developed: FRAC_PI_2 * 1.88,
        wall: 17.0,
        fixed: 6,
    }
}

fn assert_folds(flat: [f64; 3], folded: [f64; 3]) {
    let found = state().folded(Point3::from(flat));
    assert!(found.distance(Point3::from(folded)) < EPS, "{found:?}");
}

#[test]
fn the_sheet_before_the_bend_stays_in_place() {
    assert_folds([10.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
    assert_folds([10.0, 57.0, 2.0], [10.0, 57.0, 2.0]);
}

#[test]
fn the_end_of_the_bend_is_one_radius_out_and_up() {
    let end = 57.0 + state().developed;
    assert_folds([0.0, end, 2.0], [0.0, 58.0, 3.0]);
    assert_folds([0.0, end, 0.0], [0.0, 60.0, 3.0]);
}

#[test]
fn the_middle_of_the_bend_turns_by_half_its_angle() {
    let half = 0.5 * std::f64::consts::SQRT_2;
    assert_folds(
        [0.0, 57.0 + 0.5 * state().developed, 0.0],
        [0.0, 57.0 + 3.0 * half, 3.0 - 3.0 * half],
    );
}

#[test]
fn the_wall_keeps_its_length_beyond_the_bend() {
    let end = 57.0 + state().developed;
    assert_folds([40.0, end + 17.0, 2.0], [40.0, 58.0, 20.0]);
    assert_folds([40.0, end + 17.0, 0.0], [40.0, 60.0, 20.0]);
}

#[test]
fn an_edge_across_the_bend_meets_both_of_its_limits() {
    let state = state();
    let point = |y: f64| Point3::new(40.0, y, 2.0);
    let found = state.crossings([point(66.0), point(50.0)]);
    let expected = [point(57.0), point(57.0 + state.developed)];
    assert_eq!(found.len(), 2);
    for (found, expected) in found.into_iter().zip(expected) {
        assert!(found.distance(expected) < EPS, "{found:?}");
    }
    assert!(state.crossings([point(57.0), point(50.0)]).is_empty());
}

/// A circle of 5 mm on the face at 2 mm, about a point at `y` across the sheet.
fn circle(y: f64) -> CircleCurve {
    CircleCurve::try_new(
        Point3::new(50.0, y, 2.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        5.0,
    )
    .expect("circle")
}

fn assert_same_points(found: &[Point3], expected: &[Point3]) {
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for point in expected {
        assert!(
            found.iter().any(|found| found.distance(*point) < EPS),
            "{point:?} is not in {found:?}"
        );
    }
}

#[test]
fn a_round_hole_across_the_bend_meets_each_limit_twice() {
    let state = state();
    let end = state.developed;
    let half = (25.0 - end * end).sqrt();
    assert_same_points(
        &state.arc_crossings(&circle(57.0), [0.25, 0.25 + TAU]),
        &[
            Point3::new(45.0, 57.0, 2.0),
            Point3::new(55.0, 57.0, 2.0),
            Point3::new(50.0 - half, 57.0 + end, 2.0),
            Point3::new(50.0 + half, 57.0 + end, 2.0),
        ],
    );
}

#[test]
fn an_arc_meets_a_limit_only_within_its_own_angles() {
    let state = state();
    let end = state.developed;
    let half = (25.0 - end * end).sqrt();
    let expected = [
        Point3::new(45.0, 57.0, 2.0),
        Point3::new(50.0 - half, 57.0 + end, 2.0),
    ];
    let range = [FRAC_PI_2, 3.0 * FRAC_PI_2];
    assert_same_points(&state.arc_crossings(&circle(57.0), range), &expected);
    let turned = range.map(|angle| angle - TAU);
    assert_same_points(&state.arc_crossings(&circle(57.0), turned), &expected);
}

#[test]
fn a_circle_that_touches_the_bend_or_is_clear_of_it_meets_no_limit() {
    for y in [52.0, 40.0] {
        assert_same_points(&state().arc_crossings(&circle(y), [0.0, TAU]), &[]);
    }
}
