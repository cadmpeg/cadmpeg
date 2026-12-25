// SPDX-License-Identifier: Apache-2.0
//! The spline of a solved curve has the points of the curve over the range.

use super::super::arc::RationalArc;
use super::super::{index_knots, linear_knots, NurbsCurve};
use super::SplineFormError;
use crate::eval::admission::EvaluationAdmission::Standard;
use crate::eval::decode::{curve_point_solved, nurbs_curve_point_at};
use crate::geometry::analytic::{
    CircleCurve, DegenerateCurve, EllipseCurve, HyperbolaCurve, LineCurve, ParabolaCurve,
};
use crate::geometry::sampled::{PolylineCurve, PolylineSamples, PolylineVertex};
use crate::geometry::{PlacedCurve, SolvedCurveGeometry};
use crate::math::{Point3, Vector3};
use crate::transform::Transform;

/// Relative distance within which a curve and its spline agree at a parameter.
const EXACT_FORM_AGREEMENT: f64 = 1e-9;

const MAX_ARCS: u32 = 16;

/// The spline of `curve` over `range`, which has the point of `curve` at each
/// parameter where the spline states that parameter as `map` gives.
#[track_caller]
fn assert_nurbs_equals(
    curve: &SolvedCurveGeometry,
    range: [f64; 2],
    map: impl Fn(f64) -> f64,
) -> NurbsCurve {
    let nurbs = curve
        .to_nurbs(range, MAX_ARCS)
        .expect("the curve has a NURBS form");
    let knots = nurbs.knots().as_slice();
    assert_eq!([knots[0], knots[knots.len() - 1]], range);
    for step in 0..=8 {
        let parameter = range[0] + (range[1] - range[0]) * f64::from(step) / 8.0;
        let expected = curve_point_solved(Standard, curve, parameter)
            .expect("the curve has a point")
            .get();
        let actual = nurbs_curve_point_at(Standard, &nurbs, map(parameter))
            .expect("the NURBS form has a point");
        let scale = 1.0 + expected.x.abs().max(expected.y.abs()).max(expected.z.abs());
        assert!(
            actual.distance(expected) <= EXACT_FORM_AGREEMENT * scale,
            "{curve:?} at {parameter}"
        );
    }
    nurbs
}

fn circular(range: [f64; 2]) -> impl Fn(f64) -> f64 {
    let arc = RationalArc::circular(range, range).expect("the range has arcs");
    move |value| arc.parameter(value)
}

fn hyperbolic(range: [f64; 2]) -> impl Fn(f64) -> f64 {
    let arc = RationalArc::hyperbolic(range, range).expect("the range has arcs");
    move |value| arc.parameter(value)
}

fn parabola(vertex: Point3, focal_distance: f64) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(
            vertex,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            focal_distance,
        )
        .expect("a parabola"),
    )
}

#[test]
fn conic_curves_equal_their_nurbs_forms() {
    let center = Point3::new(2.0, -1.0, 0.5);
    let axis = Vector3::new(0.0, 0.6, 0.8);
    let major = Vector3::new(1.0, 0.0, 0.0);

    let circle = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(center, axis, major, 1.5).expect("circle fixture"),
    );
    let range = [0.25, 4.0];
    assert_nurbs_equals(&circle, range, circular(range));

    let ellipse = SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(center, axis, major, 3.0, 1.0).expect("ellipse fixture"),
    );
    let range = [0.0, std::f64::consts::TAU];
    assert_nurbs_equals(&ellipse, range, circular(range));

    let hyperbola = SolvedCurveGeometry::Hyperbola(
        HyperbolaCurve::try_new(center, axis, major, 2.0, 0.5).expect("hyperbola fixture"),
    );
    let range = [-1.5, 2.0];
    assert_nurbs_equals(&hyperbola, range, hyperbolic(range));

    let parabola = SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(center, axis, major, 0.75).expect("parabola fixture"),
    );
    assert_nurbs_equals(&parabola, [-2.0, 3.0], |value| value);
}

#[test]
fn an_ellipse_arc_has_exact_rational_quadratic_points() {
    let curve = SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
            2.0,
        )
        .expect("an ellipse"),
    )
    .to_nurbs([0.0, std::f64::consts::FRAC_PI_2], MAX_ARCS)
    .expect("valid ellipse arc");
    assert_eq!(curve.degree(), 2);
    assert_eq!(curve.control_points().len(), 3);
    for (parameter, expected) in [
        (0.0, Point3::new(5.0, 2.0, 3.0)),
        (
            std::f64::consts::FRAC_PI_4,
            Point3::new(1.0 + 2.0 * 2.0_f64.sqrt(), 2.0 + 2.0_f64.sqrt(), 3.0),
        ),
        (std::f64::consts::FRAC_PI_2, Point3::new(1.0, 4.0, 3.0)),
    ] {
        let actual =
            nurbs_curve_point_at(Standard, &curve, parameter).expect("ellipse NURBS evaluates");
        assert!(
            actual.distance(expected) <= 1.0e-12,
            "{actual:?} != {expected:?}"
        );
    }
}

#[test]
fn a_parabola_arc_has_exact_quadratic_points() {
    let curve = parabola(Point3::new(1.0, 2.0, 3.0), 2.0)
        .to_nurbs([-1.0, 3.0], MAX_ARCS)
        .expect("valid parabola arc");
    for (parameter, expected) in [
        (-1.0, Point3::new(3.0, -2.0, 3.0)),
        (1.0, Point3::new(3.0, 6.0, 3.0)),
        (3.0, Point3::new(19.0, 14.0, 3.0)),
    ] {
        let actual =
            nurbs_curve_point_at(Standard, &curve, parameter).expect("parabola NURBS evaluates");
        assert!(
            actual.distance(expected) <= 1.0e-12,
            "{actual:?} != {expected:?}"
        );
    }
}

