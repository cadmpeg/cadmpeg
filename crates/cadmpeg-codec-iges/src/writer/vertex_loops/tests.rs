// SPDX-License-Identifier: Apache-2.0
//! Which vertex uses a trimmed-surface version leaves out, and which faces it
//! cannot hold.

use super::without_vertex_uses;
use crate::test_support::decode;
use crate::test_support::test_solids_and_structure::{
    explicit_tetrahedron_solid_file, explicit_vertex_loop_file,
};
use crate::test_support::test_surface_fixtures::trimmed_plane_file;
use crate::IgesVersion;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, LoopId, PcurveId, RegionId, ShellId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{
    AnchoredVertexUse, BodyKind, FaceLoops, Loop, LoopBoundary, PcurveUse, Region, Shell,
    ShellMember,
};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::losses::charged;

const OMITTED: &str = "iges/writer.vertex-loop-omitted";

/// A tetrahedron whose first face has a second loop, the vertex loop
/// `pole`, at a vertex that its edges use.
fn tetrahedron_with_vertex_loop() -> (CadIr, LoopId, LoopId) {
    let mut ir = decode(explicit_tetrahedron_solid_file()).ir().clone();
    let pole = LoopId::mint("test:model:loop#pole").expect("identity grammar");
    let vertex = ir.geometry.vertices[0].id.clone();
    let face = &mut ir.geometry.faces[0];
    let ring = face.loops.stated().next().expect("a ring").clone();
    face.loops = FaceLoops::classified(pole.clone(), vec![ring.clone()]);
    let face = face.id.clone();
    ir.geometry.loops.push(Loop {
        id: pole.clone(),
        face,
        boundary: LoopBoundary::Vertex {
            vertex,
            pcurves: Vec::new(),
        },
    });
    (ir, ring, pole)
}

#[test]
fn a_sphere_loses_its_vertex_loop_and_the_vertex_only_it_uses() {
    let ir = decode(explicit_vertex_loop_file()).ir().clone();
    for version in [
        IgesVersion::V4_0,
        IgesVersion::V5_0,
        IgesVersion::V5_1,
        IgesVersion::V5_2,
    ] {
        let (smaller, losses) = without_vertex_uses(&ir, version)
            .expect("a sphere needs no boundary")
            .expect("the vertex use is left out");
        let geometry = &smaller.geometry;
        assert_eq!(geometry.faces[0].loops, FaceLoops::unspecified(Vec::new()));
        assert!(geometry.loops.is_empty(), "{version:?}");
        assert!(geometry.vertices.is_empty(), "{version:?}");
        let notes = charged(&losses, OMITTED);
        assert_eq!(notes.len(), 1, "{losses:#?}");
        assert!(
            notes[0].contains(ir.geometry.vertices[0].id.as_str()),
            "{notes:?}"
        );
    }
}

/// The ring that stays is the outer loop, and the vertex that edges use stays.
#[test]
fn a_ring_beside_a_vertex_loop_becomes_the_outer_loop() {
    let (ir, ring, pole) = tetrahedron_with_vertex_loop();
    let (smaller, losses) = without_vertex_uses(&ir, IgesVersion::V5_0)
        .expect("the ring bounds the face")
        .expect("the vertex use is left out");
    let geometry = &smaller.geometry;
    assert_eq!(
        geometry.faces[0].loops,
        FaceLoops::classified(ring, Vec::new())
    );
    assert!(geometry.loops.iter().all(|loop_| loop_.id != pole));
    assert_eq!(geometry.vertices, ir.geometry.vertices);
    assert_eq!(geometry.points, ir.geometry.points);
    assert_eq!(charged(&losses, OMITTED).len(), 1, "{losses:#?}");
}

#[test]
fn a_vertex_use_in_a_coedge_ring_is_left_out() {
    let mut ir = decode(explicit_tetrahedron_solid_file()).ir().clone();
    let vertex = ir.geometry.vertices[0].id.clone();
    let coedges = ir.geometry.loops[0].coedges().to_vec();
    let after = coedges[0].clone();
    ir.geometry.loops[0]
        .replace_ring(
            coedges.clone(),
            vec![AnchoredVertexUse {
                vertex,
                after,
                pcurves: Vec::new(),
            }],
        )
        .expect("a ring");
    let (smaller, _) = without_vertex_uses(&ir, IgesVersion::V4_0)
        .expect("the ring bounds the face")
        .expect("the vertex use is left out");
    let ring = &smaller.geometry.loops[0];
    assert_eq!(ring.coedges(), coedges);
    assert!(ring.anchored_vertex_uses().is_empty());
}

