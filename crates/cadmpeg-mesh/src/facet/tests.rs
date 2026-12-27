// SPDX-License-Identifier: Apache-2.0
//! Meshes as bodies of plane faces.

use cadmpeg_ir::topology::BodyKind;

use cadmpeg_ir::math::Point3;

use crate::brep::MAX_RECOGNIZED_TRIANGLES;
use crate::test_support::{boxed, document, faceted, shown, volume, within, SIDES};
use crate::{FacetOptions, Mesh, MeshLossCode};

#[test]
fn a_closed_mesh_is_a_solid_of_plane_faces() {
    let mut solid = faceted(&document(boxed(&SIDES)));
    assert_eq!(solid.geometry.bodies.len(), 1);
    assert_eq!(solid.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(solid.geometry.faces.len(), 6);
    assert_eq!(solid.geometry.edges.len(), 12);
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
    assert_eq!(sheet.geometry.faces.len(), 5);
}

#[test]
fn each_solid_and_each_open_part_is_a_body() {
    let mut mesh = boxed(&SIDES);
    let mut add = |offset: f64, sides: &[[u32; 4]]| {
        let first = u32::try_from(mesh.positions.len()).expect("a small mesh");
        for z in [0.0, 10.0] {
            for [x, y] in [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]] {
                mesh.push_vertex(Point3::new(x + offset, y, z))
                    .expect("a vertex");
            }
        }
        for side in sides {
            mesh.push_polygon(&side.map(|corner| corner + first));
        }
    };
    add(20.0, &SIDES);
    add(40.0, &SIDES[..5]);
    let parts = faceted(&document(mesh));
    let kinds: Vec<BodyKind> = parts.geometry.bodies.iter().map(|body| body.kind).collect();
    assert_eq!(kinds, [BodyKind::Solid, BodyKind::Solid, BodyKind::Sheet]);
}

fn codes(mesh: Mesh, history: bool) -> Vec<MeshLossCode> {
    let result = within(|ctx| crate::faceted(ctx, document(mesh), FacetOptions { history }))
        .expect("facet mesh");
    [
        MeshLossCode::SourceShapeRecognized,
        MeshLossCode::SourceShapeNotSearched,
        MeshLossCode::SourceMeshSkipped,
    ]
    .into_iter()
    .filter(|code| {
        let code = code.note("").code;
        result.losses.iter().any(|loss| loss.code == code)
    })
    .collect()
}

#[test]
fn recognized_features_and_a_mesh_without_an_area_are_reported() {
    assert_eq!(codes(boxed(&SIDES), false), []);
    assert_eq!(
        codes(boxed(&SIDES), true),
        [MeshLossCode::SourceShapeRecognized]
    );
    let mut line = Mesh::named(None);
    for x in [0.0, 1.0, 2.0] {
        line.push_vertex(Point3::new(x, 0.0, 0.0))
            .expect("a vertex");
    }
    line.push_polygon(&[0, 1, 2]);
    assert_eq!(codes(line, false), [MeshLossCode::SourceMeshSkipped]);
}

#[test]
fn a_mesh_that_is_too_large_to_search_is_reported() {
    let mut sheet = Mesh::named(None);
    let side = 320_u32;
    for x in 0..=side {
        for y in 0..=side {
            sheet
                .push_vertex(Point3::new(f64::from(x), f64::from(y), 0.0))
                .expect("a vertex");
        }
    }
    let row = side + 1;
    for x in 0..side {
        for y in 0..side {
            let at = x * row + y;
            sheet.push_polygon(&[at, at + row, at + row + 1, at + 1]);
        }
    }
    assert!(sheet.triangles.len() > MAX_RECOGNIZED_TRIANGLES);
    assert_eq!(codes(sheet, false), [MeshLossCode::SourceShapeNotSearched]);
}
