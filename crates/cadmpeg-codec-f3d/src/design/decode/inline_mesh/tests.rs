// SPDX-License-Identifier: Apache-2.0

use super::mesh;
use crate::test_support::inline_mesh_fixture::{mesh_record, EDGES, POSITIONS, TRIANGLES};

const SCOPE: u32 = 176;

fn record(positions: &[[f32; 3]], triangles: &[[u32; 3]], edges: &[[u32; 2]]) -> Vec<u8> {
    mesh_record(b"268", 177, SCOPE, positions, triangles, edges)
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
    huge[109..113].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(mesh(&huge), None);
}
