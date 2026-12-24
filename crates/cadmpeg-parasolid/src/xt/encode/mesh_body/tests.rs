// SPDX-License-Identifier: Apache-2.0
//! Mesh body tests.

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::tessellation::{
    ColorAddressing, MeshColors, MeshProperty, Meshed, TessellationTriangleGroup,
};
use cadmpeg_ir::topology::{BodyKind, Color};

use super::{mesh_bodies, RestatedBodyKind};
use crate::test_support::mesh::{mesh_only_body, open_mesh_only_body};

#[test]
fn a_region_free_body_states_one_loopless_face_per_tessellation() {
    let source = mesh_only_body(BodyKind::General).expect("the mesh fixture");
    let meshed = mesh_bodies(&source).expect("the mesh body is stated");
    let model = &meshed.ir.geometry;
    let [body] = model.bodies.as_slice() else {
        panic!("one body");
    };
    assert_eq!(body.kind, BodyKind::Solid);
    assert_eq!(
        meshed.restated_kinds,
        [RestatedBodyKind {
            body: body.id.clone(),
            source: BodyKind::General,
            stated: BodyKind::Solid,
        }]
    );
    assert!(meshed.open.is_empty());
    let [region] = model.regions.as_slice() else {
        panic!("one region");
    };
    assert_eq!(region.body, body.id);
    let region = &region.id;
    let [shell] = model.shells.as_slice() else {
        panic!("one shell");
    };
    assert_eq!(&shell.region, region);
    let [face] = model.faces.as_slice() else {
        panic!("one face");
    };
    assert_eq!(face.shell, shell.id);
    assert_eq!(face.loops.stated().count(), 0);
    let surface = model
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .expect("the face surface");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(polygonal)) = &surface.geometry
    else {
        panic!("a polygonal surface");
    };
    let [tessellation] = meshed.ir.model.tessellations.as_slice() else {
        panic!("one tessellation");
    };
    assert_eq!(polygonal.vertices(), tessellation.vertices().as_slice());
    assert_eq!(polygonal.triangles(), tessellation.triangles().as_slice());
    let Meshed::Body { faces, .. } = &tessellation.of else {
        panic!("a body mesh");
    };
    assert_eq!(faces, std::slice::from_ref(&face.id));
    assert!(meshed.unstated.is_empty());
}

#[test]
fn a_body_with_regions_keeps_its_tessellation_unstated() {
    let mut source = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let mesh = mesh_only_body(BodyKind::General).expect("the mesh fixture");
    let tessellation = mesh.model.tessellations[0].clone().with_of(Meshed::Body {
        body: source.geometry.bodies[0].id.clone(),
        faces: Vec::new(),
    });
    source.model.tessellations.push(tessellation);
    let meshed = mesh_bodies(&source).expect("the model is unchanged");
    assert_eq!(meshed.ir.geometry.faces.len(), 6);
    assert!(matches!(
        &meshed.ir.model.tessellations[0].of,
        Meshed::Body { faces, .. } if faces.is_empty()
    ));
}

#[test]
fn triangle_groups_and_colours_are_reported_as_unstated() {
    let mut source = mesh_only_body(BodyKind::General).expect("the mesh fixture");
    let tessellation = source.model.tessellations.remove(0);
    let grouped = tessellation
        .with_triangle_groups(vec![TessellationTriangleGroup {
            source_id: None,
            face: None,
            triangles: vec![0, 1, 2, 3],
        }])
        .expect("one group covers every triangle")
        .with_colors(Some(MeshColors {
            addressing: ColorAddressing::Triangle,
            values: vec![Color::new(1.0, 0.0, 0.0, 1.0).expect("a colour"); 4],
        }))
        .expect("one colour per triangle");
    source.model.tessellations.push(grouped);
    let meshed = mesh_bodies(&source).expect("the mesh body is stated");
    let id = &meshed.ir.model.tessellations[0].id;
    for property in [MeshProperty::TriangleGroups, MeshProperty::Colors] {
        assert_eq!(meshed.unstated.get(&property), Some(&vec![id.clone()]));
    }
}

#[test]
fn a_closed_solid_mesh_body_keeps_its_kind() {
    let source = mesh_only_body(BodyKind::Solid).expect("the mesh fixture");
    let meshed = mesh_bodies(&source).expect("the mesh body is stated");
    assert_eq!(meshed.ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert!(meshed.restated_kinds.is_empty());
}

#[test]
fn an_open_mesh_states_a_sheet_and_is_reported_open() {
    let source = open_mesh_only_body(BodyKind::General).expect("the mesh fixture");
    let meshed = mesh_bodies(&source).expect("the mesh body is stated");
    let tessellation = &meshed.ir.model.tessellations[0];
    assert_eq!(meshed.open, std::slice::from_ref(&tessellation.id));
    assert_eq!(meshed.ir.geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(meshed.restated_kinds[0].stated, BodyKind::Sheet);
}
