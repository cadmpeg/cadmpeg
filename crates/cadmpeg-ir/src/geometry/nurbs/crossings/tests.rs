// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI, TAU};

use super::*;
use crate::scalar::PositiveLength;

/// Agreement of two values that differ by the rounding of a quadrature.
const EPS_VALUE: f64 = 1.0e-10;
/// The distance within which a crossing is found.
const EPS_FOUND: f64 = 1.0e-6;
const WORK: usize = 100_000;

fn curve(degree: u32, knots: &[f64], poles: &[(f64, f64)], weights: Option<&[f64]>) -> PlanarSpans {
    let curve = PcurveNurbs::from_lanes(
        degree,
        knots.to_vec(),
        poles.iter().map(|(u, v)| Point2::new(*u, *v)).collect(),
        weights.map(<[f64]>::to_vec),
        false,
    )
    .expect("curve");
    PlanarSpans::build(&curve).expect("spans")
}

/// The parabola v = u * u from u = 0 to u = 1, with u as its parameter.
fn parabola() -> PlanarSpans {
    curve(
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        &[(0.0, 0.0), (0.5, 0.0), (1.0, 1.0)],
        None,
    )
}

/// The unit circle about the origin as four quarters, from angle 0.
fn round() -> PlanarSpans {
    let half = FRAC_1_SQRT_2;
    curve(
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
        &[
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
            (1.0, 0.0),
        ],
        Some(&[1.0, half, 1.0, half, 1.0, half, 1.0, half, 1.0]),
    )
}

fn line(start: (f64, f64), end: (f64, f64)) -> PlanarSegment {
    PlanarSegment::Line {
        start: Point2::new(start.0, start.1),
        end: Point2::new(end.0, end.1),
    }
}

#[track_caller]
fn assert_near(found: f64, wanted: f64) {
    assert!(
        (found - wanted).abs() <= EPS_VALUE,
        "{found} against {wanted}"
    );
}

#[track_caller]
fn assert_points(found: Option<Vec<Point2>>, wanted: &[(f64, f64)]) {
    let found = found.expect("crossings");
    assert_eq!(found.len(), wanted.len(), "{found:?} against {wanted:?}");
    for (found, wanted) in found.iter().zip(wanted) {
        let gap = point_distance(*found, Point2::new(wanted.0, wanted.1));
        assert!(gap <= 4.0 * EPS_FOUND, "{found:?} against {wanted:?}");
    }
}

#[test]
fn the_area_under_a_curve_is_that_of_its_equation() {
    // Of v = u * u, the integral of u dv - v du is that of u * u du.
    let origin = Point2::new(0.0, 0.0);
    assert_near(parabola().doubled_area(0.0, 1.0, origin), 1.0 / 3.0);
    assert_near(parabola().doubled_area(1.0, 0.0, origin), -1.0 / 3.0);
    // Of v = u * u * u it is that of 2 u * u * u du.
    let cubic = curve(
        3,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        &[(0.0, 0.0), (1.0 / 3.0, 0.0), (2.0 / 3.0, 0.0), (1.0, 1.0)],
        None,
    );
    let quarter = |u: f64| 0.5 * u * u * u * u;
    assert_near(
        cubic.doubled_area(0.25, 0.75, origin),
        quarter(0.75) - quarter(0.25),
    );
}

#[test]
fn a_whole_circle_has_its_area_about_any_point() {
    for about in [(0.0, 0.0), (0.3, -0.2), (100.0, 50.0)] {
        let about = Point2::new(about.0, about.1);
        assert_near(round().doubled_area(0.0, 4.0, about), TAU);
    }
}

#[test]
fn a_curve_turns_round_the_points_inside_it_only() {
    let round = round();
    assert_near(round.turned(0.0, 4.0, Point2::new(0.3, -0.2)), TAU);
    assert_near(round.turned(4.0, 0.0, Point2::new(0.3, -0.2)), -TAU);
    // Inside the hull of the first quarter, outside its curve and inside it.
    assert_near(round.turned(0.0, 4.0, Point2::new(0.8, 0.8)), 0.0);
    assert_near(round.turned(0.0, 4.0, Point2::new(0.6, 0.6)), TAU);
    // Half the circle as seen from its center.
    assert_near(round.turned(1.0, 3.0, Point2::new(0.0, 0.0)), PI);
}

#[test]
fn a_curve_leaves_either_end_along_its_tangent() {
    let round = round();
    // Forward from angle pi/2 the unit circle runs along -u and turns left;
    // backward it runs along u and turns right.
    let (angle, curvature) = round.departure([1.0, 2.0], true).expect("departure");
    assert_near(angle.abs(), PI);
    assert_near(curvature.expect("curvature"), 1.0);
    let (angle, curvature) = round.departure([0.0, 1.0], false).expect("departure");
    assert_near(angle, 0.0);
    assert_near(curvature.expect("curvature"), -1.0);
    assert_eq!(round.departure([1.0, 1.0], true), None);
}

