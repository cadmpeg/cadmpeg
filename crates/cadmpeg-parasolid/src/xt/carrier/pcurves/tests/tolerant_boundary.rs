// SPDX-License-Identifier: Apache-2.0
//! Tests for TolerantIntersection NURBS boundary completion without a solved 3D carrier.

use super::super::super::geometry_work::GeometryWorkBudget;
use super::super::super::support_uv::CompletionLedger;
use super::super::{
    complete_exact_boundary_intersection_pcurves_with_budget, exact_boundary_pcurve_with_index,
    WorkBudget,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::intersection_curves::TolerantIntersectionConstruction;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{EdgeId, PointId, ProceduralCurveId, SurfaceId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{
    FinitePoint3, IncreasingParameterInterval, NonNegativeReal, ParameterInterval, PositiveLength,
};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

fn planar_nurbs(rows: Vec<Vec<Point3>>) -> NurbsSurface {
    let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    NurbsSurface::from_lanes(axis(), axis(), NurbsSurfaceLanes::new(rows, None), false).unwrap()
}

fn tolerant_fixture(
    tag: &str,
    surfaces: [NurbsSurface; 2],
    endpoints: [Point3; 2],
    stated_range: Option<[f64; 2]>,
) -> (CadIr, EdgeId, cadmpeg_ir::ids::CurveId, SurfaceId) {
    let mut ir = CadIr::empty();
    let [p0, p1] = endpoints;
    let pt0 = PointId::mint(format!("{tag}:point#0")).unwrap();
    let pt1 = PointId::mint(format!("{tag}:point#1")).unwrap();
    let v0 = VertexId::mint(format!("{tag}:vertex#0")).unwrap();
    let v1 = VertexId::mint(format!("{tag}:vertex#1")).unwrap();
    ir.geometry.points.extend([
        Point::new(pt0.clone(), FinitePoint3::new(p0).unwrap(), None),
        Point::new(pt1.clone(), FinitePoint3::new(p1).unwrap(), None),
    ]);
    ir.geometry
        .vertices
        .extend([Vertex::new(v0.clone(), pt0), Vertex::new(v1.clone(), pt1)]);
    let s0_id = SurfaceId::mint(format!("{tag}:surface#0")).unwrap();
    let s1_id = SurfaceId::mint(format!("{tag}:surface#1")).unwrap();
    let [s0, s1] = surfaces;
    ir.geometry.surfaces.extend([
        Surface::new(
            s0_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(s0)),
        ),
        Surface::new(
            s1_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(s1)),
        ),
    ]);
    let construction_id = ProceduralCurveId::mint(format!("{tag}:construction#0")).unwrap();
    let curve_id = cadmpeg_ir::ids::CurveId::mint(format!("{tag}:curve#0")).unwrap();
    let construction =
        TolerantIntersectionConstruction::try_new([s0_id.clone(), s1_id], endpoints, 1.0e-5)
            .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction_id.clone(),
        ProceduralCurveDefinition::TolerantIntersection {
            construction,
            parameterization: None,
            cache: None,
        },
    ));
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Procedural {
            construction: construction_id,
            cache: None,
        },
    ));
    let edge_id = EdgeId::mint(format!("{tag}:edge#0")).unwrap();
    let mut edge = Edge {
        ends: Some(EdgeEnds::new(v0, v1)),
        tolerance: PositiveLength::new(1.0e-5),
        ..Edge::new(
            edge_id.clone(),
            EdgeCarrier::new(Some(curve_id.clone()), None).unwrap(),
        )
    };
    if let Some(range) = stated_range {
        edge.set_param_range(Some(ParameterInterval::from(
            IncreasingParameterInterval::new(range).unwrap(),
        )));
    }
    ir.geometry.edges.push(edge);
    (ir, edge_id, curve_id, s0_id)
}

fn param_range_exactness(annotations: &AnnotationBuilder, edge_id: &EdgeId) -> Option<Exactness> {
    annotations
        .annotations()
        .exactness()
        .get(&cadmpeg_ir::annotations::AnnotationKey::from(edge_id))
        .and_then(|note| note.fields().get("param_range"))
        .copied()
}

#[test]
fn tolerant_intersection_without_solved_carrier_completes_from_nurbs_boundary() {
    let p0 = Point3::new(0.0, 0.0, 0.0);
    let p1 = Point3::new(0.0, 10.0, 0.0);
    let s0 = planar_nurbs(vec![
        vec![p0, p1],
        vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 10.0, 0.0)],
    ]);
    let s1 = planar_nurbs(vec![
        vec![p0, p1],
        vec![Point3::new(0.0, 0.0, 10.0), Point3::new(0.0, 10.0, 10.0)],
    ]);
    let (mut ir, edge_id, _, _) = tolerant_fixture("test:tolerant", [s0, s1], [p0, p1], None);

    crate::test_support::with_decode_context(|ctx| {
        let mut annotations = AnnotationBuilder::new();
        let ledger = CompletionLedger::default();
        let transfers = WorkBudget::new(1024);
        let geometry = GeometryWorkBudget::from_context(ctx, 1 << 20);
        complete_exact_boundary_intersection_pcurves_with_budget(
            &mut ir,
            &mut annotations,
            (0, &ledger),
            &transfers,
            &geometry,
        )
        .unwrap();

        let ProceduralCurveDefinition::TolerantIntersection {
            parameterization: Some(parameterization),
            ..
        } = ir.geometry.procedural_curves[0].definition()
        else {
            panic!("expected tolerant intersection parameterization without a solved 3D carrier");
        };
        assert_eq!(
            parameterization.parameter_range(),
            IncreasingParameterInterval::new([0.0, 1.0]).unwrap()
        );
        assert_eq!(
            ir.geometry.edges[0]
                .param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            Some([0.0, 1.0])
        );
        assert_eq!(
            param_range_exactness(&annotations, &edge_id),
            Some(Exactness::Inferred)
        );
    });
}

