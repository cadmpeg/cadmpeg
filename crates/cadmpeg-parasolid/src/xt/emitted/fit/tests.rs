// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the shared solved-cache fit.

use super::{fit_curve, FIT_TOLERANCE_MM};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;

type Sample = Result<Option<Point3>, CodecError>;

fn fit(
    point: impl Fn(f64) -> Option<Point3>,
    range: [f64; 2],
    breaks: &[f64],
    resolved: impl Fn(f64, f64) -> bool,
) -> Option<NurbsCurve> {
    fit_curve(
        |t| -> Sample { Ok(point(t)) },
        range,
        breaks,
        |low, high| Ok(resolved(low, high)),
    )
    .expect("the fit fits the service policy")
}

fn worst(fitted: &CurveGeometry, point: impl Fn(f64) -> Option<Point3>, range: [f64; 2]) -> f64 {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    (0..=10_007)
        .map(|i| range[0] + (range[1] - range[0]) * f64::from(i) / 10_007.0)
        .map(|t| {
            crate::xt::emitted::evaluate::curve_point(&ctx, fitted, t)
                .expect("evaluation admission")
                .expect("a point on the fitted curve")
                .get()
                .distance(point(t).unwrap())
        })
        .fold(0.0, f64::max)
}

fn solved(nurbs: NurbsCurve) -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs))
}

fn multiplicity(knots: &[f64], at: f64) -> usize {
    knots.iter().filter(|knot| **knot == at).count()
}

/// A helix of radius 100 mm over two turns: within the bound at dense
/// samples, in its own parameter, C1 at every break, through both ends.
#[test]
fn a_smooth_curve_is_fitted_within_the_bound_in_its_own_parameter() {
    let helix = |t: f64| Some(Point3::new(100.0 * t.cos(), 100.0 * t.sin(), 7.0 * t));
    let range = [0.25, 0.25 + 4.0 * std::f64::consts::PI];
    let nurbs = fit(helix, range, &[], |_, _| true).unwrap();
    assert_eq!(nurbs.degree(), 3);
    let knots = nurbs.knots().to_vec();
    assert_eq!([knots[0], knots[knots.len() - 1]], range);
    assert!(knots[4..knots.len() - 4]
        .iter()
        .all(|knot| multiplicity(&knots, *knot) == 2));
    let poles = nurbs.control_points();
    assert!(poles[0].get().distance(helix(range[0]).unwrap()) < 1e-12);
    assert!(
        poles[poles.len() - 1]
            .get()
            .distance(helix(range[1]).unwrap())
            < 1e-12
    );
    let fitted = solved(nurbs);
    let departure = worst(&fitted, helix, range);
    assert!(departure <= FIT_TOLERANCE_MM, "{departure}");
    assert!(knots.len() > 40, "{}", knots.len());
}

/// A corner at a break is kept as a corner.  One the breaks do not name
/// is still met within the bound, by spans bisected down onto it.
#[test]
fn a_corner_is_kept_at_a_break_and_bounded_off_one() {
    let corner = |t: f64| Some(Point3::new(t, (t - 1.0).abs() * 3.0, t * t));
    let nurbs = fit(corner, [0.0, 2.5], &[1.0], |_, _| true).unwrap();
    assert_eq!(multiplicity(nurbs.knots(), 1.0), 3);
    let fitted = solved(nurbs);
    let departure = worst(&fitted, corner, [0.0, 2.5]);
    assert!(departure <= FIT_TOLERANCE_MM, "{departure}");
    let nurbs = fit(corner, [0.0, 2.5], &[], |_, _| true).unwrap();
    assert_eq!(multiplicity(nurbs.knots(), 1.0), 0);
    let fitted = solved(nurbs);
    let departure = worst(&fitted, corner, [0.0, 2.5]);
    assert!(departure <= FIT_TOLERANCE_MM, "{departure}");
}

