// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic byte-fixture builders for the crate's `#[cfg(test)]` suites.
//!
//! Helpers hand-build `.prt` byte images and embedded-stream payloads. They
//! construct raw bytes only; no native record type crosses in here.

use super::test_bytes::{record_offset, rewrite_cells};
use cadmpeg_core::bytes::find;
use cadmpeg_parasolid::test_support::fixed_record::{face_record, fin_record, loop_record};
use cadmpeg_parasolid::test_support::fixed_record::{put_f64, put_ref, put_vec3, record};
use cadmpeg_parasolid::test_support::fixed_streams::{
    bspline_partition_stream, linked_surface_stream, offset_surface_topology_partition_stream,
    topology_partition_stream, trimmed_topology_partition_stream, DELTAS_PREAMBLE,
};
use cadmpeg_parasolid::test_support::fixed_streams::{
    deltas_record, push_bspline_curve_data, push_bspline_surface_data, push_references,
};

pub(crate) fn status_framed_deltas_stream() -> Vec<u8> {
    let mut stream = DELTAS_PREAMBLE.to_vec();
    let mut face = deltas_record(14, 100, 7);
    push_references(&mut face, &[1]);
    face.extend_from_slice(&(-31_415_800_000_000.0f64).to_be_bytes());
    push_references(&mut face, &[1; 5]);
    face.push(b'+');
    push_references(&mut face, &[1; 5]);
    stream.extend(face);
    stream.extend_from_slice(&16u16.to_be_bytes());
    stream.extend_from_slice(&50_000u16.to_be_bytes());
    stream.extend_from_slice(&[0, 1]);
    stream
}

pub(crate) fn status_framed_deltas_point_stream() -> Vec<u8> {
    let mut stream = deltas_record(29, 50, 900);
    push_references(&mut stream, &[1; 4]);
    for value in [0.0125f64, -0.002, 0.004] {
        stream.extend_from_slice(&value.to_be_bytes());
    }
    stream
}

pub(crate) fn deltas_point_partition_stream() -> Vec<u8> {
    deltas_stream_with_record(status_framed_deltas_point_stream())
}

pub(crate) fn deltas_edge_partition_stream() -> Vec<u8> {
    let mut edge = deltas_record(16, 8, 901);
    push_references(&mut edge, &[1]);
    edge.extend_from_slice(&0.000_9f64.to_be_bytes());
    push_references(&mut edge, &[7, 1, 1, 9, 1, 1, 1]);
    deltas_stream_with_record(edge)
}

pub(crate) fn deltas_face_vertex_partition_stream() -> Vec<u8> {
    let mut stream = DELTAS_PREAMBLE.to_vec();
    stream.extend(deltas_record(14, 4, 902));
    push_references(&mut stream, &[1]);
    stream.extend_from_slice(&0.000_8f64.to_be_bytes());
    push_references(&mut stream, &[1, 1, 5, 3, 6]);
    stream.push(b'+');
    push_references(&mut stream, &[1; 5]);

    stream.extend(deltas_record(18, 10, 903));
    push_references(&mut stream, &[1, 1, 1, 1, 11]);
    stream.extend_from_slice(&0.000_7f64.to_be_bytes());
    push_references(&mut stream, &[1]);
    stream
}

pub(crate) fn deltas_loop_partition_stream() -> Vec<u8> {
    let mut loop_ = deltas_record(15, 5, 904);
    push_references(&mut loop_, &[1, 7, 4, 1]);
    deltas_stream_with_record(loop_)
}

pub(crate) fn deltas_shell_partition_stream() -> Vec<u8> {
    let mut shell = deltas_record(13, 3, 905);
    push_references(&mut shell, &[1, 2, 1, 4, 1, 1, 12, 1]);
    deltas_stream_with_record(shell)
}