#[test]
fn a_curve_meets_a_line_and_an_arc_where_their_equations_agree() {
    let parabola = parabola();
    let mut work = WORK;
    assert_points(
        parabola.segment_crossings(None, &line((-1.0, 0.25), (1.0, 0.25)), EPS_FOUND, &mut work),
        &[(0.5, 0.25)],
    );
    // Outside the parameter interval, and beyond the end of the line.
    for (range, end) in [([0.6, 1.0], 1.0), ([0.0, 1.0], 0.4)] {
        assert_points(
            parabola.segment_crossings(
                Some(range),
                &line((-1.0, 0.25), (end, 0.25)),
                EPS_FOUND,
                &mut work,
            ),
            &[],
        );
    }
    // On the unit circle u * u + v * v = 1, so v * v + v = 1.
    let v = 0.5 * (5.0_f64.sqrt() - 1.0);
    let arc = |start_angle, end_angle| PlanarSegment::Arc {
        center: Point2::new(0.0, 0.0),
        radius: PositiveLength::new(1.0).expect("radius"),
        start_angle,
        end_angle,
    };
    assert_points(
        parabola.segment_crossings(None, &arc(0.0, TAU), EPS_FOUND, &mut work),
        &[(v.sqrt(), v)],
    );
    assert_points(
        parabola.segment_crossings(None, &arc(FRAC_PI_4, FRAC_PI_2), EPS_FOUND, &mut work),
        &[],
    );
    assert!(work < WORK);
}

#[test]
fn two_curves_meet_where_their_equations_agree() {
    // v = u * u and u = v * v meet at the origin and at (1, 1).
    let turned = curve(
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        &[(0.0, 0.0), (0.0, 0.5), (1.0, 1.0)],
        None,
    );
    let mut work = WORK;
    assert_points(
        parabola().crossings(None, &turned, None, EPS_FOUND, &mut work),
        &[(0.0, 0.0), (1.0, 1.0)],
    );
    assert_points(
        parabola().crossings(Some([0.5, 1.0]), &turned, None, EPS_FOUND, &mut work),
        &[(1.0, 1.0)],
    );
}

#[test]
fn two_curves_meet_where_both_are_halved() {
    let across = |poles: [(f64, f64); 2]| curve(1, &[0.0, 0.0, 1.0, 1.0], &poles, None);
    let mut work = WORK;
    assert_points(
        across([(-1.0, 0.0), (1.0, 0.0)]).crossings(
            None,
            &across([(0.0, -1.0), (0.0, 1.0)]),
            None,
            EPS_FOUND,
            &mut work,
        ),
        &[(0.0, 0.0)],
    );
}

#[test]
fn a_search_beyond_its_work_has_no_answer() {
    let mut work = 3;
    assert_eq!(
        parabola().segment_crossings(None, &line((-1.0, 0.25), (1.0, 0.25)), EPS_FOUND, &mut work),
        None
    );
}

#[test]
fn nodes_on_a_curve_divide_its_interval() {
    let on = |u: f64| Point2::new(u, u * u);
    let parameters = parabola()
        .split_parameters(
            [0.0, 1.0],
            &[on(0.75), Point2::new(0.5, 0.5), on(0.25), on(0.0)],
            EPS_FOUND,
        )
        .expect("parameters");
    assert_eq!(parameters.len(), 4, "{parameters:?}");
    for (found, wanted) in parameters.iter().zip([0.0, 0.25, 0.75, 1.0]) {
        assert!((found - wanted).abs() <= 2.0 * EPS_FOUND, "{parameters:?}");
    }
}

#[test]
fn a_closed_curve_keeps_both_ends_of_its_interval() {
    let triangle = curve(
        1,
        &[0.0, 0.0, 1.0, 2.0, 3.0, 3.0],
        &[(0.0, 0.0), (4.0, 0.0), (0.0, 4.0), (0.0, 0.0)],
        None,
    );
    let split = |nodes: &[Point2]| {
        triangle
            .split_parameters([0.0, 3.0], nodes, EPS_FOUND)
            .expect("parameters")
    };
    assert_eq!(split(&[]), [0.0, 3.0]);
    assert_eq!(split(&[Point2::new(0.0, 0.0)]), [0.0, 3.0]);
    let [start, corner, end] = split(&[Point2::new(4.0, 0.0)])[..] else {
        panic!("one node");
    };
    assert_eq!([start, end], [0.0, 3.0]);
    assert!((corner - 1.0).abs() <= 2.0 * EPS_FOUND);
}

#[test]
fn curves_run_along_each_other_whatever_their_parameters() {
    // The parabola from u = 1 to u = 0 over a parameter interval of length 4.
    let backward = curve(
        2,
        &[2.0, 2.0, 2.0, 6.0, 6.0, 6.0],
        &[(1.0, 1.0), (0.5, 0.0), (0.0, 0.0)],
        None,
    );
    let parabola = parabola();
    let along = |range, other| parabola.runs_along(range, &backward, other, EPS_FOUND);
    assert!(along([0.0, 1.0], [2.0, 6.0]));
    assert!(along([0.0, 0.5], [4.0, 6.0]));
    assert!(!along([0.0, 1.0], [4.0, 6.0]));
    assert!(parabola.passes([0.0, 0.5], Point2::new(0.25, 0.0625), EPS_FOUND));
    assert!(!parabola.passes([0.5, 1.0], Point2::new(0.25, 0.0625), EPS_FOUND));
}

#[test]
fn a_periodic_curve_has_no_spans() {
    let periodic = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 1.0, 2.0, 3.0],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        None,
        true,
    )
    .expect("curve");
    assert!(PlanarSpans::build(&periodic).is_none());
}
