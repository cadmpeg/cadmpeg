// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, PI, TAU};

use cadmpeg_core::decode::test_support::service_decode_context;

use crate::design::ops::sketch::{DefiningRole, PlanarCurve};
use crate::design::stated_relation::CurvePoint;
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::Point2;
use crate::scalar::{Angle, FiniteReal, PositiveLength};
use crate::scalar::{FinitePoint2, UnitVector2};

fn at(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(u, v)).unwrap()
}

fn length(value: f64) -> PositiveLength {
    PositiveLength::new(value).unwrap()
}

fn direction(angle: f64) -> UnitVector2 {
    UnitVector2::new([angle.cos(), angle.sin()]).unwrap()
}

fn ellipse(range: Option<[f64; 2]>) -> PlanarCurve {
    PlanarCurve::Ellipse {
        center: at(1.0, 2.0),
        major: direction(FRAC_PI_2),
        radii: [length(4.0), length(3.0)],
        range: range.map(|range| range.map(|angle| Angle::new(angle).unwrap())),
    }
}

fn spline(knots: Vec<f64>, weights: Option<Vec<f64>>, periodic: bool) -> PlanarCurve {
    let poles = vec![
        Point2::new(0.0, 0.0),
        Point2::new(2.0, 4.0),
        Point2::new(6.0, 4.0),
        Point2::new(8.0, 0.0),
    ];
    PlanarCurve::Nurbs(PcurveNurbs::from_lanes(2, knots, poles, weights, periodic).unwrap())
}

#[track_caller]
fn assert_ends(curve: &PlanarCurve, expected: [[f64; 2]; 2]) {
    let ends = curve.ends().expect("two ends");
    for (end, [u, v]) in ends.into_iter().zip(expected) {
        assert!((end.u - u).hypot(end.v - v) < 1e-12, "{end:?}");
    }
    let ctx = service_decode_context();
    assert_eq!(curve.evaluated_ends(&ctx).unwrap(), Some(ends));
    assert_eq!(
        [DefiningRole::Start, DefiningRole::End].map(|role| curve.role_point(&role)),
        ends.map(Some)
    );
}

#[test]
fn a_bounded_curve_starts_and_ends_where_its_parameters_say() {
    assert_ends(
        &PlanarCurve::Line {
            start: at(1.0, 2.0),
            end: at(3.0, 5.0),
        },
        [[1.0, 2.0], [3.0, 5.0]],
    );
    assert_ends(
        &PlanarCurve::Arc {
            center: at(1.0, 2.0),
            radius: length(2.0),
            start: Angle::new(FRAC_PI_6).unwrap(),
            end: Angle::new(PI).unwrap(),
        },
        [[1.0 + 3.0_f64.sqrt(), 3.0], [-1.0, 2.0]],
    );
    assert_ends(&ellipse(Some([0.0, FRAC_PI_2])), [[1.0, 6.0], [-2.0, 2.0]]);
    assert_ends(
        &PlanarCurve::Parabola {
            vertex: at(1.0, 2.0),
            axis: direction(0.0),
            focal: length(1.0),
            range: Some([-2.0, 0.0].map(|value| FiniteReal::new(value).unwrap())),
        },
        [[2.0, 0.0], [1.0, 2.0]],
    );
    let quarter = 1.25_f64.acosh();
    assert_ends(
        &PlanarCurve::Hyperbola {
            center: at(1.0, 2.0),
            major: direction(0.0),
            radii: [length(4.0), length(3.0)],
            range: Some([0.0, quarter].map(|value| FiniteReal::new(value).unwrap())),
        },
        [[5.0, 2.0], [6.0, 4.25]],
    );
}

#[test]
fn a_closed_or_unbounded_curve_has_no_ends() {
    let ctx = service_decode_context();
    let circle = PlanarCurve::Circle {
        center: at(1.0, 2.0),
        radius: length(2.0),
    };
    let line = PlanarCurve::InfiniteLine {
        through: at(0.0, 0.0),
        direction: direction(0.0),
    };
    for (curve, closes) in [
        (circle, true),
        (ellipse(None), true),
        (line, false),
        (PlanarCurve::Point(at(1.0, 2.0)), false),
    ] {
        assert_eq!(curve.closes(), closes);
        assert_eq!(curve.ends(), None);
        assert_eq!(curve.evaluated_ends(&ctx).unwrap(), None);
    }
}

#[test]
fn a_clamped_spline_ends_at_its_outer_poles() {
    let knots = vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0];
    for weights in [None, Some(vec![0.3, 1.0, 1.0, 0.7])] {
        let curve = spline(knots.clone(), weights, false);
        assert_ends(&curve, [[0.0, 0.0], [8.0, 0.0]]);
        assert!(!curve.closes());
    }
}

