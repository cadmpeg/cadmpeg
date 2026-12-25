// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::math::{Point3, Vector3};

fn point(x: f64, y: f64, z: f64) -> CurveShape {
    CurveShape::Point(Point3::new(x, y, z))
}

#[test]
fn point_on_curve_agreement_tests_the_bounded_interval() {
    let tolerance = 1e-5;
    let arc = CurveShape::Arc {
        center: Point3::new(0.0, 0.0, 0.0),
        normal: Vector3::new(0.0, 0.0, 1.0),
        reference: Vector3::new(1.0, 0.0, 0.0),
        radius: 10.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_2,
        start_point: Point3::new(10.0, 0.0, 0.0),
        end_point: Point3::new(0.0, 10.0, 0.0),
    };
    assert!(!point_on_curve_agrees(
        &point(-10.0, 0.0, 0.0),
        &arc,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(10.0, 0.0, 0.0),
        &arc,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(0.0, 10.0, 0.0),
        &arc,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(
            10.0 * std::f64::consts::FRAC_1_SQRT_2,
            10.0 * std::f64::consts::FRAC_1_SQRT_2,
            0.0
        ),
        &arc,
        tolerance
    ));
    assert!(!point_on_curve_agrees(
        &point(11.0, 0.0, 0.0),
        &arc,
        tolerance
    ));

    let ellipse = CurveShape::Ellipse {
        center: Point3::new(0.0, 0.0, 0.0),
        major_direction: Vector3::new(1.0, 0.0, 0.0),
        minor_direction: Vector3::new(0.0, 1.0, 0.0),
        major_radius: 10.0,
        minor_radius: 5.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_2,
        start_point: Point3::new(10.0, 0.0, 0.0),
        end_point: Point3::new(0.0, 5.0, 0.0),
    };
    assert!(!point_on_curve_agrees(
        &point(-10.0, 0.0, 0.0),
        &ellipse,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(10.0, 0.0, 0.0),
        &ellipse,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(0.0, 5.0, 0.0),
        &ellipse,
        tolerance
    ));

    let flat = CurveShape::Ellipse {
        center: Point3::new(0.0, 0.0, 0.0),
        major_direction: Vector3::new(1.0, 0.0, 0.0),
        minor_direction: Vector3::new(0.0, 1.0, 0.0),
        major_radius: 100.0,
        minor_radius: 10.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_2,
        start_point: Point3::new(100.0, 0.0, 0.0),
        end_point: Point3::new(0.0, 10.0, 0.0),
    };
    let beyond = std::f64::consts::FRAC_PI_2 + 5e-7;
    assert!(!point_on_curve_agrees(
        &point(100.0 * beyond.cos(), 10.0 * beyond.sin(), 0.0),
        &flat,
        tolerance
    ));
    let before = -5e-7_f64;
    assert!(point_on_curve_agrees(
        &point(100.0 * before.cos(), 10.0 * before.sin(), 0.0),
        &flat,
        tolerance
    ));
    let earlier = -2e-6_f64;
    assert!(!point_on_curve_agrees(
        &point(100.0 * earlier.cos(), 10.0 * earlier.sin(), 0.0),
        &flat,
        tolerance
    ));
}
