// SPDX-License-Identifier: Apache-2.0
//! Synthetic standard-family topology streams for fixture CATParts.

use crate::test_support::test_bytes::{be_f32, le_f32};

pub(crate) const FBB_ROW: [u8; 8] = [0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2, 0xd2];

const UNIT_SQUARE: [[f32; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [1.0, 1.0, 0.0],
    [0.0, 1.0, 0.0],
];

/// The edge table delimiter of one family.
pub(crate) const fn edge_delimiter(family: u8) -> [u8; 8] {
    [0x10, family, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00]
}

/// Appends a counted edge table. Each row holds `N` big-endian handles of `W` bytes.
pub(crate) fn push_edge_table<const W: usize, const N: usize>(
    bytes: &mut Vec<u8>,
    kind: u8,
    rows: &[[[u8; W]; N]],
    delimiter: [u8; 8],
) {
    let count = u8::try_from(rows.len()).expect("fixture row count");
    let arity = u8::try_from(N).expect("fixture row arity");
    bytes.extend_from_slice(&[0x01, kind, count]);
    for row in rows {
        bytes.extend_from_slice(&[0x02, arity]);
        bytes.extend(row.iter().flatten());
    }
    bytes.extend_from_slice(&delimiter);
}

/// Appends one `05 08 01` vertex row.
pub(crate) fn push_vertex_row(bytes: &mut Vec<u8>, point: [f32; 3]) {
    bytes.extend_from_slice(&[0x05, 0x08, 0x01]);
    for value in point {
        bytes.extend_from_slice(&le_f32(value));
    }
}

/// Appends the counted `01 06` vertex table.
pub(crate) fn push_vertex_table(bytes: &mut Vec<u8>, points: &[[f32; 3]]) {
    let count = u8::try_from(points.len()).expect("fixture vertex count");
    bytes.extend_from_slice(&[0x01, 0x06, count]);
    for &point in points {
        push_vertex_row(bytes, point);
    }
}

/// `count` points one unit apart along X.
pub(crate) fn x_axis_points(count: u8) -> Vec<[f32; 3]> {
    (0..count)
        .map(|index| [f32::from(index), 0.0, 0.0])
        .collect()
}

pub(crate) fn standard_quad_topology_stream() -> Vec<u8> {
    let mut bytes = vec![0x01, 0x44, 0x01, 0xff, 10, 0, 0, 0, 10];
    for handle in [1u16, 10, 11, 12, 13, 14, 15, 16, 17, 10] {
        bytes.extend_from_slice(&handle.to_be_bytes());
    }

    bytes.extend_from_slice(&FBB_ROW);
    let rows = [
        [100u16, 11, 101],
        [101, 13, 102],
        [102, 15, 103],
        [103, 17, 100],
    ];
    push_edge_table(
        &mut bytes,
        1,
        &rows.map(|row| row.map(u16::to_be_bytes)),
        edge_delimiter(0x24),
    );
    push_vertex_table(&mut bytes, &UNIT_SQUARE);
    bytes
}

pub(crate) fn compact_standard_triangle_topology_stream() -> Vec<u8> {
    let mut bytes = vec![0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0, 1, 2];
    bytes.extend_from_slice(&FBB_ROW);
    let rows = [[0u8, 1], [1, 2], [2, 0]];
    push_edge_table(
        &mut bytes,
        1,
        &rows.map(|row| row.map(u8::to_be_bytes)),
        edge_delimiter(0x24),
    );
    push_vertex_table(
        &mut bytes,
        &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    );
    bytes
}

pub(crate) fn fbb_only_quad_topology_stream() -> Vec<u8> {
    let standard = standard_quad_topology_stream();
    let fbb_start = standard
        .windows(4)
        .position(|marker| marker == [0x30, 0x04, 0x04, 0xff])
        .expect("FBB face row");
    let mut bytes = standard[..fbb_start + 8].to_vec();
    bytes[1] = 0x4c;
    let mut frame = Vec::new();
    for value in [0.0f32, 0.0, 1.0] {
        frame.extend_from_slice(&le_f32(value));
    }
    bytes.splice(8..8, frame);
    for (kind, rows) in [
        (1, [[10u16, 11, 12], [12, 13, 14]]),
        (2, [[14u16, 15, 16], [16, 17, 10]]),
    ] {
        push_edge_table(
            &mut bytes,
            kind,
            &rows.map(|row| row.map(u16::to_be_bytes)),
            edge_delimiter(0xf4),
        );
    }
    push_vertex_table(&mut bytes, &UNIT_SQUARE);
    bytes
}

pub(crate) fn fbb_mixed_boundary_topology_stream() -> Vec<u8> {
    let complete = fbb_only_quad_topology_stream();
    let table_start = complete
        .windows(5)
        .position(|window| window == [0x01, 0x01, 0x02, 0x02, 0x03])
        .expect("first FBB edge table");
    let vertex_start = complete
        .windows(3)
        .position(|marker| marker == [0x01, 0x06, 0x04])
        .expect("FBB vertex table");
    let mut bytes = complete[..table_start].to_vec();
    let boundary = [[99u16, 11, 12, 13, 98]];
    push_edge_table(
        &mut bytes,
        1,
        &boundary.map(|row| row.map(u16::to_be_bytes)),
        edge_delimiter(0xf4),
    );
    let rows = [[14u16, 15], [15, 16], [16, 17], [17, 10]];
    push_edge_table(
        &mut bytes,
        2,
        &rows.map(|row| row.map(u16::to_be_bytes)),
        edge_delimiter(0xf4),
    );
    bytes.extend_from_slice(&complete[vertex_start..]);
    bytes
}

pub(crate) fn fbb_only_quad_unmatched_edge_topology_stream() -> Vec<u8> {
    let mut bytes = fbb_only_quad_topology_stream();
    let row_header = bytes
        .windows(5)
        .position(|window| window == [0x01, 0x01, 0x02, 0x02, 0x03])
        .expect("first FBB edge table");
    for (offset, handle) in (row_header + 5..row_header + 11).zip([0u8, 20, 0, 21, 0, 22]) {
        bytes[offset] = handle;
    }
    bytes
}

pub(super) fn fbb_only_quad_surface_stream() -> Vec<u8> {
    let mut bytes = vec![0x11, 0x22, 0x33, 0x00, 0x02, 0x00, 0x33, 0x32];
    for value in [0.5f32, 0.5, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 2.0] {
        bytes.extend_from_slice(&le_f32(value));
    }
    bytes.push(0x01);
    for (tag, center) in [
        (1u8, [0.5f32, 0.0]),
        (2, [1.0, 0.5]),
        (3, [0.5, 1.0]),
        (4, [0.0, 0.5]),
    ] {
        bytes.extend_from_slice(&[0x60, tag, 0, 0, 0x00, 0x12, 0x00, 0x33, 0x37]);
        for value in [center[0], center[1], 0.0, 0.5] {
            bytes.extend_from_slice(&be_f32(value));
        }
        bytes.extend_from_slice(&[0, 0]);
    }
    bytes
}
