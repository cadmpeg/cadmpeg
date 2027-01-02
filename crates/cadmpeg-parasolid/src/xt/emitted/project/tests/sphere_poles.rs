// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the edge without a curve in a sphere face of three circles.

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
    Sense, Vertex,
};

use super::DerivedPassPolicy;
use crate::xt::emitted::project::seams::{synthesize_sphere_seams, SeamStep, SphereSeamInputs};
use crate::xt::emitted::project::{BrepArenas, ProjectedBrep};
use crate::xt::identity::XtScopeRole;

/// A face of the sphere of radius 2 about the origin with a ring of three
/// circles and the edge #3 without a curve, which runs from the last of
/// `corners` to the first.
fn three_circles_and_one_bare_edge(corners: [Point3; 4]) -> ProjectedBrep {
    bare_edge_ring("pole", corners)
}

/// The same face with its records in `scope`.
fn bare_edge_ring(scope: &str, corners: [Point3; 4]) -> ProjectedBrep {
    let up = Vector3::new(0.0, 0.0, 1.0);
    let across = Vector3::new(1.0, 0.0, 0.0);
    let origin = Point3::new(0.0, 0.0, 0.0);
    let surface = SurfaceId::mint(format!("test:{scope}:surface#1")).unwrap();
    let face = FaceId::mint(format!("test:{scope}:face#1")).unwrap();
    let owner_loop = LoopId::mint(format!("test:{scope}:loop#1")).unwrap();
    let mut out = ProjectedBrep::default();
    out.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(origin, up, across, 2.0).unwrap(),
        )),
    ));
    let vertex = |index: usize| VertexId::mint(format!("test:{scope}:vertex#{index}")).unwrap();
    let coedge = |index: usize| CoedgeId::mint(format!("test:{scope}:coedge#{index}")).unwrap();
    for (index, corner) in corners.into_iter().enumerate() {
        let point = PointId::mint(format!("test:{scope}:point#{index}")).unwrap();
        let position = FinitePoint3::new(corner).unwrap();
        out.points.push(Point::new(point.clone(), position, None));
        out.vertices.push(Vertex::new(vertex(index), point));
        let edge = EdgeId::mint(format!("test:{scope}:edge#{index}")).unwrap();
        let curve = (index < 3).then(|| {
            let curve = CurveId::mint(format!("test:{scope}:curve#{index}")).unwrap();
            out.curves.push(Curve::new(
                curve.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    CircleCurve::try_new(origin, up, across, 2.0).unwrap(),
                )),
            ));
            curve
        });
        out.edges.push(Edge {
            ends: Some(EdgeEnds::new(vertex(index), vertex((index + 1) % 4))),
            ..Edge::new(edge.clone(), EdgeCarrier::unbounded(curve))
        });
        out.coedges.push(Coedge::new(
            coedge(index),
            owner_loop.clone(),
            edge,
            coedge(index),
            Sense::Forward,
        ));
    }
    out.loops.push(Loop {
        id: owner_loop.clone(),
        face: face.clone(),
        boundary: LoopBoundary::Ring(
            LoopRing::new((0..4).map(coedge).collect(), Vec::new()).unwrap(),
        ),
    });
    out.faces.push(Face::new(
        face,
        ShellId::mint(format!("test:{scope}:shell#1")).unwrap(),
        surface,
        Sense::Forward,
        FaceLoops::Unspecified {
            loops: vec![owner_loop],
        },
    ));
    out
}

/// A face of the same sphere in `scope` with a ring of three circles through the pole.
fn ring_through_pole(scope: &str) -> ProjectedBrep {
    let pole = Point3::new(0.0, 0.0, 2.0);
    let mut out = bare_edge_ring(scope, [pole, EQUATOR[0], EQUATOR[1], pole]);
    out.edges.truncate(3);
    out.coedges.truncate(3);
    let [first, last] = [0, 2].map(|index| out.vertices[index].id.clone());
    out.edges[2].ends = Some(EdgeEnds::new(last, first));
    let ring = out.coedges.iter().map(|coedge| coedge.id.clone()).collect();
    out.loops[0].boundary = LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).unwrap());
    out
}

#[track_caller]
fn degenerate_points(brep: &ProjectedBrep) -> Vec<Point3> {
    let steps = synthesize_sphere_seams(
        BrepArenas::of(brep),
        SphereSeamInputs {
            policy: &DerivedPassPolicy,
            scope_role: XtScopeRole::Stream(0),
            edge_key_prefix: "sphere-seam:",
            face_key_prefix: "sphere-seam-face:",
        },
    )
    .unwrap()
    .steps;
    assert!(!steps
        .iter()
        .any(|step| matches!(step, SeamStep::Point { .. })));
    steps
        .iter()
        .filter_map(|step| match step {
            SeamStep::Curve(curve) => {
                assert!(steps.iter().any(
                    |step| matches!(step, SeamStep::Built(id) if id.as_str() == curve.id.as_str())
                ));
                match &curve.geometry {
                    CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(point)) => {
                        Some(point.point().get())
                    }
                    other => panic!("{other:?}"),
                }
            }
            _ => None,
        })
        .collect()
}

