// SPDX-License-Identifier: Apache-2.0
//! Meshes as bodies of plane faces.

use cadmpeg_ir::topology::BodyKind;

use crate::test_support::{boxed, document, faceted, shown, volume, SIDES};

#[test]
fn a_closed_mesh_is_a_solid_of_plane_faces() {
    let mut solid = faceted(&document(boxed(&SIDES)));
    assert_eq!(solid.geometry.bodies.len(), 1);
    assert_eq!(solid.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(solid.geometry.faces.len(), 12);
    assert_eq!(solid.geometry.edges.len(), 18);
    solid.model.tessellations.clear();
    let [mesh] = &shown(&solid)[..] else {
        panic!("one body gives one mesh")
    };
    assert_eq!(mesh.positions.len(), 8);
    assert_eq!(mesh.triangles.len(), 12);
    assert!((volume(mesh) - 1000.0).abs() < 1.0e-9);
}

#[test]
fn an_open_mesh_is_a_sheet() {
    let sheet = faceted(&document(boxed(&SIDES[..5])));
    assert_eq!(sheet.geometry.bodies.len(), 1);
    assert_eq!(sheet.geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(sheet.geometry.faces.len(), 10);
}
