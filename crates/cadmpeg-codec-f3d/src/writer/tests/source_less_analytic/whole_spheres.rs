// SPDX-License-Identifier: Apache-2.0
//! Source-less faces that cover a whole sphere and end only at its poles.

use cadmpeg_asm::brep::records::FaceContainment;
use cadmpeg_ir::geometry::analytic::SphereSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, EdgeId, FaceId, LoopId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Region, Sense, Shell,
};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::model::{id, push_vertex};

use crate::test_support::native_fixture::f3d_native;
use crate::test_support::round_trip;

const RADIUS: f64 = 4.0;

fn sphere_between_pole_edges(kind: BodyKind) -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        id(SurfaceId::mint, "surface", "ball"),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                RADIUS,
            )
            .expect("sphere"),
        )),
    ));
    let face = id(FaceId::mint, "face", "ball");
    for (pole, height) in [("north", RADIUS), ("south", -RADIUS)] {
        push_vertex(&mut ir, pole, Point3::new(0.0, 0.0, height));
        let vertex = id(VertexId::mint, "vertex", pole);
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(vertex.clone(), vertex)),
            ..Edge::new(id(EdgeId::mint, "edge", pole), EdgeCarrier::unbounded(None))
        });
        let coedge = id(CoedgeId::mint, "coedge", pole);
        let owner = id(LoopId::mint, "loop", pole);
        ir.geometry.coedges.push(Coedge::new(
            coedge.clone(),
            owner.clone(),
            id(EdgeId::mint, "edge", pole),
            coedge.clone(),
            Sense::Forward,
        ));
        ir.geometry.loops.push(Loop {
            id: owner,
            face: face.clone(),
            boundary: LoopBoundary::Ring(LoopRing::new(vec![coedge], Vec::new()).expect("ring")),
        });
    }
    let shell = id(ShellId::mint, "shell", "ball");
    let region = id(RegionId::mint, "region", "ball");
    let body = id(BodyId::mint, "body", "ball");
    ir.geometry.faces.push(Face::new(
        face,
        shell.clone(),
        id(SurfaceId::mint, "surface", "ball"),
        Sense::Forward,
        FaceLoops::Unspecified {
            loops: vec![
                id(LoopId::mint, "loop", "north"),
                id(LoopId::mint, "loop", "south"),
            ],
        },
    ));
    ir.geometry
        .shells
        .push(Shell::new(shell.clone(), region.clone()));
    ir.geometry
        .regions
        .push(Region::new(region, body.clone(), vec![shell]));
    ir.geometry.bodies.push(Body::new(body, kind));
    ir.finalize();
    ir
}

#[track_caller]
fn kind_and_containment(kind: BodyKind) -> (BodyKind, Option<FaceContainment>) {
    let read = round_trip::write_and_decode(
        &sphere_between_pole_edges(kind),
        "source-less sphere between pole edges encode",
        "source-less sphere between pole edges round trip",
    );
    let geometry = &read.ir().geometry;
    assert_eq!(geometry.bodies.len(), 1);
    assert_eq!(geometry.faces.len(), 1);
    let sidedness = f3d_native(read.ir()).face_sidedness;
    (
        geometry.bodies[0].kind,
        sidedness.first().and_then(|side| side.containment),
    )
}

#[test]
fn a_solid_sphere_between_pole_edges_is_written_single_sided() {
    assert_eq!(
        kind_and_containment(BodyKind::Solid),
        (BodyKind::Solid, None)
    );
}

#[test]
fn a_sheet_sphere_between_pole_edges_is_written_double_sided() {
    assert_eq!(
        kind_and_containment(BodyKind::Sheet),
        (BodyKind::Sheet, Some(FaceContainment::Out))
    );
}
