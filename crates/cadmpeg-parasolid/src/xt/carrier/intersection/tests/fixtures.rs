// SPDX-License-Identifier: Apache-2.0
//! Host layout and byte fixtures for the shared intersection tests.

use crate::pointer;
use crate::xmt::NonNullXmt;
use crate::xt::framing::{read_sequence_at, read_xmt, skip_sequence_at};
use crate::xt::layout::{ChartLayout, NurbsLayout};
use crate::xt::node_kind::NodeKind;
use crate::xt::record::FixedLayout;

/// Parasolid `MEMBER_OF_FEATURE` record tag.
const MEMBER_OF_FEATURE: u8 = 91;

/// Attribute-field offset of the fixed topology records that carry one.
const TOPOLOGY_ATTRIBUTES: usize = 8;

/// Attribute-field offset of a fin record.
const FIN_ATTRIBUTES: usize = 4;

/// Attribute-field offset of the analytic common header.
const ANALYTIC_ATTRIBUTES: usize = 8;

/// The fixed-record boundaries the intersection fixtures were built against.
pub(super) struct FixtureLayout;

impl FixedLayout for FixtureLayout {
    fn kind(&self, tag: u8) -> Option<u16> {
        NodeKind::try_from(tag)
            .ok()
            .map(|kind| u16::from(kind.code()))
    }

    fn fixed_len(&self, kind: u16) -> Option<usize> {
        Some(match u8::try_from(kind).ok()? {
            12 | 13 => 24,
            14 => 39,
            15 => 16,
            16 => 32,
            17 => 23,
            18 => 28,
            19 => 16,
            29 => 40,
            30 => 67,
            31 => 99,
            32 => 107,
            38 => 31,
            50 => 91,
            51 => 99,
            52 => 115,
            53 => 99,
            54 => 107,
            56 => 66,
            60 => 31,
            67 => 53,
            68 => 165,
            124 => 23,
            133 => 85,
            134 => 23,
            137 => 33,
            _ => return None,
        })
    }

    fn payload_shift(
        &self,
        stream: &[u8],
        at: usize,
        kind: u16,
        header_shift: usize,
    ) -> Option<usize> {
        let kind = NodeKind::try_from(u8::try_from(kind).ok()?).ok()?;
        payload_shift(stream, at, kind, header_shift)
    }

    fn record_base(&self, kind: u16) -> Option<usize> {
        Some(match NodeKind::try_from(u8::try_from(kind).ok()?).ok()? {
            NodeKind::Face
            | NodeKind::Edge
            | NodeKind::Shell
            | NodeKind::Loop
            | NodeKind::Vertex
            | NodeKind::Point => TOPOLOGY_ATTRIBUTES,
            NodeKind::Fin => FIN_ATTRIBUTES,
            _ => return None,
        })
    }

    fn analytic_base(&self) -> usize {
        ANALYTIC_ATTRIBUTES
    }

    fn schema_declaration_at(&self, stream: &[u8], at: usize) -> bool {
        self.schema_declaration_end(stream, at).is_some()
    }

    fn schema_declaration_end(&self, stream: &[u8], at: usize) -> Option<usize> {
        intersection_data_schema_header_end(stream, at)
    }

    fn nurbs(&self) -> NurbsLayout {
        NurbsLayout::default()
    }

    fn chart(&self) -> ChartLayout {
        ChartLayout { preamble_len: 52 }
    }

    fn boundary_override(&self, stream: &[u8], at: usize) -> bool {
        if self.schema_declaration_at(stream, at) {
            return true;
        }
        let Some(&tag) = at.checked_add(1).and_then(|position| stream.get(position)) else {
            return false;
        };
        tag == MEMBER_OF_FEATURE && member_of_feature_frame(stream, at)
    }
}

/// Type-38 first-use edit adding the support-UV `intersection_data` pointer.
/// The terminal ASCII `Z` ends the declaration; index data follows it.
pub(super) const TYPE_38_SCHEMA_HEADER: &[u8] = &[
    0x00, 0x26, 0x0c, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x41, 0x11,
    0x69, 0x6e, 0x74, 0x65, 0x72, 0x73, 0x65, 0x63, 0x74, 0x69, 0x6f, 0x6e, 0x5f, 0x64, 0x61, 0x74,
    0x61, 0x00, 0xcc, 0x00, 0x01, 0x5a,
];