pub(crate) fn deltas_fin_partition_stream() -> Vec<u8> {
    let mut stream = DELTAS_PREAMBLE.to_vec();
    stream.extend_from_slice(&17u16.to_be_bytes());
    stream.extend_from_slice(&7u16.to_be_bytes());
    push_references(&mut stream, &[1, 5, 7, 7, 10, 1, 8, 9, 1]);
    stream.push(b'-');
    stream
}

/// Build a deltas analytic-surface partition record: the shared transmit
/// preamble, a `type`/`xmt`/`node_id` header, a five-reference run, the `+`
/// status marker, and the shape's big-endian `f64` payload values.
fn deltas_analytic_partition_stream(
    type_code: u16,
    xmt: u16,
    node_id: u32,
    values: &[f64],
) -> Vec<u8> {
    let mut record = deltas_record(type_code, xmt, node_id);
    push_references(&mut record, &[1; 5]);
    record.push(b'+');
    for value in values {
        record.extend_from_slice(&value.to_be_bytes());
    }
    deltas_stream_with_record(record)
}

pub(crate) fn deltas_line_partition_stream() -> Vec<u8> {
    deltas_analytic_partition_stream(30, 9, 906, &[0.004, 0.005, 0.006, 0.0, 1.0, 0.0])
}

pub(crate) fn deltas_plane_partition_stream() -> Vec<u8> {
    deltas_analytic_partition_stream(
        50,
        6,
        907,
        &[0.001, 0.002, 0.003, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0],
    )
}

pub(crate) fn deltas_offset_surface_partition_stream() -> Vec<u8> {
    let mut surface = deltas_record(60, 12, 907);
    push_references(&mut surface, &[1; 5]);
    surface.push(b'+');
    surface.extend_from_slice(b"V");
    surface.push(1);
    push_references(&mut surface, &[6]);
    surface.extend_from_slice(&0.004_5f64.to_be_bytes());
    surface.extend_from_slice(&0xc2bc_928f_996e_0000u64.to_be_bytes());
    deltas_stream_with_record(surface)
}

/// A forward-sense geometry record of `tag` at xmt 12 with unit leading
/// references.
fn unlinked_geometry_record(tag: u8, len: usize, node_id: u32) -> Vec<u8> {
    let mut geometry = record(tag, len);
    put_ref(&mut geometry, 2, 12);
    geometry[4..8].copy_from_slice(&node_id.to_be_bytes());
    for at in [8, 10, 12, 14, 16] {
        put_ref(&mut geometry, at, 1);
    }
    geometry[18] = b'+';
    geometry
}

fn status_frame_compact_references(mut record: Vec<u8>, reference_offsets: &[usize]) -> Vec<u8> {
    for &offset in reference_offsets.iter().rev() {
        record.insert(offset + 2, 1);
    }
    record
}

fn deltas_stream_with_record(record: Vec<u8>) -> Vec<u8> {
    let mut stream = DELTAS_PREAMBLE.to_vec();
    stream.extend(record);
    stream
}

pub(crate) fn deltas_blend_surface_partition_stream() -> Vec<u8> {
    let mut blend = unlinked_geometry_record(56, 66, 908);
    blend[19] = b'R';
    put_ref(&mut blend, 20, 6);
    put_ref(&mut blend, 22, 6);
    put_ref(&mut blend, 24, 1);
    put_f64(&mut blend, 26, -0.004);
    put_f64(&mut blend, 34, 0.004);
    put_f64(&mut blend, 42, 1.0);
    put_f64(&mut blend, 50, 1.0);
    for at in [58, 60, 62, 64] {
        put_ref(&mut blend, at, 1);
    }
    deltas_stream_with_record(status_frame_compact_references(
        blend,
        &[8, 10, 12, 14, 16, 20, 22, 24, 58, 60, 62, 64],
    ))
}

