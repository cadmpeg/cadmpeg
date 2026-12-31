// SPDX-License-Identifier: Apache-2.0
//! Pole-patch rejection before NURBS point inversion in the owner pass.

use crate::tessellation::{surface_measure_with, NurbsPatchBoxes, SurfaceMeasureMode};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_parasolid::test_support::wavy::wavy_surface;

const FIT_TOLERANCE: f64 = 1.0e-3;

#[test]
fn a_patch_box_refusal_agrees_with_the_unpruned_measure() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("test context");
    let surface = SolvedSurfaceGeometry::Nurbs(wavy_surface(None));
    let boxes = NurbsPatchBoxes::of(&surface).expect("patch boxes of a NURBS surface");
    let mut refused = 0_usize;
    for x in -2..=18 {
        for y in -2..=16 {
            for z in -3..=3 {
                let point = Point3::new(f64::from(x) * 0.97, f64::from(y) * 0.93, f64::from(z));
                let measure = surface_measure_with(
                    &ctx,
                    &surface,
                    point,
                    Some(FIT_TOLERANCE),
                    SurfaceMeasureMode::WithNormal,
                )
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
        &wavy_surface(None),
        1.4,
        2.1,
    )
    .expect("surface point")
    .get();
    assert!(!boxes.excludes(on_surface, FIT_TOLERANCE));
    assert!(surface_measure_with(
        &ctx,
        &surface,
        on_surface,
        Some(FIT_TOLERANCE),
        SurfaceMeasureMode::WithNormal,
    )
    .expect("measure within the test budget")
    .is_some());
}
