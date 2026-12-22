// SPDX-License-Identifier: Apache-2.0

use super::{mesh, scope_mesh_record};
use crate::test_support::inline_mesh_fixture::{
    mesh_record, mesh_scope, EDGES, POSITIONS, TRIANGLES,
};

const SCOPE: u32 = 176;

fn record(positions: &[[f32; 3]], triangles: &[[u32; 3]], edges: &[[u32; 2]]) -> Vec<u8> {
    mesh_record(b"268", 177, SCOPE, positions, triangles, edges)
}

#[test]
fn a_mesh_scope_names_the_record_of_its_one_mesh() {
    let scope = |count| mesh_scope(b"268", SCOPE, count, 177);
    assert_eq!(scope_mesh_record(&scope(1)), Some(177));
    assert_eq!(scope_mesh_record(&scope(0)), None);
    assert_eq!(scope_mesh_record(&scope(2)), None);
    let mut unmarked = scope(1);
    unmarked[25] = 0;
    assert_eq!(scope_mesh_record(&unmarked), None);
    assert_eq!(scope_mesh_record(&scope(1)[..30]), None);
}

#[test]
fn a_mesh_record_states_its_scope_vertices_and_triangles() {
    let mesh = mesh(&record(&POSITIONS, &TRIANGLES, &EDGES)).unwrap();
    assert_eq!(mesh.scope_record_index, SCOPE);
    let vertices = mesh
        .vertices
        .iter()
        .map(|point| {
            let point = point.get();
            [point.x, point.y, point.z]
        })
        .collect::<Vec<_>>();
    assert_eq!(
        vertices,
        [
            [0.0, 0.0, 0.0],
            [15.0, 0.0, 0.0],
            [0.0, 20.0, 0.0],
            [0.0, 0.0, 5.0]
        ]
    );
    assert_eq!(mesh.triangles, TRIANGLES);
}

#[test]
fn a_mesh_record_whose_lanes_disagree_is_refused() {
    let mut outside = TRIANGLES;
    outside[3][2] = 4;
    let mut other_edge = EDGES;
    other_edge[5] = [0, 1];
    let mut infinite = POSITIONS;
    infinite[1][0] = f32::INFINITY;
    for bytes in [
        record(&[], &TRIANGLES, &EDGES),
        record(&POSITIONS, &[], &[]),
        record(&POSITIONS, &outside, &EDGES),
        record(&POSITIONS, &TRIANGLES, &EDGES[..5]),
        record(&POSITIONS, &TRIANGLES, &other_edge),
        record(&infinite, &TRIANGLES, &EDGES),
    ] {
        assert_eq!(mesh(&bytes), None);
    }
    let whole = record(&POSITIONS, &TRIANGLES, &EDGES);
    for len in [0, 100, 150, 200, whole.len() - 8] {
        assert_eq!(mesh(&whole[..len]), None, "{len} bytes");
    }
    let mut huge = whole;
    huge[109..113].copy_from_slice(&(u32::MAX - u32::MAX % 3).to_le_bytes());
    assert_eq!(mesh(&huge), None);
}
