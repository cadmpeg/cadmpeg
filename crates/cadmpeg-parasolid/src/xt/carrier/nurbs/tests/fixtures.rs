// SPDX-License-Identifier: Apache-2.0
//! Host layout and byte fixtures for the shared NURBS tests.

use crate::pointer;
use crate::test_support::encoded_xmt;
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

/// The fixed-record boundaries the NURBS fixtures were built against.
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
        NurbsLayout {
            surface_u_periodic: 4,
            surface_v_periodic: 5,
            surface_u_degree: 6,
            surface_v_degree: 8,
            surface_u_pole_count: 10,
            surface_v_pole_count: 14,
            surface_u_knot_type: 18,
            surface_v_knot_type: 19,
            surface_u_distinct_knot_count: 20,
            surface_v_distinct_knot_count: 24,
            surface_rational: 28,
            surface_dimension: 32,
            surface_short_probe: 44,
            surface_short_payload: 46,
            surface_references: 34,
            surface_u_multiplicity: 36,
            surface_v_multiplicity: 38,
            surface_u_knots: 40,
            surface_v_knots: 42,
            surface_reference_end: 54,
            curve_len: 21,
            curve_degree: 4,
            curve_pole_count: 6,
            curve_dimension: 10,
            curve_distinct_knot_count: 12,
            curve_knot_type: 16,
            curve_periodic: 17,
            curve_compact_lane: 23,
            surface_payload_tag: 125,
            curve_payload_tag: 135,
        }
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
const TYPE_38_SCHEMA_HEADER: &[u8] = &[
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

pub(super) fn be_f64(v: f64) -> [u8; 8] {
    v.to_be_bytes()
}

pub(super) fn put_f64(record: &mut [u8], at: usize, value: f64) {
    record[at..at + 8].copy_from_slice(&be_f64(value));
}

pub(super) fn put_ref(record: &mut [u8], at: usize, reference: u16) {
    record[at..at + 2].copy_from_slice(&reference.to_be_bytes());
}

/// One fixed-length record: a `00 <tag>` header then zeroed payload the caller
/// fills at the documented offsets.
pub(super) fn record(tag: u8, len: usize) -> Vec<u8> {
    let mut record = [u8::default()].repeat(len);
    record[0] = 0x00;
    record[1] = tag;
    record
}

pub(super) fn bspline_partition_stream() -> Vec<u8> {
    let mut s = Vec::new();
    s.extend_from_slice(
        b"PS\x00\x00\x00\x1b: TRANSMIT FILE (partition)\x00\x00\x00\x0fSCH_TEST_1_9999\x00",
    );
    let mut surface = record(124, 23);
    put_ref(&mut surface, 2, 10);
    surface[18] = b'+';
    put_ref(&mut surface, 19, 20);
    put_ref(&mut surface, 21, 21);
    s.extend(surface);

    let mut descriptor = record(126, 49);
    put_ref(&mut descriptor, 2, 20);
    put_ref(&mut descriptor, 6, 1);
    put_ref(&mut descriptor, 8, 1);
    put_ref(&mut descriptor, 12, 2);
    put_ref(&mut descriptor, 16, 2);
    descriptor[18] = 5;
    descriptor[19] = 5;
    descriptor[20..24].copy_from_slice(&2u32.to_be_bytes());
    descriptor[24..28].copy_from_slice(&2u32.to_be_bytes());
    put_ref(&mut descriptor, 32, 3);
    for (index, reference) in [22, 30, 31, 32, 33].into_iter().enumerate() {
        put_ref(&mut descriptor, 34 + index * 3, reference);
    }
    s.extend(descriptor);

    let mut data = record(125, 97 + 12 * 8);
    put_ref(&mut data, 2, 21);
    data[90] = b'+';
    data[91..95].copy_from_slice(&12u32.to_be_bytes());
    put_ref(&mut data, 95, 22);
    for (index, value) in [
        0.0, 0.0, 0.0, 0.0, 0.02, 0.0, 0.01, 0.0, 0.0, 0.01, 0.02, 0.0,
    ]
    .into_iter()
    .enumerate()
    {
        put_f64(&mut data, 97 + index * 8, value);
    }
    s.extend(data);

    for (tag, reference, values) in [(127, 30, vec![2u16, 2]), (127, 31, vec![2, 2])] {
        let mut array = record(tag, 8 + values.len() * 2);
        array[4..6].copy_from_slice(
            &(u16::try_from(values.len()).expect("fixture value fits u16")).to_be_bytes(),
        );
        put_ref(&mut array, 6, reference);
        for (index, value) in values.into_iter().enumerate() {
            put_ref(&mut array, 8 + index * 2, value);
        }
        s.extend(array);
    }
    for reference in [32, 33] {
        let mut array = record(128, 8 + 2 * 8);
        array[4..6].copy_from_slice(&2u16.to_be_bytes());
        put_ref(&mut array, 6, reference);
        put_f64(&mut array, 8, 0.0);
        put_f64(&mut array, 16, 1.0);
        s.extend(array);
    }

    let mut curve = record(134, 23);
    put_ref(&mut curve, 2, 50);
    curve[18] = b'+';
    put_ref(&mut curve, 19, 40);
    put_ref(&mut curve, 21, 41);
    s.extend(curve);
    let mut curve_descriptor = record(136, 30);
    put_ref(&mut curve_descriptor, 2, 40);
    put_ref(&mut curve_descriptor, 4, 1);
    put_ref(&mut curve_descriptor, 8, 2);
    put_ref(&mut curve_descriptor, 10, 3);
    put_ref(&mut curve_descriptor, 14, 2);
    curve_descriptor[16] = 5;
    for (index, reference) in [44, 42, 43].into_iter().enumerate() {
        put_ref(&mut curve_descriptor, 21 + index * 3, reference);
    }
    s.extend(curve_descriptor);
    let mut curve_data = record(135, 15 + 6 * 8);
    put_ref(&mut curve_data, 2, 41);
    curve_data[9..13].copy_from_slice(&6u32.to_be_bytes());
    put_ref(&mut curve_data, 13, 44);
    for (index, value) in [0.0, 0.0, 0.0, 0.02, 0.0, 0.0].into_iter().enumerate() {
        put_f64(&mut curve_data, 15 + index * 8, value);
    }
    s.extend(curve_data);
    for (tag, reference) in [(127, 42), (128, 43)] {
        let mut array = record(tag, if tag == 127 { 12 } else { 24 });
        array[4..6].copy_from_slice(&2u16.to_be_bytes());
        put_ref(&mut array, 6, reference);
        if tag == 127 {
            put_ref(&mut array, 8, 2);
            put_ref(&mut array, 10, 2);
        } else {
            put_f64(&mut array, 8, 0.0);
            put_f64(&mut array, 16, 1.0);
        }
        s.extend(array);
    }
    s
}

pub(super) fn extended_bspline_surface_stream() -> Vec<u8> {
    let descriptor_ref = 40_000u32;
    let payload_ref = 40_001u32;
    let support_refs = [40_010u32, 40_011, 40_012, 40_013];

    let mut stream = Vec::new();
    let mut wrapper = record(124, 19);
    put_ref(&mut wrapper, 2, 10);
    wrapper[18] = b'+';
    stream.extend(wrapper);
    stream.extend(encoded_xmt(descriptor_ref));
    stream.extend(encoded_xmt(payload_ref));

    let xmt = encoded_xmt(descriptor_ref);
    let shift = xmt.len() - 2;
    let encoded_payload_ref = encoded_xmt(payload_ref);
    let mut descriptor = [0u8].repeat(56 + shift + encoded_payload_ref.len());
    descriptor[..2].copy_from_slice(&126u16.to_be_bytes());
    descriptor[2..2 + xmt.len()].copy_from_slice(&xmt);
    put_ref(&mut descriptor, 6 + shift, 1);
    put_ref(&mut descriptor, 8 + shift, 1);
    put_ref(&mut descriptor, 12 + shift, 2);
    put_ref(&mut descriptor, 16 + shift, 2);
    descriptor[18 + shift] = 5;
    descriptor[19 + shift] = 5;
    descriptor[20 + shift..24 + shift].copy_from_slice(&2u32.to_be_bytes());
    descriptor[24 + shift..28 + shift].copy_from_slice(&2u32.to_be_bytes());
    let mut at = 34 + shift;
    for reference in [
        40_009,
        support_refs[0],
        support_refs[1],
        support_refs[2],
        support_refs[3],
    ] {
        let encoded = encoded_xmt(reference);
        descriptor[at..at + encoded.len()].copy_from_slice(&encoded);
        at += encoded.len();
    }
    assert_eq!(at, 54 + shift);
    put_ref(&mut descriptor, 54 + shift, 125);
    descriptor[56 + shift..].copy_from_slice(&encoded_payload_ref);
    stream.extend(descriptor);

    let xmt = encoded_xmt(payload_ref);
    let shift = xmt.len() - 2;
    let first = encoded_xmt(40_009);
    let data_at = 95 + shift + first.len();
    let mut payload = [0u8].repeat(data_at + 12 * 8);
    payload[..2].copy_from_slice(&125u16.to_be_bytes());
    payload[2..2 + xmt.len()].copy_from_slice(&xmt);
    payload[90 + shift] = b'+';
    payload[91 + shift..95 + shift].copy_from_slice(&12u32.to_be_bytes());
    payload[95 + shift..data_at].copy_from_slice(&first);
    for (index, value) in [
        0.0, 0.0, 0.0, 0.0, 0.02, 0.0, 0.01, 0.0, 0.0, 0.01, 0.02, 0.0,
    ]
    .into_iter()
    .enumerate()
    {
        put_f64(&mut payload, data_at + index * 8, value);
    }
    stream.extend(payload);

    for (tag, reference, values) in [
        (127, support_refs[0], vec![2u16, 2]),
        (127, support_refs[1], vec![2, 2]),
    ] {
        let reference = encoded_xmt(reference);
        let mut array = record(tag, 6 + reference.len() + values.len() * 2);
        array[4..6].copy_from_slice(
            &(u16::try_from(values.len()).expect("fixture value fits u16")).to_be_bytes(),
        );
        array[6..6 + reference.len()].copy_from_slice(&reference);
        for (index, value) in values.into_iter().enumerate() {
            put_ref(&mut array, 6 + reference.len() + index * 2, value);
        }
        stream.extend(array);
    }
    for reference in [support_refs[2], support_refs[3]] {
        let reference = encoded_xmt(reference);
        let mut array = record(128, 6 + reference.len() + 16);
        array[4..6].copy_from_slice(&2u16.to_be_bytes());
        array[6..6 + reference.len()].copy_from_slice(&reference);
        put_f64(&mut array, 6 + reference.len(), 0.0);
        put_f64(&mut array, 14 + reference.len(), 1.0);
        stream.extend(array);
    }
    stream
}
