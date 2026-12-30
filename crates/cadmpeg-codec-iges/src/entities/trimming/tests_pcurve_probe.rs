// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, EdgeId, SurfaceId, VertexId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{Edge, Sense};
use cadmpeg_ir::CadIr;

#[test]
fn nearly_closed_open_edge_probes_the_interior_before_trusting_nearer_endpoints() {
    use std::f64::consts::TAU;

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut ir = CadIr::empty();
    let surface_id = SurfaceId::mint("test:model:surface#plane").expect("identity grammar");
    let (normal, u_axis) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                u_axis,
            )
            .unwrap(),
        )),
    ));
    let radius = 5.0_f64;
    let curve_id = CurveId::mint("test:model:curve#circle").expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                u_axis,
                radius,
            )
            .unwrap(),
        )),
    ));
    let edge_range = [0.0, TAU - 1.0e-6 / radius];
    let v_start = VertexId::mint("test:model:vertex#start").expect("identity grammar");
    let v_end = VertexId::mint("test:model:vertex#end").expect("identity grammar");
    let edge = Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(v_start, v_end)),
        ..Edge::new(
            EdgeId::mint("test:model:edge#open").expect("identity grammar"),
            cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), Some(edge_range)).unwrap(),
        )
    };
    let start = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(radius, 0.0, 0.0)).unwrap();
    let end = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(
        radius * edge_range[1].cos(),
        radius * edge_range[1].sin(),
        0.0,
    ))
    .unwrap();
    let pcurve = PcurveGeometry::Circle(
        cadmpeg_ir::geometry::pcurve::CirclePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            radius,
        )
        .unwrap(),
    );
    let pcurve_range = [-0.9e-6 / radius, TAU + 0.1e-6 / radius];
    let index = cadmpeg_ir::index::ModelIndex::build(&ir);
    let (_, _, _, direction) = super::select_boundary_edge_from_resolved(
        vec![(&edge, start, end)],
        &index,
        super::BoundaryMatch {
            surface_id: &surface_id,
            pcurves: &[(pcurve, pcurve_range)],
            sense: Sense::Reversed,
            tolerance: 1.0e-7,
            pcurve_tolerance: 1.0e-5,
            parameter_curves_authoritative: true,
            reversal: super::PairedSegmentReversal::None,
        },
        &ctx,
    )
    .expect("interior probe selects forward direction over nearer reversed endpoints");
    assert_eq!(direction, super::PcurveDirection::ModelCurve);
}
