// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve, ParabolaCurve};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

use super::conic_nurbs;
use crate::brep::convert::evaluate;
use crate::brep::NurbsCurveRecord;

/// Distance within which an exact rational form reproduces its conic.
const EXACT: f64 = 1e-12;

fn z() -> Vector3 {
    Vector3::new(0.0, 0.0, 1.0)
}

fn x() -> Vector3 {
    Vector3::new(1.0, 0.0, 0.0)
}

fn origin() -> Point3 {
    Point3::new(0.0, 0.0, 0.0)
}

/// Points of `curve` at seventeen even steps of `range`, ends included.
fn samples(curve: &NurbsCurveRecord<3>, range: [f64; 2]) -> Vec<[f64; 3]> {
    (0..=16)
        .map(|step| {
            let t = range[0] + (range[1] - range[0]) * f64::from(step) / 16.0;
            evaluate(curve, t).expect("point")
        })
        .collect()
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    (0..3).all(|axis| (a[axis] - b[axis]).abs() < EXACT)
}

#[test]
fn a_closed_circle_with_no_range_is_one_full_turn() {
    let circle = CircleCurve::try_new(origin(), z(), x(), 2.0).unwrap();
    let (curve, range) =
        conic_nurbs(&SolvedCurveGeometry::Circle(circle), None, true).expect("written");
    let points = samples(&curve, range);
    assert!(near(points[0], [2.0, 0.0, 0.0]));
    assert!(near(points[16], [2.0, 0.0, 0.0]));
    assert!(near(points[8], [-2.0, 0.0, 0.0]));
    for point in points {
        assert!((point[0].hypot(point[1]) - 2.0).abs() < EXACT && point[2].abs() < EXACT);
    }
}

#[test]
fn a_circle_arc_keeps_its_range() {
    let circle = CircleCurve::try_new(origin(), z(), x(), 1.0).unwrap();
    let quarter = std::f64::consts::FRAC_PI_2;
    let (curve, range) = conic_nurbs(
        &SolvedCurveGeometry::Circle(circle),
        Some([0.0, quarter]),
        false,
    )
    .expect("written");
    let points = samples(&curve, range);
    assert!(near(points[0], [1.0, 0.0, 0.0]));
    assert!(near(points[16], [0.0, 1.0, 0.0]));
    for point in points {
        assert!((point[0].hypot(point[1]) - 1.0).abs() < EXACT);
    }
}

#[test]
fn an_ellipse_arc_lies_on_its_ellipse() {
    let ellipse = EllipseCurve::try_new(origin(), z(), x(), 4.0, 2.0).unwrap();
    let (curve, range) = conic_nurbs(
        &SolvedCurveGeometry::Ellipse(ellipse),
        Some([0.0, std::f64::consts::PI]),
        false,
    )
    .expect("written");
    let points = samples(&curve, range);
    assert!(near(points[0], [4.0, 0.0, 0.0]));
    assert!(near(points[16], [-4.0, 0.0, 0.0]));
    for [x, y, _] in points {
        assert!((x * x / 16.0 + y * y / 4.0 - 1.0).abs() < EXACT);
    }
}

#[test]
fn a_parabola_arc_lies_on_its_parabola() {
    let parabola = ParabolaCurve::try_new(origin(), z(), x(), 0.5).unwrap();
    let (curve, range) = conic_nurbs(
        &SolvedCurveGeometry::Parabola(parabola),
        Some([-1.0, 1.0]),
        false,
    )
    .expect("written");
    let points = samples(&curve, range);
    assert!(near(points[0], [0.5, -1.0, 0.0]));
    assert!(near(points[16], [0.5, 1.0, 0.0]));
    for [x, y, _] in points {
        assert!((y * y - 4.0 * 0.5 * x).abs() < EXACT);
    }
}

#[test]
fn a_conic_with_no_range_that_is_not_a_closed_turn_is_not_written() {
    let circle = CircleCurve::try_new(origin(), z(), x(), 1.0).unwrap();
    assert!(conic_nurbs(&SolvedCurveGeometry::Circle(circle), None, false).is_none());
    let parabola = ParabolaCurve::try_new(origin(), z(), x(), 0.5).unwrap();
    assert!(conic_nurbs(&SolvedCurveGeometry::Parabola(parabola), None, true).is_none());
    let line = LineCurve::try_new(origin(), x()).unwrap();
    assert!(conic_nurbs(&SolvedCurveGeometry::Line(line), Some([0.0, 1.0]), false).is_none());
}