#[test]
fn tolerant_intersection_rejects_interior_segment_between_boundaries() {
    let p0 = Point3::new(5.0, 0.0, 0.0);
    let p1 = Point3::new(5.0, 10.0, 0.0);
    let s0 = planar_nurbs(vec![
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 10.0, 0.0)],
        vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 10.0, 0.0)],
    ]);
    let s1 = planar_nurbs(vec![
        vec![p0, p1],
        vec![Point3::new(5.0, 0.0, 10.0), Point3::new(5.0, 10.0, 10.0)],
    ]);
    let (ir, _, curve_id, s0_id) = tolerant_fixture("test:tolerant-int", [s0, s1], [p0, p1], None);

    crate::test_support::with_decode_context(|ctx| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let geometry = GeometryWorkBudget::from_context(ctx, 1 << 20);
        let candidate = exact_boundary_pcurve_with_index(
            &index,
            &curve_id,
            &s0_id,
            [p0, p1],
            [0.0, 1.0],
            NonNegativeReal::new(1.0e-5).unwrap(),
            true,
            &geometry,
        )
        .unwrap();
        assert!(candidate.is_none());
    });
}

#[test]
fn tolerant_intersection_rejects_periodic_seam_with_two_matching_boundaries() {
    let p0 = Point3::new(0.0, 0.0, 0.0);
    let p1 = Point3::new(0.0, 10.0, 0.0);
    let seam = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 0.5, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![p0, p1],
                vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 10.0, 0.0)],
                vec![p0, p1],
            ],
            None,
        ),
        false,
    )
    .unwrap();
    let s1 = planar_nurbs(vec![
        vec![p0, p1],
        vec![Point3::new(0.0, 0.0, 10.0), Point3::new(0.0, 10.0, 10.0)],
    ]);
    let (ir, _, curve_id, seam_id) =
        tolerant_fixture("test:tolerant-seam", [seam, s1], [p0, p1], None);

    crate::test_support::with_decode_context(|ctx| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let geometry = GeometryWorkBudget::from_context(ctx, 1 << 20);
        let result = exact_boundary_pcurve_with_index(
            &index,
            &curve_id,
            &seam_id,
            [p0, p1],
            [0.0, 1.0],
            NonNegativeReal::new(1.0e-5).unwrap(),
            true,
            &geometry,
        )
        .unwrap();
        assert!(
            result.is_none(),
            "seam matching both u=0 and u=1 must be rejected as non-unique"
        );
        // Exhausting the budget before checking the second boundary must also return None.
        let full = GeometryWorkBudget::from_context(ctx, 1 << 20);
        let _ = exact_boundary_pcurve_with_index(
            &index,
            &curve_id,
            &seam_id,
            [p0, p1],
            [0.0, 1.0],
            NonNegativeReal::new(1.0e-5).unwrap(),
            true,
            &full,
        )
        .unwrap();
        let spent = full.consumed();
        for cap in 0..spent {
            let short = GeometryWorkBudget::from_context(ctx, cap);
            let partial = exact_boundary_pcurve_with_index(
                &index,
                &curve_id,
                &seam_id,
                [p0, p1],
                [0.0, 1.0],
                NonNegativeReal::new(1.0e-5).unwrap(),
                true,
                &short,
            )
            .unwrap();
            assert!(
                partial.is_none(),
                "cap {cap}/{spent} must not accept an unchecked seam boundary"
            );
        }
    });
}

#[test]
fn tolerant_intersection_preserves_stated_edge_param_range() {
    let p0 = Point3::new(0.0, 0.0, 0.0);
    let p1 = Point3::new(0.0, 10.0, 0.0);
    let s0 = planar_nurbs(vec![
        vec![p0, p1],
        vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 10.0, 0.0)],
    ]);
    let s1 = planar_nurbs(vec![
        vec![p0, p1],
        vec![Point3::new(0.0, 0.0, 10.0), Point3::new(0.0, 10.0, 10.0)],
    ]);
    let (mut ir, edge_id, _, _) =
        tolerant_fixture("test:tolerant-stated", [s0, s1], [p0, p1], Some([2.0, 5.0]));

    crate::test_support::with_decode_context(|ctx| {
        let mut annotations = AnnotationBuilder::new();
        let ledger = CompletionLedger::default();
        let transfers = WorkBudget::new(1024);
        let geometry = GeometryWorkBudget::from_context(ctx, 1 << 20);
        complete_exact_boundary_intersection_pcurves_with_budget(
            &mut ir,
            &mut annotations,
            (0, &ledger),
            &transfers,
            &geometry,
        )
        .unwrap();

        let ProceduralCurveDefinition::TolerantIntersection {
            parameterization: Some(parameterization),
            ..
        } = ir.geometry.procedural_curves[0].definition()
        else {
            panic!("expected tolerant intersection parameterization");
        };
        assert_eq!(
            parameterization.parameter_range(),
            IncreasingParameterInterval::new([2.0, 5.0]).unwrap()
        );
        assert_eq!(
            ir.geometry.edges[0]
                .param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            Some([2.0, 5.0])
        );
        assert_eq!(param_range_exactness(&annotations, &edge_id), None);
    });
}