/// A smooth break is C1: the pole either side and the joint are in line.
#[test]
fn a_smooth_break_is_a_double_knot() {
    let cubic = |t: f64| Some(Point3::new(t, t * t, t * t * t));
    let nurbs = fit(cubic, [0.0, 2.0], &[0.5], |_, _| true).unwrap();
    assert_eq!(
        nurbs.knots().as_slice(),
        [0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 2.0, 2.0, 2.0, 2.0]
    );
    let fitted = solved(nurbs);
    assert!(worst(&fitted, cubic, [0.0, 2.0]) < 1e-9);
}

/// A span the caller does not call resolved is halved though its samples
/// are within the margin: a line, which one span fits exactly.
#[test]
fn an_unresolved_span_is_halved_whatever_its_samples_read() {
    let line = |t: f64| Some(Point3::new(100.0 * t, 0.0, 0.0));
    let whole = fit(line, [0.0, 1.0], &[], |_, _| true).unwrap();
    assert_eq!(whole.knots().len(), 8);
    let halved = fit(line, [0.0, 1.0], &[], |low, high| high - low < 0.3).unwrap();
    assert_eq!(
        halved.knots().as_slice(),
        [0.0, 0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0, 1.0]
    );
}

/// A break given twice, or out of order, is one break: a pcurve's knot
/// vector repeats its interior knots.
#[test]
fn repeated_and_unordered_breaks_are_single_breaks() {
    let cubic = |t: f64| Some(Point3::new(t, t * t, t * t * t));
    let nurbs = fit(
        cubic,
        [0.0, 2.0],
        &[1.5, 0.5, 0.5, 1.5, 0.0, 2.0],
        |_, _| true,
    )
    .unwrap();
    assert_eq!(
        nurbs.knots().as_slice(),
        [0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 1.5, 1.5, 2.0, 2.0, 2.0, 2.0]
    );
    // A double knot is C1: the joint lies between its neighbouring poles
    // in the ratio of the span widths.
    let poles = nurbs.control_points();
    let (before, after, joint) = (poles[2].get(), poles[3].get(), cubic(0.5).unwrap());
    let on_line = Point3::new(
        (2.0 * before.x + after.x) / 3.0,
        (2.0 * before.y + after.y) / 3.0,
        (2.0 * before.z + after.z) / 3.0,
    );
    assert!(on_line.distance(joint) < 1e-9, "{on_line:?} {joint:?}");
}

/// A point that does not evaluate, or is not finite, refuses the fit.
#[test]
fn an_unevaluable_point_refuses_the_fit() {
    let line = |t: f64| Some(Point3::new(t, 0.0, 0.0));
    assert!(fit(line, [0.0, 1.0], &[], |_, _| true).is_some());
    assert!(fit(
        |t| (t < 0.7).then(|| Point3::new(t, 0.0, 0.0)),
        [0.0, 1.0],
        &[],
        |_, _| true
    )
    .is_none());
    assert!(fit(
        |t| Some(Point3::new(t, f64::NAN, 0.0)),
        [0.0, 1.0],
        &[],
        |_, _| true
    )
    .is_none());
    assert!(fit(line, [1.0, 1.0], &[], |_, _| true).is_none());
    assert!(fit(line, [1.0, 0.0], &[], |_, _| true).is_none());
    // A jump is within the bound of no curve.
    let jump = |t: f64| Some(Point3::new(t, if t < 0.3 { 0.0 } else { 1.0 }, 0.0));
    assert!(fit(jump, [0.0, 1.0], &[], |_, _| true).is_none());
}

/// An evaluator refusal is the fit's error.
#[test]
fn a_refused_evaluation_refuses_the_fit() {
    let refused = fit_curve(
        |_| -> Sample { Err(CodecError::malformed("refused")) },
        [0.0, 1.0],
        &[],
        |_, _| Ok(true),
    );
    assert!(refused.is_err(), "{refused:?}");
}
