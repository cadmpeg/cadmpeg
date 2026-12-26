// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::ids::ShellId;

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::topology::FaceLoops;

use super::super::{state_face_loops, BrepFaceReferences};

fn plane() -> SurfaceGeometry {
    SurfaceGeometry::Solved(crate::test_support::plane_geometry(
        [0.0, 0.0, 3.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ))
}

#[test]
fn a_loopless_face_on_a_plane_is_stated_partial_with_a_loss() {
    let references = BrepFaceReferences::from_loops(
        7.into(),
        &ShellId::compose(&crate::identity::VISIBGEOM_SHELL, 1),
        0,
    )
    .expect("build the face references");
    let mut losses = Vec::new();
    let loops = state_face_loops(
        references.face_loops,
        &references.face,
        ("VisibGeom", 7),
        Some(&plane()),
        &mut losses,
    );
    assert_eq!(loops, FaceLoops::PartialUnspecified { loops: Vec::new() });
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::TopologyFaceBoundaryUnstated
            .note("")
            .code
    );
    assert_eq!(
        losses[0].code.to_string(),
        "creo/topology.face-boundary-unstated"
    );
    assert!(
        losses[0].message.contains("creo:visibgeom:face#7"),
        "{}",
        losses[0].message
    );
}

#[test]
fn a_loopless_face_on_an_opaque_surface_keeps_its_form_without_a_loss() {
    let opaque = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    let mut losses = Vec::new();
    let loops = state_face_loops(
        None,
        &crate::identity::compose_checked(&crate::identity::VISIBGEOM_FACE, 7)
            .expect("face identity"),
        ("VisibGeom", 7),
        Some(&opaque),
        &mut losses,
    );
    assert_eq!(loops, FaceLoops::unspecified(Vec::new()));
    assert!(losses.is_empty());
}