/// The parameter curve along a pole closes the parameter boundary between two
/// coedges, so it stays, after the curves of the coedge before the pole.
#[test]
fn a_parameter_curve_along_a_pole_follows_the_coedge_before_it() {
    let mut ir = decode(trimmed_plane_file()).ir().clone();
    let vertex = ir.geometry.vertices[0].id.clone();
    let coedges = ir.geometry.loops[0].coedges().to_vec();
    let after = coedges[0].clone();
    let stated = |ir: &CadIr| {
        ir.geometry
            .coedges
            .iter()
            .find(|coedge| coedge.id == after)
            .expect("the first coedge")
            .pcurves
            .clone()
    };
    let before = stated(&ir);
    let mut along = ir.geometry.pcurves[0].clone();
    along.id = PcurveId::mint("test:model:pcurve#pole").expect("identity grammar");
    let use_ = PcurveUse {
        pcurve: along.id.clone(),
        ..before.first().expect("a parameter curve").clone()
    };
    ir.geometry.pcurves.push(along);
    ir.geometry.loops[0]
        .replace_ring(
            coedges,
            vec![AnchoredVertexUse {
                vertex,
                after: after.clone(),
                pcurves: vec![use_.clone()],
            }],
        )
        .expect("a ring");
    let (smaller, _) = without_vertex_uses(&ir, IgesVersion::V5_1)
        .expect("the ring bounds the face")
        .expect("the vertex use is left out");
    let mut expected = before;
    expected.push(use_.clone());
    assert_eq!(stated(&smaller), expected);
    assert!(smaller
        .geometry
        .pcurves
        .iter()
        .any(|pcurve| pcurve.id == use_.pcurve));
}

#[test]
fn a_plane_that_only_a_vertex_loop_bounds_is_refused_by_name() {
    let mut ir = decode(explicit_vertex_loop_file()).ir().clone();
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("a plane"),
    ));
    let refused = without_vertex_uses(&ir, IgesVersion::V5_2).expect_err("the face has no extent");
    assert!(refused.records.contains(ir.geometry.faces[0].id.as_str()));
}

/// Type 508 states the vertex use wherever the version holds the body.
#[test]
fn a_version_that_holds_the_body_keeps_its_vertex_uses() {
    let sheet = decode(explicit_vertex_loop_file()).ir().clone();
    let (solid, _, _) = tetrahedron_with_vertex_loop();
    for (ir, version) in [
        (&sheet, IgesVersion::V5_3),
        (&solid, IgesVersion::V5_1),
        (&solid, IgesVersion::V5_2),
        (&solid, IgesVersion::V5_3),
    ] {
        let kept = without_vertex_uses(ir, version).expect("no face is refused");
        assert!(kept.is_none(), "{version:?}");
    }
}

#[test]
fn a_vertex_that_a_wire_shell_uses_survives_the_omitted_loop() {
    let mut ir = decode(explicit_vertex_loop_file()).ir().clone();
    let vertex = ir.geometry.vertices[0].clone();
    let mut wire = ir.geometry.bodies[0].clone();
    wire.id = BodyId::mint("test:model:body#wire").expect("identity grammar");
    wire.kind = BodyKind::Wire;
    let region_id = RegionId::mint("test:model:region#wire").expect("identity grammar");
    let shell_id = ShellId::mint("test:model:shell#wire").expect("identity grammar");
    ir.geometry.regions.push(Region::new(
        region_id.clone(),
        wire.id.clone(),
        vec![shell_id.clone()],
    ));
    let mut shell = Shell::new(shell_id, region_id);
    shell.members.push(ShellMember::FreeVertex {
        id: vertex.id.clone(),
    });
    ir.geometry.shells.push(shell);
    ir.geometry.bodies.push(wire);
    ir.finalize();

    let (smaller, losses) = without_vertex_uses(&ir, IgesVersion::V5_0)
        .expect("the sphere has finite extent")
        .expect("the vertex loop is omitted");
    assert!(smaller
        .geometry
        .vertices
        .iter()
        .any(|kept| kept.id == vertex.id));
    assert!(smaller
        .geometry
        .points
        .iter()
        .any(|kept| kept.id == vertex.point));
    assert_eq!(charged(&losses, OMITTED).len(), 1);
}
