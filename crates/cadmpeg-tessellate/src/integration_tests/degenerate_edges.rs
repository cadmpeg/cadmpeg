// SPDX-License-Identifier: Apache-2.0
//! Faces bounded by an edge closed on one point.

use cadmpeg_ir::geometry::analytic::{CircleCurve, ConeSurface, DegenerateCurve};
use cadmpeg_ir::geometry::{PlacedCurve, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{FaceLoops, Sense};
use cadmpeg_ir::CadIr;

use super::face_records::{push_corners, push_face, push_loop, push_side, push_surface};
use super::{area, FACETED_AREA_RATIO};
use crate::{Options, Tessellator};

/// Half angle of the cone that `cone_to_apex` narrows along.
const APEX_HALF_ANGLE: f64 = std::f64::consts::FRAC_PI_4;

/// The form of the inner loop's edge of `cone_to_apex`.
#[derive(Clone, Copy, Debug)]
enum Apex {
    /// Closed on the apex, on a degenerate curve at the apex, with no range.
    Point,
    /// As `Point`, on the identity placement of the degenerate curve.
    Placed,
    /// As `Point`, with the base circle stating no range either.
    UnrangedBase,
    /// As `Point`, with the range `[0, 1]`.
    Ranged,
    /// As `Point`, on a degenerate curve away from the apex.
    Far,
    /// From the apex to the base vertex, on a degenerate curve at the apex,
    /// with no range.
    Open,
}

/// The cone of base radius 1 about `z` that narrows up `+z` at half angle
/// `APEX_HALF_ANGLE` from its base circle at `z = 0` to its apex. Its outer
/// loop is the base circle; its inner loop is one edge of form `apex`.
fn cone_to_apex(apex: Apex) -> (CadIr, FaceId) {
    let top = Point3::new(0.0, 0.0, 1.0 / APEX_HALF_ANGLE.tan());
    let corners = [Point3::new(1.0, 0.0, 0.0), top];
    let mut ir = CadIr::empty();
    let cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, -1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
        1.0,
        APEX_HALF_ANGLE,
    )
    .unwrap();
    push_surface(&mut ir, "cone", SolvedSurfaceGeometry::Cone(cone));
    push_corners(&mut ir, &corners);
    let point = |at: Point3| SolvedCurveGeometry::Degenerate(DegenerateCurve::try_new(at).unwrap());
    let apex_curve = match apex {
        Apex::Placed => SolvedCurveGeometry::Transformed(
            PlacedCurve::try_new(
                Box::new(point(top)),
                cadmpeg_ir::transform::Transform::identity(),
            )
            .unwrap(),
        ),
        Apex::Far => point(Point3::new(5.0, 5.0, 5.0)),
        _ => point(top),
    };
    let edges = [
        (
            SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .unwrap(),
            ),
            (!matches!(apex, Apex::UnrangedBase)).then_some([0.0, std::f64::consts::TAU]),
            [0, 0],
        ),
        (
            apex_curve,
            matches!(apex, Apex::Ranged).then_some([0.0, 1.0]),
            [1, usize::from(!matches!(apex, Apex::Open))],
        ),
    ];
    let mut loops = Vec::new();
    for (index, (geometry, range, ends)) in edges.into_iter().enumerate() {
        let key = index.to_string();
        let coedge = push_side(&mut ir, &key, &key, geometry, range, ends, Sense::Forward);
        loops.push(push_loop(&mut ir, "cone", &key, vec![coedge]));
    }
    let apex_loop = loops.pop().unwrap();
    let loops = FaceLoops::classified(loops.pop().unwrap(), vec![apex_loop]);
    let face = push_face(&mut ir, "cone", "cone", Sense::Forward, loops);
    (ir, face)
}

/// The samples of edge `index` of `ir`.
fn edge_samples(ir: &cadmpeg_ir::CadIr, index: usize) -> crate::boundary::Sampled {
    let model = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let options = Options::default();
    crate::boundary::samples(
        &model,
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        options.chord,
        options.angle,
        &ir.geometry.edges[index],
    )
}

