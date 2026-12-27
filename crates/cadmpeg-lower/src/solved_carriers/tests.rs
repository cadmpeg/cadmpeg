// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::test_support::service_decode_context;

use super::solved;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::surface_point_solved;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::EdgeCarrier;

/// A straight side of a swept face is a line without a parameter range.
#[test]
fn a_swept_spline_whose_edges_state_no_range_has_an_exact_solved_form() {
    let mut ir = unit_cube().expect("the example cube builds");
    let directrix = CurveId::mint("test:model:curve#directrix").expect("a curve id");
    let construction =
        ProceduralSurfaceId::mint("test:model:construction#sweep").expect("a construction id");
    let from = Point3::new(0.0, 0.0, 0.0);
    let to = Point3::new(1.0, 0.0, 0.0);
    let spline = NurbsCurve::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0], vec![from, to], None, false)
        .expect("a spline");
    let geometry = &mut ir.geometry;
    geometry.curves.push(Curve::new(
        directrix.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spline)),
    ));
    let swept = LinearSweepSurfaceConstruction::try_new(directrix, Vector3::new(0.0, 0.0, 2.0))
        .expect("a sweep");
    geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::LinearSweep(swept),
        None,
    ));
    geometry.surfaces[0].geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    for edge in &mut geometry.edges {
        edge.carrier = EdgeCarrier::new(edge.curve().cloned(), None).expect("a line");
    }
    let ctx = service_decode_context();
    let written = solved(&ctx, &ir);
    let surface = &written.geometry.surfaces[0].geometry;
    assert!(surface.procedural_construction().is_some());
    let form = surface.solved().expect("the sweep has a solved form");
    let at = surface_point_solved(EvaluationAdmission::Standard, form, 0.25, 0.125)
        .expect("a point")
        .get();
    assert!(
        at.distance(Point3::new(0.25, 0.0, 0.25)) < 1.0e-12,
        "{at:?}"
    );
}
