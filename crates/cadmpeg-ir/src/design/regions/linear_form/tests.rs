// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

use super::{LinearForm, Side};
use crate::design::construction::FrameValue;
use crate::design::ops::sketch::PlanarCurve;
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::{Point2, Point3, Vector3};
use crate::scalar::{Angle, PositiveLength};
use crate::scalar::{FinitePoint2, FinitePoint3, UnitVector2, UnitVector3};

const EPS: f64 = 1.0e-12;
const U: LinearForm = LinearForm {
    constant: 0.0,
    slope: [1.0, 0.0],
};

fn point(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(u, v)).expect("point")
}

fn arc(center: (f64, f64), radius: f64, start: f64, end: f64) -> PlanarCurve {
    PlanarCurve::Arc {
        center: point(center.0, center.1),
        radius: PositiveLength::new(radius).expect("radius"),
        start: Angle::new(start).expect("angle"),
        end: Angle::new(end).expect("angle"),
    }
}

fn spline(poles: &[(f64, f64)], weights: Option<Vec<f64>>) -> PlanarCurve {
    PlanarCurve::Nurbs(
        PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            poles.iter().map(|at| point(at.0, at.1).get()).collect(),
            weights,
            false,
        )
        .expect("spline"),
    )
}

fn assert_range(form: LinearForm, curve: &PlanarCurve, expected: [f64; 2]) {
    let range = form.range(curve).expect("range");
    for (value, expected) in range.into_iter().zip(expected) {
        assert!((value - expected).abs() <= EPS, "{range:?} of {curve:?}");
    }
}

#[test]
fn an_arc_reaches_the_extremes_that_it_passes() {
    assert_range(U, &arc((0.0, 0.0), 2.0, -FRAC_PI_2, FRAC_PI_2), [0.0, 2.0]);
    assert_range(U, &arc((0.0, 0.0), 2.0, FRAC_PI_2, -FRAC_PI_2), [-2.0, 0.0]);
    assert_range(U, &arc((1.0, 0.0), 2.0, 0.0, FRAC_PI_2), [1.0, 3.0]);
    assert_range(
        U,
        &arc((0.0, 0.0), 1.0, TAU - 1.0, TAU + 0.5),
        [1.0_f64.cos(), 1.0],
    );
}

#[test]
fn a_closed_curve_spans_its_diameter() {
    let diagonal = LinearForm {
        constant: 1.0,
        slope: [FRAC_1_SQRT_2, FRAC_1_SQRT_2],
    };
    let circle = PlanarCurve::Circle {
        center: point(1.0, 1.0),
        radius: PositiveLength::new(3.0).expect("radius"),
    };
    let middle = 1.0 + 2.0 * FRAC_1_SQRT_2;
    assert_range(diagonal, &circle, [middle - 3.0, middle + 3.0]);
    assert_range(U, &arc((5.0, 0.0), 1.0, 0.3, 0.3 + TAU), [4.0, 6.0]);
}

#[test]
fn an_ellipse_reaches_across_its_turned_axes() {
    let ellipse = |range: Option<[f64; 2]>| PlanarCurve::Ellipse {
        center: point(0.0, 0.0),
        major: UnitVector2::new([0.0, 1.0]).expect("direction"),
        radii: [4.0, 1.0].map(|radius| PositiveLength::new(radius).expect("radius")),
        range: range.map(|range| range.map(|end| Angle::new(end).expect("angle"))),
    };
    assert_range(U, &ellipse(None), [-1.0, 1.0]);
    assert_range(U, &ellipse(Some([0.0, PI])), [-1.0, 0.0]);
}

#[test]
fn the_poles_of_a_spline_settle_a_side_only_where_they_agree() {
    let bowed = spline(&[(1.0, 0.0), (3.0, 1.0), (1.0, 2.0)], None);
    assert_range(U, &bowed, [1.0, 3.0]);
    assert_eq!(U.side(&bowed, EPS), Some(Side::Positive));
    let near = spline(&[(1.0, 0.0), (-0.5, 1.0), (1.0, 2.0)], None);
    assert_eq!(U.side(&near, EPS), None);
    let inverted = spline(
        &[(1.0, 0.0), (3.0, 1.0), (1.0, 2.0)],
        Some(vec![1.0, -0.5, 1.0]),
    );
    assert_eq!(U.range(&inverted), None);
}

