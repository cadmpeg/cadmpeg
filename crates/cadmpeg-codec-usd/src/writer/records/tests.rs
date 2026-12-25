// SPDX-License-Identifier: Apache-2.0

mod apex_loops;
mod arc_edges;
mod extrusions;
mod pcurve_ranges;
mod placed_pcurves;
mod point_edges;
mod reversed_torus;
mod wire_edges;

use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, HyperbolaCurve, ParabolaCurve};
use cadmpeg_ir::geometry::{PlacedCurve, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;

use super::wire_nurbs;
use crate::brep::convert::evaluate;
use crate::brep::NurbsCurveRecord;

/// Distance within which an exact rational form reproduces its conic.
const EXACT: f64 = 1e-12;

const QUARTER: f64 = std::f64::consts::FRAC_PI_2;

fn z() -> Vector3 {
    Vector3::new(0.0, 0.0, 1.0)
}

fn x() -> Vector3 {
    Vector3::new(1.0, 0.0, 0.0)
}

fn origin() -> Point3 {
    Point3::new(0.0, 0.0, 0.0)
}

fn unit_circle() -> SolvedCurveGeometry {
    SolvedCurveGeometry::Circle(CircleCurve::try_new(origin(), z(), x(), 1.0).unwrap())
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

fn on_unit_circle(points: &[[f64; 3]]) -> bool {
    points
        .iter()
        .all(|point| (point[0].hypot(point[1]) - 1.0).abs() < EXACT && point[2].abs() < EXACT)
}

#[test]
fn a_circle_arc_keeps_its_stated_range() {
    let (curve, range) = wire_nurbs(&unit_circle(), [0.0, QUARTER]).unwrap();
    let points = samples(&curve, range);
    assert!(near(points[0], [1.0, 0.0, 0.0]) && near(points[16], [0.0, 1.0, 0.0]));
    assert!(on_unit_circle(&points));
}

/// The samples of the NURBS form of `geometry` over `range`.
fn arc_samples(geometry: &SolvedCurveGeometry, range: [f64; 2]) -> Vec<[f64; 3]> {
    let (curve, range) = wire_nurbs(geometry, range).unwrap();
    samples(&curve, range)
}

#[test]
fn an_ellipse_arc_lies_on_its_ellipse() {
    let ellipse = EllipseCurve::try_new(origin(), z(), x(), 4.0, 2.0).unwrap();
    let points = arc_samples(
        &SolvedCurveGeometry::Ellipse(ellipse),
        [0.0, std::f64::consts::PI],
    );
    assert!(near(points[0], [4.0, 0.0, 0.0]) && near(points[16], [-4.0, 0.0, 0.0]));
    for [x, y, _] in points {
        assert!((x * x / 16.0 + y * y / 4.0 - 1.0).abs() < EXACT);
    }
}

#[test]
fn a_parabola_arc_lies_on_its_parabola() {
    let parabola = ParabolaCurve::try_new(origin(), z(), x(), 0.5).unwrap();
    let points = arc_samples(&SolvedCurveGeometry::Parabola(parabola), [-1.0, 1.0]);
    assert!(near(points[0], [0.5, -1.0, 0.0]) && near(points[16], [0.5, 1.0, 0.0]));
    for [x, y, _] in points {
        assert!((y * y - 2.0 * x).abs() < EXACT);
    }
}

#[test]
fn a_hyperbola_arc_lies_on_its_branch() {
    let hyperbola = HyperbolaCurve::try_new(origin(), z(), x(), 2.0, 1.0).unwrap();
    let points = arc_samples(&SolvedCurveGeometry::Hyperbola(hyperbola), [-1.0, 1.0]);
    let at = |t: f64| [2.0 * t.cosh(), t.sinh(), 0.0];
    assert!(near(points[0], at(-1.0)) && near(points[16], at(1.0)));
    for [x, y, _] in points {
        assert!(x > 0.0 && (x * x / 4.0 - y * y - 1.0).abs() < 1e-10);
    }
}

#[test]
fn a_placed_circle_is_written_at_its_placement() {
    let lift = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 5.0],
    ])
    .unwrap();
    let placed = PlacedCurve::try_new(Box::new(unit_circle()), lift).unwrap();
    let (curve, range) = wire_nurbs(
        &SolvedCurveGeometry::Transformed(placed),
        [0.0, 4.0 * QUARTER],
    )
    .unwrap();
    for point in samples(&curve, range) {
        assert!((point[0].hypot(point[1]) - 1.0).abs() < EXACT && (point[2] - 5.0).abs() < EXACT);
    }
}

#[test]
fn a_full_turn_past_one_turn_by_rounding_is_written() {
    let range = [1.0, 1.0 + 4.0 * QUARTER + 1e-12];
    let (curve, range) = wire_nurbs(&unit_circle(), range).unwrap();
    assert!(on_unit_circle(&samples(&curve, range)));
}

#[test]
fn a_circle_on_an_empty_range_or_past_one_turn_is_not_written() {
    assert!(wire_nurbs(&unit_circle(), [0.0, 7.0]).is_none());
    assert!(wire_nurbs(&unit_circle(), [1.0, 1.0]).is_none());
}

#[test]
fn a_hyperbola_past_the_binary64_range_is_not_written() {
    let hyperbola = HyperbolaCurve::try_new(origin(), z(), x(), 1e-3, 1e-3).unwrap();
    assert!(wire_nurbs(&SolvedCurveGeometry::Hyperbola(hyperbola), [0.0, 712.0],).is_none());
}

#[test]
fn a_free_circle_is_written_as_rational_nurbs_curves() {
    let line = crate::test_support::decode(
        "#usda 1.0\ndef BasisCurves \"C\"\n{\n    uniform token type = \"linear\"\n    int[] curveVertexCounts = [2]\n    point3f[] points = [(0, 0, 0), (1, 0, 0)]\n}\n",
    );
    let (mut ir, _, _) = line.into_parts();
    ir.geometry.edges.clear();
    ir.geometry.curves[0].geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(unit_circle());
    ir.geometry.curves[0].parameter_range = None;
    let (text, report) = crate::test_support::encode(&ir);
    assert!(text.contains("def NurbsCurves"), "{text}");
    assert!(text.contains("double[] pointWeights"), "{text}");
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::UsdLossCode::ExportCarrierNotWritten.kind()));
}