pub(crate) fn deltas_trimmed_curve_partition_stream() -> Vec<u8> {
    let mut trim = unlinked_geometry_record(133, 85, 909);
    put_ref(&mut trim, 19, 9);
    put_f64(&mut trim, 69, 0.000_3);
    put_f64(&mut trim, 77, 0.000_7);
    deltas_stream_with_record(status_frame_compact_references(
        trim,
        &[8, 10, 12, 14, 16, 19],
    ))
}

pub(crate) fn deltas_surface_curve_partition_stream() -> Vec<u8> {
    let mut surface_curve = unlinked_geometry_record(137, 33, 910);
    put_ref(&mut surface_curve, 19, 6);
    put_ref(&mut surface_curve, 21, 9);
    put_ref(&mut surface_curve, 23, 9);
    put_f64(&mut surface_curve, 25, 0.000_02);
    deltas_stream_with_record(status_frame_compact_references(
        surface_curve,
        &[8, 10, 12, 14, 16, 19, 21, 23],
    ))
}

/// Point both the edge and fin topology records at geometry reference
/// `reference`.
fn link_partition_edge_and_fin(stream: &mut [u8], reference: u16) {
    for (kind, xmt, field) in [(16u8, 8u8, 24usize), (17, 7, 18)] {
        let record = find(stream, &[0, kind, 0, xmt]).expect("topology record");
        put_ref(stream, record + field, reference);
    }
}

pub(crate) fn circle_topology_partition_stream() -> Vec<u8> {
    let mut stream = topology_partition_stream();
    link_partition_edge_and_fin(&mut stream, 12);
    let mut circle = record(31, 99);
    put_ref(&mut circle, 2, 12);
    circle[18] = b'+';
    put_vec3(&mut circle, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut circle, 43, [0.0, 0.0, 1.0]);
    put_vec3(&mut circle, 67, [1.0, 0.0, 0.0]);
    put_f64(&mut circle, 91, 0.01);
    stream.extend(circle);
    stream
}

pub(crate) fn deltas_circle_partition_stream() -> Vec<u8> {
    deltas_analytic_partition_stream(
        31,
        12,
        908,
        &[0.001, 0.002, 0.003, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.025],
    )
}

pub(crate) fn ellipse_topology_partition_stream() -> Vec<u8> {
    let mut stream = topology_partition_stream();
    link_partition_edge_and_fin(&mut stream, 13);
    let mut ellipse = record(32, 107);
    put_ref(&mut ellipse, 2, 13);
    ellipse[18] = b'+';
    put_vec3(&mut ellipse, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut ellipse, 43, [0.0, 0.0, 1.0]);
    put_vec3(&mut ellipse, 67, [1.0, 0.0, 0.0]);
    put_f64(&mut ellipse, 91, 0.02);
    put_f64(&mut ellipse, 99, 0.01);
    stream.extend(ellipse);
    stream
}

pub(crate) fn deltas_ellipse_partition_stream() -> Vec<u8> {
    deltas_analytic_partition_stream(
        32,
        13,
        909,
        &[
            0.001, 0.002, 0.003, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.03, 0.012,
        ],
    )
}

pub(crate) fn cylinder_topology_partition_stream() -> Vec<u8> {
    linked_surface_stream(51, 99, |cylinder| {
        put_vec3(cylinder, 19, [0.0, 0.0, 0.0]);
        put_vec3(cylinder, 43, [0.0, 0.0, 1.0]);
        put_f64(cylinder, 67, 0.01);
        put_vec3(cylinder, 75, [1.0, 0.0, 0.0]);
    })
}

pub(crate) fn deltas_cylinder_partition_stream() -> Vec<u8> {
    deltas_analytic_partition_stream(
        51,
        12,
        910,
        &[0.001, 0.002, 0.003, 0.0, 1.0, 0.0, 0.025, 1.0, 0.0, 0.0],
    )
}

