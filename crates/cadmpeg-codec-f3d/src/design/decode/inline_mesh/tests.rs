// SPDX-License-Identifier: Apache-2.0

use super::mesh;

const SCOPE: u32 = 176;
const TRIANGLES: [[u32; 3]; 4] = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
const EDGES: [[u32; 2]; 6] = [[0, 2], [2, 1], [1, 0], [1, 3], [3, 0], [2, 3]];

/// A tetrahedron record: its fixed head, positions, topology words, triangles
/// and edges.
fn record(positions: &[[f32; 3]], triangles: &[[u32; 3]], edges: &[[u32; 2]]) -> Vec<u8> {
    let count = |len: usize| u32::try_from(len).unwrap().to_le_bytes();
    let mut bytes = vec![0_u8; 77];
    bytes.push(1);
    bytes.extend(SCOPE.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.resize(109, 0);
    bytes.extend(count(3 * positions.len()));
    for value in positions.iter().flatten() {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(count(3 * positions.len()));
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend(count(triangles.len()));
    for word in [0_u32, 2, 0, 0] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(count(3 * triangles.len()));
    bytes.extend([0; 8]);
    bytes.extend(count(3 * triangles.len()));
    for index in triangles.iter().flatten() {
        bytes.extend(index.to_le_bytes());
    }
    bytes.extend(count(2 * edges.len()));
    for index in edges.iter().flatten() {
        bytes.extend(index.to_le_bytes());
    }
    bytes.extend([1, 1, 0, 0]);
    bytes
}

const POSITIONS: [[f32; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [1.5, 0.0, 0.0],
    [0.0, 2.0, 0.0],
    [0.0, 0.0, 0.5],
];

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