#[test]
fn parabola_arc_keeps_finite_poles_across_an_overflowing_parameter_span() {
    let curve = parabola(Point3::new(0.0, 0.0, 0.0), f64::from_bits(1))
        .to_nurbs([-f64::MAX, f64::MAX], MAX_ARCS)
        .expect("finite parabola poles");
    assert_eq!(
        curve.knots().as_slice(),
        &[
            -f64::MAX,
            -f64::MAX,
            -f64::MAX,
            f64::MAX,
            f64::MAX,
            f64::MAX
        ]
    );
    assert_eq!(curve.control_points().len(), 3);
    assert!(curve
        .control_points()
        .iter()
        .all(|point| point.get().is_finite()));
}

#[test]
fn audit_regression_parabola_keeps_finite_scaled_coordinates() {
    let curve = parabola(Point3::new(0., 0., 0.), 1e308)
        .to_nurbs([1e-100, 2e-100], MAX_ARCS)
        .expect("finite parabola interval");
    let points = curve.control_points();
    for (point, expected) in [(&points[0], 2e208), (&points[2], 4e208)] {
        assert!((point.y / expected - 1.).abs() <= 8. * f64::EPSILON);
        assert!(point.is_finite());
    }
}

#[test]
fn a_line_a_polyline_and_a_spline_keep_their_parameter() {
    let line = SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(1.0, 2.0, 3.0), Vector3::new(0.6, 0.0, -0.8))
            .expect("a line"),
    );
    let same = |value: f64| value;
    assert_eq!(assert_nurbs_equals(&line, [-2.0, 5.0], same).degree(), 1);

    let points = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(1.0, 2.0, 0.0),
        Point3::new(0.0, 2.0, 4.0),
    ];
    let counted = PolylineSamples::Unparameterized {
        points: points.to_vec().try_into().expect("four points"),
    };
    let stated = PolylineSamples::Parameterized {
        vertices: points
            .iter()
            .zip([-1.0, 0.5, 0.75, 4.0])
            .map(|(point, parameter)| PolylineVertex {
                parameter,
                point: *point,
            })
            .collect::<Vec<_>>()
            .try_into()
            .expect("four points"),
    };
    for (samples, whole, part, joints) in [
        (counted, [0.0, 3.0], [0.5, 2.25], 4),
        (stated, [-1.0, 4.0], [0.0, 0.625], 3),
    ] {
        let polyline =
            SolvedCurveGeometry::Polyline(PolylineCurve::new(samples, 0.0).expect("a polyline"));
        let spline = assert_nurbs_equals(&polyline, whole, same);
        assert_eq!(spline.control_points().len(), points.len());
        assert_eq!(
            assert_nurbs_equals(&polyline, part, same)
                .control_points()
                .len(),
            joints
        );
        let spline = SolvedCurveGeometry::Nurbs(spline);
        assert_nurbs_equals(&spline, part, same);
    }
}

#[test]
fn a_placed_curve_has_the_spline_of_its_basis_placed() {
    let circle = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("a circle"),
    );
    // A shear with unequal scales, which no circle or ellipse of the same
    // parameter keeps.
    let transform = Transform::affine([
        [2.0, 0.5, 0.0, 10.0],
        [0.0, 3.0, 0.0, -4.0],
        [0.25, 0.0, 1.0, 1.0],
    ])
    .expect("a finite placement");
    let placed = SolvedCurveGeometry::Transformed(
        PlacedCurve::try_new(Box::new(circle), transform).expect("a placed circle"),
    );
    let range = [-0.5, 2.0];
    assert_nurbs_equals(&placed, range, circular(range));
}

#[test]
fn a_curve_without_a_spline_over_the_range_is_refused() {
    let circle = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("a circle"),
    );
    let turn = [0.0, std::f64::consts::TAU];
    assert!(circle.to_nurbs(turn, 4).is_ok());
    assert_eq!(
        circle.to_nurbs(turn, 3),
        Err(SplineFormError::Arcs {
            range: turn,
            max_arcs: 3
        })
    );
    for range in [[1.0, 1.0], [2.0, 1.0]] {
        assert_eq!(
            circle.to_nurbs(range, 4),
            Err(SplineFormError::EmptyRange { range })
        );
    }
    for range in [[0.0, f64::INFINITY], [f64::NAN, 1.0]] {
        assert!(matches!(
            circle.to_nurbs(range, 4),
            Err(SplineFormError::EmptyRange { .. })
        ));
    }
    let point = SolvedCurveGeometry::Degenerate(
        DegenerateCurve::try_new(Point3::new(0.0, 0.0, 0.0)).expect("a point"),
    );
    for curve in [point, SolvedCurveGeometry::Unknown { record: None }] {
        assert_eq!(curve.to_nurbs(turn, 4), Err(SplineFormError::Kind));
    }
}

#[test]
fn the_knots_of_degree_one_double_both_ends() {
    assert_eq!(linear_knots([2.0, 3.0, 7.0]), [2.0, 2.0, 3.0, 7.0, 7.0]);
    assert_eq!(index_knots(3), [0.0, 0.0, 1.0, 2.0, 2.0]);
    assert!(linear_knots([]).is_empty());
}