pub(crate) fn cone_topology_partition_stream() -> Vec<u8> {
    linked_surface_stream(52, 115, |cone| {
        put_vec3(cone, 19, [0.0, 0.0, 0.0]);
        put_vec3(cone, 43, [0.0, 0.0, 1.0]);
        put_f64(cone, 67, 0.01);
        put_f64(cone, 75, 0.0);
        put_f64(cone, 83, 1.0);
        put_vec3(cone, 91, [1.0, 0.0, 0.0]);
    })
}

pub(crate) fn deltas_cone_partition_stream() -> Vec<u8> {
    deltas_analytic_partition_stream(
        52,
        12,
        911,
        &[
            0.001,
            0.002,
            0.003,
            0.0,
            1.0,
            0.0,
            0.025,
            0.5,
            3.0f64.sqrt() / 2.0,
            1.0,
            0.0,
            0.0,
        ],
    )
}

pub(crate) fn sphere_topology_partition_stream() -> Vec<u8> {
    linked_surface_stream(53, 99, |sphere| {
        put_vec3(sphere, 19, [0.0, 0.0, 0.0]);
        put_f64(sphere, 43, 0.01);
        put_vec3(sphere, 51, [0.0, 0.0, 1.0]);
        put_vec3(sphere, 75, [1.0, 0.0, 0.0]);
    })
}

/// A body whose only face covers a whole sphere and therefore has no loop.
pub(crate) fn whole_sphere_partition_stream() -> Vec<u8> {
    let mut s = Vec::new();
    s.extend_from_slice(b"PS\x00\x00\x00/: TRANSMIT FILE (partition) created by modeller\x00\x00\x00\x0fSCH_TEST_1_9999\x00");

    let mut body = record(12, 24);
    put_ref(&mut body, 2, 2);
    s.extend_from_slice(&body);

    let mut shell = record(13, 24);
    put_ref(&mut shell, 2, 3);
    put_ref(&mut shell, 8, 1); // attributes
    put_ref(&mut shell, 10, 2); // body
    put_ref(&mut shell, 12, 1); // next shell
    put_ref(&mut shell, 14, 4); // first face
    put_ref(&mut shell, 16, 1); // sentinel
    put_ref(&mut shell, 18, 1); // sentinel
    put_ref(&mut shell, 20, 12); // region
    put_ref(&mut shell, 22, 1); // sentinel
    s.extend_from_slice(&shell);

    let mut face = record(14, 39);
    put_ref(&mut face, 2, 4);
    put_f64(&mut face, 10, 0.000_2); // 0.2 mm
    put_ref(&mut face, 18, 1); // next face
    put_ref(&mut face, 20, 1); // previous face
    put_ref(&mut face, 22, 1); // no loop
    put_ref(&mut face, 24, 3); // shell
    put_ref(&mut face, 26, 6); // sphere
    face[28] = b'+';
    s.extend_from_slice(&face);

    let mut sphere = record(53, 99);
    put_ref(&mut sphere, 2, 6);
    sphere[18] = b'+';
    put_vec3(&mut sphere, 19, [0.0, 0.0, 0.0]);
    put_f64(&mut sphere, 43, 0.01);
    put_vec3(&mut sphere, 51, [0.0, 0.0, 1.0]);
    put_vec3(&mut sphere, 75, [1.0, 0.0, 0.0]);
    s.extend_from_slice(&sphere);

    let mut region = record(19, 16);
    put_ref(&mut region, 2, 12);
    s.extend_from_slice(&region);
    s
}

pub(crate) fn deltas_sphere_partition_stream() -> Vec<u8> {
    deltas_analytic_partition_stream(
        53,
        12,
        912,
        &[0.001, 0.002, 0.003, 0.025, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0],
    )
}

pub(crate) fn swept_surface_topology_partition_stream() -> Vec<u8> {
    let mut stream = linked_surface_stream(67, 53, |swept| {
        put_ref(swept, 19, 40);
        put_vec3(swept, 21, [0.0, 0.0, 1.0]);
        put_f64(swept, 45, 0.02);
    });
    let mut section = record(30, 67);
    put_ref(&mut section, 2, 40);
    section[18] = b'+';
    put_vec3(&mut section, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut section, 43, [1.0, 0.0, 0.0]);
    stream.extend(section);
    stream
}

