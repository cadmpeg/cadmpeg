// SPDX-License-Identifier: Apache-2.0
//! The solved support patch of a linear sweep that a blend reads.

use crate::xt::emitted::project::site::linear_sweep_patch;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

/// The point of `patch` at `(u, v)`.
fn patch_point(patch: &SolvedSurfaceGeometry, u: f64, v: f64) -> Point3 {
    let SolvedSurfaceGeometry::Nurbs(surface) = patch else {
        panic!("a sweep patch is a NURBS surface");
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty test input fits the service policy");
    crate::xt::emitted::evaluate::nurbs_surface_point(&ctx, surface, u, v)
        .expect("the evaluation stays in budget")
        .expect("the patch evaluates")
        .get()
}

#[test]
fn an_ellipse_directrix_sweeps_through_its_full_turn() {
    let ellipse = EllipseCurve::try_from_parts(
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 2.0, 0.0)).expect("finite"),
        cadmpeg_ir::units::OrthonormalFrame3::new(
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("frame"),
        cadmpeg_ir::scalar::PositiveLength::new(5.0).expect("major"),
        cadmpeg_ir::scalar::PositiveLength::new(2.0).expect("minor"),
    )
    .expect("ellipse");
    let directrix = cadmpeg_ir::geometry::SolvedCurveGeometry::Ellipse(ellipse);
    let patch = linear_sweep_patch(
        &directrix,
        Vector3::new(0.0, 0.0, 2.0),
        &[Point3::new(6.0, 2.0, -1.0), Point3::new(1.0, 4.0, 3.0)],
        0.0,
    )
    .expect("an ellipse directrix gives a patch");
    let SolvedSurfaceGeometry::Nurbs(surface) = &patch else {
        panic!("a sweep patch is a NURBS surface");
    };
    let v_knots = surface.v_knots().as_slice();
    let [v_low, v_high] = [v_knots[0], v_knots[v_knots.len() - 1]];
    assert!(v_low <= -1.0 && v_high >= 3.0);
    for step in 0..16_u32 {
        let u = f64::from(step) * std::f64::consts::TAU / 16.0;
        let point = patch_point(&patch, u, 0.0);
        let (x, y) = ((point.x - 1.0) / 5.0, (point.y - 2.0) / 2.0);
        assert!((x * x + y * y - 1.0).abs() < 1.0e-12, "{point:?}");
        assert!(point.z.abs() < 1.0e-12);
    }
}

#[test]
fn a_margin_extends_the_sweep_past_the_points_that_state_it() {
    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        3.0,
    )
    .expect("circle");
    let directrix = cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(circle);
    let points = [Point3::new(3.0, 0.0, 0.0), Point3::new(-3.0, 0.0, 4.0)];
    for (margin, low, high) in [(0.0, 0.0, 4.0), (2.0, -2.0, 6.0)] {
        let patch = linear_sweep_patch(&directrix, Vector3::new(0.0, 0.0, 1.0), &points, margin)
            .expect("a circle directrix gives a patch");
        let SolvedSurfaceGeometry::Nurbs(surface) = &patch else {
            panic!("a sweep patch is a NURBS surface");
        };
        let v_knots = surface.v_knots().as_slice();
        assert_eq!(v_knots[0], low);
        assert_eq!(v_knots[v_knots.len() - 1], high);
    }
}

#[test]
fn a_circle_directrix_sweeps_through_its_full_turn() {
    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        3.0,
    )
    .expect("circle");
    let directrix = cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(circle);
    let patch = linear_sweep_patch(
        &directrix,
        Vector3::new(0.0, 0.0, 1.0),
        &[Point3::new(3.0, 0.0, 0.0), Point3::new(-3.0, 0.0, 4.0)],
        0.0,
    )
    .expect("a circle directrix gives a patch");
    for step in 0..16_u32 {
        let u = f64::from(step) * std::f64::consts::TAU / 16.0;
        let point = patch_point(&patch, u, 2.0);
        assert!((point.x.hypot(point.y) - 3.0).abs() < 1.0e-12, "{point:?}");
        assert!((point.z - 2.0).abs() < 1.0e-12);
    }
}
