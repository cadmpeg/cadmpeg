// SPDX-License-Identifier: Apache-2.0
//! Pole-patch rejection before NURBS point inversion in the owner pass.

use crate::tessellation::{surface_measure, NurbsPatchBoxes};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Point3;

const FIT_TOLERANCE: f64 = 1.0e-3;

fn index_f64(index: usize) -> f64 {
    cadmpeg_core::convert::f64_from_index(index).expect("small index is exact")
}

/// A cubic surface over a 6 by 6 grid with three knot spans per axis.
fn wavy_surface() -> NurbsSurface {
    let knots = || vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0, 3.0];
    let rows = (0..6)
        .map(|u| {
            (0..6)
                .map(|v| {
                    let (u, v) = (index_f64(u), index_f64(v));
                    Point3::new(3.1 * u, 2.7 * v, 2.2 * (0.9 * u).sin() * (0.7 * v).cos())
                })
                .collect()
        })
        .collect();
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, knots(), false),
        NurbsSurfaceAxis::new(3, knots(), false),
        NurbsSurfaceLanes::new(rows, None),
        false,
    )
    .expect("valid test NURBS surface")
}

#[test]
fn a_patch_box_refusal_agrees_with_the_unpruned_measure() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("test context");
    let surface = SolvedSurfaceGeometry::Nurbs(wavy_surface());
    let boxes = NurbsPatchBoxes::of(&surface).expect("patch boxes of a NURBS surface");
    let mut refused = 0_usize;
    for x in -2..=18 {
        for y in -2..=16 {
            for z in -3..=3 {
                let point = Point3::new(f64::from(x) * 0.97, f64::from(y) * 0.93, f64::from(z));
                let measure = surface_measure(&ctx, &surface, point, Some(FIT_TOLERANCE))
                    .expect("measure within the test budget");
                if boxes.excludes(point, FIT_TOLERANCE) {
                    refused += 1;
                    assert!(measure.is_none(), "{point:?}");
                }
            }
        }
    }
    assert!(refused > 0);
    let on_surface = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &wavy_surface(),
        1.4,
        2.1,
    )
    .expect("surface point")
    .get();
    assert!(!boxes.excludes(on_surface, FIT_TOLERANCE));
    assert!(
        surface_measure(&ctx, &surface, on_surface, Some(FIT_TOLERANCE))
            .expect("measure within the test budget")
            .is_some()
    );
}
