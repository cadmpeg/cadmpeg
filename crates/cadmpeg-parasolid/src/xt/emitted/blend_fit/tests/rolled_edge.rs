// SPDX-License-Identifier: Apache-2.0
//! A ball that rolls on an edge in place of a face.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::{fit, rolled_edge, Side, SolvedSpines};
use super::{ends, floor_plane, line};

#[test]
fn a_ball_rolls_on_an_edge_that_its_spine_keeps_the_radius_from() {
    let floor = floor_plane();
    let edge = line(Point3::new(0.0, 0.0, 0.4), Vector3::new(0.0, 1.0, 0.0));
    let spine = line(Point3::new(0.8, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0));
    let vertices = [
        Point3::new(0.8, 0.0, 0.0),
        Point3::new(0.0, 0.0, 0.4),
        Point3::new(0.8, 2.0, 0.0),
        Point3::new(0.0, 2.0, 0.4),
    ];
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let solved_spines = SolvedSpines::default();
    let rolled = |edge, radius| {
        rolled_edge(&ctx, &spine, edge, radius, ends(&vertices), &solved_spines).unwrap()
    };
    let higher = line(Point3::new(0.0, 0.0, 0.5), Vector3::new(0.0, 1.0, 0.0));
    assert!(rolled(&higher, 1.0).is_none());
    let fitted = fit(
        &ctx,
        &spine,
        [Side::Surface(&floor), rolled(&edge, 1.0).unwrap()],
        1.0,
        ends(&vertices),
        &solved_spines,
    )
    .unwrap()
    .unwrap();
    let surface = SolvedSurfaceGeometry::Nurbs(fitted.surface);
    for station in 0..=8 {
        let y = f64::from(station) / 4.0;
        for (v, x, z) in [(0.0, 0.8, 0.0), (1.0, 0.0, 0.4)] {
            let point = cadmpeg_ir::eval::surface_partials(&ctx, &surface, y, v)
                .unwrap()
                .into_raw()
                .point;
            let miss = point.distance(Point3::new(x, y, z));
            assert!(miss <= 1.0e-5, "v {v} at {y}: {miss}");
        }
    }
}
