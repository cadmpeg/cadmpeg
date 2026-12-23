// SPDX-License-Identifier: Apache-2.0
//! Host layout and byte fixtures for the shared NURBS tests.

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