/// The end offset of the complete type-38 schema header at `offset`.
fn intersection_data_schema_header_end(stream: &[u8], offset: usize) -> Option<usize> {
    let end = offset.checked_add(TYPE_38_SCHEMA_HEADER.len())?;
    (stream.get(offset..end) == Some(TYPE_38_SCHEMA_HEADER)).then_some(end)
}

/// Return whether a complete `MEMBER_OF_FEATURE` frame with a non-null owner
/// starts at `pos`.
fn member_of_feature_frame(stream: &[u8], pos: usize) -> bool {
    let frame = |identity_at: usize| -> Option<()> {
        let (xmt, extra) = read_xmt(stream, identity_at)?;
        NonNullXmt::try_from(xmt).ok()?;
        let mut at = identity_at.checked_add(2 + extra + 4)?;
        let references = read_sequence_at::<6>(stream, &mut at)?;
        NonNullXmt::try_from(references[1]).ok()?;
        stream.get(pos..at).map(|_| ())
    };
    let identity_at = pos + 2;
    frame(identity_at).is_some()
        || (stream.get(identity_at) == Some(&0xff) && frame(identity_at + 1).is_some())
}

fn payload_shift(stream: &[u8], pos: usize, kind: NodeKind, header_shift: usize) -> Option<usize> {
    if kind == NodeKind::Face {
        let mut at = pos + TOPOLOGY_ATTRIBUTES + header_shift;
        let start = at;
        pointer::read_at(stream, &mut at)?;
        at += 8;
        skip_sequence_at(stream, &mut at, 5)?;
        at += 1;
        skip_sequence_at(stream, &mut at, 5)?;
        return Some(at - start - 31);
    }
    if kind == NodeKind::Edge {
        let mut at = pos + TOPOLOGY_ATTRIBUTES + header_shift;
        let start = at;
        pointer::read_at(stream, &mut at)?;
        at += 8;
        skip_sequence_at(stream, &mut at, 7)?;
        return Some(at - start - 24);
    }
    let (offset, before, trailing_bytes, after) = match kind {
        NodeKind::Shell => (TOPOLOGY_ATTRIBUTES, 8, 0, 0),
        NodeKind::Loop => (TOPOLOGY_ATTRIBUTES, 4, 0, 0),
        NodeKind::Fin => (FIN_ATTRIBUTES, 9, 1, 0),
        NodeKind::Vertex => (TOPOLOGY_ATTRIBUTES, 5, 8, 1),
        NodeKind::Point => (TOPOLOGY_ATTRIBUTES, 4, 24, 0),
        _ => (0, 0, 0, 0),
    };
    if before != 0 {
        let mut at = pos + offset + header_shift;
        let start = at;
        skip_sequence_at(stream, &mut at, before)?;
        at += trailing_bytes;
        skip_sequence_at(stream, &mut at, after)?;
        let compact = before * 2 + trailing_bytes + after * 2;
        return Some(at - start - compact);
    }
    let compact_kind = matches!(
        kind,
        NodeKind::Line
            | NodeKind::Circle
            | NodeKind::Ellipse
            | NodeKind::Intersection
            | NodeKind::Plane
            | NodeKind::Cylinder
            | NodeKind::Cone
            | NodeKind::Sphere
            | NodeKind::Torus
            | NodeKind::SweptSurface
            | NodeKind::SpunSurface
            | NodeKind::BlendSurface
            | NodeKind::OffsetSurface
            | NodeKind::BSurface
            | NodeKind::TrimmedCurve
            | NodeKind::BCurve
            | NodeKind::SpCurve
    );
    if !compact_kind {
        return Some(0);
    }
    let mut at = pos + ANALYTIC_ATTRIBUTES + header_shift;
    let start = at;
    skip_sequence_at(stream, &mut at, 5)?;
    matches!(stream.get(at), Some(b'+' | b'-')).then_some(())?;
    at += 1;
    let common_extra = at - start - 11;
    let tail_start = at;
    match kind {
        NodeKind::Intersection => {
            skip_sequence_at(stream, &mut at, 6)?;
        }
        NodeKind::BlendSurface => {
            at += 1;
            skip_sequence_at(stream, &mut at, 3)?;
        }
        NodeKind::OffsetSurface => {
            at += 2;
            pointer::read_at(stream, &mut at)?;
        }
        NodeKind::SweptSurface => {
            pointer::read_at(stream, &mut at)?;
            at += 32;
        }
        NodeKind::SpunSurface => {
            pointer::read_at(stream, &mut at)?;
            at += 144;
        }
        NodeKind::BSurface | NodeKind::BCurve => {
            skip_sequence_at(stream, &mut at, 2)?;
        }
        NodeKind::TrimmedCurve => {
            pointer::read_at(stream, &mut at)?;
        }
        NodeKind::SpCurve => {
            skip_sequence_at(stream, &mut at, 3)?;
        }
        _ => {}
    }
    let compact_tail_len = match kind {
        NodeKind::Intersection => 12,
        NodeKind::BlendSurface => 7,
        NodeKind::OffsetSurface => 4,
        NodeKind::SweptSurface => 34,
        NodeKind::SpunSurface => 146,
        NodeKind::BSurface | NodeKind::BCurve => 4,
        NodeKind::TrimmedCurve => 2,
        NodeKind::SpCurve => 6,
        _ => 0,
    };
    Some(common_extra + at - tail_start - compact_tail_len)
}

