// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the rolling ball as a chart support.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

use super::{Ball, BallInputs};

const RADIUS: f64 = 2.0;
/// Distance of the stored spine chart from the exact centre locus.
const SPINE_OFFSET: f64 = 0.01;
const EPS_POINT: f64 = 1.0e-8;

fn plane(normal: Vector3, u_axis: Vector3) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(Point3::new(0.0, 0.0, 0.0), normal, u_axis).unwrap(),
    )
}

/// A ball rolling in the corner of the floor `z = 0` and the wall `x = 0`:
/// its centres lie on the line `x = z = RADIUS`, which the stored spine
/// charts `SPINE_OFFSET` above.
fn corner_spine() -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            1,
            vec![0.0, 0.0, 10.0, 10.0],
            NurbsPoles3::Polynomial {
                points: vec![
                    Point3::new(RADIUS, 0.0, RADIUS + SPINE_OFFSET),
                    Point3::new(RADIUS, 10.0, RADIUS + SPINE_OFFSET),
                ],
            },
            false,
        )
        .unwrap(),
    ))
}

#[test]
fn a_pipe_foot_lies_at_the_radius_from_the_exact_centre() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let wall = plane(Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0));
    let spine = corner_spine();
    let ball = Ball::new(
        &ctx,
        BallInputs {
            spine: &spine,
            supports: [&floor, &wall],
            radius: RADIUS,
        },
    )
    .unwrap()
    .unwrap();

    let (foot, normal) = ball
        .pipe_foot(Point3::new(RADIUS + 5.0, 3.0, RADIUS + 1.0))
        .unwrap();
    let length = 26.0_f64.sqrt();
    let expected = Point3::new(
        RADIUS + RADIUS * 5.0 / length,
        3.0,
        RADIUS + RADIUS / length,
    );
    assert!(foot.distance(expected) <= EPS_POINT, "{foot:?}");
    assert!((normal.x - 5.0 / length).abs() <= EPS_POINT, "{normal:?}");
    assert!(ball.take_refusal().is_none());
}

#[test]
fn a_track_point_is_the_contact_on_its_support() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let floor = plane(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let wall = plane(Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0));
    let spine = corner_spine();
    let ball = Ball::new(
        &ctx,
        BallInputs {
            spine: &spine,
            supports: [&floor, &wall],
            radius: RADIUS,
        },
    )
    .unwrap()
    .unwrap();

    let (contact, tangent) = ball
        .track_point(0, Point3::new(RADIUS + 0.2, 4.0, 0.3))
        .unwrap();
    assert!(
        contact.distance(Point3::new(RADIUS, 4.0, 0.0)) <= EPS_POINT,
        "{contact:?}"
    );
    assert!((tangent.y.abs() - 1.0).abs() <= EPS_POINT, "{tangent:?}");
}