pub(crate) fn torus_topology_partition_stream() -> Vec<u8> {
    linked_surface_stream(54, 107, |torus| {
        put_vec3(torus, 19, [0.0, 0.0, 0.0]);
        put_vec3(torus, 43, [0.0, 0.0, 1.0]);
        put_f64(torus, 67, 0.03);
        put_f64(torus, 75, 0.01);
        put_vec3(torus, 83, [1.0, 0.0, 0.0]);
    })
}

pub(crate) fn deltas_torus_partition_stream() -> Vec<u8> {
    deltas_analytic_partition_stream(
        54,
        12,
        913,
        &[
            0.001, 0.002, 0.003, 0.0, 1.0, 0.0, 0.04, 0.015, 1.0, 0.0, 0.0,
        ],
    )
}

pub(crate) fn bspline_surface_replacement_partition_stream() -> Vec<u8> {
    let mut stream = bspline_partition_stream();
    push_bspline_surface_data(
        &mut stream,
        [60, 61, 62],
        [
            0.0, 0.0, 0.0, 0.0, 0.03, 0.0, 0.015, 0.0, 0.0, 0.015, 0.03, 0.0,
        ],
    );
    stream
}

/// A deltas B-spline wrapper record that points at `descriptor` and `data`.
fn deltas_bspline_wrapper_stream(
    type_code: u16,
    xmt: u16,
    node_id: u32,
    links: [u16; 2],
) -> Vec<u8> {
    let mut wrapper = deltas_record(type_code, xmt, node_id);
    push_references(&mut wrapper, &[1; 5]);
    wrapper.push(b'+');
    push_references(&mut wrapper, &links);
    deltas_stream_with_record(wrapper)
}

pub(crate) fn deltas_bspline_surface_wrapper_stream() -> Vec<u8> {
    deltas_bspline_wrapper_stream(124, 10, 914, [60, 61])
}

pub(crate) fn bspline_curve_replacement_partition_stream() -> Vec<u8> {
    let mut stream = bspline_partition_stream();
    push_bspline_curve_data(&mut stream, [70, 71, 72], [0.0, 0.0, 0.0, 0.02, 0.01, 0.0]);
    stream
}

pub(crate) fn deltas_bspline_curve_wrapper_stream() -> Vec<u8> {
    deltas_bspline_wrapper_stream(134, 50, 915, [70, 71])
}

pub(crate) fn mismatched_trimmed_topology_partition_stream() -> Vec<u8> {
    let mut stream = trimmed_topology_partition_stream();
    let point_vec = stream.len() - 85 - 40 + 16;
    put_vec3(&mut stream, point_vec, [0.000_5, 0.01, 0.0]);
    stream
}

pub(crate) fn partnered_trimmed_topology_partition_stream() -> Vec<u8> {
    let mut stream = trimmed_topology_partition_stream();
    let trim = find(&stream, &[0, 133, 0, 12]).expect("trimmed curve");
    put_f64(&mut stream, trim + 69, 0.000_75);
    put_f64(&mut stream, trim + 77, 0.000_25);
    let face = find(&stream, &[0, 14, 0, 4]).expect("first face");
    put_ref(&mut stream, face + 18, 20);
    let fin = find(&stream, &[0, 17, 0, 7]).expect("first fin");
    put_ref(&mut stream, fin + 14, 22);
    let first_point = find(&stream, &[0, 29, 0, 11]).expect("first point");
    put_vec3(&mut stream, first_point + 16, [0.000_25, 0.0, 0.0]);

    stream.extend(face_record(20, 0.000_2, [1, 4, 21, 3, 6]));
    stream.extend(loop_record(21, [22, 20, 1]));
    stream.extend(fin_record(22, [21, 22, 22, 23, 7, 8, 1], b'-'));

    let mut second_vertex = record(18, 28);
    put_ref(&mut second_vertex, 2, 23);
    put_ref(&mut second_vertex, 16, 24);
    put_f64(&mut second_vertex, 18, 0.000_1);
    stream.extend(second_vertex);

    let mut second_point = record(29, 40);
    put_ref(&mut second_point, 2, 24);
    put_vec3(&mut second_point, 16, [0.000_75, 0.0, 0.0]);
    stream.extend(second_point);
    stream
}

