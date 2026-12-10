// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the departure a completed intersection pcurve states.

use super::super::super::geometry_work::GeometryWorkBudget;
use super::super::completed_pcurve_departure;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

/// The distance of the pcurve below from the line: its image on the floor
/// runs parallel to the line at this distance.
const OFFSET: f64 = 0.03;
const EPS_DISTANCE: f64 = 1.0e-9;

#[test]
fn a_completed_pcurve_states_its_distance_from_its_edge_curve() {
    crate::test_support::with_decode_context(|ctx| {
        let surface = SurfaceId::mint("test:model:entity#synthetic:floor").unwrap();
        let curve = CurveId::mint("test:model:entity#synthetic:line").unwrap();
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });
        ir.geometry.curves.push(Curve {
            id: curve.clone(),
            parameter_range: None,
            source_object: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                    .unwrap(),
            )),
        });
        let pcurve = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::new(
                1,
                vec![0.0, 0.0, 10.0, 10.0],
                PcurveNurbsPoles::Polynomial {
                    points: vec![Point2::new(0.0, OFFSET), Point2::new(10.0, OFFSET)],
                },
                false,
            )
            .unwrap(),
        };
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = GeometryWorkBudget::from_context(ctx, 100_000);
        let departure =
            completed_pcurve_departure(&index, &curve, &surface, &pcurve, [0.0, 10.0], &budget)
                .unwrap()
                .unwrap();
        assert!((departure - OFFSET).abs() <= EPS_DISTANCE, "{departure}");
    });
}