/// An apex edge, closed on the apex on a degenerate curve at the apex with
/// no range, directly or through a placement, is one boundary point: the
/// face meshes the cone's lateral area `π r s`, with slant height
/// `s = r / sin α`. A closed base circle with no range keeps its whole
/// circle.
#[test]
fn a_cone_whose_apex_edge_is_one_point_meshes_its_lateral_area() {
    let expected = std::f64::consts::PI / APEX_HALF_ANGLE.sin();
    for apex in [Apex::Point, Apex::Placed, Apex::UnrangedBase] {
        let (ir, face) = cone_to_apex(apex);
        let samples = edge_samples(&ir, 1).unwrap();
        assert!(samples.degenerate, "{apex:?}");
        let base = edge_samples(&ir, 0).unwrap();
        assert!(!base.degenerate && base.params.len() > 2, "{apex:?}");
        let mesh = Tessellator::new(&ir, Options::default())
            .face(&face)
            .unwrap();
        let found = area(&mesh);
        assert!(
            (found - expected).abs() <= FACETED_AREA_RATIO * expected,
            "{apex:?}: area {found}, expected {expected}"
        );
    }
}

/// A degenerate edge that states a range samples its curve; one between two
/// vertices, or on a point away from its vertex, has no samples with no
/// range.
#[test]
fn a_ranged_open_or_distant_point_edge_is_no_boundary_point() {
    let (ir, _) = cone_to_apex(Apex::Ranged);
    assert!(!edge_samples(&ir, 1).unwrap().degenerate);
    for apex in [Apex::Open, Apex::Far] {
        let (ir, face) = cone_to_apex(apex);
        let refusal = Tessellator::new(&ir, Options::default())
            .face(&face)
            .unwrap_err();
        assert!(
            refusal.to_string().contains("has no parameter range"),
            "{apex:?}: {refusal}"
        );
    }
}

/// A sphere of radius 1 whose only loop is one edge closed on its north pole
/// on a degenerate curve at the pole with no range: that loop bounds no area,
/// as a vertex loop does, and the face meshes the whole sphere, `4π`.
#[test]
fn a_face_whose_only_loop_is_one_point_meshes_its_whole_surface() {
    use cadmpeg_ir::geometry::analytic::{DegenerateCurve, SphereSurface};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::topology::{
        Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
        Sense, Vertex,
    };

    let pole = Point3::new(0.0, 0.0, 1.0);
    let mut ir = cadmpeg_ir::CadIr::empty();
    let surface = SurfaceId::mint("test:model:surface#sphere").unwrap();
    let face = FaceId::mint("test:model:face#sphere").unwrap();
    let loop_id = LoopId::mint("test:model:loop#pole").unwrap();
    let vertex = VertexId::mint("test:model:vertex#pole").unwrap();
    let point = PointId::mint("test:model:point#pole").unwrap();
    let curve = CurveId::mint("test:model:curve#pole").unwrap();
    let edge = EdgeId::mint("test:model:edge#pole").unwrap();
    let coedge = CoedgeId::mint("test:model:coedge#pole").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        )),
    });
    ir.geometry.points.push(Point::new(
        point.clone(),
        cadmpeg_ir::units::FinitePoint3::new(pole).unwrap(),
        None,
    ));
    ir.geometry.vertices.push(Vertex {
        id: vertex.clone(),
        point,
        tolerance: None,
    });
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        source_object: None,
        parameter_range: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
            DegenerateCurve::try_new(pole).unwrap(),
        )),
    });
    ir.geometry.edges.push(Edge {
        id: edge.clone(),
        carrier: EdgeCarrier::new(Some(curve), None).unwrap(),
        ends: Some(EdgeEnds::new(vertex.clone(), vertex)),
        tolerance: None,
    });
    ir.geometry.coedges.push(Coedge {
        id: coedge.clone(),
        owner_loop: loop_id.clone(),
        edge,
        radial_next: coedge.clone(),
        sense: Sense::Forward,
        pcurves: Vec::new(),
        use_curve: None,
    });
    ir.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face: face.clone(),
        boundary: LoopBoundary::Ring(LoopRing::new(vec![coedge], Vec::new()).unwrap()),
    });
    ir.geometry.faces.push(Face {
        id: face.clone(),
        shell: ShellId::mint("test:model:shell#sphere").unwrap(),
        surface,
        sense: Sense::Forward,
        loops: FaceLoops::classified(loop_id, Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    let mesh = Tessellator::new(&ir, Options::default())
        .face(&face)
        .unwrap();
    let expected = 4.0 * std::f64::consts::PI;
    let found = area(&mesh);
    assert!(
        (found - expected).abs() <= FACETED_AREA_RATIO * expected,
        "area {found}, expected {expected}"
    );
}
