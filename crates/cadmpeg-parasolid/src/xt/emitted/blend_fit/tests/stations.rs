// SPDX-License-Identifier: Apache-2.0
//! The ball centers at the stations of a fit.

use std::rc::Rc;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::{arc_point, BlendGeometry, Side, SolvedSpines, MAX_POLYLINE_FALLBACK_SOLVES};
use super::{floor_plane, plane, polyline};

#[test]
fn a_ball_stays_on_its_side_of_a_wall_that_a_spine_chord_crosses() {
    let floor = floor_plane();
    let wall = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .unwrap(),
    ));
    let (sin, cos) = std::f64::consts::FRAC_PI_6.sin_cos();
    // The middle of the chord lies inside the cylinder, the ball outside it.
    assert!(11.0 * cos < 10.0);
    let spine = polyline(
        &[0.0, 1.0],
        &[
            Point3::new(11.0 * cos, -11.0 * sin, 1.0),
            Point3::new(11.0 * cos, 11.0 * sin, 1.0),
        ],
    );
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let solved_spines = SolvedSpines::default();
    let geometry = BlendGeometry::with_sides(
        &ctx,
        &spine,
        [vec![Side::Surface(&floor)], vec![Side::Surface(&wall)]],
        1.0,
        &solved_spines,
    );
    let center = geometry.center(0.5).unwrap();
    assert!(center.distance(Point3::new(11.0, 0.0, 1.0)) < 1.0e-9);
}

#[test]
fn a_station_solves_after_the_ball_it_rolls_on_spent_its_fallback_solves() {
    let floor = floor_plane();
    let pipe = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .unwrap(),
    ));
    let wall = plane(
        Point3::new(1.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    );
    // No center solves at the last point, above the axis of the pipe. The centers
    // of the last span are solved one by one.
    let inner_spine = polyline(
        &[0.0, 10.0, 11.0],
        &[
            Point3::new(2.0, 0.0, 1.0),
            Point3::new(2.0, 10.0, 1.0),
            Point3::new(0.0, 11.0, 3.0),
        ],
    );
    let outer_spine = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 12.0, 12.0, 12.0, 12.0],
            NurbsPoles3::Polynomial {
                points: [0.0, 4.0, 8.0, 12.0]
                    .map(|y| Point3::new(2.0, y, 3.0))
                    .to_vec(),
            },
            false,
        )
        .unwrap(),
    ));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let solved_spines = SolvedSpines::default();
    let inner = Rc::new(BlendGeometry::with_sides(
        &ctx,
        &inner_spine,
        [vec![Side::Surface(&floor)], vec![Side::Surface(&pipe)]],
        1.0,
        &solved_spines,
    ));
    let outer = BlendGeometry::with_sides(
        &ctx,
        &outer_spine,
        [
            vec![Side::Blend(Rc::clone(&inner))],
            vec![Side::Surface(&wall)],
        ],
        1.0,
        &solved_spines,
    );
    inner.fallback_solves.set(MAX_POLYLINE_FALLBACK_SOLVES);
    let section = outer.section(10.5).unwrap();
    assert!(inner.fallback_solves.get() > 0);
    assert!(arc_point(&section, 0.0).distance(Point3::new(2.0, 10.5, 2.0)) < 1.0e-6);
    assert!(arc_point(&section, 1.0).distance(Point3::new(1.0, 10.5, 3.0)) < 1.0e-6);
}
