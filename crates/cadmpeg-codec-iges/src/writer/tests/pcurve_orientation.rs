// SPDX-License-Identifier: Apache-2.0
//! Pcurve ends mapped through their face support before orientation.

use super::super::records::TopologyIndex;
use super::super::{validate_brep_pcurve_uses, PcurveOrientationContext, UseDirection};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{PcurveUse, Sense};
use cadmpeg_ir::CadIr;

#[test]
fn a_pcurve_end_whose_support_point_overflows_is_refused_as_non_finite() {
    test_ctx!(ctx);
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(f64::MAX, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let id = PcurveId::mint("test:iges:pcurve#overflow").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(f64::MAX, 0.0))
                .expect("valid LinePcurve fixture"),
        ),
        metadata: PcurveMetadata::general(
            None,
            Some(cadmpeg_ir::scalar::FiniteVector::new([-1.0, 1.0]).expect("finite range")),
            None,
        ),
    });
    let index = TopologyIndex::new(&ir);
    let context = PcurveOrientationContext {
        ctx: &ctx,
        index: &index,
        surface: &surface,
        natural_start: Point3::new(0.0, 0.0, 0.0),
        natural_end: Point3::new(1.0, 0.0, 0.0),
        direction: UseDirection::traversed(Sense::Forward),
        tolerance: 1.0e-6,
        owner: "edge test",
        coedge: None,
    };
    let error = context
        .map(&[PcurveUse::new(id)])
        .expect_err("the end has no finite point");
    assert_eq!(
        error.to_string(),
        cadmpeg_core::CodecError::malformed(
            "IGES point edge test pcurve test:iges:pcurve#overflow end has non-finite coordinates"
        )
        .to_string()
    );
}

fn line_pcurve_end_error(surface: &SurfaceGeometry, line: LinePcurve) -> String {
    test_ctx!(ctx);
    let id = PcurveId::mint("test:iges:pcurve#overflow").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry: PcurveGeometry::Line(line),
        metadata: PcurveMetadata::general(
            None,
            Some(cadmpeg_ir::scalar::FiniteVector::new([-1.0, 1.0]).expect("finite range")),
            None,
        ),
    });
    let index = TopologyIndex::new(&ir);
    let context = PcurveOrientationContext {
        ctx: &ctx,
        index: &index,
        surface,
        natural_start: Point3::new(0.0, 0.0, 0.0),
        natural_end: Point3::new(1.0, 0.0, 0.0),
        direction: UseDirection::traversed(Sense::Forward),
        tolerance: 1.0e-6,
        owner: "edge test",
        coedge: None,
    };
    context
        .map(&[PcurveUse::new(id)])
        .expect_err("the end has no finite point")
        .to_string()
}

fn origin_plane() -> SolvedSurfaceGeometry {
    cadmpeg_test_support::model::xy_plane()
}

#[test]
fn a_pcurve_end_whose_placed_support_point_overflows_is_refused_as_non_finite() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedSurface::try_new(
            Box::new(origin_plane()),
            cadmpeg_ir::transform::Transform::affine([
                [1.0, 0.0, 0.0, f64::MAX],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ])
            .expect("affine transform"),
        )
        .expect("valid PlacedSurface fixture"),
    ));
    let line = LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(f64::MAX, 0.0))
        .expect("valid LinePcurve fixture");
    assert_eq!(
        line_pcurve_end_error(&surface, line),
        cadmpeg_core::CodecError::malformed(
            "IGES point edge test pcurve test:iges:pcurve#overflow end has non-finite coordinates"
        )
        .to_string()
    );
}

#[test]
fn a_pcurve_end_whose_line_point_overflows_is_refused_as_non_finite() {
    let line = LinePcurve::try_new(Point2::new(f64::MAX, 0.0), Point2::new(f64::MAX, 0.0))
        .expect("valid LinePcurve fixture");
    assert_eq!(
        line_pcurve_end_error(&SurfaceGeometry::Solved(origin_plane()), line),
        cadmpeg_core::CodecError::malformed(
            "IGES point edge test pcurve test:iges:pcurve#overflow end has non-finite coordinates"
        )
        .to_string()
    );
}