/// Write a big-endian `f64` at `at`.
pub(super) fn put_f64(record: &mut [u8], at: usize, value: f64) {
    record[at..at + 8].copy_from_slice(&value.to_be_bytes());
}

/// Write a big-endian reference at `at`.
pub(super) fn put_ref(record: &mut [u8], at: usize, reference: u16) {
    record[at..at + 2].copy_from_slice(&reference.to_be_bytes());
}

/// Write a big-endian three-vector at `at`.
pub(super) fn put_vec3(record: &mut [u8], at: usize, xyz: [f64; 3]) {
    for (index, value) in xyz.into_iter().enumerate() {
        put_f64(record, at + index * 8, value);
    }
}

/// One fixed-length record: a `00 <tag>` header then zeroed payload the caller
/// fills at the documented offsets.
pub(super) fn record(tag: u8, len: usize) -> Vec<u8> {
    let mut record = [u8::default()].repeat(len);
    record[0] = 0x00;
    record[1] = tag;
    record
}

pub(super) fn topology_partition_stream() -> Vec<u8> {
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
    put_ref(&mut face, 22, 5); // loop
    put_ref(&mut face, 24, 3); // shell
    put_ref(&mut face, 26, 6); // plane
    face[28] = b'+';
    s.extend_from_slice(&face);

    let mut loop_ = record(15, 16);
    put_ref(&mut loop_, 2, 5);
    put_ref(&mut loop_, 10, 7); // fin
    put_ref(&mut loop_, 12, 4); // face
    put_ref(&mut loop_, 14, 1); // next loop
    s.extend_from_slice(&loop_);

    let mut fin = record(17, 23);
    put_ref(&mut fin, 2, 7);
    put_ref(&mut fin, 6, 5); // loop
    put_ref(&mut fin, 8, 7); // next (one-fin ring)
    put_ref(&mut fin, 10, 7); // previous
    put_ref(&mut fin, 12, 10); // vertex
    put_ref(&mut fin, 14, 1); // no partner fin
    put_ref(&mut fin, 16, 8); // edge
    put_ref(&mut fin, 18, 9); // curve
    fin[22] = b'+';
    s.extend_from_slice(&fin);

    let mut edge = record(16, 32);
    put_ref(&mut edge, 2, 8);
    put_f64(&mut edge, 10, 0.000_3); // 0.3 mm
    put_ref(&mut edge, 18, 7); // fin
    put_ref(&mut edge, 24, 9); // curve
    s.extend_from_slice(&edge);

    let mut plane = record(50, 91);
    put_ref(&mut plane, 2, 6);
    plane[18] = b'+';
    put_vec3(&mut plane, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut plane, 43, [0.0, 0.0, 1.0]);
    put_vec3(&mut plane, 67, [1.0, 0.0, 0.0]);
    s.extend_from_slice(&plane);

    let mut line = record(30, 67);
    put_ref(&mut line, 2, 9);
    line[18] = b'+';
    put_vec3(&mut line, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut line, 43, [1.0, 0.0, 0.0]);
    s.extend_from_slice(&line);

    let mut vertex = record(18, 28);
    put_ref(&mut vertex, 2, 10);
    put_ref(&mut vertex, 16, 11); // point
    put_f64(&mut vertex, 18, 0.000_1); // 0.1 mm
    s.extend_from_slice(&vertex);

    let mut region = record(19, 16);
    put_ref(&mut region, 2, 12);
    s.extend_from_slice(&region);

    let mut point = record(29, 40);
    put_ref(&mut point, 2, 11);
    put_vec3(&mut point, 16, [0.01, 0.02, 0.03]);
    s.extend_from_slice(&point);
    s
}