#[test]
fn an_unclamped_spline_is_evaluated_at_the_ends_of_its_domain() {
    let ctx = service_decode_context();
    let curve = spline((0..7).map(f64::from).collect(), None, false);
    assert_eq!(curve.ends(), None);
    assert_eq!(
        curve.evaluated_ends(&ctx).unwrap(),
        Some([at(1.0, 2.0), at(7.0, 2.0)])
    );
}

#[test]
fn a_spline_clamped_at_one_end_keeps_that_pole() {
    let ctx = service_decode_context();
    let curve = spline(vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0], None, false);
    assert_eq!(curve.ends(), None);
    assert_eq!(
        curve.evaluated_ends(&ctx).unwrap(),
        Some([at(0.0, 0.0), at(7.0, 2.0)])
    );
}

#[test]
fn a_spline_with_a_knot_too_many_does_not_end_at_its_outer_pole() {
    let curve = spline(vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0], None, false);
    assert_eq!(curve.role_point(&DefiningRole::Start), None);
    assert_eq!(curve.role_point(&DefiningRole::End), Some(at(8.0, 0.0)));
    let curve = spline(vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], None, false);
    assert_eq!(curve.role_point(&DefiningRole::Start), Some(at(0.0, 0.0)));
    assert_eq!(curve.role_point(&DefiningRole::End), None);
}

#[test]
fn a_periodic_spline_closes_and_names_its_seam() {
    let ctx = service_decode_context();
    let curve = spline((0..7).map(f64::from).collect(), None, true);
    assert!(curve.closes());
    assert_eq!(curve.ends(), None);
    assert_eq!(curve.evaluated_ends(&ctx).unwrap(), None);
    assert_eq!(
        curve.evaluated_point(&ctx, CurvePoint::Start).unwrap(),
        Some(at(1.0, 2.0))
    );
}

#[test]
fn a_conic_with_a_center_names_it() {
    let ctx = service_decode_context();
    let center = Some(at(1.0, 2.0));
    for curve in [ellipse(None), ellipse(Some([0.0, 1.0]))] {
        assert_eq!(curve.center(), center);
        assert_eq!(
            curve.evaluated_point(&ctx, CurvePoint::Center).unwrap(),
            center
        );
        assert_eq!(curve.role_point(&DefiningRole::Center), center);
    }
    assert_eq!(PlanarCurve::Point(at(1.0, 2.0)).center(), None);
}

#[test]
fn a_part_of_a_conic_names_the_points_of_the_whole_conic() {
    let quarter = PlanarCurve::Arc {
        center: at(1.0, 2.0),
        radius: length(2.0),
        start: Angle::new(0.0).unwrap(),
        end: Angle::new(FRAC_PI_2).unwrap(),
    };
    for (curve, [u, v]) in [
        (quarter, [-1.0, 2.0]),
        (ellipse(Some([0.0, 1.0])), [1.0, -2.0]),
    ] {
        let point = curve.conic_point(PI).expect("a point");
        assert!((point.u - u).hypot(point.v - v) < 1e-12, "{point:?}");
    }
    let line = PlanarCurve::Line {
        start: at(0.0, 0.0),
        end: at(1.0, 0.0),
    };
    assert_eq!(line.conic_point(0.5), None);
}

fn arc(range: [f64; 2]) -> PlanarCurve {
    PlanarCurve::Arc {
        center: at(1.0, 2.0),
        radius: length(2.0),
        start: Angle::new(range[0]).unwrap(),
        end: Angle::new(range[1]).unwrap(),
    }
}

const EPS_ON: f64 = 1.0e-6;

#[test]
fn an_arc_box_holds_the_counterclockwise_arc_also_across_the_zero_angle() {
    let [near, far] = [5.0_f64, 1.0].map(|angle| Point2::new(angle.cos(), angle.sin()));
    let right = [
        Point2::new(near.u.mul_add(2.0, 1.0), near.v.mul_add(2.0, 2.0)),
        Point2::new(3.0, far.v.mul_add(2.0, 2.0)),
    ];
    for range in [[5.0, 1.0], [5.0 - TAU, 1.0], [5.0, 1.0 + TAU]] {
        let found = arc(range).bounds().expect("a box");
        for (found, wanted) in found.into_iter().zip(right) {
            assert!(
                (found.u - wanted.u).hypot(found.v - wanted.v) < 1e-12,
                "{range:?}: {found:?} against {wanted:?}"
            );
        }
    }
}

