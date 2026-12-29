// SPDX-License-Identifier: Apache-2.0

use super::{mesh, scope_mesh_record};
use crate::test_support::inline_mesh_fixture::{
    mesh_record, mesh_scope, EDGES, POSITIONS, TRIANGLES,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;

const SCOPE: u32 = 176;

fn record(positions: &[[f32; 3]], triangles: &[[u32; 3]], edges: &[[u32; 2]]) -> Vec<u8> {
    mesh_record(b"268", 177, SCOPE, positions, triangles, edges, None)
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

fn placed(rows: [[f64; 4]; 4]) -> Vec<u8> {
    mesh_record(
        b"268",
        177,
        SCOPE,
        &POSITIONS,
        &TRIANGLES,
        &EDGES,
        Some(rows),
    )
}

#[test]
fn a_stored_placement_moves_the_vertices_into_the_design() {
    let quarter_turn = [
        [0.0, -1.0, 0.0, 3.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, -1.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let read = mesh(&placed(quarter_turn)).expect("a placed mesh");
    let point = |x, y, z| FinitePoint3::new(Point3::new(x, y, z)).expect("finite");
    assert_eq!(
        read.vertices,
        [
            point(30.0, 0.0, -10.0),
            point(30.0, 15.0, -10.0),
            point(10.0, 0.0, -10.0),
            point(30.0, 0.0, -5.0),
        ]
    );
    assert_eq!(read.triangles, TRIANGLES);
}

#[test]
fn a_placement_that_is_not_affine_or_an_unknown_flag_is_refused() {
    let mut rows = [[0.0; 4]; 4];
    assert_eq!(mesh(&placed(rows)), None);
    rows[3] = [0.0, 0.0, 0.5, 1.0];
    assert_eq!(mesh(&placed(rows)), None);
    let mut unknown = record(&POSITIONS, &TRIANGLES, &EDGES);
    unknown[88] = 2;
    assert_eq!(mesh(&unknown), None);
}

#[test]
fn a_flagged_scope_prefix_moves_the_mesh_reference_by_one_word() {
    let plain = mesh_scope(b"261", SCOPE, 1, 177);
    assert_eq!(scope_mesh_record(&plain), Some(177));
    let mut flagged = plain.clone();
    flagged[20] = 1;
    assert_eq!(scope_mesh_record(&flagged), None);
    flagged.splice(21..21, [0; 4]);
    assert_eq!(scope_mesh_record(&flagged), Some(177));
    let mut unknown = plain;
    unknown[20] = 2;
    assert_eq!(scope_mesh_record(&unknown), None);
}
