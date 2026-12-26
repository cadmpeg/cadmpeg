// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;

use super::super::orient_tolerant_intersection_pcurve;

#[test]
fn an_offset_pcurve_that_ends_at_the_start_vertex_is_reversed() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let pcurve = PcurveGeometry::Offset(
            cadmpeg_ir::geometry::pcurve::OffsetPcurve::try_new(
                2.5,
                Box::new(PcurveGeometry::Line(
                    cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                        Point2::new(1.0, 3.0),
                        Point2::new(2.0, -1.0),
                    )
                    .unwrap(),
                )),
            )
            .unwrap(),
        );
        let support = SurfaceId::mint("test:model:entity#nx:test:offset-orientation-support")
            .expect("identity grammar");
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface {
            id: support.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });
        let first = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &pcurve,
            2.0,
        )
        .unwrap();
        let second = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &pcurve,
            6.0,
        )
        .unwrap();
        let oriented = orient_tolerant_intersection_pcurve(
            geometry_ctx,
            &ir,
            &CurveId::mint("test:model:entity#nx:test:unused-orientation-curve")
                .expect("identity grammar"),
            (&support, &pcurve),
            [2.0, 6.0],
            [
                Point3::new(second.u, second.v, 0.0),
                Point3::new(first.u, first.v, 0.0),
            ],
            1.0e-12,
        )
        .expect("reversed lanes pair")
        .expect("offset endpoints select the reversed terminal branch");
        for parameter in [2.0, 3.0, 5.0, 6.0] {
            let expected = cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &pcurve,
                8.0 - parameter,
            )
            .unwrap();
            let actual = cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &oriented,
                parameter,
            )
            .unwrap();
            assert!((actual.u - expected.u).abs() < 1.0e-12);
            assert!((actual.v - expected.v).abs() < 1.0e-12);
        }
    });
}