#[test]
fn a_bounded_conic_passes_through_both_its_ends_and_not_beyond_them() {
    for range in [[0.3, 1.9], [5.0, 7.0], [2.0, 1.0], [-3.0, 0.0]] {
        for (curve, speeds) in [
            (arc(range), [2.0; 2]),
            (
                ellipse(Some(range)),
                range.map(|t: f64| (4.0 * t.sin()).hypot(3.0 * t.cos())),
            ),
        ] {
            for ((end, outward), speed) in range.into_iter().zip([-1.0, 1.0]).zip(speeds) {
                for (factor, within) in [(-50.0, true), (0.0, true), (0.5, true), (1.5, false)] {
                    let parameter = end + outward * factor * EPS_ON / speed;
                    let point = curve.conic_point(parameter).unwrap().get();
                    assert_eq!(
                        curve.passes_through(point, EPS_ON),
                        within,
                        "{curve:?} at {parameter}"
                    );
                }
            }
            let middle = curve
                .conic_point(range[0] + 0.5 * (range[1] - range[0]).rem_euclid(TAU))
                .unwrap();
            assert!(curve.passes_through(middle.get(), EPS_ON));
            assert!(!curve.passes_through(Point2::new(1.0, 2.0), EPS_ON));
        }
    }
}

#[test]
fn an_arc_of_a_whole_turn_passes_through_each_point_of_its_circle() {
    for start in [0.0, 0.1, 0.7] {
        let curve = arc([start, start + TAU]);
        assert!(curve.passes_through(Point2::new(-1.0, 2.0), EPS_ON));
    }
}

#[test]
fn a_point_past_the_end_of_a_long_line_is_off_it_by_its_distance() {
    let line = PlanarCurve::Line {
        start: at(0.0, 0.0),
        end: at(100.0, 0.0),
    };
    for past in [0.5, 1.5, 50.0].map(|factor| factor * EPS_ON) {
        for u in [-past, 100.0 + past] {
            let on = line.passes_through(Point2::new(u, 0.0), EPS_ON);
            assert_eq!(on, past <= EPS_ON, "{u}");
        }
    }
}

#[test]
fn an_open_spline_passes_through_its_ends_and_not_through_an_inner_pole() {
    let knots = vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0];
    for weights in [None, Some(vec![0.3, 1.0, 1.0, 0.7])] {
        let curve = spline(knots.clone(), weights, false);
        for (u, v, on) in [
            (0.0, 0.0, true),
            (8.0, 0.0, true),
            (4.0, 4.0, true),
            (2.0, 4.0, false),
            (4.0, 9.0, false),
        ] {
            let found = curve.passes_through(Point2::new(u, v), EPS_ON);
            assert_eq!(found, on, "{u}, {v}");
        }
    }
}

/// A periodic spline states each knot and pole of its turn, so its domain holds
/// the whole curve: here from the middle of the first two poles.
#[test]
fn a_periodic_spline_passes_through_the_points_of_its_turn() {
    let periodic = spline((0..7).map(f64::from).collect(), None, true);
    assert!(periodic.passes_through(Point2::new(1.0, 2.0), EPS_ON));
    assert!(!periodic.passes_through(Point2::new(0.0, 0.0), EPS_ON));
}

/// The end of the second span is nearer to the samples of the first span than
/// they are to a point of that span.
#[test]
fn a_point_between_the_ends_of_a_span_lies_on_a_two_span_spline() {
    let poles = [[0.0, 0.0], [10.0, 0.0], [5.0, 0.2]].map(Point2::from);
    let knots = vec![0.0, 0.0, 1.0, 2.0, 2.0];
    let spline = PcurveNurbs::from_lanes(1, knots, poles.to_vec(), None, false).unwrap();
    assert!(spline.passes_through(Point2::new(5.0, 0.0), 1.0e-5));
    assert!(!spline.passes_through(Point2::new(5.0, 1.0), 1.0e-5));
}

#[test]
fn a_bounded_parabola_passes_through_its_points_and_not_beyond_its_ends() {
    let parabola = |range: Option<[f64; 2]>| PlanarCurve::Parabola {
        vertex: at(1.0, 2.0),
        axis: direction(FRAC_PI_2),
        focal: length(2.5),
        range: range.map(|range| range.map(|end| FiniteReal::new(end).unwrap())),
    };
    let bounded = parabola(Some([-5.0, 10.0]));
    for parameter in [-5.0, 0.0, 3.0, 10.0] {
        let point = bounded.conic_point(parameter).unwrap();
        assert!(bounded.passes_through(point.get(), EPS_ON));
    }
    let beyond = bounded.conic_point(-6.0).unwrap();
    assert!(!bounded.passes_through(beyond.get(), EPS_ON));
    assert!(!bounded.passes_through(Point2::new(1.0, 3.0), EPS_ON));
    assert!(parabola(None).parabola_spline().is_none());
}
