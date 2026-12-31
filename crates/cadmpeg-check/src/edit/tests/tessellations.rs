// SPDX-License-Identifier: Apache-2.0
//! Removal of the tessellations that show the geometry it deletes (§4).

use super::{definition, feature, grouped, id};
use crate::edit::Editor;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};

fn mesh(key: u32, of: Meshed) -> Tessellation {
    let mesh = TessellationMesh::List {
        vertices: Vec::new(),
        triangles: Vec::new(),
    };
    Tessellation::new(id("tessellation", key), mesh, Vec::new())
        .unwrap()
        .with_of(of)
}

#[test]
fn removing_a_feature_removes_the_meshes_of_its_bodies_alone() {
    let mut document = grouped();
    let of_body = |key: u32| Meshed::Body {
        body: id("body", key),
        faces: Vec::new(),
    };
    document.model.tessellations = vec![
        mesh(1, of_body(1)),
        mesh(2, of_body(2)),
        mesh(
            3,
            Meshed::Display {
                definition: definition(),
            },
        ),
    ];

    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .remove_member(&Member::Feature(feature(2)))
    .unwrap();

    let kept: Vec<TessellationId> = document
        .model
        .tessellations
        .iter()
        .map(|tessellation| tessellation.id.clone())
        .collect();
    assert_eq!(kept, vec![id("tessellation", 1), id("tessellation", 3)]);
}