pub(super) fn charted_intersection_curve_topology_partition_stream() -> Vec<u8> {
    let mut stream = topology_partition_stream();
    for (tag, xmt, offset) in [(16, 8, 24), (17, 7, 18)] {
        let marker = [0, tag, 0, xmt];
        let record = stream
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("topology record");
        put_ref(&mut stream, record + offset, 12);
    }

    let mut intersection = record(38, 31);
    put_ref(&mut intersection, 2, 12);
    put_ref(&mut intersection, 8, 1);
    intersection[18] = b'+';
    for (index, reference) in [6, 1, 20, 21, 22, 23].into_iter().enumerate() {
        put_ref(&mut intersection, 19 + index * 2, reference);
    }
    stream.extend(intersection);

    let mut chart = record(40, 108);
    chart[2..6].copy_from_slice(&2u32.to_be_bytes());
    put_ref(&mut chart, 6, 20);
    put_f64(&mut chart, 8, 0.0);
    put_f64(&mut chart, 16, 1.0);
    chart[24..28].copy_from_slice(&2u32.to_be_bytes());
    put_f64(&mut chart, 28, 0.000_01);
    put_f64(&mut chart, 36, 0.001);
    put_f64(&mut chart, 44, -31_415_800_000_000.0);
    put_f64(&mut chart, 52, -31_415_800_000_000.0);
    put_vec3(&mut chart, 60, [0.0, 0.0, 0.0]);
    put_vec3(&mut chart, 84, [0.01, 0.0, 0.0]);
    stream.extend(chart);

    for (xmt, point) in [(21, [0.0, 0.0, 0.0]), (22, [0.01, 0.0, 0.0])] {
        let mut term = record(41, 34);
        term[2..6].copy_from_slice(&1u32.to_be_bytes());
        put_ref(&mut term, 6, xmt);
        term[8..10].copy_from_slice(b"L?");
        put_vec3(&mut term, 10, point);
        stream.extend(term);
    }

    let mut uv = record(204, 41);
    uv[2..6].copy_from_slice(&4u32.to_be_bytes());
    put_ref(&mut uv, 6, 23);
    uv[8] = 2;
    for (index, value) in [0.0, 0.0, 0.01, 0.0].into_iter().enumerate() {
        put_f64(&mut uv, 9 + index * 8, value);
    }
    stream.extend(uv);
    stream
}

pub(super) fn charted_intersection_with_edge_endpoint_witnesses_stream() -> Vec<u8> {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let first_fin = stream
        .windows(4)
        .position(|window| window == [0, 17, 0, 7])
        .expect("first fin record");
    put_ref(&mut stream, first_fin + 8, 13);
    put_ref(&mut stream, first_fin + 10, 13);
    let first_point = stream
        .windows(4)
        .position(|window| window == [0, 29, 0, 11])
        .expect("first point record");
    put_vec3(&mut stream, first_point + 16, [0.01, 0.0, 0.0]);

    let mut second_fin = record(17, 23);
    put_ref(&mut second_fin, 2, 13);
    put_ref(&mut second_fin, 6, 5);
    put_ref(&mut second_fin, 8, 7);
    put_ref(&mut second_fin, 10, 7);
    put_ref(&mut second_fin, 12, 14);
    put_ref(&mut second_fin, 14, 1);
    put_ref(&mut second_fin, 16, 8);
    put_ref(&mut second_fin, 18, 12);
    second_fin[22] = b'+';
    stream.extend(second_fin);

    let mut second_vertex = record(18, 28);
    put_ref(&mut second_vertex, 2, 14);
    put_ref(&mut second_vertex, 16, 15);
    put_f64(&mut second_vertex, 18, 0.000_1);
    stream.extend(second_vertex);

    let mut second_point = record(29, 40);
    put_ref(&mut second_point, 2, 15);
    put_vec3(&mut second_point, 16, [0.0, 0.0, 0.0]);
    stream.extend(second_point);
    stream
}

/// Replace the chart and both count1 LIMIT rows with the same complete ext11 states.
fn replace_intersection_hvec_storage(stream: &mut Vec<u8>, chart: usize, entries: Vec<u8>) {
    assert_eq!(entries.len(), 2 * 88);
    for (xmt, index) in [(22_u8, 1_usize), (21, 0)] {
        let term = stream
            .windows(8)
            .position(|w| w == [0, 41, 0, 0, 0, 1, 0, xmt])
            .expect("LIMIT row");
        stream.splice(
            term + 10..term + 34,
            entries[index * 88..(index + 1) * 88].iter().copied(),
        );
    }
    stream.splice(chart + 60..chart + 108, entries);
}

