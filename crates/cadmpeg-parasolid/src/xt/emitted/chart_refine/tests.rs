// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the shared chart refinement.

use crate::xt::emitted::evaluate;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};

use super::Support;

#[test]
fn a_closed_chart_refines_to_a_curve_with_one_closure_point() {
    let floor = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let tube = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .unwrap(),
    ));
    let turn = std::f64::consts::TAU / 16.0;
    let mut points = (0..16)
        .map(|index| {
            let angle = f64::from(index) * turn;
            Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 0.0)
        })
        .collect::<Vec<_>>();
    points.push(points[0]);
    let mut knots = vec![0.0];
    knots.extend((0..=16).map(f64::from));
    knots.push(16.0);
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).unwrap(),
    ));

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refined = super::refine(
        &ctx,
        &chart,
        [Support::Analytic(&floor), Support::Analytic(&tube)],
    )
    .unwrap()
    .unwrap();

    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let NurbsPoles3::Polynomial { points } = refined.curve.pole_rows() else {
        panic!("a refined chart is polynomial");
    };
    assert_eq!(points.first(), points.last());
}

#[test]
fn a_chart_where_its_supports_touch_stays_on_both() {
    // The floor z = 0 and a plane tilted 1e-5 from it about the y axis
    // touch along the y axis.
    let floor = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let tilted = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(-1.0e-5, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 1.0e-5),
        )
        .unwrap(),
    ));
    let points = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(0.0, 3.0, 0.0),
    ];
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 3.0, 3.0],
            NurbsPoles3::Polynomial { points },
            false,
        )
        .unwrap(),
    ));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refined = super::refine(
        &ctx,
        &chart,
        [Support::Analytic(&floor), Support::Analytic(&tilted)],
    )
    .unwrap()
    .unwrap();
    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve));
    for s in [0.0, 0.5, 1.0, 2.0, 3.0] {
        let point = evaluate::curve_point(&ctx, &solved, s)
            .unwrap()
            .unwrap()
            .get();
        assert!(
            point.x.abs() < 1.0e-9 && point.z.abs() < 1.0e-9,
            "{point:?}"
        );
        assert!((point.y - s).abs() < 1.0e-9, "{point:?}");
    }
}

#[test]
fn a_node_without_a_tangent_takes_the_arc_through_its_neighbour() {
    // On the unit circle about the origin, the arc leaving (1, 0, 0)
    // along +y reaches (0, 1, 0) heading along -x.
    let tangent = super::arc_tangent(
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Some(Vector3::new(0.0, 1.0, 0.0)),
    )
    .unwrap();
    assert!(tangent.cross(Vector3::new(-1.0, 0.0, 0.0)).norm() < 1.0e-12);
}

fn floor() -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ))
}

fn tube() -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .unwrap(),
    ))
}

/// Assert that `curve` lies within `tolerance` of the circle of radius 10
/// in z = 0 at `samples` parameters, and return its two ends.
fn assert_on_circle(curve: NurbsCurve, samples: u32, tolerance: f64) -> [Point3; 2] {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let knots = curve.knots().as_slice().to_vec();
    let (low, high) = (knots[0], knots[knots.len() - 1]);
    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
    let point = |t: f64| {
        evaluate::curve_point(&ctx, &solved, t)
            .unwrap()
            .unwrap()
            .get()
    };
    for index in 0..=samples {
        let p = point(low + (high - low) * f64::from(index) / f64::from(samples));
        assert!(p.z.abs() <= tolerance, "{p:?}");
        assert!((p.x.hypot(p.y) - 10.0).abs() <= tolerance, "{p:?}");
    }
    [point(low), point(high)]
}

#[test]
fn a_chart_on_a_plane_and_a_cylinder_refines_onto_their_circle() {
    // Chart points lie near the circle of radius 10 in z = 0, off it by
    // the chord sag of a coarse polyline.
    let points = (0..=8)
        .map(|k| {
            let angle = std::f64::consts::FRAC_PI_2 * f64::from(k) / 8.0;
            Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 0.0)
        })
        .collect::<Vec<_>>();
    let mut knots = vec![0.0];
    knots.extend((0..=8).map(f64::from));
    knots.push(8.0);
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).unwrap(),
    ));
    let (plane, cylinder) = (floor(), tube());
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refined = super::refine(
        &ctx,
        &chart,
        [Support::Analytic(&plane), Support::Analytic(&cylinder)],
    )
    .unwrap()
    .unwrap();
    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let [start, end] = assert_on_circle(refined.curve, 64, super::REFINED_CHORD_TOLERANCE_MM);
    assert!(start.distance(Point3::new(10.0, 0.0, 0.0)) < 1.0e-9);
    assert!(end.distance(Point3::new(0.0, 10.0, 0.0)) < 1.0e-9);
}

#[test]
fn a_nurbs_and_plane_intersection_refines_onto_both() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

    let (plane, _) = (floor(), tube());
    let w = FRAC_1_SQRT_2;
    let ring = [(10.0, 0.0, 1.0), (10.0, 10.0, w), (0.0, 10.0, 1.0)];
    let rows = [-1.0, 1.0]
        .into_iter()
        .map(|z| ring.iter().map(|&(x, y, _)| Point3::new(x, y, z)).collect())
        .collect();
    let weights = (0..2)
        .map(|_| ring.iter().map(|&(_, _, wt)| wt).collect())
        .collect();
    let nurbs_tube = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(
                2,
                vec![0.0, 0.0, 0.0, FRAC_PI_2, FRAC_PI_2, FRAC_PI_2],
                false,
            ),
            NurbsSurfaceLanes::new(rows, Some(weights)),
            false,
        )
        .unwrap(),
    ));
    let points = (0..=8)
        .map(|k| {
            let angle = FRAC_PI_2 * f64::from(k) / 8.0;
            Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 0.0)
        })
        .collect::<Vec<_>>();
    let mut knots = vec![0.0];
    knots.extend((0..=8).map(f64::from));
    knots.push(8.0);
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).unwrap(),
    ));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refined = super::refine(
        &ctx,
        &chart,
        [Support::Analytic(&plane), Support::Analytic(&nurbs_tube)],
    )
    .unwrap()
    .unwrap();
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(ref nurbs_chart)) = chart else {
        panic!("degree-one chart");
    };
    let (on_supports, first_feet) = super::stored_on_supports_with_feet(
        &ctx,
        nurbs_chart,
        [Support::Analytic(&plane), Support::Analytic(&nurbs_tube)],
    )
    .unwrap();
    assert!(!on_supports);
    let refined_seeded = super::refine_with_feet(
        &ctx,
        &chart,
        [Support::Analytic(&plane), Support::Analytic(&nurbs_tube)],
        first_feet,
    )
    .unwrap()
    .unwrap();
    assert_eq!(refined.curve, refined_seeded.curve);
    assert_eq!(
        refined.chord_error_mm.to_bits(),
        refined_seeded.chord_error_mm.to_bits()
    );
    assert!(refined.chord_error_mm <= super::REFINED_CHORD_TOLERANCE_MM);
    let [start, end] = assert_on_circle(refined.curve, 64, super::REFINED_CHORD_TOLERANCE_MM);
    assert!(start.distance(Point3::new(10.0, 0.0, 0.0)) < 1.0e-9);
    assert!(end.distance(Point3::new(0.0, 10.0, 0.0)) < 1.0e-9);
}
