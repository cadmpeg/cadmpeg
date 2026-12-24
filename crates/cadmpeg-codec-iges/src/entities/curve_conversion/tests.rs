// SPDX-License-Identifier: Apache-2.0
use super::{angularly_equal, elliptical_arc_nurbs, parabolic_arc_nurbs, ANGULAR_TOLERANCE};
use crate::test_support::nurbs_curve_at;

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;

#[test]
fn angular_equality_has_one_inclusive_absolute_boundary() {
    assert!(angularly_equal(0.0, ANGULAR_TOLERANCE));
    assert!(angularly_equal(
        std::f64::consts::TAU,
        std::f64::consts::TAU - ANGULAR_TOLERANCE
    ));
    assert!(!angularly_equal(0.0, ANGULAR_TOLERANCE * 1.01));
}

#[test]
fn an_ellipse_arc_has_exact_rational_quadratic_points() {
    let curve = elliptical_arc_nurbs(
        Point3::new(1.0, 2.0, 3.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        PositiveLength::new(4.0).expect("positive major radius"),
        PositiveLength::new(2.0).expect("positive minor radius"),
        [0.0, std::f64::consts::FRAC_PI_2],
    )
    .expect("arc lanes pair")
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
        let actual = nurbs_curve_at(&curve, parameter).expect("ellipse NURBS evaluates");
        assert!(
            actual.distance(expected) <= 1.0e-12,
            "{actual:?} != {expected:?}"
        );
    }
}

#[test]
fn a_parabola_arc_has_exact_quadratic_points() {
    let curve = parabolic_arc_nurbs(
        Point3::new(1.0, 2.0, 3.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        PositiveLength::new(2.0).expect("positive focal distance"),
        [-1.0, 3.0],
    )
    .expect("arc lanes pair")
    .expect("valid parabola arc");
    for (parameter, expected) in [
        (-1.0, Point3::new(3.0, -2.0, 3.0)),
        (1.0, Point3::new(3.0, 6.0, 3.0)),
        (3.0, Point3::new(19.0, 14.0, 3.0)),
    ] {
        let actual = nurbs_curve_at(&curve, parameter).expect("parabola NURBS evaluates");
        assert!(
            actual.distance(expected) <= 1.0e-12,
            "{actual:?} != {expected:?}"
        );
    }
}

#[test]
fn parabola_arc_keeps_finite_poles_across_an_overflowing_parameter_span() {
    let curve = parabolic_arc_nurbs(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        PositiveLength::new(f64::from_bits(1)).expect("positive subnormal focal distance"),
        [-f64::MAX, f64::MAX],
    )
    .expect("parabola arc conversion")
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
    let curve = parabolic_arc_nurbs(
        Point3::new(0., 0., 0.),
        Vector3::new(0., 0., 1.),
        Vector3::new(1., 0., 0.),
        PositiveLength::new(1e308).expect("positive focal distance"),
        [1e-100, 2e-100],
    )
    .expect("valid quadratic NURBS")
    .expect("finite parabola interval");
    let points = curve.control_points();
    for (point, expected) in [(&points[0], 2e208), (&points[2], 4e208)] {
        assert!((point.y / expected - 1.).abs() <= 8. * f64::EPSILON);
        assert!(point.is_finite());
    }
}