#[test]
fn a_pcurve_on_an_extrusion_whose_directrix_acceleration_overflows_maps_to_finite_points() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, PlacedCurve, ProceduralSurface, SolvedCurveGeometry,
    };
    test_ctx!(ctx);
    let directrix =
        cadmpeg_ir::ids::CurveId::mint("test:iges:curve#directrix").expect("identity grammar");
    let construction = cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:iges:procedural#extrusion")
        .expect("identity grammar");
    let id = PcurveId::mint("test:iges:pcurve#extrusion").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve::new(
        directrix.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
            PlacedCurve::try_new(
                Box::new(SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                        Point3::new(-2.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        2.0,
                    )
                    .expect("valid CircleCurve fixture"),
                )),
                cadmpeg_ir::transform::Transform::affine([
                    [f64::MAX, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ])
                .expect("affine transform"),
            )
            .expect("valid PlacedCurve fixture"),
        )),
    ));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Extrusion(
            ExtrusionSurfaceConstruction::try_new(
                directrix,
                None,
                Vector3::new(0.0, 0.0, 1.0),
                None,
                None,
            )
            .expect("valid extrusion fixture"),
        ),
        None,
    ));
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 1.0), Point2::new(0.0, 1.0))
                .expect("valid LinePcurve fixture"),
        ),
        metadata: PcurveMetadata::general(
            None,
            Some(cadmpeg_ir::scalar::FiniteVector::new([-1.0, 1.0]).expect("finite range")),
            None,
        ),
    });
    let surface = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    let index = TopologyIndex::new(&ir);
    let context = PcurveOrientationContext {
        ctx: &ctx,
        index: &index,
        surface: &surface,
        natural_start: Point3::new(0.0, 0.0, 0.0),
        natural_end: Point3::new(0.0, 0.0, 2.0),
        direction: UseDirection::traversed(Sense::Forward),
        tolerance: 1.0e-6,
        owner: "edge test",
        coedge: None,
    };
    assert_eq!(
        context
            .map(&[PcurveUse::new(id)])
            .map_err(|error| error.to_string()),
        Ok(vec![[
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 2.0)
        ]])
    );
}

#[test]
fn closed_edge_two_pcurve_chain_resolves_reversed_direction() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId, PointId, VertexId};
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, EdgeEnds, Point, Vertex};

    test_ctx!(ctx);
    let surface = SurfaceGeometry::Solved(origin_plane());
    let mut ir = CadIr::empty();
    let pt_id = PointId::mint("test:iges:point#seam").expect("identity grammar");
    let v_id = VertexId::mint("test:iges:vertex#seam").expect("identity grammar");
    let c_id = CurveId::mint("test:iges:curve#circle").expect("identity grammar");
    let e_id = EdgeId::mint("test:iges:edge#circle").expect("identity grammar");
    let l_id = LoopId::mint("test:iges:loop#l").expect("identity grammar");
    let co_id = CoedgeId::mint("test:iges:coedge#c").expect("identity grammar");
    let p1_id = PcurveId::mint("test:iges:pcurve#half1").expect("identity grammar");
    let p2_id = PcurveId::mint("test:iges:pcurve#half2").expect("identity grammar");
    let still = PcurveId::mint("test:iges:pcurve#still").expect("identity grammar");

    ir.geometry.points.push(Point::new(
        pt_id.clone(),
        FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).unwrap(),
        None,
    ));
    ir.geometry.vertices.push(Vertex::new(v_id.clone(), pt_id));
    ir.geometry.curves.push(Curve::new(
        c_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        )),
    ));
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v_id.clone(), v_id)),
        ..Edge::new(
            e_id.clone(),
            EdgeCarrier::new(Some(c_id), Some([0.0, std::f64::consts::TAU])).unwrap(),
        )
    });
    let coedge = Coedge::new(co_id.clone(), l_id, e_id, co_id, Sense::Forward);
    ir.geometry.coedges.push(coedge);
    // Two-pcurve chain tracing the circle clockwise (opposite CCW edge):
    // half1: (1,0) -> (0,-1) -> (-1,0), half2: (-1,0) -> (0,1) -> (1,0).
    let half_circle = |x_axis: Point2, y_axis: Point2| {
        PcurveGeometry::Circle(
            cadmpeg_ir::geometry::pcurve::CirclePcurve::try_new(
                Point2::new(0.0, 0.0),
                x_axis,
                y_axis,
                1.0,
            )
            .unwrap(),
        )
    };
    // `still` keeps the start point, so it says nothing about the direction.
    let half = std::f64::consts::PI;
    for (id, x_axis, y_axis, end) in [
        (
            still.clone(),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, -1.0),
            0.0,
        ),
        (
            p1_id.clone(),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, -1.0),
            half,
        ),
        (
            p2_id.clone(),
            Point2::new(-1.0, 0.0),
            Point2::new(0.0, 1.0),
            half,
        ),
    ] {
        ir.geometry.pcurves.push(Pcurve {
            id,
            geometry: half_circle(x_axis, y_axis),
            metadata: PcurveMetadata::general(
                None,
                Some(cadmpeg_ir::scalar::FiniteVector::new([0.0, end]).unwrap()),
                None,
            ),
        });
    }
    let index = TopologyIndex::new(&ir);
    let context = PcurveOrientationContext {
        ctx: &ctx,
        index: &index,
        surface: &surface,
        natural_start: Point3::new(1.0, 0.0, 0.0),
        natural_end: Point3::new(1.0, 0.0, 0.0),
        direction: UseDirection::traversed(Sense::Forward),
        tolerance: 1.0e-6,
        owner: "closed edge test",
        coedge: index.records.coedges("test:iges:coedge#c"),
    };
    let chain = [still, p1_id, p2_id].map(PcurveUse::new);
    for uses in [&chain[1..], &chain[..]] {
        let checked = context
            .orientation_checked(uses)
            .expect("closed chain resolves");
        assert_eq!(checked, (Sense::Reversed, false));
    }
}