pub(crate) fn forward_trimmed_curve_chain_stream() -> Vec<u8> {
    let mut stream = trimmed_topology_partition_stream();
    let first = find(&stream, &[0, 133, 0, 12]).expect("first trimmed curve");
    put_ref(&mut stream, first + 19, 20);

    let mut second = record(133, 85);
    put_ref(&mut second, 2, 20);
    second[18] = b'+';
    put_ref(&mut second, 19, 9);
    put_f64(&mut second, 69, 0.000_25);
    put_f64(&mut second, 77, 0.000_75);
    stream.extend(second);
    stream
}

/// A wide pointer that names no record.
const WIDE_DANGLING: u32 = 40_000;

pub(crate) fn topology_with_extended_edge_curve_reference() -> Vec<u8> {
    let mut stream = topology_partition_stream();
    let curve = 40_009;
    let sites = [
        (record_offset(&stream, 30, 9) + 2, curve),
        (record_offset(&stream, 17, 7) + 18, curve),
        (record_offset(&stream, 16, 8) + 24, curve),
    ];
    rewrite_cells(&mut stream, &sites);
    stream
}

pub(crate) fn topology_with_extended_face_attribute_reference() -> Vec<u8> {
    let mut stream = topology_partition_stream();
    let face = record_offset(&stream, 14, 4);
    rewrite_cells(&mut stream, &[(face + 8, WIDE_DANGLING)]);
    stream
}

pub(crate) fn topology_with_extended_edge_attribute_reference() -> Vec<u8> {
    let mut stream = topology_partition_stream();
    let edge = record_offset(&stream, 16, 8);
    rewrite_cells(&mut stream, &[(edge + 8, WIDE_DANGLING)]);
    stream
}

/// The shell, loop, fin, vertex, and point identities and every reference to
/// them in four-byte cells.
pub(crate) fn topology_with_extended_internal_topology_references() -> Vec<u8> {
    super::test_streams::widen_topology_xmts(&topology_partition_stream(), |xmt| {
        matches!(xmt, 3 | 5 | 7 | 10 | 11)
    })
}

pub(crate) fn topology_with_fully_extended_geometry_headers() -> Vec<u8> {
    let mut stream = topology_partition_stream();
    for (tag, xmt) in [(50, 6), (30, 9)] {
        fully_extend_common_header(&mut stream, [0, tag, 0, xmt]);
    }
    stream
}

pub(crate) fn topology_with_escaped_geometry_envelopes() -> Vec<u8> {
    let mut stream = topology_partition_stream();
    for marker in [[0, 50, 0, 6], [0, 30, 0, 9]] {
        let record = find(&stream, &marker).expect("geometry record");
        stream.insert(record + 2, 0xff);
    }
    stream
}

pub(crate) fn offset_surface_with_fully_extended_common_header() -> Vec<u8> {
    let mut stream = offset_surface_topology_partition_stream();
    fully_extend_common_header(&mut stream, [0, 60, 0, 12]);
    stream
}

/// Give the five common-header pointers after the identity of the record
/// that starts with `marker` the four-byte cell of a wide pointer.
pub(crate) fn fully_extend_common_header(stream: &mut Vec<u8>, marker: [u8; 4]) {
    let record = find(stream, &marker).expect("compact geometry record");
    let sites = [0, 1, 2, 3, 4].map(|index| (record + 8 + index * 2, WIDE_DANGLING));
    rewrite_cells(stream, &sites);
}
