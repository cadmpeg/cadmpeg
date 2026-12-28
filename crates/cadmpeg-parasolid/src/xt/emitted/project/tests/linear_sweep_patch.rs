// SPDX-License-Identifier: Apache-2.0
//! The solved support patch of a linear sweep that a blend reads.

use crate::xt::emitted::project::site::{continued_straight, linear_sweep_patch};
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

fn patch_point(patch: &SolvedSurfaceGeometry, u: f64, v: f64) -> Point3 {
    let SolvedSurfaceGeometry::Nurbs(surface) = patch else {
        panic!("a sweep patch is a NURBS surface");
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty test input fits the service policy");
    crate::xt::emitted::evaluate::finite(cadmpeg_ir::eval::decode::nurbs_surface_point(
        &ctx, surface, u, v,
    ))
    .expect("the evaluation stays in budget")
    .expect("the patch evaluates")
    .get()
}

#[test]
fn an_ellipse_directrix_sweeps_through_its_full_turn() {
    let ellipse = EllipseCurve::try_from_parts(
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 2.0, 0.0)).expect("finite"),
        cadmpeg_ir::scalar::OrthonormalFrame3::new(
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
fn an_open_directrix_goes_on_straight_past_its_ends() {
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, WeightedPole};
    let points = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(3.0, 4.0, 0.0),
        Point3::new(10.0, 4.0, 0.0),
        Point3::new(10.0, 9.0, 0.0),
    ];
    let knots = vec![2.0, 2.0, 2.0, 2.0, 5.0, 5.0, 5.0, 5.0];
    let weighted = [1.0, 2.0, 0.5, 1.5]
        .into_iter()
        .zip(&points)
        .map(|(weight, &point)| WeightedPole {
            point,
            weight: cadmpeg_ir::scalar::NonZeroReal::new(weight).expect("weight"),
        })
        .collect();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty test input fits the service policy");
    for poles in [
        NurbsPoles3::Polynomial {
            points: points.clone(),
        },
        NurbsPoles3::Rational { points: weighted },
    ] {
        let stored = NurbsCurve::new(3, knots.clone(), poles, false).expect("curve");
        let long = continued_straight(&stored, 5.0).expect("both ends have a tangent");
        let at = |curve: &NurbsCurve, parameter: f64| {
            let curve = cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(curve.clone()),
            );
            crate::xt::emitted::evaluate::finite(cadmpeg_ir::eval::decode::curve_point(
                &ctx, &curve, parameter,
            ))
            .expect("the evaluation stays in budget")
            .expect("the curve evaluates")
            .get()
        };
        for step in 0..=12 {
            let parameter = 2.0 + f64::from(step) / 4.0;
            assert!(at(&long, parameter).distance(at(&stored, parameter)) < 1.0e-12);
        }
        let ends = long.knots().as_slice();
        let (low, high) = (ends[0], ends[ends.len() - 1]);
        assert!(low < 2.0 && high > 5.0);
        assert!(at(&long, low).distance(Point3::new(-3.0, -4.0, 0.0)) < 1.0e-12);
        assert!(at(&long, high).distance(Point3::new(10.0, 14.0, 0.0)) < 1.0e-12);
        // The same speed on both sides of an end.
        let speed = |from: f64, to: f64| at(&long, from).distance(at(&long, to)) / (to - from);
        assert!((speed(2.0 - 1.0e-6, 2.0) / speed(2.0, 2.0 + 1.0e-6) - 1.0).abs() < 1.0e-4);
        assert!((speed(5.0 - 1.0e-6, 5.0) / speed(5.0, 5.0 + 1.0e-6) - 1.0).abs() < 1.0e-4);
    }
}

#[test]
fn a_closed_directrix_has_no_end_to_go_on_from() {
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    let points = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(4.0, 0.0, 0.0),
        Point3::new(0.0, 4.0, 0.0),
        Point3::new(0.0, 0.0, 0.0),
    ];
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let ring = NurbsCurve::new(3, knots, NurbsPoles3::Polynomial { points }, false).expect("curve");
    assert!(continued_straight(&ring, 5.0).is_none());
}