#[test]
fn undecided_closed_pcurve_chain_charges_direction_assumed_loss() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId, PointId, VertexId};
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, EdgeEnds, Point, Vertex};

    test_ctx!(ctx);
    let surface = SurfaceGeometry::Solved(origin_plane());
    let mut ir = CadIr::empty();
    let pt_id = PointId::mint("test:iges:point#seam").expect("identity grammar");
    let v_id = VertexId::mint("test:iges:vertex#seam").expect("identity grammar");
    let c_id = CurveId::mint("test:iges:curve#circle").expect("identity grammar");
    let e_id = EdgeId::mint("test:iges:edge#circle").expect("identity grammar");
    let l_id = LoopId::mint("test:iges:loop#l").expect("identity grammar");
    let co_id = CoedgeId::mint("test:iges:coedge#c").expect("identity grammar");

    ir.geometry.points.push(Point::new(
        pt_id.clone(),
        FinitePoint3::new(Point3::new(-1.0, 0.0, 0.0)).unwrap(),
        None,
    ));
    ir.geometry.vertices.push(Vertex::new(v_id.clone(), pt_id));
    ir.geometry.curves.push(Curve::new(
        c_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        )),
    ));
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v_id.clone(), v_id)),
        ..Edge::new(
            e_id.clone(),
            EdgeCarrier::new(
                Some(c_id),
                Some([-std::f64::consts::PI, std::f64::consts::PI]),
            )
            .unwrap(),
        )
    });
    ir.geometry.coedges.push(Coedge::new(
        co_id.clone(),
        l_id,
        e_id,
        co_id,
        Sense::Forward,
    ));
    // The chain runs along the axis of symmetry of the circle and back, so each of its points is
    // equally far from both directions of the edge.
    let uses = [("out", [-1.0, 0.0]), ("back", [0.0, -1.0])].map(|(name, [from, to])| {
        let id = PcurveId::mint(format!("test:iges:pcurve#{name}")).expect("identity grammar");
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(from, 0.0), Point2::new(to - from, 0.0)).unwrap(),
            ),
            metadata: PcurveMetadata::general(
                None,
                Some(cadmpeg_ir::scalar::FiniteVector::new([0.0, 1.0]).unwrap()),
                None,
            ),
        });
        PcurveUse::new(id)
    });
    let index = TopologyIndex::new(&ir);
    let context = PcurveOrientationContext {
        ctx: &ctx,
        index: &index,
        surface: &surface,
        natural_start: Point3::new(-1.0, 0.0, 0.0),
        natural_end: Point3::new(-1.0, 0.0, 0.0),
        direction: UseDirection::traversed(Sense::Forward),
        tolerance: 1.0e-6,
        owner: "coedge test:iges:coedge#c",
        coedge: index.records.coedges("test:iges:coedge#c"),
    };
    let mut losses = Vec::new();
    validate_brep_pcurve_uses(&context, &uses, &mut losses)
        .expect("undecided closed chain assumes traversal");
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code,
        crate::loss::IgesLossCode::WriterPcurveDirectionAssumed.kind()
    );
}
