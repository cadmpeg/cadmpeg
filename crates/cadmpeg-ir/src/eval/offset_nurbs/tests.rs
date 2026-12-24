// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::geometry::analytic::{EllipseCurve, LineCurve};
use crate::ids::CurveId;
use crate::math::{Point3, Vector3};

const UP: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};

/// A spline in the plane `z = 0` with every knot of `knots` given as often as it repeats.
fn spline(degree: u32, knots: Vec<f64>, poles: &[[f64; 2]]) -> SolvedCurveGeometry {
    let poles = poles.iter().map(|&[x, y]| Point3::new(x, y, 0.0)).collect();
    SolvedCurveGeometry::Nurbs(NurbsCurve::from_lanes(degree, knots, poles, None, false).unwrap())
}

/// A cubic of two spans.
fn two_spans() -> SolvedCurveGeometry {
    spline(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
        &[[0.0, 2.0], [3.0, 2.0], [5.0, 3.0], [7.0, 2.0], [10.0, 2.0]],
    )
}

fn ellipse() -> SolvedCurveGeometry {
    SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            UP,
            Vector3::new(1.0, 0.0, 0.0),
            6.0,
            2.0,
        )
        .unwrap(),
    )
}

fn fit(
    source: &SolvedCurveGeometry,
    normal: Vector3,
    distance: f64,
    linear: f64,
    work: &WorkBudget,
) -> Option<OffsetFit> {
    let id = CurveId::mint("test:offset:curve#source").unwrap();
    offset_nurbs(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &PlaneOffset {
            source: &id,
            normal,
            distance,
        },
        source,
        PositiveLength::new(linear).unwrap(),
        work,
    )
    .unwrap()
}

/// The largest distance between the fit and the offset over `count` even steps of the domain. The
/// offset is computed here from the point and the tangent of the source.
fn deviation(
    source: &SolvedCurveGeometry,
    normal: Vector3,
    distance: f64,
    fit: &OffsetFit,
    count: u32,
) -> f64 {
    let curve = SolvedCurveGeometry::Nurbs(fit.curve.clone());
    let [start, end] = source.closed_traversal_range().unwrap().endpoints();
    assert_eq!(
        curve.closed_traversal_range().unwrap().endpoints(),
        [start, end]
    );
    let standard = EvaluationAdmission::Standard;
    (0..=count)
        .map(|step| {
            let t = start + (end - start) * f64::from(step) / f64::from(count);
            let point = curve_point_solved(standard, source, t).unwrap().get();
            let across = normal.cross(curve_tangent_solved(standard, source, t).unwrap().get());
            let exact = point.translated(across, distance / across.norm());
            let fitted = curve_point_solved(standard, &curve, t).unwrap().get();
            fitted.distance(exact)
        })
        .fold(0.0, f64::max)
}

#[test]
fn the_fit_of_a_spline_offset_reaches_the_tolerance_of_the_document() {
    let source = two_spans();
    for linear in [1.0e-3, 1.0e-5, 1.0e-7] {
        let work = WorkBudget::new(1 << 20);
        let fit = fit(&source, UP, -2.0, linear, &work).expect("fitted offset");
        assert!(fit.error.get() <= linear * TOLERANCE_FRACTION);
        assert!(deviation(&source, UP, -2.0, &fit, 5_000) <= linear);
        assert!(!fit.curve.periodic());
    }
}

/// The offset is as long as its source needs, however many spans that has.
#[test]
fn a_spline_of_many_spans_has_a_fitted_offset() {
    const SPANS: u32 = 2_000;
    let mut knots = vec![0.0; 3];
    knots.extend((0..=SPANS).map(f64::from));
    knots.extend([f64::from(SPANS); 3]);
    let poles: Vec<_> = (0..SPANS + 3)
        .map(|pole| {
            let x = f64::from(pole);
            [x, 4.0 * (x * 0.2).sin()]
        })
        .collect();
    let source = spline(3, knots, &poles);
    let linear = 1.0e-5;
    let work = WorkBudget::new(1 << 24);
    let fit = fit(&source, UP, 0.5, linear, &work).expect("fitted offset");
    assert!(deviation(&source, UP, 0.5, &fit, 20_000) <= linear);
}

/// Two cubic pieces meet in one direction at different speeds, which a knot of full multiplicity
/// allows. The offset has no jump there.
#[test]
fn a_knot_of_full_multiplicity_without_a_corner_does_not_stop_the_fit() {
    let source = spline(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0],
        &[
            [0.0, 0.0],
            [1.0, 0.5],
            [2.0, 1.0],
            [3.0, 1.0],
            [6.0, 1.0],
            [8.0, 0.0],
            [9.0, -2.0],
        ],
    );
    let linear = 1.0e-6;
    let work = WorkBudget::new(1 << 20);
    let fit = fit(&source, UP, 0.75, linear, &work).expect("fitted offset");
    assert!(deviation(&source, UP, 0.75, &fit, 5_000) <= linear);
}

/// The two sides of a corner have offsets apart from each other, so no curve joins them.
#[test]
fn a_corner_of_the_source_has_no_fit() {
    let source = spline(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 2.0],
        &[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0]],
    );
    let work = WorkBudget::new(1 << 20);
    assert_eq!(fit(&source, UP, 1.0, 1.0e-3, &work), None);
    assert!(!work.exhausted());
}

#[test]
fn the_offset_of_a_full_ellipse_closes() {
    let source = ellipse();
    let oblique = Vector3::new(0.6, 0.0, 0.8);
    for (normal, distance) in [(UP, 0.5), (UP, -3.0), (oblique, 0.5)] {
        let linear = 1.0e-6;
        let work = WorkBudget::new(1 << 20);
        let fit = fit(&source, normal, distance, linear, &work).expect("fitted offset");
        assert!(deviation(&source, normal, distance, &fit, 5_000) <= linear);
        assert!(fit.curve.periodic());
        let poles = fit.curve.control_points();
        assert_eq!(poles.first(), poles.last());
    }
}

#[test]
fn a_source_without_a_bounded_domain_has_no_fit() {
    let line = SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    );
    let work = WorkBudget::new(1 << 20);
    assert_eq!(fit(&line, UP, 1.0, 1.0e-3, &work), None);
}

#[test]
fn a_fit_ends_with_the_work_it_may_use() {
    let work = WorkBudget::new(40);
    assert_eq!(fit(&two_spans(), UP, -2.0, 1.0e-7, &work), None);
    assert!(work.exhausted());
}
