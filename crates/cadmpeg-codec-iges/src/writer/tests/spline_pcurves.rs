// SPDX-License-Identifier: Apache-2.0
//! The spline of a written parameter curve.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::nurbs_curve_point_at;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, EllipsePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PlacedPcurve,
};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::transform::Transform2;
use cadmpeg_ir::units::FiniteVector;

use super::super::spline_pcurve;

/// Bound on the distance between a point of a written arc and the conic it
/// states, per unit of the conic's size.
const ON_CONIC: f64 = 1.0e-12;

/// Samples per arc span used to check a written curve.
const SAMPLES: u32 = 64;

fn range(start: f64, end: f64) -> FiniteVector<2> {
    FiniteVector::new([start, end]).expect("a finite range")
}

/// The written spline of `geometry` over `range`, or `None` when the writer
/// refuses it.
fn lifted(name: &str, geometry: &PcurveGeometry, range: FiniteVector<2>) -> Option<NurbsCurve> {
    let pcurve = Pcurve {
        id: PcurveId::mint(format!("test:model:pcurve#{name}")).expect("identity grammar"),
        geometry: geometry.clone(),
        metadata: PcurveMetadata::general(None, Some(range), None),
    };
    let nurbs = spline_pcurve(&pcurve, range).ok()?;
    nurbs.lift(|point| Point3::new(point.u, point.v, 0.0)).ok()
}

/// The points of `curve` at `SAMPLES` equal steps over its knot domain,
/// with both ends.
fn samples(curve: &NurbsCurve) -> Vec<Point2> {
    let knots: Vec<f64> = curve
        .knots()
        .finite_knots()
        .map(cadmpeg_ir::scalar::FiniteReal::get)
        .collect();
    let (start, end) = (knots[0], knots[knots.len() - 1]);
    (0..=SAMPLES)
        .map(|step| {
            let parameter = start + (end - start) * f64::from(step) / f64::from(SAMPLES);
            let point = nurbs_curve_point_at(EvaluationAdmission::Standard, curve, parameter)
                .expect("a point")
                .get();
            assert!(point.z.abs() <= ON_CONIC, "{point:?}");
            Point2::new(point.x, point.y)
        })
        .collect()
}

/// The circle of `radius` about `(u, v)`, with its angle measured from `+u`
/// toward `+v`.
fn circle(u: f64, v: f64, radius: f64) -> PcurveGeometry {
    PcurveGeometry::Circle(
        CirclePcurve::try_new(
            Point2::new(u, v),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            radius,
        )
        .expect("a circle"),
    )
}

/// Asserts that `points` start at `start` and end at `end`, to `scale`.
#[track_caller]
fn assert_ends(points: &[Point2], start: [f64; 2], end: [f64; 2], scale: f64) {
    assert!(
        close(points[0], Point2::new(start[0], start[1]), scale),
        "{:?}",
        points[0]
    );
    let last = points[points.len() - 1];
    assert!(close(last, Point2::new(end[0], end[1]), scale), "{last:?}");
}

fn close(left: Point2, right: Point2, scale: f64) -> bool {
    (left.u - right.u).hypot(left.v - right.v) <= ON_CONIC * scale.max(1.0)
}

/// A circle of radius 2 about `(1, 2)` over three quarter turns: every
/// written point lies on the circle, the ends are its points at 0 and
/// `3π/2`, and the curve stays within the swept quarter-plane.
#[test]
fn a_circle_arc_is_written_on_its_circle() {
    let circle = circle(1.0, 2.0, 2.0);
    let curve = lifted("circle", &circle, range(0.0, 3.0 * FRAC_PI_2)).expect("lifted");
    let points = samples(&curve);
    for point in &points {
        let radius = (point.u - 1.0).hypot(point.v - 2.0);
        assert!((radius - 2.0).abs() <= ON_CONIC * 2.0, "{point:?}");
        assert!(
            !(point.u > 1.0 && point.v < 2.0),
            "{point:?} is in the unswept quarter"
        );
    }
    assert_ends(&points, [3.0, 2.0], [1.0, 0.0], 3.0);
}

/// An ellipse with semi-axes 3 along `(0.6, 0.8)` and 1 along `(-0.8, 0.6)`
/// over a full turn: every written point satisfies its equation.
#[test]
fn an_ellipse_is_written_on_its_ellipse() {
    let ellipse = PcurveGeometry::Ellipse(
        EllipsePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(0.6, 0.8),
            Point2::new(-0.8, 0.6),
            3.0,
            1.0,
        )
        .expect("an ellipse"),
    );
    let curve = lifted("ellipse", &ellipse, range(0.0, TAU)).expect("lifted");
    for point in samples(&curve) {
        let along = point.u * 0.6 + point.v * 0.8;
        let across = -point.u * 0.8 + point.v * 0.6;
        let value = (along / 3.0).powi(2) + across.powi(2);
        assert!((value - 1.0).abs() <= ON_CONIC * 10.0, "{point:?}");
    }
}

/// A unit circle placed by a quarter turn and the translation `(5, 0)` is
/// written on the image circle, from the image of its start.
#[test]
fn a_placed_circle_is_written_on_its_image() {
    let basis = circle(0.0, 0.0, 1.0);
    let transform =
        Transform2::affine([[0.0, -1.0, 5.0], [1.0, 0.0, 0.0]]).expect("a rigid motion");
    let placed = PcurveGeometry::Transformed(
        PlacedPcurve::try_new(Box::new(basis), transform).expect("a placed circle"),
    );
    let curve = lifted("placed", &placed, range(0.0, PI)).expect("lifted");
    let points = samples(&curve);
    for point in &points {
        let radius = (point.u - 5.0).hypot(point.v);
        assert!((radius - 1.0).abs() <= ON_CONIC * 5.0, "{point:?}");
    }
    assert_ends(&points, [5.0, 1.0], [5.0, -1.0], 5.0);
}

/// A line placed by a uniform scale keeps the parameter of its basis: its
/// written ends are the images of the basis ends.
#[test]
fn a_placed_line_is_written_between_the_images_of_its_ends() {
    let basis = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(1.0, 1.0), Point2::new(1.0, 0.0)).expect("a line"),
    );
    let transform = Transform2::affine([[2.0, 0.0, 0.0], [0.0, 2.0, 0.0]]).expect("a scale");
    let placed = PcurveGeometry::Transformed(
        PlacedPcurve::try_new(Box::new(basis), transform).expect("a placed line"),
    );
    let curve = lifted("placed", &placed, range(0.0, 3.0)).expect("lifted");
    let points = samples(&curve);
    assert_ends(&points, [2.0, 2.0], [8.0, 2.0], 8.0);
}

#[test]
fn a_circle_range_longer_than_a_turn_is_refused() {
    let circle = circle(0.0, 0.0, 1.0);
    assert!(lifted("circle", &circle, range(0.0, TAU + 0.5)).is_none());
}

/// A full turn stated with rounding is one turn.
#[test]
fn a_turn_stated_with_rounding_is_one_turn() {
    let circle = circle(0.0, 0.0, 1.0);
    assert!(lifted("circle", &circle, range(0.0, TAU * (1.0 + 1.0e-12))).is_some());
}
