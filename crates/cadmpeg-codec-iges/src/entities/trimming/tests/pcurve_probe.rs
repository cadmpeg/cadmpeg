// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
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
    let (_, _, _, direction) = super::super::select_boundary_edge_from_resolved(
        vec![(&edge, start, end)],
        &index,
        super::super::BoundaryMatch {
            surface_id: &surface_id,
            pcurves: &[(pcurve, pcurve_range)],
            sense: Sense::Reversed,
            tolerance: 1.0e-7,
            pcurve_tolerance: 1.0e-5,
            parameter_curves_authoritative: true,
            reversal: super::super::PairedSegmentReversal::None,
        },
        &ctx,
    )
    .expect("interior probe selects forward direction over nearer reversed endpoints");
    assert_eq!(direction, super::super::PcurveDirection::ModelCurve);
}

#[test]
fn unequal_speed_nearly_closed_open_edge_trusts_endpoint_misses_over_unmatched_probe() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut ir = CadIr::empty();
    let surface_id = SurfaceId::mint("test:model:surface#plane").expect("identity grammar");
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    let corners = [
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 10.0],
        [0.0, 10.0],
        [0.0, 0.001],
    ];
    let curve_id = CurveId::mint("test:model:curve#loop").expect("identity grammar");
    // Unequal segment parameter spans (0.001 vs 1.499) place the 1/64
    // forward probe far past the first corner while the 1/64 backward probe
    // stays near the start, mimicking joined composite curves.
    let model_curve = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 0.001, 1.5, 1.501, 3.0, 3.0],
        corners
            .iter()
            .map(|&[x, y]| Point3::new(x, y, 0.0))
            .collect(),
        None,
        false,
    )
    .unwrap();
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(model_curve)),
    ));
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
            corners.iter().map(|&[u, v]| Point2::new(u, v)).collect(),
            None,
            false,
        )
        .unwrap(),
    };
    let edge_range = [0.0, 3.0];
    let edge = Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            VertexId::mint("test:model:vertex#start").expect("identity grammar"),
            VertexId::mint("test:model:vertex#end").expect("identity grammar"),
        )),
        ..Edge::new(
            EdgeId::mint("test:model:edge#loop").expect("identity grammar"),
            cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), Some(edge_range)).unwrap(),
        )
    };
    let start = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap();
    let end = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.001, 0.0)).unwrap();
    let index = cadmpeg_ir::index::ModelIndex::build(&ir);
    let (_, _, _, direction) = super::super::select_boundary_edge_from_resolved(
        vec![(&edge, start, end)],
        &index,
        super::super::BoundaryMatch {
            surface_id: &surface_id,
            pcurves: &[(pcurve, [0.0, 4.0])],
            sense: Sense::Forward,
            tolerance: 1.0e-4,
            pcurve_tolerance: 2.0e-3,
            parameter_curves_authoritative: true,
            reversal: super::super::PairedSegmentReversal::None,
        },
        &ctx,
    )
    .expect("endpoint misses decide forward when unequal-speed probe lands on neither end");
    assert_eq!(direction, super::super::PcurveDirection::Traversal);
}