pub(super) fn ext11_charted_intersection_curve_stream() -> Vec<u8> {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let chart = stream
        .windows(8)
        .position(|window| window == [0, 40, 0, 0, 0, 2, 0, 20])
        .expect("chart record");
    let mut entries = [0u8; 2 * 11 * 8].to_vec();
    for (index, point) in [[0.0, 0.0, 0.0], [0.01, 0.0, 0.0]].into_iter().enumerate() {
        let at = index * 88;
        put_vec3(&mut entries, at, point);
        put_vec3(&mut entries, at + 56, [1.0, 0.0, 0.0]);
        put_f64(&mut entries, at + 80, [2.0, 5.0][index]);
    }
    replace_intersection_hvec_storage(&mut stream, chart, entries);
    stream
}

pub(super) fn two_support_charted_intersection_curve_stream() -> Vec<u8> {
    two_support_charted_intersection_curve_stream_with_second_plane_axis([1.0, 0.0, 0.0])
}

fn two_support_charted_intersection_curve_stream_with_second_plane_axis(
    second_plane_axis: [f64; 3],
) -> Vec<u8> {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    put_ref(&mut stream, intersection + 21, 13);

    let uv = stream
        .windows(8)
        .position(|window| window == [0, 204, 0, 0, 0, 4, 0, 23])
        .expect("UV record");
    stream[uv + 2..uv + 6].copy_from_slice(&8u32.to_be_bytes());
    stream[uv + 8] = 4;
    let mut values = [0u8; 8 * 8].to_vec();
    for (index, value) in [0.0, 0.0, 0.0, 0.0, 0.01, 0.0, 0.01, 0.0]
        .into_iter()
        .enumerate()
    {
        put_f64(&mut values, index * 8, value);
    }
    stream.splice(uv + 9..uv + 41, values);

    let mut second_plane = record(50, 91);
    put_ref(&mut second_plane, 2, 13);
    second_plane[18] = b'+';
    put_vec3(&mut second_plane, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut second_plane, 43, [0.0, 1.0, 0.0]);
    put_vec3(&mut second_plane, 67, second_plane_axis);
    stream.extend(second_plane);
    stream
}

pub(super) fn blend_bound_charted_intersection_curve_stream() -> Vec<u8> {
    let mut stream = two_support_charted_intersection_curve_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    put_ref(&mut stream, intersection + 21, 14);

    let mut bridge = record(59, 24);
    put_ref(&mut bridge, 2, 14);
    bridge[4..8].copy_from_slice(&9u32.to_be_bytes());
    for at in [8, 10, 12, 14, 16] {
        put_ref(&mut bridge, at, 1);
    }
    bridge[18] = b'+';
    put_ref(&mut bridge, 19, 0);
    put_ref(&mut bridge, 21, 13);
    stream.extend(bridge);
    stream
}

/// The `(deltas)` prologue of a test stream.
const DELTAS_PREAMBLE: &[u8] =
    b"PS\x00\x00\x00,: TRANSMIT FILE (deltas) created by modeller\x00\x00\x00\x0fSCH_TEST_1_9999\x00";

/// A Deltas stream whose type-38 declaration precedes a status-framed
/// INTERSECTION and one compact instance.
pub(super) fn deltas_intersection_curve_stream() -> Vec<u8> {
    let mut stream = DELTAS_PREAMBLE.to_vec();
    stream.extend_from_slice(crate::xt::layout_profile::TYPE_38_SCHEMA_HEADER);
    stream.extend_from_slice(&12u16.to_be_bytes());
    stream.extend_from_slice(&7u32.to_be_bytes());
    for reference in [1u16, 1, 1, 1, 1] {
        stream.extend_from_slice(&reference.to_be_bytes());
        stream.push(1);
    }
    stream.push(b'-');
    for reference in [6u16, 7] {
        stream.extend_from_slice(&reference.to_be_bytes());
        stream.push(1);
    }
    for reference in [15u16, 14, 13] {
        stream.extend_from_slice(&reference.to_be_bytes());
        stream.push(0);
    }
    stream.extend_from_slice(&[0, 1, 1]);

    stream.push(0x5a);
    stream.extend_from_slice(&12u16.to_be_bytes());
    stream.extend_from_slice(&7u32.to_be_bytes());
    for reference in [1u16, 1, 1, 1, 1] {
        stream.extend_from_slice(&reference.to_be_bytes());
    }
    stream.push(b'+');
    for reference in [6u16, 6, 1, 1, 1, 1] {
        stream.extend_from_slice(&reference.to_be_bytes());
    }
    stream
}
