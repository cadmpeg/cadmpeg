// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn zero_offset_keeps_the_cone_apex() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let base = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            0.0,
            1.0,
            0.5,
        )
        .unwrap(),
    ));
    for distance in [0.0, -0.0, 2.0] {
        let offset = super::super::OffsetSupport {
            base: base.clone(),
            distance,
        };
        let point = offset.point(&ctx, Point2::new(0.0, 0.0)).unwrap();
        if distance == 0.0 {
            assert_eq!(point, Some(Point3::new(0.0, 0.0, 0.0)));
        } else {
            assert_eq!(point, None);
        }
    }
}
