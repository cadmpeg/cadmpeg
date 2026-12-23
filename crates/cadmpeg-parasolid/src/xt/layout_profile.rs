// SPDX-License-Identifier: Apache-2.0
//! The shared Parasolid fixed-record layout profile.
//!
//! The profile is the fixed-record projection of the XT schemas that transmit
//! streams declare. It implements [`FixedLayout`] over the generated
//! `crate::layout` values so every host that carries those streams reads one
//! profile.

use crate::layout::analytic_common_header as analytic;
use crate::layout::chart_s_preamble;
use crate::layout::circle_payload as circle;
use crate::layout::cone_payload as cone;
use crate::layout::cylinder_payload as cylinder;
use crate::layout::edge_node as edge;
use crate::layout::ellipse_payload as ellipse;
use crate::layout::face_node as face;
use crate::layout::fin_node as fin;
use crate::layout::intersection_type_38 as intersection;
use crate::layout::line_payload as line;
use crate::layout::loop_node;
use crate::layout::nurbs_curve_descriptor_prefix as curve_desc;
use crate::layout::nurbs_surface_descriptor_prefix as surf_desc;
use crate::layout::offset_surf_payload as offset_surf;
use crate::layout::plane_payload as plane;
use crate::layout::point_node as point;
use crate::layout::shell_node as shell;
use crate::layout::sp_curve_payload as sp_curve;
use crate::layout::sphere_payload as sphere;
use crate::layout::spun_surf_payload as spun;
use crate::layout::swept_surf_payload as swept;
use crate::layout::torus_payload as torus;
use crate::layout::trimmed_curve_payload as trimmed;
use crate::layout::vertex_node as vertex;
use crate::pointer;
use crate::xmt::NonNullXmt;
use crate::xt::framing::{read_sequence_at, read_xmt, skip_sequence_at};
use crate::xt::layout::{ChartLayout, NurbsLayout};
use crate::xt::node_kind::NodeKind;
use crate::xt::record::FixedLayout;

/// The Parasolid fixed-record layout of the XT schemas transmit streams declare.
///
/// The profile covers the §4.1 node kinds, their fixed lengths and payload
/// shifts, the §5.1 attribute bases, the §6.x NURBS offsets, and the §6.3
/// chart preamble.
pub struct ParasolidFixedLayout;

impl FixedLayout for ParasolidFixedLayout {
    fn kind(&self, tag: u8) -> Option<u16> {
        NodeKind::try_from(tag)
            .ok()
            .map(|kind| u16::from(kind.code()))
    }

