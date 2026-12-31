// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_test_support::bytes::push_fields;

use super::meshes;
use crate::carchive::reader::MacroMesh;
use crate::records::FeatureInputLane;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::history::bare_lane;

/// A lane of `configuration` with one triangle, whose last index is `last`.
fn lane(configuration: &str, last: u32) -> (FeatureInputLane, MacroMesh) {
    let mut payload = vec![0; 5];
    let vertices = (payload.len(), 3);
    for corner in [
        "f64:0 f64:0 f64:0",
        "f64:0.01 f64:0 f64:0",
        "f64:0 f64:0.02 f64:0",
    ] {
        push_fields(&mut payload, &format!("u32:3 {corner}"));
    }
    push_fields(&mut payload, "u32:1 u32:1");
    let faces = (payload.len(), 1);
    push_fields(&mut payload, &format!("u32:3 u32:0 u32:1 u32:{last}"));
    let lane = FeatureInputLane {
        configuration: Some(configuration.to_owned()),
        native_payload: payload.into(),
        ..bare_lane(&format!(
            "sldprt:feature-input:resolved-features#{configuration}"
        ))
    };
    (lane, MacroMesh { vertices, faces })
}

fn read(held: Vec<(FeatureInputLane, MacroMesh)>) -> (Vec<Tessellation>, usize) {
    let mut exact = ExactProfiles::default();
    let lanes = held.into_iter().map(|(lane, mesh)| {
        let walk = crate::test_support::carchive::walk_of(&mut exact, &lane.id);
        walk.macro_meshes = vec![mesh];
        lane
    });
    let lanes = lanes.collect::<Vec<_>>();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut losses = Vec::new();
    let read = meshes(&ctx, &lanes, &exact, Some(1), &mut losses).unwrap();
    (read, losses.len())
}

#[test]
fn a_macro_feature_mesh_is_geometry_of_the_part() {
    let (meshes, lost) = read(vec![lane("0", 2)]);
    let [mesh] = &meshes[..] else {
        panic!("one mesh: {meshes:?}");
    };
    assert_eq!(lost, 0);
    assert!(matches!(mesh.of, Meshed::Definition { .. }));
    assert_eq!(mesh.triangles(), [[0, 1, 2]]);
    let corners = mesh.vertices().into_iter().map(FinitePoint3::get);
    let corners = corners.map(|vertex| [vertex.x, vertex.y, vertex.z]);
    let expected = [[0.0; 3], [10.0, 0.0, 0.0], [0.0, 20.0, 0.0]];
    for (corner, expected) in corners.zip(expected) {
        for (value, expected) in corner.into_iter().zip(expected) {
            assert!((value - expected).abs() < 1e-9);
        }
    }
}

#[test]
fn a_mesh_with_an_index_past_its_vertices_or_of_another_configuration_is_charged() {
    let (meshes, lost) = read(vec![lane("0", 3)]);
    assert_eq!((meshes.len(), lost), (0, 1));
    let (meshes, lost) = read(vec![lane("0", 2), lane("1", 2)]);
    assert_eq!((meshes.len(), lost), (1, 1));
    assert!(meshes[0].id.as_str().contains("macro-mesh#1:"));
}