const EQUATOR: [Point3; 2] = [
    Point3 {
        x: 2.0,
        y: 0.0,
        z: 0.0,
    },
    Point3 {
        x: 0.0,
        y: 2.0,
        z: 0.0,
    },
];

#[test]
fn an_edge_without_a_curve_collapses_to_the_pole_of_its_vertices() {
    let [a, b] = EQUATOR;
    for z in [2.0, -2.0] {
        let pole = Point3::new(0.0, 0.0, z);
        let brep = three_circles_and_one_bare_edge([pole, a, b, pole]);
        assert_eq!(degenerate_points(&brep), [pole]);
    }
}

#[test]
fn a_vertex_lies_at_a_pole_within_the_stated_tolerances() {
    let [a, b] = EQUATOR;
    let pole = Point3::new(0.0, 0.0, -2.0);
    let beside = Point3::new(1.0e-4, 0.0, -2.0);
    let tolerance = PositiveLength::new(1.0e-3);
    let mut brep = three_circles_and_one_bare_edge([beside, a, b, pole]);
    assert!(degenerate_points(&brep).is_empty());
    brep.vertices[0].tolerance = tolerance;
    assert_eq!(degenerate_points(&brep), [pole]);
    brep.vertices[0].tolerance = None;
    brep.edges[3].tolerance = tolerance;
    assert_eq!(degenerate_points(&brep), [pole]);
}

#[test]
fn an_edge_without_a_curve_off_the_poles_stays_as_it_is_stored() {
    let [a, b] = EQUATOR;
    let north = Point3::new(0.0, 0.0, 2.0);
    let south = Point3::new(0.0, 0.0, -2.0);
    let side = Point3::new(-2.0, 0.0, 0.0);
    for corners in [
        [north, a, b, south],
        [north, a, b, side],
        [a, b, side, Point3::new(0.0, -2.0, 0.0)],
    ] {
        let brep = three_circles_and_one_bare_edge(corners);
        assert!(degenerate_points(&brep).is_empty(), "{corners:?}");
    }
}

#[test]
fn an_edge_that_two_sphere_faces_share_collapses_once() {
    let pole = Point3::new(0.0, 0.0, 2.0);
    let mut brep = three_circles_and_one_bare_edge([pole, EQUATOR[0], EQUATOR[1], pole]);
    let owner_loop = LoopId::mint("test:pole:loop#2").unwrap();
    let mut face = brep.faces[0].clone();
    face.id = FaceId::mint("test:pole:face#2").unwrap();
    face.loops = FaceLoops::Unspecified {
        loops: vec![owner_loop.clone()],
    };
    brep.loops.push(Loop {
        id: owner_loop,
        face: face.id.clone(),
        boundary: brep.loops[0].boundary.clone(),
    });
    brep.faces.push(face);
    assert_eq!(degenerate_points(&brep), [pole]);
}

fn seam_ids(brep: &ProjectedBrep) -> Vec<CurveId> {
    synthesize_sphere_seams(
        BrepArenas::of(brep),
        SphereSeamInputs {
            policy: &DerivedPassPolicy,
            scope_role: XtScopeRole::Stream(0),
            edge_key_prefix: "sphere-seam:",
            face_key_prefix: "sphere-seam-face:",
        },
    )
    .unwrap()
    .steps
    .into_iter()
    .filter_map(|step| match step {
        SeamStep::Curve(curve) => Some(curve.id),
        _ => None,
    })
    .collect::<Vec<_>>()
}

#[test]
fn a_seam_keeps_its_id_when_another_face_precedes_its_face() {
    let pole = Point3::new(0.0, 0.0, 2.0);
    for mut brep in [
        bare_edge_ring("pole", [pole, EQUATOR[0], EQUATOR[1], pole]),
        ring_through_pole("pole"),
    ] {
        let alone = seam_ids(&brep);
        assert_eq!(alone.len(), 1);
        let mut other = brep.faces[0].clone();
        other.id = FaceId::mint("test:pole:face#2").unwrap();
        other.loops = FaceLoops::Unspecified { loops: Vec::new() };
        brep.faces.insert(0, other);
        assert_eq!(seam_ids(&brep), alone);
    }
}

#[test]
fn the_seams_of_two_faces_with_one_key_in_two_scopes_have_two_ids() {
    let pole = Point3::new(0.0, 0.0, 2.0);
    let bare = |scope: &str| bare_edge_ring(scope, [pole, EQUATOR[0], EQUATOR[1], pole]);
    for [mut brep, other] in [
        ["first", "second"].map(bare),
        ["first", "second"].map(ring_through_pole),
    ] {
        brep.surfaces.extend(other.surfaces);
        brep.points.extend(other.points);
        brep.vertices.extend(other.vertices);
        brep.curves.extend(other.curves);
        brep.edges.extend(other.edges);
        brep.coedges.extend(other.coedges);
        brep.loops.extend(other.loops);
        brep.faces.extend(other.faces);
        let [first, second] = &seam_ids(&brep)[..] else {
            panic!("one seam for each face");
        };
        assert_ne!(first, second);
    }
}