    fn fixed_len(&self, kind: u16) -> Option<usize> {
        NodeKind::try_from(u8::try_from(kind).ok()?)
            .ok()
            .map(fixed_len)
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
            NodeKind::Face => face::ATTRIBUTES,
            NodeKind::Edge => edge::ATTRIBUTES,
            NodeKind::Shell => shell::ATTRIBUTES,
            NodeKind::Loop => loop_node::ATTRIBUTES,
            NodeKind::Fin => fin::ATTRIBUTES,
            NodeKind::Vertex => vertex::ATTRIBUTES,
            NodeKind::Point => point::ATTRIBUTES,
            _ => return None,
        })
    }

    fn analytic_base(&self) -> usize {
        analytic::ATTRIBUTES
    }

    fn schema_declaration_at(&self, stream: &[u8], at: usize) -> bool {
        self.schema_declaration_end(stream, at).is_some()
    }

    fn schema_declaration_end(&self, stream: &[u8], at: usize) -> Option<usize> {
        intersection_data_schema_header_end(stream, at)
    }

    fn find_schema_declaration(&self, stream: &[u8], from: usize) -> Option<(usize, usize)> {
        cadmpeg_core::bytes::find_from(stream, TYPE_38_SCHEMA_HEADER, from)
            .map(|at| (at, at + TYPE_38_SCHEMA_HEADER.len()))
    }

    fn nurbs(&self) -> NurbsLayout {
        NurbsLayout {
            surface_u_periodic: surf_desc::U_PERIODIC,
            surface_v_periodic: surf_desc::V_PERIODIC,
            surface_u_degree: surf_desc::U_DEGREE,
            surface_v_degree: surf_desc::V_DEGREE,
            surface_u_pole_count: surf_desc::U_POLE_COUNT,
            surface_v_pole_count: surf_desc::V_POLE_COUNT,
            surface_u_knot_type: surf_desc::U_KNOT_TYPE,
            surface_v_knot_type: surf_desc::V_KNOT_TYPE,
            surface_u_distinct_knot_count: surf_desc::U_DISTINCT_KNOT_COUNT,
            surface_v_distinct_knot_count: surf_desc::V_DISTINCT_KNOT_COUNT,
            surface_rational: surf_desc::RATIONAL,
            surface_dimension: surf_desc::DIMENSION,
            surface_short_probe: 44,
            surface_short_payload: 46,
            surface_references: 34,
            surface_u_multiplicity: 36,
            surface_v_multiplicity: 38,
            surface_u_knots: 40,
            surface_v_knots: 42,
            surface_reference_end: 54,
            curve_len: curve_desc::LEN,
            curve_degree: curve_desc::DEGREE,
            curve_pole_count: curve_desc::POLE_COUNT,
            curve_dimension: curve_desc::DIMENSION,
            curve_distinct_knot_count: curve_desc::DISTINCT_KNOT_COUNT,
            curve_knot_type: curve_desc::KNOT_TYPE,
            curve_periodic: curve_desc::PERIODIC,
            curve_compact_lane: 23,
            surface_payload_tag: 125,
            curve_payload_tag: 135,
        }
    }

    fn chart(&self) -> ChartLayout {
        ChartLayout {
            preamble_len: chart_s_preamble::LEN,
        }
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

/// The type-38 first-use schema header that appends the `intersection_data`
/// pointer.
///
/// The terminal ASCII `Z` ends the declaration; the index data of the first
/// type-38 instance follows it.
pub const TYPE_38_SCHEMA_HEADER: &[u8] = &[
    0x00, 0x26, 0x0c, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x41, 0x11,
    0x69, 0x6e, 0x74, 0x65, 0x72, 0x73, 0x65, 0x63, 0x74, 0x69, 0x6f, 0x6e, 0x5f, 0x64, 0x61, 0x74,
    0x61, 0x00, 0xcc, 0x00, 0x01, 0x5a,
];

/// The end offset of the complete type-38 schema header at `offset`.
fn intersection_data_schema_header_end(stream: &[u8], offset: usize) -> Option<usize> {
    if stream.get(offset) != Some(&0x00)
        || stream.get(offset.checked_add(1)?) != Some(&0x26)
        || stream.get(offset.checked_add(2)?) != Some(&0x0c)
    {
        return None;
    }
    let end = offset.checked_add(TYPE_38_SCHEMA_HEADER.len())?;
    (stream.get(offset..end) == Some(TYPE_38_SCHEMA_HEADER)).then_some(end)
}

/// Parasolid `MEMBER_OF_FEATURE` record tag.
const MEMBER_OF_FEATURE: u8 = 91;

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

pub(crate) fn payload_shift(
    stream: &[u8],
    pos: usize,
    kind: NodeKind,
    header_shift: usize,
) -> Option<usize> {
    if kind == NodeKind::Face {
        let mut at = pos + face::ATTRIBUTES + header_shift;
        let start = at;
        pointer::read_at(stream, &mut at)?;
        at += 8;
        skip_sequence_at(stream, &mut at, 5)?;
        at += 1;
        skip_sequence_at(stream, &mut at, 5)?;
        return Some(at - start - 31);
    }
    if kind == NodeKind::Edge {
        let mut at = pos + edge::ATTRIBUTES + header_shift;
        let start = at;
        pointer::read_at(stream, &mut at)?;
        at += 8;
        skip_sequence_at(stream, &mut at, 7)?;
        return Some(at - start - 24);
    }
    let (offset, before, trailing_bytes, after) = match kind {
        NodeKind::Shell => (shell::ATTRIBUTES, 8, 0, 0),
        NodeKind::Loop => (loop_node::ATTRIBUTES, 4, 0, 0),
        NodeKind::Fin => (fin::ATTRIBUTES, 9, 1, 0),
        NodeKind::Vertex => (vertex::ATTRIBUTES, 5, 8, 1),
        NodeKind::Point => (point::ATTRIBUTES, 4, 24, 0),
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
    let mut at = pos + analytic::ATTRIBUTES + header_shift;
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

pub(crate) fn fixed_len(kind: NodeKind) -> usize {
    match kind {
        NodeKind::Body => 24,
        NodeKind::Shell => shell::LEN,
        NodeKind::Face => face::LEN,
        NodeKind::Loop => loop_node::LEN,
        NodeKind::Edge => edge::LEN,
        NodeKind::Fin => fin::LEN,
        NodeKind::Vertex => vertex::LEN,
        NodeKind::Region => 16,
        NodeKind::Point => point::LEN,
        NodeKind::Line => line::LEN,
        NodeKind::Circle => circle::LEN,
        NodeKind::Ellipse => ellipse::LEN,
        NodeKind::Intersection => intersection::LEN,
        NodeKind::Plane => plane::LEN,
        NodeKind::Cylinder => cylinder::LEN,
        NodeKind::Cone => cone::LEN,
        NodeKind::Sphere => sphere::LEN,
        NodeKind::Torus => torus::LEN,
        NodeKind::SweptSurface => swept::LEN,
        NodeKind::SpunSurface => spun::LEN,
        NodeKind::BlendSurface => 66,
        NodeKind::OffsetSurface => offset_surf::LEN,
        NodeKind::BSurface | NodeKind::BCurve => 23,
        NodeKind::TrimmedCurve => trimmed::LEN,
        NodeKind::SpCurve => sp_curve::LEN,
    }
}

#[cfg(test)]
mod tests;