#[test]
fn a_turn_moves_its_left_side_toward_the_normal() {
    let frame = FrameValue::from_axes(
        FinitePoint3::new(Point3::new(0.0, 0.0, 5.0)).expect("origin"),
        UnitVector3::Y_AXIS,
        UnitVector3::Z_AXIS,
    )
    .expect("frame");
    let form = LinearForm::toward_normal(
        &frame,
        Point3::new(3.0, 0.0, 7.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    for (at, expected) in [((0.0, 0.0), 2.0), ((2.0, 9.0), 0.0), ((3.0, -4.0), -1.0)] {
        let value = form.at(Point2::new(at.0, at.1));
        assert!((value - expected).abs() <= EPS, "{value} at {at:?}");
    }
}

#[test]
fn sides_join_to_the_signs_of_all_curves() {
    assert_eq!(Side::of([-1.0e-9, 2.0], 1.0e-6), Side::Positive);
    assert_eq!(Side::of_values([1.0e-9, -2.0], 1.0e-6), Side::Negative);
    assert_eq!(Side::of_values([1.0, -2.0], 1.0e-6), Side::Both);
    assert_eq!(Side::of_values([], 1.0e-6), Side::On);
    assert_eq!(Side::On.and(Side::Negative), Side::Negative);
    assert_eq!(Side::Positive.and(Side::Positive), Side::Positive);
    assert_eq!(Side::Positive.and(Side::Negative), Side::Both);
    assert_eq!(Side::Both.and(Side::On), Side::Both);
}

#[test]
fn the_left_of_a_line_is_positive() {
    let form = LinearForm::left_of(Point2::new(1.0, 0.0), [0.0, 1.0]);
    assert!((form.at(Point2::new(0.0, 5.0)) - 1.0).abs() <= EPS);
    assert!((form.at(Point2::new(3.0, -2.0)) + 2.0).abs() <= EPS);
}

#[test]
fn the_gap_between_two_planes_is_the_difference_of_the_travels_to_them() {
    let frame = FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 1.0)).expect("point"),
        x_axis: UnitVector3::new(Vector3::new(1.0, 0.0, 0.0)).expect("axis"),
        y_axis: UnitVector3::new(Vector3::new(0.0, 1.0, 0.0)).expect("axis"),
        z_axis: UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("axis"),
    };
    let up = Vector3::new(0.0, 0.0, 1.0);
    let level = (Point3::new(9.0, 9.0, 5.0), Vector3::new(0.0, 0.0, -1.0));
    let slant = (
        Point3::new(0.0, 0.0, 3.0),
        Vector3::new(-FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2),
    );
    let to = |plane| LinearForm::along_to_plane(&frame, up, plane, EPS);
    let gap = to(level).expect("crossed") - to(slant).expect("crossed");
    let circle = PlanarCurve::Circle {
        center: point(0.0, 0.0),
        radius: PositiveLength::new(1.0).expect("radius"),
    };
    let line = PlanarCurve::Line {
        start: point(0.0, 0.0),
        end: point(1.5, 0.0),
    };
    let [low, high] = gap.range_over([&circle, &line]).expect("range");
    assert!((low - 0.5).abs() <= EPS && (high - 3.0).abs() <= EPS);
    assert_eq!(gap.range_over([]), None);
    let along = (Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(to(along), None);
}

#[test]
fn toward_normal_in_plane_and_side_over_reject_off_plane_axes_and_straddling_splines() {
    let frame = FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("point"),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    let in_plane = LinearForm::toward_normal_in_plane(
        &frame,
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 2.0, 0.0),
        1.0e-9,
        Some(1.0e-6),
    )
    .expect("in-plane axis");
    assert_eq!(
        LinearForm::toward_normal_in_plane(
            &frame,
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 1.0e-3),
            1.0e-9,
            Some(1.0e-6),
        ),
        None
    );
    assert_eq!(
        LinearForm::toward_normal_in_plane(
            &frame,
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.0),
            1.0e-9,
            Some(1.0e-6),
        ),
        None
    );
    assert!(LinearForm::toward_normal_in_plane(
        &frame,
        Point3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 1.0, 0.0),
        1.0e-9,
        None,
    )
    .is_some());

    let right_line = PlanarCurve::Line {
        start: point(5.0, 0.0),
        end: point(5.0, 10.0),
    };
    let left_point = PlanarCurve::Point(point(-5.0, 0.0));
    let straddling = spline(&[(1.0, 0.0), (-1.0, 5.0), (1.0, 10.0)], None);
    assert_eq!(
        in_plane.side_over([&right_line, &left_point], 1.0e-6),
        Some(Side::Negative)
    );
    let left_line = PlanarCurve::Line {
        start: point(-5.0, 0.0),
        end: point(-5.0, 10.0),
    };
    assert_eq!(
        in_plane.side_over([&right_line, &left_line], 1.0e-6),
        Some(Side::Both)
    );
    assert_eq!(in_plane.side_over([&right_line, &straddling], 1.0e-6), None);
}
