// SPDX-License-Identifier: Apache-2.0
//! B2/B3/B4-family consolidated record vocabulary.
//!
//! Decodes analytic circle, cylinder, cone, and revolution charts, offset and
//! construction-use supports, class-`0x5e`/`0x62` owner and link records,
//! parameter-space packets, consolidated plane carriers, and consolidated UV
//! pcurves.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength, PositiveReal};
use cadmpeg_ir::scalar::{FiniteVector, OrthonormalFrame3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::mem::size_of;

use crate::analytic::charts::{ConeChart, CylinderChart, SphereChart, TorusChart};
use crate::checked::{
    ExactDeviation, ExactHypotUnitVector3, ExactNormUnitVector3, ExactUnitVector3, SquaredLength,
    UnitFrame3,
};
use crate::families::a5a8::records::FreeformSurface;
use crate::families::chart_curve::LineRecord;
use crate::families::offset_record::OffsetRecord;
use crate::families::owner_numeric_tail::CatiaOwnerNumericTail;
use crate::wire::bytes::persistent_ref;
use crate::wire::bytes::{
    allocation_reference, compact_int, f64_le, finite_f64_lane, read_f64_array,
    AllocationReference, AllocationReferenceEncoding,
};
use crate::wire::compact_unsigned::CompactUnsigned;
#[cfg(test)]
use crate::wire::records::consolidated_records;
use crate::wire::records::{
    consolidated_frame, family_frames_from_records, records_are_contiguous, ConsolidatedFamily,
    ConsolidatedFrame, ConsolidatedFrameFlag, ConsolidatedFrameWidth, ConsolidatedRawFrame,
    ConsolidatedRecord,
};

const EPS_B2_RECORD_COARSE_GEOMETRY: f64 = 1.0e-6;
const EPS_PARAMETER_LINE: f64 = 1.0e-12;
/// Whether `record` is the class-`0x65` group separator, which starts a new
/// allocation sequence.
pub(crate) fn is_group_separator(data: &[u8], record: &ConsolidatedRecord) -> bool {
    const SINGLE_CHILD_PAYLOAD: [u8; 4] = [0x81, 0x03, 0x05, 0x0d];
    record.family() == crate::wire::records::ConsolidatedFamily::B
        && record.class() == 0x65
        && record
            .payload()
            .and_then(|payload| data.get(payload))
            .is_some_and(|payload| payload == SINGLE_CHILD_PAYLOAD)
}

/// Whether the allocation sequence before `record` ends at it. A class-`0x65`
/// record whose payload spans two sources can be a separator, so it ends the
/// sequence too.
pub(crate) fn ends_allocation_group(data: &[u8], record: &ConsolidatedRecord) -> bool {
    is_group_separator(data, record)
        || (record.family() == ConsolidatedFamily::B
            && record.class() == 0x65
            && record.payload().is_none())
}

/// Offset-surface constructor stored in a `b2 03 31` support record or a
/// kind-`0x01` `b2 03 30` construction-use record.
#[derive(Debug, Clone)]
pub(in crate::families) struct B2OffsetSupport {
    pub(in crate::families) pos: usize,
    pub(in crate::families) support_id: u32,
    pub(in crate::families) distance: FiniteReal,
    pub(in crate::families) u_range: IncreasingParameterInterval,
    pub(in crate::families) v_range: IncreasingParameterInterval,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2ParameterPoint {
    pub(crate) pos: usize,
    pub(crate) end: usize,
    pub(crate) operand: CompactUnsigned,
    pub(crate) control: u8,
    pub(crate) payload: B2ParameterPointPayload,
}

impl B2ParameterPoint {
    pub(in crate::families) fn line(&self) -> Option<LineRecord> {
        self.payload.line(self.control)
    }

    pub(in crate::families) fn axis_line(&self) -> Option<[[f64; 2]; 2]> {
        let line = self.line()?;
        let ends = line.ends();
        (matches!(line, LineRecord::Constant { .. }) && ends[0] != ends[1]).then_some(ends)
    }
}

/// Layout-specific scalar lane of a class-`0x18` parameter-space record.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum B2ParameterPointPayload {
    /// One retained scalar after two zero tuple fields are elided.
    Scalar {
        /// Stored scalar.
        value: FiniteReal,
    },
    /// Two stored scalars in source order.
    TwoScalars {
        /// Ordered finite scalar lane.
        values: FiniteVector<2>,
    },
    /// Three stored scalars in source order.
    ThreeScalars {
        /// Ordered finite scalar lane.
        values: FiniteVector<3>,
    },
    /// Four stored scalars in source order.
    FourScalars {
        /// Ordered finite scalar lane.
        values: FiniteVector<4>,
    },
    /// Unsplit five-scalar layout.
    FiveScalars {
        /// Stored scalar payload.
        values: FiniteVector<5>,
    },
    /// Six stored scalars in source order.
    SixScalars {
        /// Ordered finite scalar lane.
        values: FiniteVector<6>,
    },
}

impl B2ParameterPointPayload {
    pub(crate) const fn byte_len(&self, operand: CompactUnsigned) -> u8 {
        let payload_len: u8 = match self {
            Self::Scalar { .. } => 9,
            Self::TwoScalars { .. } => 17,
            Self::ThreeScalars { .. } => 25,
            Self::FourScalars { .. } => 33,
            Self::FiveScalars { .. } => 41,
            Self::SixScalars { .. } => 49,
        };
        // wrapping-exception: CompactUnsigned::byte_len is in 1..=5 and payload_len is at most 49 (sum <= 54 <= u8::MAX).
        operand.byte_len().wrapping_add(payload_len)
    }

    fn line(&self, control: u8) -> Option<LineRecord> {
        let (scalars, count) = match self {
            Self::Scalar { value } => ([value.get(), 0.0, 0.0, 0.0, 0.0, 0.0], 1),
            Self::TwoScalars { values } => ([values[0], values[1], 0.0, 0.0, 0.0, 0.0], 2),
            Self::ThreeScalars { values } => ([values[0], values[1], values[2], 0.0, 0.0, 0.0], 3),
            Self::FourScalars { values } => {
                ([values[0], values[1], values[2], values[3], 0.0, 0.0], 4)
            }
            Self::FiveScalars { values } => (
                [values[0], values[1], values[2], values[3], values[4], 0.0],
                5,
            ),
            Self::SixScalars { values } => (values.get(), 6),
        };
        LineRecord::compact(control, &scalars[..count])
    }

    pub(crate) fn matches_control(&self, control: u8) -> bool {
        self.line(control).is_some_and(|line| match line {
            LineRecord::Directed { direction, .. } => {
                Vector3::new(direction[0], direction[1], 0.0).is_unit_within(EPS_PARAMETER_LINE)
            }
            LineRecord::Constant { .. } | LineRecord::Axial { .. } => true,
        })
    }
}

/// Stored scalar layout of a consolidated class-`0x27` plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[wire(repr = u8, error_fmt = "unknown plane selector {value:#04x}")]
pub(crate) enum B2PlaneCarrierLayout {
    /// Point and bounds; U is implicit +X.
    #[wire(code = 0xec)]
    ImplicitX,
    /// Point, stored U-X component, and bounds; U-Y is zero.
    #[wire(code = 0xe4)]
    DirectionX,
    /// Point, both stored XY components of U, and bounds.
    #[wire(code = 0xc4)]
    DirectionXY,
    /// Point and bounds; U is implicit +Y.
    #[wire(code = 0xdc)]
    ImplicitY,
    /// Point, stored U-Y component, and bounds; U-X is zero.
    #[wire(code = 0xd4)]
    DirectionY,
    /// Origin XYZ and bounds; U is implicit +Y.
    #[wire(code = 0xd8)]
    SpatialImplicitY,
}

impl B2PlaneCarrierLayout {
    pub(crate) const fn scalar_count(self) -> usize {
        match self {
            Self::ImplicitX | Self::ImplicitY => 6,
            Self::DirectionX | Self::DirectionY | Self::SpatialImplicitY => 7,
            Self::DirectionXY => 8,
        }
    }

    fn admits_direction(self, [x, y, z]: [f64; 3]) -> bool {
        z == 0.0
            && match self {
                Self::ImplicitX => x == 1.0 && y == 0.0,
                Self::ImplicitY | Self::SpatialImplicitY => x == 0.0 && y == 1.0,
                Self::DirectionX => y == 0.0,
                Self::DirectionY => x == 0.0,
                Self::DirectionXY => true,
            }
    }
}

/// Exact stored plane chart or an unclassified finite scalar lane.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum B2PlaneCarrierPayload {
    /// Point, unit U direction and increasing parameter bounds.
    Plane {
        /// Source scalar layout; omitted direction components are implicit.
        layout: B2PlaneCarrierLayout,
        /// Stored XY point; model-space Z is zero for planar XY layouts.
        point: FiniteVector<2>,
        /// Stored or implicit horizontal U direction.
        direction: ExactHypotUnitVector3,
        /// Stored U bounds.
        u_range: IncreasingParameterInterval,
        /// Stored V bounds; V is global +Z.
        v_range: IncreasingParameterInterval,
        /// Stored origin Z coordinate when present on the selector.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin_z: Option<FiniteReal>,
    },
    /// Complete finite lane for an unassigned selector.
    ScalarLane {
        /// Source selector, carried separately by the native record wire view.
        #[serde(skip, default)]
        selector: u8,
        /// Complete source-order scalar lane.
        values: Vec<FiniteReal>,
    },
}

impl B2PlaneCarrierPayload {
    pub(crate) fn selector(&self) -> u8 {
        match self {
            Self::Plane { layout, .. } => u8::from(*layout),
            Self::ScalarLane { selector, .. } => *selector,
        }
    }

    pub(crate) fn valid_plane(&self) -> bool {
        match self {
            Self::Plane {
                layout,
                direction,
                origin_z,
                ..
            } => {
                if *layout == B2PlaneCarrierLayout::SpatialImplicitY {
                    origin_z.is_some() && layout.admits_direction(direction.get())
                } else {
                    origin_z.is_none() && layout.admits_direction(direction.get())
                }
            }
            Self::ScalarLane { .. } => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2PlaneCarrier {
    pub(crate) pos: usize,
    pub(crate) end: usize,
    pub(crate) width: ConsolidatedFrameWidth,
    pub(crate) flag: ConsolidatedFrameFlag,
    pub(crate) header_token: u32,
    pub(crate) payload: B2PlaneCarrierPayload,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct B2ReferenceList {
    pub(crate) pos: usize,
    pub(crate) references: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2OwnerPacket {
    pub(crate) pos: usize,
    pub(crate) source_index: usize,
    pub(crate) header_token: u32,
    pub(crate) reference_encoding: B2OwnerReferenceEncoding,
    /// Nine compact persistent identities following the `0x89` count.
    pub(crate) references: [u32; 9],
    pub(crate) identity_encodings: [B2OwnerIdentityEncoding; 9],
    pub(crate) numeric_tail: CatiaOwnerNumericTail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct B2OwnerIdentityTarget {
    /// Owning class-`0x62` packet offset.
    pub(crate) owner_pos: usize,
    pub(crate) source_index: usize,
    pub(crate) slot: u8,
    pub(crate) distance: u32,
    /// Selected class-`0x5d` or class-`0x5e` record offset.
    pub(crate) target_pos: usize,
    pub(crate) target_class: crate::families::b2::records::CatiaOwnerIdentityClass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct B2OwnerBoundaryEdge {
    pub(crate) slot: u8,
    /// Resolved class-`0x5e` edge-record offset.
    pub(crate) target_pos: usize,
    /// Resolved class-`0x5d` endpoint-record offsets, in edge order.
    pub(crate) endpoint_records: [usize; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum B2OwnerChartCarrier {
    /// B-family class-`0x28` cylinder carrier.
    B28,
    /// B-family class-`0x2b` torus carrier.
    B2b,
    A32,
}

/// One allocation-local reference in a class-`0x37` owner-chart bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct B2OwnerChartBridgeReference {
    pub(crate) value: u32,
    pub(crate) encoding: AllocationReferenceEncoding,
}

/// Structurally complete class-`0x37` owner-chart bridge.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum B2OwnerChartBridge {
    SupportedSurface {
        pos: usize,
        carrier_surface: B2OwnerChartBridgeReference,
        support_surfaces: [B2OwnerChartBridgeReference; 2],
        support_pcurves: [B2OwnerChartBridgeReference; 2],
        middle_controls: [CatiaOwnerChartMiddleControl; 2],
        terminal_control: CatiaOwnerChartTerminalControl,
        construction_radius: PositiveLength,
    },
    Extended {
        pos: usize,
        references: [B2OwnerChartBridgeReference; 8],
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2RollingBallConstruction {
    pub(crate) pos: usize,
    pub(crate) source_index: usize,
    pub(crate) carrier_pos: usize,
    pub(crate) support_surface_positions: [usize; 2],
    pub(crate) support_pcurve_positions: [usize; 2],
    pub(crate) middle_controls: [CatiaOwnerChartMiddleControl; 2],
    pub(crate) terminal_control: CatiaOwnerChartTerminalControl,
    pub(crate) construction_radius: PositiveLength,
}

/// One source-closed carrier chart terminated by a fixed-nine owner packet.
///
/// The relation is admitted only when the four ordered class-`0x18` records
/// reproduce the owner's complete parameter rectangle.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2OwnerChart {
    pub(crate) owner_pos: usize,
    pub(crate) source_index: usize,
    pub(crate) carrier_pos: usize,
    pub(crate) carrier: B2OwnerChartCarrier,
    /// Immediately following class-`0x37` bridge record.
    pub(crate) bridge: B2OwnerChartBridge,
    parameter_points: [usize; 4],
}

impl B2OwnerChart {
    pub(crate) fn parameter_point_offsets(&self) -> [usize; 4] {
        self.parameter_points
    }
}

/// Count-framed class-`0x62` owner record with a class-specific tail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct B2CountedOwner {
    pub(crate) pos: usize,
    pub(crate) source_index: usize,
    pub(crate) header_token: u32,
    /// Persistent identities selected by the leading `0x80+n` count.
    pub(crate) references: Vec<u32>,
    pub(crate) reference_encodings: Vec<AllocationReferenceEncoding>,
    pub(crate) tail: super::counted_owner_tail::CountedOwnerTail,
}

/// Reference dialect used by a nine-reference class-`0x62` owner packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum B2OwnerReferenceEncoding {
    /// Strong identities use `0x0a <u16le>` and weak identities use compact integers.
    TaggedU16Strong,
    WidthCodedStrong,
    AllCompact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum B2OwnerIdentityEncoding {
    Allocation(AllocationReferenceEncoding),
    RawU8,
}

/// Structurally complete consolidated class-`0x5b` or class-`0x5c` record.
///
/// The complete payload is retained as an opaque body. No field role is
/// assigned until a source-closed relation establishes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct B2Class5b5cRecord {
    pub(crate) frame: ConsolidatedRawFrame,
    pub(crate) source_index: usize,
    pub(crate) source_offset: usize,
    pub(crate) class: crate::families::b2::records::CatiaClass5b5c,
}

/// Target encoding of a structurally complete class-`0x5f` node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum B2FaceNode5fTargetEncoding {
    Compact,
    OwnedChild,
    /// Strong persistent target encoded as `0x0a <u16le>`.
    TaggedU16Strong,
}

/// Structurally complete class-`0x5f` node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct B2FaceNode5f {
    pub(crate) pos: usize,
    pub(crate) header_token: u32,
    /// Target encoding selected after the `0x82` lead.
    pub(crate) target_encoding: B2FaceNode5fTargetEncoding,
    /// Persistent target between the `0x82` lead and the terminal pair.
    pub(crate) target: u32,
    pub(crate) terminal: [u8; 2],
}

/// Derived adjacent class-`0x5f` node and class-`0x62` packet relation.
///
/// This relation retains source adjacency and the successor identity. It does
/// not assign a higher-level object or allocation role to either record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2AdjacentFaceOwner {
    /// Class-`0x5f` node immediately preceding the class-`0x62` packet.
    pub(crate) face_node: B2FaceNode5f,
    pub(crate) owner: B2OwnerPacket,
}

/// Derived adjacent class-`0x5f` node and count-framed class-`0x62` packet
/// relation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct B2AdjacentFaceCountedOwner {
    /// Class-`0x5f` node immediately preceding the class-`0x62` packet.
    pub(crate) face_node: B2FaceNode5f,
    pub(crate) owner: B2CountedOwner,
}

/// Settled terminal sense code in a class-`0x06` consolidated use record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum B2UseSense {
    Sense84,
    Sense88,
}

/// Closed payload grammar of a class-`0x06` consolidated use record.
#[derive(Debug, Clone, PartialEq, Eq)]
enum B2UsePayload {
    Closed {
        sense: B2UseSense,
        references: Vec<u32>,
    },
    SenseOnly(B2UseSense),
    Opaque,
}

/// Byte-level metadata from a class-`0x06` consolidated use record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct B2UseMetadata {
    pub(in crate::families) pos: usize,
    pub(super) payload: Vec<u8>,
    kind: B2UsePayload,
}

impl B2UseMetadata {
    pub(crate) fn sense(&self) -> Option<B2UseSense> {
        match self.kind {
            B2UsePayload::Closed { sense, .. } | B2UsePayload::SenseOnly(sense) => Some(sense),
            B2UsePayload::Opaque => None,
        }
    }

    pub(crate) fn references(&self) -> Option<&[u32]> {
        match &self.kind {
            B2UsePayload::Closed { references, .. } => Some(references.as_slice()),
            B2UsePayload::SenseOnly(_) | B2UsePayload::Opaque => None,
        }
    }
}

/// Structurally decoded width-coded class-`0x5e` edge node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct B2EdgeNode {
    pub(crate) pos: usize,
    pub(crate) header_token: u32,
    pub(crate) curve_ref: u32,
    pub(crate) start_vertex_ref: u32,
    pub(crate) end_vertex_ref: u32,
    pub(crate) start_parameter_ref: u32,
    pub(crate) end_parameter_ref: u32,
    pub(crate) reference_encodings: [AllocationReferenceEncoding; 5],
    pub(crate) terminal_value: u32,
    pub(crate) terminal_encoding: AllocationReferenceEncoding,
    pub(crate) tail: u8,
}

pub(in crate::families) fn b2_use_metadata_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<B2UseMetadata> {
    let mut uses = Vec::new();
    for frame in family_frames_from_records(records, ConsolidatedFamily::B, 0x06) {
        let payload = data[frame.payload..frame.end].to_vec();
        let sense = match payload.last() {
            Some(0x84) => Some(B2UseSense::Sense84),
            Some(0x88) => Some(B2UseSense::Sense88),
            _ => None,
        };
        let kind = match sense {
            None => B2UsePayload::Opaque,
            Some(sense) => {
                let references = if let Some((end, count)) = frame.end.checked_sub(1).zip(
                    data.get(frame.payload)
                        .and_then(|byte| byte.checked_sub(0x80)),
                ) {
                    let count = usize::from(count);
                    let mut at = frame.payload.checked_add(1_usize);
                    let mut parsed = [0u32; 127];
                    let mut valid = at.is_some();
                    if let Some(cursor) = &mut at {
                        for value in parsed.iter_mut().take(count) {
                            let Some(reference) = compact_int(data, cursor) else {
                                valid = false;
                                break;
                            };
                            *value = reference;
                        }
                    }
                    if valid && at == Some(end) {
                        Some(parsed[..count].to_vec())
                    } else {
                        None
                    }
                } else {
                    None
                };
                match references {
                    Some(references) => B2UsePayload::Closed { sense, references },
                    None => B2UsePayload::SenseOnly(sense),
                }
            }
        };
        uses.push(B2UseMetadata {
            pos: frame.pos,
            payload,
            kind,
        });
    }
    uses
}

#[must_use]
#[cfg(test)]
pub(in crate::families) fn b2_edge_nodes(data: &[u8]) -> Vec<B2EdgeNode> {
    let records = consolidated_records(data);
    b2_edge_nodes_from_records(data, &records).collect()
}

pub(crate) fn b2_edge_nodes_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2EdgeNode> + 'a {
    edge_nodes(data, records, false)
}

pub(in crate::families) fn owned_edge_nodes<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2EdgeNode> + 'a {
    edge_nodes(data, records, true)
}

fn wide_edge_references(data: &[u8], at: &mut usize) -> Option<[AllocationReference; 5]> {
    let wide = |at: &mut usize| {
        if *data.get(*at)? != 0x0e {
            return None;
        }
        let value = View::u24_le_at(data, at.checked_add(1)?)?;
        *at = at.checked_add(4)?;
        Some(AllocationReference {
            value,
            encoding: AllocationReferenceEncoding::TaggedU24,
        })
    };
    let map = wide(at)?;
    if u16::try_from(map.value).is_ok() {
        return None;
    }
    let start = allocation_reference(data, at)?;
    let end = allocation_reference(data, at)?;
    let a = wide(at)?;
    let b = wide(at)?;
    (a.value == map.value.checked_add(1)? && b.value == a.value.checked_add(1)?)
        .then_some([map, start, end, a, b])
}

fn edge_nodes<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
    owned: bool,
) -> impl Iterator<Item = B2EdgeNode> + 'a {
    family_frames_from_records(records, ConsolidatedFamily::B, 0x5e).filter_map(move |frame| {
        let token_start = frame.pos.checked_add(4)?;
        let mut token_end = token_start;
        let header_value = compact_int(data, &mut token_end)?;
        let canonical_token_width = match header_value {
            0..=0x3f => 1,
            0x40..=0xff => 2,
            0x100..=0xffff => 3,
            _ if owned => 4,
            _ => 3,
        };
        if token_end != frame.payload
            || frame.payload.checked_sub(token_start)? != canonical_token_width
        {
            return None;
        }
        let mut at = frame.payload;
        let references = if let Some((refs, next)) = owned
            .then(|| {
                let mut next = at;
                let refs = wide_edge_references(data.get(..frame.end)?, &mut next)?;
                (next.checked_add(1)? == frame.end).then_some((refs, next))
            })
            .flatten()
        {
            at = next;
            refs
        } else {
            [
                allocation_reference(data, &mut at)?,
                allocation_reference(data, &mut at)?,
                allocation_reference(data, &mut at)?,
                allocation_reference(data, &mut at)?,
                allocation_reference(data, &mut at)?,
            ]
        };
        let [curve_ref, start_vertex_ref, end_vertex_ref, start_parameter_ref, end_parameter_ref] =
            references.map(|reference| reference.value);
        let reference_encodings = references.map(|reference| reference.encoding);
        let terminal_at = at;
        let tail = *data.get(terminal_at)?;
        let terminal = allocation_reference(data, &mut at)?;
        let terminal_allowed = at == frame.end
            && Some(at) == terminal_at.checked_add(1_usize)
            && (matches!(
                (terminal.encoding, terminal.value),
                (
                    AllocationReferenceEncoding::BackwardDistance,
                    0 | 8 | 9 | 10
                ) | (AllocationReferenceEncoding::Selector2, 0 | 8 | 10)
            ) || owned
                && matches!(
                    (terminal.encoding, terminal.value),
                    (AllocationReferenceEncoding::Selector2, 4 | 6)
                        | (AllocationReferenceEncoding::BackwardDistance, 6)
                ));
        terminal_allowed.then_some(B2EdgeNode {
            pos: frame.pos,
            header_token: frame.header_token,
            curve_ref,
            start_vertex_ref,
            end_vertex_ref,
            start_parameter_ref,
            end_parameter_ref,
            reference_encodings,
            terminal_value: terminal.value,
            terminal_encoding: terminal.encoding,
            tail,
        })
    })
}

pub(crate) fn b2_two_edge_owner_relation(
    data: &[u8],
    owner: &ConsolidatedRecord,
    edges: &[B2EdgeNode],
) -> Option<bool> {
    let [first, second] = edges else { return None };
    if owner.family() != ConsolidatedFamily::B || owner.class() != 0x62 {
        return None;
    }
    let payload = owner.payload()?;
    let mut view = View::over_retained(data).child(payload.start, payload.end)?;
    view.skip(4)?;
    let token = view.u8()?;
    if token & 3 != 3 {
        return None;
    }
    for edge in edges {
        for encoding in &edge.reference_encodings[1..3] {
            if !matches!(
                encoding,
                AllocationReferenceEncoding::BackwardDistance
                    | AllocationReferenceEncoding::OwnedChild
            ) {
                return None;
            }
        }
    }
    let complement = u32::from(token >> 2).checked_sub(1)?;
    two_edge_complement_relation(
        complement,
        [first.start_vertex_ref, first.end_vertex_ref],
        [second.start_vertex_ref, second.end_vertex_ref],
    )
}

fn two_edge_complement_relation(
    complement: u32,
    first: [u32; 2],
    second: [u32; 2],
) -> Option<bool> {
    let same = first[0].checked_add(second[0]) == Some(complement)
        && first[1].checked_add(second[1]) == Some(complement);
    let opposite = first[0].checked_add(second[1]) == Some(complement)
        && first[1].checked_add(second[0]) == Some(complement);
    (same != opposite).then_some(same)
}

pub(crate) fn b2_reference_lists_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<B2ReferenceList> {
    let mut lists = Vec::new();
    for frame in family_frames_from_records(records, ConsolidatedFamily::B, 0x37) {
        if frame.header_token != 5
            || !matches!(
                frame.end.checked_sub(frame.payload),
                Some(0x22 | 0x24 | 0x26)
            )
            || frame.end.checked_sub(8).and_then(|at| f64_le(data, at)) != Some(FiniteReal::ONE)
        {
            continue;
        }
        let Some(refs_end) = frame.end.checked_sub(8_usize) else {
            continue;
        };
        let mut at = frame.payload;
        let mut references = Vec::new();
        let mut valid = true;
        while at < refs_end {
            let Some(reference) = compact_int(data, &mut at) else {
                valid = false;
                break;
            };
            references.push(reference);
        }
        if valid && at == refs_end {
            lists.push(B2ReferenceList {
                pos: frame.pos,
                references,
            });
        }
    }
    lists
}

pub(in crate::families) fn counted_owner_payload_and_tail(
    payload: &[u8],
) -> Option<(
    Vec<(u32, AllocationReferenceEncoding)>,
    super::counted_owner_tail::CountedOwnerTail,
)> {
    let count = payload.first().and_then(|lead| lead.checked_sub(0x80))?;
    if count == 0 {
        return None;
    }
    let mut at = 1;
    let mut refs = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let reference = allocation_reference(payload, &mut at)?;
        refs.push((reference.value, reference.encoding));
    }
    let tail = super::counted_owner_tail::CountedOwnerTail::new(payload.get(at..)?.to_vec())?;
    Some((refs, tail))
}

pub(in crate::families) fn b2_counted_owner_payload(
    payload: &[u8],
) -> Option<Vec<(u32, AllocationReferenceEncoding)>> {
    counted_owner_payload_and_tail(payload).map(|(refs, _)| refs)
}

pub(crate) fn b2_counted_owners_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<B2CountedOwner> {
    let mut owners = Vec::new();
    for (frame, source_index) in b2_owner_frames(records) {
        if b2_owner_packet_from_frame(data, frame, source_index).is_some() {
            continue;
        }
        let Some((refs, tail)) = data
            .get(frame.payload..frame.end)
            .and_then(counted_owner_payload_and_tail)
        else {
            continue;
        };
        let (references, reference_encodings) = refs.into_iter().unzip();
        owners.push(B2CountedOwner {
            pos: frame.pos,
            source_index,
            header_token: frame.header_token,
            references,
            reference_encodings,
            tail,
        });
    }
    owners
}

/// Decode fixed-nine class-`0x62` owner packets whose references and numeric
/// tail consume the complete frame.
#[must_use]
#[cfg(test)]
fn b2_owner_packets(data: &[u8]) -> Vec<B2OwnerPacket> {
    let records = consolidated_records(data);
    b2_owner_packets_from_records(data, &records).collect()
}

pub(crate) fn b2_owner_packets_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2OwnerPacket> + 'a {
    b2_owner_frames(records)
        .filter_map(|(frame, source_index)| b2_owner_packet_from_frame(data, frame, source_index))
}

pub(crate) fn b2_owner_packet_from_frame(
    data: &[u8],
    frame: ConsolidatedFrame,
    source_index: usize,
) -> Option<B2OwnerPacket> {
    let mut candidates = [
        B2OwnerReferenceEncoding::TaggedU16Strong,
        B2OwnerReferenceEncoding::WidthCodedStrong,
        B2OwnerReferenceEncoding::AllCompact,
    ]
    .into_iter()
    .filter_map(|encoding| b2_fixed_owner_packet(data, frame, source_index, encoding));
    let packet = candidates.next()?;
    candidates.next().is_none().then_some(packet)
}

/// Resolve backward-distance identities in fixed-nine owner packets within
/// one contiguous record source and its local class-`0x5d`/`0x5e` allocation
/// sequence. The explicit class-`0x65` group separator starts a new
/// allocation sequence even when its frame is physically contiguous.
pub(crate) fn b2_owner_identity_targets_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<B2OwnerIdentityTarget> {
    let mut packets = BTreeMap::new();
    for packet in b2_owner_packets_from_records(data, records) {
        packets.insert((packet.source_index, packet.pos), packet);
    }
    let mut allocation = Vec::<usize>::new();
    let mut targets = Vec::new();
    for (index, record) in records.iter().enumerate() {
        if index > 0
            && !index
                .checked_sub(1_usize)
                .and_then(|prev| records.get(prev..=index))
                .is_some_and(crate::wire::records::records_are_contiguous)
        {
            allocation.clear();
        }
        if ends_allocation_group(data, record) {
            allocation.clear();
            continue;
        }
        if record.family() == crate::wire::records::ConsolidatedFamily::B
            && matches!(record.class(), 0x5d | 0x5e)
        {
            allocation.push(index);
        }
        let Some(packet) = packets.get(&(record.source_index(), record.byte_offset())) else {
            continue;
        };
        for (slot, (distance, encoding)) in (0u8..).zip(
            packet
                .references
                .iter()
                .copied()
                .zip(packet.identity_encodings),
        ) {
            if encoding
                != B2OwnerIdentityEncoding::Allocation(
                    AllocationReferenceEncoding::BackwardDistance,
                )
            {
                continue;
            }
            let Some(target_index) = usize::try_from(distance)
                .ok()
                .and_then(|distance| allocation.len().checked_sub(distance))
                .and_then(|ordinal| allocation.get(ordinal))
                .copied()
            else {
                continue;
            };
            let target = &records[target_index];
            let Ok(target_class) =
                crate::families::b2::records::CatiaOwnerIdentityClass::try_from(target.class())
            else {
                continue;
            };
            targets.push(B2OwnerIdentityTarget {
                owner_pos: packet.pos,
                source_index: packet.source_index,
                slot,
                distance,
                target_pos: target.byte_offset(),
                target_class,
            });
        }
    }
    targets
}

pub(in crate::families) fn b2_closed_owner_boundary_edges(
    targets: &[B2OwnerIdentityTarget],
    endpoint_records: &HashMap<usize, [usize; 2]>,
) -> Option<[B2OwnerBoundaryEdge; 4]> {
    let [first, second, third, fourth] = targets else {
        return None;
    };
    if targets.iter().any(|target| {
        target.target_class != crate::families::b2::records::CatiaOwnerIdentityClass::Edge
    }) {
        return None;
    }
    let edge = |target: &B2OwnerIdentityTarget| {
        Some(B2OwnerBoundaryEdge {
            slot: target.slot,
            target_pos: target.target_pos,
            endpoint_records: *endpoint_records.get(&target.target_pos)?,
        })
    };
    let (Some(first), Some(second), Some(third), Some(fourth)) =
        (edge(first), edge(second), edge(third), edge(fourth))
    else {
        return None;
    };
    let mut edges = [first, second, third, fourth];
    edges.sort_unstable_by_key(|left| left.slot);
    if edges.windows(2).any(|pair| pair[0].slot == pair[1].slot)
        || edges
            .iter()
            .any(|edge| edge.endpoint_records[0] == edge.endpoint_records[1])
    {
        return None;
    }

    let mut edge_keys = edges.map(|edge| {
        let [start, end] = edge.endpoint_records;
        if start < end {
            [start, end]
        } else {
            [end, start]
        }
    });
    edge_keys.sort_unstable_by(Ord::cmp);
    if edge_keys.windows(2).any(|pair| pair[0] == pair[1]) {
        return None;
    }
    let mut vertices = [
        edges[0].endpoint_records[0],
        edges[0].endpoint_records[1],
        edges[1].endpoint_records[0],
        edges[1].endpoint_records[1],
        edges[2].endpoint_records[0],
        edges[2].endpoint_records[1],
        edges[3].endpoint_records[0],
        edges[3].endpoint_records[1],
    ];
    vertices.sort_unstable_by(Ord::cmp);
    (vertices[0] == vertices[1]
        && vertices[1] != vertices[2]
        && vertices[2] == vertices[3]
        && vertices[3] != vertices[4]
        && vertices[4] == vertices[5]
        && vertices[5] != vertices[6]
        && vertices[6] == vertices[7])
        .then_some(edges)
}

pub(crate) fn b2_owner_charts_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<B2OwnerChart> {
    let mut owners = BTreeMap::new();
    for owner in b2_owner_packets_from_records(data, records) {
        owners.insert((owner.source_index, owner.pos), owner);
    }
    let mut parameter_points = BTreeMap::new();
    for point in b2_parameter_points_from_records(data, records) {
        parameter_points.insert(point.pos, point);
    }
    let mut charts = Vec::new();
    for window in records.windows(7) {
        let chart = (|| {
            let [carrier, references, side_05, side_09, side_0d, side_11, owner_record] = window
            else {
                return None;
            };
            let carrier_kind = match (carrier.family(), carrier.class()) {
                (ConsolidatedFamily::B, 0x28) => B2OwnerChartCarrier::B28,
                (ConsolidatedFamily::B, 0x2b) => B2OwnerChartCarrier::B2b,
                (ConsolidatedFamily::A, 0x32) => B2OwnerChartCarrier::A32,
                _ => return None,
            };
            if !crate::wire::records::records_are_contiguous(window)
                || window.iter().any(|record| record.range().is_none())
                || window[1..]
                    .iter()
                    .any(|record| record.family() != ConsolidatedFamily::B)
                || references.class() != 0x37
                || [
                    side_05.class(),
                    side_09.class(),
                    side_0d.class(),
                    side_11.class(),
                ] != [0x18; 4]
                || owner_record.class() != 0x62
            {
                return None;
            }
            let owner = owners.get(&(owner_record.source_index(), owner_record.byte_offset()))?;
            let mut frames = family_frames_from_records(
                std::slice::from_ref(references),
                ConsolidatedFamily::B,
                0x37,
            );
            let bridge_frame = frames.next()?;
            if frames.next().is_some() {
                return None;
            }
            let bridge = parse_owner_chart_bridge(data, bridge_frame, carrier_kind, true)?;
            let points = [
                parameter_points.get(&side_05.byte_offset())?,
                parameter_points.get(&side_09.byte_offset())?,
                parameter_points.get(&side_0d.byte_offset())?,
                parameter_points.get(&side_11.byte_offset())?,
            ];
            if points.map(|point| point.operand.value()) != [1, 2, 3, 4]
                || !owner_chart_bounds_match(carrier_kind, &points, &owner.numeric_tail)
            {
                return None;
            }
            Some(B2OwnerChart {
                owner_pos: owner.pos,
                source_index: owner.source_index,
                carrier_pos: carrier.byte_offset(),
                carrier: carrier_kind,
                bridge,
                parameter_points: points.map(|point| point.pos),
            })
        })();
        if let Some(chart) = chart {
            charts.push(chart);
        }
    }
    charts
}

pub(in crate::families) fn read_count5_owner_chart_tail(
    data: &[u8],
    at: &mut usize,
) -> Option<(PositiveLength, [u8; 2], [u8; 2])> {
    let mut view = View::over_retained(data.get(*at..)?);
    if view.u8()? != 0x05 {
        return None;
    }
    let radius = PositiveLength::new(FiniteReal::new(view.f64_le()?)?.get())?;
    let middle = [view.u8()?, view.u8()?];
    if view.take(8)? != [0; 8] {
        return None;
    }
    let terminal = [view.u8()?, view.u8()?];
    *at = at.checked_add(21)?;
    Some((radius, middle, terminal))
}

fn parse_owner_chart_bridge(
    data: &[u8],
    frame: ConsolidatedFrame,
    carrier: B2OwnerChartCarrier,
    require_unit_carrier_ref: bool,
) -> Option<B2OwnerChartBridge> {
    if frame.header_token != 5 {
        return None;
    }
    let count = match *data.get(frame.payload)? {
        0x85 => 5,
        0x88 => 8,
        _ => return None,
    };
    let mut at = frame.payload.checked_add(1_usize)?;
    let mut references = [None; 8];
    for slot in references.iter_mut().take(count) {
        let reference = allocation_reference(data, &mut at)?;
        *slot = Some(B2OwnerChartBridgeReference {
            value: reference.value,
            encoding: reference.encoding,
        });
    }
    let carrier_reference = references[0]?;
    if (require_unit_carrier_ref && carrier_reference.value != 1)
        || (count == 8
            && carrier_reference.encoding != AllocationReferenceEncoding::BackwardDistance)
    {
        return None;
    }
    let carrier_selector = *data.get(at)?;
    let expected_selector = match carrier {
        B2OwnerChartCarrier::B28 => 0x05,
        B2OwnerChartCarrier::B2b => 0x09,
        B2OwnerChartCarrier::A32 => 0x11,
    };
    if carrier_selector != expected_selector {
        return None;
    }
    at = at.checked_add(1_usize)?;
    if count == 5 {
        let (construction_radius, middle_bytes, terminal_bytes) =
            read_count5_owner_chart_tail(data, &mut at)?;
        let middle_controls = [
            CatiaOwnerChartMiddleControl::from_byte(middle_bytes[0])?,
            CatiaOwnerChartMiddleControl::from_byte(middle_bytes[1])?,
        ];
        let terminal_control = CatiaOwnerChartTerminalControl::from_byte(terminal_bytes[0])?;
        if terminal_bytes[1] != 0x05 || at != frame.end {
            return None;
        }
        let [Some(carrier_surface), Some(support_surface_0), Some(support_surface_1), Some(support_pcurve_0), Some(support_pcurve_1), ..] =
            references
        else {
            return None;
        };
        Some(B2OwnerChartBridge::SupportedSurface {
            pos: frame.pos,
            carrier_surface,
            support_surfaces: [support_surface_0, support_surface_1],
            support_pcurves: [support_pcurve_0, support_pcurve_1],
            middle_controls,
            terminal_control,
            construction_radius,
        })
    } else {
        let control_tokens: [u8; 3] = data.get(at..at.checked_add(3_usize)?)?.try_into().ok()?;
        let zeros = data.get(at.checked_add(3_usize)?..at.checked_add(11_usize)?)?;
        let terminal_control = *data.get(at.checked_add(11_usize)?)?;
        if control_tokens != [0x09, 0x05, 0x05]
            || zeros != [0; 8]
            || terminal_control != 0x01
            || data.get(at.checked_add(12_usize)?) != Some(&0x05)
            || at.checked_add(13_usize)? != frame.end
        {
            return None;
        }
        let [Some(first), Some(second), Some(third), Some(fourth), Some(fifth), Some(sixth), Some(seventh), Some(eighth)] =
            references
        else {
            return None;
        };
        Some(B2OwnerChartBridge::Extended {
            pos: frame.pos,
            references: [first, second, third, fourth, fifth, sixth, seventh, eighth],
        })
    }
}

pub(crate) fn b2_rolling_ball_constructions_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<B2RollingBallConstruction> {
    let mut constructions = Vec::new();
    for (index, record) in records.iter().enumerate() {
        let candidate = (|| {
            let mut frames = family_frames_from_records(
                std::slice::from_ref(record),
                ConsolidatedFamily::B,
                0x37,
            );
            let frame = frames.next()?;
            let B2OwnerChartBridge::SupportedSurface {
                pos,
                carrier_surface,
                support_surfaces,
                support_pcurves,
                middle_controls,
                terminal_control,
                construction_radius,
            } = parse_owner_chart_bridge(data, frame, B2OwnerChartCarrier::A32, false)?
            else {
                return None;
            };
            let references = [
                carrier_surface,
                support_surfaces[0],
                support_surfaces[1],
                support_pcurves[0],
                support_pcurves[1],
            ];
            if references.iter().any(|reference| {
                reference.encoding != AllocationReferenceEncoding::BackwardDistance
                    || reference.value == 0
            }) {
                return None;
            }
            let target = |slot: usize, family: ConsolidatedFamily, class: u8| {
                let distance = usize::try_from(references[slot].value).ok()?;
                let target_index = index.checked_sub(distance)?;
                let target = records.get(target_index)?;
                (target.family() == family
                    && target.class() == class
                    && target.source_index() == record.source_index()
                    && records_are_contiguous(records.get(target_index..=index)?))
                .then_some(target.byte_offset())
            };
            Some(B2RollingBallConstruction {
                pos,
                source_index: record.source_index(),
                carrier_pos: target(0, ConsolidatedFamily::A, 0x32)?,
                support_surface_positions: [
                    target(1, ConsolidatedFamily::B, 0x30)
                        .or_else(|| target(1, ConsolidatedFamily::B, 0x2e))?,
                    target(2, ConsolidatedFamily::B, 0x30)
                        .or_else(|| target(2, ConsolidatedFamily::B, 0x2e))?,
                ],
                support_pcurve_positions: [
                    target(3, ConsolidatedFamily::B, 0x20)
                        .or_else(|| target(3, ConsolidatedFamily::A, 0x20))?,
                    target(4, ConsolidatedFamily::B, 0x20)
                        .or_else(|| target(4, ConsolidatedFamily::A, 0x20))?,
                ],
                middle_controls,
                terminal_control,
                construction_radius,
            })
        })();
        if let Some(construction) = candidate {
            constructions.push(construction);
        }
    }
    constructions
}

fn owner_chart_bounds_match(
    carrier: B2OwnerChartCarrier,
    points: &[&B2ParameterPoint; 4],
    tail: &CatiaOwnerNumericTail,
) -> bool {
    let (axis, lower, upper) = if carrier == B2OwnerChartCarrier::B28 {
        (0, tail.lower(), tail.upper())
    } else {
        (
            1,
            [tail.lower()[1], tail.lower()[0]],
            [tail.upper()[1], tail.upper()[0]],
        )
    };
    let side_lower = [lower[0], lower[1], upper[1]];
    let side_upper = [upper[0], lower[1], upper[1]];
    let sides_match = (is_constant_line(points[0], axis, side_lower)
        && is_constant_line(points[1], axis, side_upper))
        || (is_constant_line(points[0], axis, side_upper)
            && is_constant_line(points[1], axis, side_lower));
    sides_match
        && is_chart_boundary(points[2], axis, lower[1], [lower[0], upper[0]])
        && is_chart_boundary(points[3], axis, upper[1], [lower[0], upper[0]])
}

fn is_constant_line(point: &B2ParameterPoint, axis: usize, expected: [f64; 3]) -> bool {
    point.line()
        == Some(LineRecord::Constant {
            axis,
            fields: expected.map(|value| (value != 0.0).then_some(value)),
        })
}

fn is_chart_boundary(
    point: &B2ParameterPoint,
    side_axis: usize,
    boundary: f64,
    range: [f64; 2],
) -> bool {
    if is_constant_line(
        point,
        usize::from(side_axis == 0),
        [boundary, range[0], range[1]],
    ) {
        return true;
    }
    let half_span = range[1] * 0.5 - range[0] * 0.5;
    let midpoint = range[0] * 0.5 + range[1] * 0.5;
    let near = |actual: f64, expected: f64| {
        (actual - expected).abs() <= EPS_PARAMETER_LINE * expected.abs().max(1.0)
    };
    matches!(
        point.line(),
        Some(LineRecord::Axial { origin, axis, range: [first, _] })
            if axis == side_axis
                && near(first, -half_span)
                && near(origin[axis], midpoint)
                && near(origin[usize::from(axis == 0)], boundary)
    )
}

fn b2_fixed_owner_packet(
    data: &[u8],
    frame: ConsolidatedFrame,
    source_index: usize,
    reference_encoding: B2OwnerReferenceEncoding,
) -> Option<B2OwnerPacket> {
    if data.get(frame.payload) != Some(&0x89) {
        return None;
    }
    let mut at = frame.payload.checked_add(1_usize)?;
    let mut references = [0u32; 9];
    let mut identity_encodings = [B2OwnerIdentityEncoding::RawU8; 9];
    for (index, (reference, identity_encoding)) in references
        .iter_mut()
        .zip(&mut identity_encodings)
        .enumerate()
    {
        (*reference, *identity_encoding) = match reference_encoding {
            B2OwnerReferenceEncoding::TaggedU16Strong if index % 2 == 0 => (
                tagged_u16_ref(data, &mut at)?,
                B2OwnerIdentityEncoding::Allocation(AllocationReferenceEncoding::TaggedU16),
            ),
            B2OwnerReferenceEncoding::TaggedU16Strong => compact_owner_identity(data, &mut at)?,
            B2OwnerReferenceEncoding::WidthCodedStrong if index % 2 == 0 => {
                compact_owner_identity(data, &mut at)?
            }
            B2OwnerReferenceEncoding::WidthCodedStrong => {
                let value = u32::from(*data.get(at)?);
                at = at.checked_add(1_usize)?;
                (value, B2OwnerIdentityEncoding::RawU8)
            }
            B2OwnerReferenceEncoding::AllCompact => compact_owner_identity(data, &mut at)?,
        };
    }
    let numeric_tail = b2_owner_numeric_tail(data.get(at..frame.end)?)?;
    Some(B2OwnerPacket {
        pos: frame.pos,
        source_index,
        header_token: frame.header_token,
        reference_encoding,
        references,
        identity_encodings,
        numeric_tail,
    })
}

fn b2_owner_frames(
    records: &[ConsolidatedRecord],
) -> impl Iterator<Item = (ConsolidatedFrame, usize)> + '_ {
    records
        .iter()
        .filter(|record| record.family() == ConsolidatedFamily::B && record.class() == 0x62)
        .filter_map(|record| Some((consolidated_frame(record)?, record.source_index())))
}

fn compact_owner_identity(data: &[u8], at: &mut usize) -> Option<(u32, B2OwnerIdentityEncoding)> {
    let lead = *data.get(*at)?;
    let encoding = match lead % 4 {
        1 => AllocationReferenceEncoding::BackwardDistance,
        0 if lead != 0 => AllocationReferenceEncoding::WidthCoded,
        _ => return None,
    };
    Some((
        compact_int(data, at)?,
        B2OwnerIdentityEncoding::Allocation(encoding),
    ))
}

fn tagged_u16_ref(data: &[u8], at: &mut usize) -> Option<u32> {
    (data.get(*at) == Some(&0x0a)).then_some(())?;
    persistent_ref(data, at)
}

fn b2_owner_numeric_tail(data: &[u8]) -> Option<CatiaOwnerNumericTail> {
    if data.len() != 62 {
        return None;
    }
    let header: [u8; 5] = data.get(..5)?.try_into().ok()?;
    if header[0] != 0x84 || !matches!(header[1], 0x41 | 0xc1) || header[4] != 0x0d {
        return None;
    }
    let parsed = super::counted_owner_tail::read_owner_numeric_bounds(data, 5)?;
    CatiaOwnerNumericTail::new(header, parsed.lower, parsed.upper, parsed.bounds)
}

pub(crate) fn b2_class5b5c_records_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Result<Vec<B2Class5b5cRecord>, CodecError> {
    let mut output = Vec::new();
    for record in records {
        if record.family() != ConsolidatedFamily::B {
            continue;
        }
        let Ok(class) = crate::families::b2::records::CatiaClass5b5c::try_from(record.class())
        else {
            continue;
        };
        let Some(payload) = record.payload().and_then(|range| data.get(range)) else {
            continue;
        };
        let payload = payload.to_vec();
        output.push(B2Class5b5cRecord {
            frame: ConsolidatedRawFrame::from_record(record, payload)?,
            source_index: record.source_index(),
            source_offset: record.source_range().start,
            class,
        });
    }
    Ok(output)
}

pub(in crate::families) fn b2_face_nodes_5f_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2FaceNode5f> + 'a {
    family_frames_from_records(records, ConsolidatedFamily::B, 0x5f).filter_map(|frame| {
        if data.get(frame.payload) != Some(&0x82) {
            return None;
        }
        let mut at = frame.payload.checked_add(1_usize)?;
        let (target_encoding, target) = if data.get(at) == Some(&0x0a) {
            (
                B2FaceNode5fTargetEncoding::TaggedU16Strong,
                persistent_ref(data, &mut at)?,
            )
        } else if data.get(at).is_some_and(|byte| byte % 4 == 3) {
            let reference = allocation_reference(data, &mut at)?;
            (B2FaceNode5fTargetEncoding::OwnedChild, reference.value)
        } else {
            (
                B2FaceNode5fTargetEncoding::Compact,
                compact_int(data, &mut at)?,
            )
        };
        let terminal = <[u8; 2]>::try_from(data.get(at..frame.end)?).ok()?;
        Some(B2FaceNode5f {
            pos: frame.pos,
            header_token: frame.header_token,
            target_encoding,
            target,
            terminal,
        })
    })
}

#[must_use]
#[cfg(test)]
fn b2_adjacent_face_owners(data: &[u8]) -> Vec<B2AdjacentFaceOwner> {
    let records = consolidated_records(data);
    b2_adjacent_face_owners_from_records(data, &records)
}

pub(crate) fn names_following_owner(
    terminal: &[u8],
    target: u32,
    last: u32,
    compact: bool,
) -> bool {
    let terminal_is_admitted = terminal == [0x03, 0x05] || (terminal == [0x03, 0x03] && compact);
    terminal_is_admitted && target.checked_add(1) == Some(last)
}

pub(crate) fn b2_adjacent_face_owners_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<B2AdjacentFaceOwner> {
    let mut nodes = BTreeMap::new();
    for record in records {
        for value in b2_face_nodes_5f_from_records(data, std::slice::from_ref(record)) {
            nodes.insert((record.source_index(), value.pos), value);
        }
    }
    let mut owners = BTreeMap::new();
    for value in b2_owner_packets_from_records(data, records) {
        owners.insert((value.source_index, value.pos), value);
    }
    let mut adjacent = Vec::new();
    for window in records.windows(2) {
        if !records_are_contiguous(window) {
            continue;
        }
        let [link_record, owner_record] = window else {
            continue;
        };
        let Some(face_node) = nodes.get(&(link_record.source_index(), link_record.byte_offset()))
        else {
            continue;
        };
        let Some(owner) = owners.get(&(owner_record.source_index(), owner_record.byte_offset()))
        else {
            continue;
        };
        if names_following_owner(
            &face_node.terminal,
            face_node.target,
            owner.references[8],
            owner.reference_encoding == B2OwnerReferenceEncoding::AllCompact,
        ) {
            adjacent.push(B2AdjacentFaceOwner {
                face_node: *face_node,
                owner: owner.clone(),
            });
        }
    }
    adjacent
}

pub(crate) fn b2_adjacent_face_counted_owners_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<B2AdjacentFaceCountedOwner> {
    let of_class = |class: u8| {
        records.iter().enumerate().filter(move |(_, record)| {
            record.family() == ConsolidatedFamily::B && record.class() == class
        })
    };
    let mut nodes = BTreeMap::new();
    for (record_index, record) in of_class(0x5f) {
        for value in b2_face_nodes_5f_from_records(data, std::slice::from_ref(record)) {
            nodes.insert(
                (record.source_index(), record.byte_offset()),
                (record_index, value),
            );
        }
    }
    let mut owners = BTreeMap::new();
    for (record_index, record) in of_class(0x62) {
        for value in b2_counted_owners_from_records(data, std::slice::from_ref(record)) {
            owners.insert((value.source_index, value.pos), (record_index, value));
        }
    }
    let mut adjacent = Vec::new();
    for (&(source_index, _), &(face_index, face_node)) in &nodes {
        if let Some((next_index, next_record)) = face_index
            .checked_add(1_usize)
            .and_then(|next_index| Some((next_index, records.get(next_index)?)))
        {
            if next_record.source_index() == source_index
                && records
                    .get(face_index..=next_index)
                    .is_some_and(records_are_contiguous)
            {
                let owner_pos = (source_index, next_record.byte_offset());
                if let Some((_, owner)) = owners.get(&owner_pos) {
                    if owner.references.last().copied().is_some_and(|last| {
                        names_following_owner(
                            &face_node.terminal,
                            face_node.target,
                            last,
                            face_node.target_encoding == B2FaceNode5fTargetEncoding::Compact
                                && owner.reference_encodings.last()
                                    == Some(&AllocationReferenceEncoding::WidthCoded),
                        )
                    }) {
                        if let Some((_, owner)) = owners.remove(&owner_pos) {
                            adjacent.push(B2AdjacentFaceCountedOwner { face_node, owner });
                            continue;
                        }
                    }
                }
            }
        }
        if face_node.target_encoding == B2FaceNode5fTargetEncoding::OwnedChild
            && face_node.terminal[0] % 4 == 3
            && face_node.terminal[1] == 0x03
        {
            let loop_ordinal = usize::from(face_node.terminal[0] >> 2);
            if let Some(target_loop_idx) = loop_ordinal
                .checked_add(1_usize)
                .and_then(|offset| face_index.checked_add(offset))
            {
                if let Some(target_record) = records.get(target_loop_idx) {
                    let owner_pos = (source_index, target_record.byte_offset());
                    if target_record.source_index() != source_index
                        || target_record.family() != ConsolidatedFamily::B
                        || target_record.class() != 0x62
                        || !records_are_contiguous(&records[face_index..=target_loop_idx])
                    {
                        continue;
                    }
                    if let Some((_, owner)) = owners.get(&owner_pos) {
                        if owner.reference_encodings.last()
                            != Some(&AllocationReferenceEncoding::BackwardDistance)
                        {
                            continue;
                        }
                        let surf_ordinal = usize::try_from(face_node.target).ok();
                        let target_surf_idx = surf_ordinal.and_then(|ordinal| {
                            ordinal
                                .checked_add(1_usize)
                                .and_then(|offset| face_index.checked_add(offset))
                        });
                        let owner_surf_dist = owner
                            .references
                            .last()
                            .copied()
                            .and_then(|dist| usize::try_from(dist).ok());
                        let owner_surf_idx =
                            owner_surf_dist.and_then(|dist| target_loop_idx.checked_sub(dist));
                        if target_surf_idx.is_some()
                            && target_surf_idx == owner_surf_idx
                            && target_surf_idx.is_some_and(|index| {
                                records.get(index).is_some_and(|record| {
                                    record.source_index() == source_index
                                        && record.family() == ConsolidatedFamily::B
                                        && record.class() == 0x37
                                })
                            })
                        {
                            if let Some((_, owner)) = owners.remove(&owner_pos) {
                                adjacent.push(B2AdjacentFaceCountedOwner { face_node, owner });
                            }
                        }
                    }
                }
            }
        }
    }
    adjacent
}

#[must_use]
#[cfg(test)]
fn b2_parameter_points(data: &[u8]) -> Vec<B2ParameterPoint> {
    let records = consolidated_records(data);
    b2_parameter_points_from_records(data, &records).collect()
}

fn class18_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<
    Item = (
        crate::wire::records::ConsolidatedFrame,
        CompactUnsigned,
        u8,
        &'a [u8],
    ),
> + 'a {
    family_frames_from_records(records, ConsolidatedFamily::B, 0x18).filter_map(move |frame| {
        if frame.header_token != 5 {
            return None;
        }
        let bytes = data.get(frame.payload..frame.end)?;
        let mut at = 0_usize;
        let operand = CompactUnsigned::read(bytes, &mut at)?;
        let control = *bytes.get(at)?;
        let lane = bytes.get(at.checked_add(1_usize)?..)?;
        Some((frame, operand, control, lane))
    })
}

fn is_sn05_class25_descriptor(
    records: &[ConsolidatedRecord],
    record_index: usize,
    control: u8,
    lane_len: usize,
) -> bool {
    if control != 0x80 || lane_len != 32 {
        return false;
    }
    let Some(next_index) = record_index.checked_add(1_usize) else {
        return false;
    };
    let Some(next) = records.get(next_index) else {
        return false;
    };
    next.family() == ConsolidatedFamily::B
        && next.class() == 0x25
        && records
            .get(record_index..=next_index)
            .is_some_and(records_are_contiguous)
}

fn parse_parameter_point(
    data: &[u8],
    records: &[ConsolidatedRecord],
    record_index: usize,
    record: &ConsolidatedRecord,
) -> Option<Result<B2ParameterPoint, ()>> {
    let (frame, operand, control, lane) =
        class18_records(data, std::slice::from_ref(record)).next()?;
    if is_sn05_class25_descriptor(records, record_index, control, lane.len()) {
        return Some(Err(()));
    }
    let payload = match lane.len() {
        8 => B2ParameterPointPayload::Scalar {
            value: f64_le(lane, 0)?,
        },
        16 => B2ParameterPointPayload::TwoScalars {
            values: read_f64_array::<2>(lane, 0)?.into(),
        },
        24 => B2ParameterPointPayload::ThreeScalars {
            values: read_f64_array::<3>(lane, 0)?.into(),
        },
        32 => B2ParameterPointPayload::FourScalars {
            values: read_f64_array::<4>(lane, 0)?.into(),
        },
        40 => B2ParameterPointPayload::FiveScalars {
            values: read_f64_array::<5>(lane, 0)?.into(),
        },
        48 => B2ParameterPointPayload::SixScalars {
            values: read_f64_array::<6>(lane, 0)?.into(),
        },
        _ => return None,
    };
    if !payload.matches_control(control) {
        return None;
    }
    Some(Ok(B2ParameterPoint {
        pos: frame.pos,
        end: frame.end,
        operand,
        control,
        payload,
    }))
}

pub(crate) fn b2_parameter_points_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2ParameterPoint> + 'a {
    records
        .iter()
        .enumerate()
        .filter_map(move |(record_index, record)| {
            parse_parameter_point(data, records, record_index, record)?.ok()
        })
}

pub(crate) fn b2_parameter_points_with_refusals(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Vec<B2ParameterPoint> {
    let mut points = Vec::new();
    let mut skipped_sn05 = 0_usize;
    for (record_index, record) in records.iter().enumerate() {
        match parse_parameter_point(data, records, record_index, record) {
            Some(Ok(point)) => points.push(point),
            Some(Err(())) => {
                if let Some(next) = skipped_sn05.checked_add(1) {
                    skipped_sn05 = next;
                }
            }
            None => {}
        }
    }
    if skipped_sn05 > 0 {
        refusal.push_counted(
            crate::loss::CatiaLossCode::GeometryParameterRangeInvalid,
            cadmpeg_core::decode::u64_from_index(skipped_sn05),
            format!(
                "{skipped_sn05} b2 03 18 control-0x80 descriptor record(s) precede class 0x25 (SN-05) and were skipped from parameter points."
            ),
        );
    }
    points
}

/// Decode complete consolidated class-`0x27` plane-carrier records.
#[must_use]
#[cfg(test)]
pub(crate) fn b2_plane_carriers(data: &[u8]) -> Vec<B2PlaneCarrier> {
    let records = consolidated_records(data);
    b2_plane_carriers_from_records(data, &records)
}

pub(crate) fn b2_plane_carriers_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<B2PlaneCarrier> {
    let mut carriers = Vec::new();
    for record in records
        .iter()
        .filter(|record| record.family() == ConsolidatedFamily::B && record.class() == 0x27)
    {
        let Some(range) = record.payload() else {
            continue;
        };
        let Some(&marker) = data.get(range.start) else {
            continue;
        };
        let Some(&selector) = range.start.checked_add(1_usize).and_then(|at| data.get(at)) else {
            continue;
        };
        if marker != 0xb4 {
            continue;
        }
        let Some(lane) = range
            .start
            .checked_add(2_usize)
            .and_then(|start| data.get(start..range.end))
        else {
            continue;
        };
        let payload = if let Ok(layout) = B2PlaneCarrierLayout::try_from(selector) {
            let count = layout.scalar_count();
            if count.checked_mul(size_of::<f64>()) != Some(lane.len()) {
                continue;
            }
            let Some(scalars) = finite_f64_lane(lane) else {
                continue;
            };
            let mut scalars = scalars.into_iter();
            let mut next = || scalars.next();
            let parsed = (|| {
                let point = [next()?, next()?];
                let origin_z = match layout {
                    B2PlaneCarrierLayout::SpatialImplicitY => Some(next()?),
                    _ => None,
                };
                let direction = match layout {
                    B2PlaneCarrierLayout::ImplicitX => [1.0, 0.0, 0.0],
                    B2PlaneCarrierLayout::ImplicitY | B2PlaneCarrierLayout::SpatialImplicitY => {
                        [0.0, 1.0, 0.0]
                    }
                    B2PlaneCarrierLayout::DirectionX => [next()?.get(), 0.0, 0.0],
                    B2PlaneCarrierLayout::DirectionY => [0.0, next()?.get(), 0.0],
                    B2PlaneCarrierLayout::DirectionXY => [next()?.get(), next()?.get(), 0.0],
                };
                Some((
                    point,
                    origin_z,
                    direction,
                    [next()?, next()?, next()?, next()?],
                ))
            })();
            let Some((point, origin_z, direction, bounds)) = parsed else {
                continue;
            };
            let (Some(direction), Some(u_range), Some(v_range)) = (
                ExactHypotUnitVector3::new(direction),
                IncreasingParameterInterval::new([bounds[0].get(), bounds[1].get()]),
                IncreasingParameterInterval::new([bounds[2].get(), bounds[3].get()]),
            ) else {
                continue;
            };
            B2PlaneCarrierPayload::Plane {
                layout,
                point: point.into(),
                direction,
                u_range,
                v_range,
                origin_z,
            }
        } else {
            let Some(values) = finite_f64_lane(lane) else {
                continue;
            };
            if values.is_empty() {
                continue;
            }
            B2PlaneCarrierPayload::ScalarLane { selector, values }
        };
        let Some(record_range) = record.range() else {
            continue;
        };
        carriers.push(B2PlaneCarrier {
            pos: record.byte_offset(),
            end: record_range.end,
            width: record.width(),
            flag: record.frame_flag(),
            header_token: record.header_token(),
            payload,
        });
    }
    carriers
}

pub(in crate::families) fn b2_plane_geometry(carrier: &B2PlaneCarrier) -> Option<SurfaceGeometry> {
    let B2PlaneCarrierPayload::Plane {
        point,
        direction,
        origin_z,
        ..
    } = &carrier.payload
    else {
        return None;
    };
    if !carrier.payload.valid_plane() {
        return None;
    }
    let z = origin_z.map_or(0.0, FiniteReal::get);
    let origin = FinitePoint3::new(Point3::new(point[0], point[1], z))?;
    let frame = OrthonormalFrame3::about_horizontal_normal((*direction).into())?;
    Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::new(origin, frame),
    )))
}

/// Decode class-`0x18` descriptors that prefix class-`0x25` edge definitions.
pub(in crate::families) fn b2_class25_descriptors_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<B2Class25Descriptor> {
    class18_records(data, records)
        .filter_map(|(frame, operand, control, lane)| {
            if !matches!(control, 0x02 | 0x0a) || !matches!(lane.len(), 16 | 24) {
                return None;
            }
            Some(B2Class25Descriptor {
                pos: frame.pos,
                record_id: operand.value(),
                control,
                values: finite_f64_lane(lane)?,
            })
        })
        .collect()
}

/// Shared-edge parameter range stored in a `b2 03 23` packet.
#[derive(Debug, Clone)]
pub(crate) struct B2EdgeParameters {
    pub(in crate::families) pos: usize,
    pub(crate) range: IncreasingParameterInterval,
    pub(crate) tolerance: FiniteReal,
}

/// Typed class-`0x18` descriptor immediately preceding a class-`0x25` edge.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2Class25Descriptor {
    pub(crate) pos: usize,
    pub(crate) record_id: u32,
    /// Descriptor control byte (`0x02` or `0x0a`).
    pub(crate) control: u8,
    pub(crate) values: Vec<FiniteReal>,
}

fn parameter_in_closed_range(value: f64, range: [f64; 2]) -> bool {
    range[0] < range[1]
        && cadmpeg_ir::scalar::parameter_in_domain(value, range, EPS_B2_RECORD_COARSE_GEOMETRY)
}

pub(in crate::families) fn b2_cone_point(cone: &ConeChart, uv: [f64; 2]) -> Option<Point3> {
    if !parameter_in_closed_range(uv[1], cone.slant_range.endpoints()) {
        return None;
    }
    let phi = uv[0] / cone.angular_scale.get();
    let (t1, t2, axis) = (
        cone.frame.reference().get(),
        cone.direction_y.get(),
        cone.frame.axis().get(),
    );
    let radial = [
        phi.cos() * t1[0] + phi.sin() * t2[0],
        phi.cos() * t1[1] + phi.sin() * t2[1],
        phi.cos() * t1[2] + phi.sin() * t2[2],
    ];
    let height = uv[1] * cone.radial_angle.get().sin();
    let radius = uv[1].mul_add(cone.radial_angle.get().cos(), cone.reference_radius.get());
    let origin = cone.origin.get();
    Some(Point3::new(
        origin.x + height * axis[0] + radius * radial[0],
        origin.y + height * axis[1] + radius * radial[1],
        origin.z + height * axis[2] + radius * radial[2],
    ))
}

pub(in crate::families) fn b2_cylinder_point(
    cylinder: &B2Cylinder,
    uv: [f64; 2],
) -> Option<Point3> {
    let CylinderChart {
        surface,
        bounds,
        chart,
    } = &cylinder.carrier;
    if !(0..2).all(|axis| parameter_in_closed_range(uv[axis], bounds[axis].endpoints())) {
        return None;
    }
    let [angle, height] = chart.point(uv);
    let radius = surface.radius().get();
    let axis = *surface.frame().axis().as_raw();
    let ref_direction = *surface.frame().reference().as_raw();
    let perpendicular = axis.cross(ref_direction);
    let origin = surface.origin().get();
    Some(Point3::new(
        origin.x
            + height * axis.x
            + radius * (angle.cos() * ref_direction.x + angle.sin() * perpendicular.x),
        origin.y
            + height * axis.y
            + radius * (angle.cos() * ref_direction.y + angle.sin() * perpendicular.y),
        origin.z
            + height * axis.z
            + radius * (angle.cos() * ref_direction.z + angle.sin() * perpendicular.z),
    ))
}

/// Arc-length circle support stored in a `b2 03 19` record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2Circle {
    pub(crate) pos: usize,
    pub(crate) layout: crate::families::b2::records::CatiaCircleLayout,
    pub(crate) record_id: u32,
    pub(crate) frame_token: u8,
    pub(crate) center_pair: FiniteVector<2>,
    pub(crate) radius: PositiveLength,
    pub(crate) range: IncreasingParameterInterval,
    pub(crate) chart_shift: FiniteReal,
}

/// One spatial circle carrier stored in a `b2 03 0f` record.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct B2SpatialCircle {
    pub(in crate::families) pos: usize,
    pub(in crate::families) header_token: u32,
    pub(in crate::families) center: FinitePoint3,
    pub(in crate::families) frame: OrthonormalFrame3,
    pub(in crate::families) radius: PositiveLength,
    pub(in crate::families) range: IncreasingParameterInterval,
    pub(in crate::families) chart_shift: FiniteReal,
}

#[must_use]
#[cfg(test)]
fn b2_spatial_circles(data: &[u8]) -> Vec<B2SpatialCircle> {
    let records = consolidated_records(data);
    b2_spatial_circles_from_records(data, &records).collect()
}

pub(in crate::families) fn b2_spatial_circles_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2SpatialCircle> + 'a {
    family_frames_from_records(records, ConsolidatedFamily::B, 0x0f)
        .filter_map(|frame| parse_b2_spatial_circle(data, frame))
}

fn parse_b2_spatial_circle(data: &[u8], frame: ConsolidatedFrame) -> Option<B2SpatialCircle> {
    let values = read_f64_array::<14>(data, frame.payload)?;
    if frame.end.checked_sub(frame.payload)? != 14_usize.checked_mul(size_of::<f64>())? {
        return None;
    }
    let center = FinitePoint3::from_coordinates(values[0], values[1], values[2]);
    let chart_shift_value = values[13];
    let values = values.map(FiniteReal::get);
    let radius = values[9];
    let range = [values[10], values[11]];
    if values[12].to_bits() != 1.0f64.to_bits() {
        return None;
    }
    let reference = ExactNormUnitVector3::new([values[3], values[4], values[5]])?;
    let transverse = ExactHypotUnitVector3::new([values[6], values[7], values[8]])?;
    let circle_frame = OrthonormalFrame3::completing(reference.into(), transverse.into())?;
    let radius = PositiveLength::new(radius)?;
    let range = IncreasingParameterInterval::new(range)?;
    Some(B2SpatialCircle {
        pos: frame.pos,
        header_token: frame.header_token,
        center,
        frame: circle_frame,
        radius,
        range,
        chart_shift: chart_shift_value,
    })
}

/// Analytic cylinder support stored in a `b2 03 28` record.
#[derive(Debug, Clone)]
pub(crate) struct B2Cylinder {
    pub(crate) header: crate::wire::records::WidthCodedToken,
    pub(crate) pos: usize,
    pub(crate) carrier: CylinderChart,
}

impl B2Cylinder {
    pub(in crate::families) fn surface_geometry(&self) -> SurfaceGeometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(self.carrier.surface))
    }
}

/// Axis-and-profile surface of revolution stored in a `b2 03 2d` record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2Revolution {
    pub(crate) pos: usize,
    pub(crate) reference_token: crate::families::b2::records::CatiaRevolutionReferenceToken,
    pub(crate) profile_reference: u16,
    pub(crate) origin: FinitePoint3,
    pub(crate) profile_frame: UnitFrame3<ExactDeviation, SquaredLength>,
    pub(crate) axis: ExactUnitVector3,
    pub(crate) angular_range: IncreasingParameterInterval,
    pub(crate) angular_interval: IncreasingParameterInterval,
    pub(crate) profile_range: IncreasingParameterInterval,
    pub(crate) angular_scale: PositiveReal,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2ResolvedRevolution {
    pub(in crate::families) revolution_index: usize,
    pub(crate) revolution: B2Revolution,
    pub(crate) profile: B2Circle,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2LineProfile {
    pub(crate) pos: usize,
    pub(crate) origin: FinitePoint3,
    pub(crate) direction: ExactUnitVector3,
    pub(crate) range: IncreasingParameterInterval,
}

/// Decode `b2 03 29` analytic cone charts.
#[must_use]
#[cfg(test)]
fn b2_cones(data: &[u8]) -> Vec<ConeChart> {
    let records = consolidated_records(data);
    b2_cones_from_records(data, &records).collect()
}

fn parse_b2_analytic<T>(
    data: &[u8],
    records: &[ConsolidatedRecord],
    class: u8,
    label: &str,
    mut refusal: Option<&mut crate::nurbs::LaneRefusals>,
    parse: impl Fn(crate::wire::records::ConsolidatedFrame, &[u8]) -> Option<Option<T>>,
) -> Vec<T> {
    let mut out = Vec::new();
    for frame in family_frames_from_records(records, ConsolidatedFamily::B, class) {
        let Some(payload) = data.get(frame.payload..frame.end) else {
            continue;
        };
        let Some(parsed) = parse(frame, payload) else {
            continue;
        };
        match parsed {
            Some(item) => out.push(item),
            None => {
                if let Some(refusal) = refusal.as_deref_mut() {
                    refusal.push_solver(
                        format_args!("b2 03 {class:02x} {label} record at byte {}", frame.pos),
                        "states an invalid frame, radius, angle, or range",
                    );
                }
            }
        }
    }
    out
}

pub(crate) fn b2_cones_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = ConeChart> + 'a {
    b2_cones_with_refusals(data, records, None).into_iter()
}

pub(in crate::families) fn b2_cones_with_refusals(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: Option<&mut crate::nurbs::LaneRefusals>,
) -> Vec<ConeChart> {
    parse_b2_analytic(data, records, 0x29, "cone", refusal, |frame, payload| {
        if payload.len() != 184 {
            return None;
        }
        Some(
            ConeChart::read(frame.pos, payload, |surface| surface)
                .filter(|cone| cone.slant_shift == FiniteReal::ZERO),
        )
    })
}

/// Decode `b2 03 2d` axis-and-profile surfaces of revolution.
#[must_use]
#[cfg(test)]
fn b2_revolutions(data: &[u8]) -> Vec<B2Revolution> {
    let records = consolidated_records(data);
    b2_revolutions_from_records(data, &records).collect()
}

pub(crate) fn b2_revolutions_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2Revolution> + 'a {
    b2_revolutions_with_refusals(data, records, None).into_iter()
}

pub(in crate::families) fn b2_revolutions_with_refusals(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: Option<&mut crate::nurbs::LaneRefusals>,
) -> Vec<B2Revolution> {
    parse_b2_analytic(
        data,
        records,
        0x2d,
        "revolution",
        refusal,
        |frame, payload| {
            if !(payload.len() == 0xae
                && payload.get(131..133) == Some(&[0x05, 0x05])
                && f64_le(payload, 141) == Some(FiniteReal::ONE)
                && f64_le(payload, 149) == Some(FiniteReal::ONE)
                && f64_le(payload, 157) == Some(FiniteReal::ZERO)
                && payload.get(165) == Some(&0x01))
            {
                return None;
            }
            let parse = || -> Option<B2Revolution> {
                let reference_token =
                    crate::families::b2::records::CatiaRevolutionReferenceToken::try_from(
                        *payload.first()?,
                    )
                    .ok()?;
                let profile_reference = View::u16_le_at(payload, 1)?;
                let axis_frame = read_f64_array::<12>(payload, 3)?;
                let bounds = read_f64_array::<4>(payload, 99)?;
                let angular_scale = f64_le(payload, 133)?;
                let mean_angle_parameter = f64_le(payload, 166)?.get();
                let origin =
                    FinitePoint3::from_coordinates(axis_frame[0], axis_frame[1], axis_frame[2]);
                let axis_frame = axis_frame.map(FiniteReal::get);
                let bounds = bounds.map(FiniteReal::get);
                let unit = ExactUnitVector3::new;
                let direction_x = unit([axis_frame[3], axis_frame[4], axis_frame[5]])?;
                let direction_y = unit([axis_frame[6], axis_frame[7], axis_frame[8]])?;
                let axis = unit([axis_frame[9], axis_frame[10], axis_frame[11]])?;
                let profile_frame = UnitFrame3::right_handed(direction_x, direction_y, axis)?;
                let angular_range = IncreasingParameterInterval::new([bounds[0], bounds[1]])?;
                let profile_range = IncreasingParameterInterval::new([bounds[2], bounds[3]])?;
                let angular_scale = PositiveReal::new(angular_scale.get())?;
                let angular_interval = IncreasingParameterInterval::new([
                    bounds[0] / angular_scale.get(),
                    bounds[1] / angular_scale.get(),
                ])?;
                (profile_reference != 0
                    && angular_interval.lower() == 0.5
                    && (bounds[1] - bounds[0]) / angular_scale.get() == std::f64::consts::TAU
                    && mean_angle_parameter / angular_scale.get() == std::f64::consts::PI + 0.5)
                    .then_some(B2Revolution {
                        pos: frame.pos,
                        reference_token,
                        profile_reference,
                        origin,
                        profile_frame,
                        axis,
                        angular_range,
                        angular_interval,
                        profile_range,
                        angular_scale,
                    })
            };
            Some(parse())
        },
    )
}

#[must_use]
#[cfg(test)]
fn b2_resolved_revolutions(data: &[u8]) -> Vec<B2ResolvedRevolution> {
    let records = consolidated_records(data);
    b2_resolved_revolutions_from_records(data, &records)
}

pub(crate) fn b2_resolved_revolutions_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<B2ResolvedRevolution> {
    b2_resolved_revolutions_with_refusals(data, records, None)
}

pub(in crate::families) fn b2_resolved_revolutions_with_refusals(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: Option<&mut crate::nurbs::LaneRefusals>,
) -> Vec<B2ResolvedRevolution> {
    let mut profiles = std::collections::BTreeMap::new();
    for circle in b2_circles_with_refusals(data, records, refusal) {
        let key = (
            circle.range.lower().to_bits(),
            circle.range.upper().to_bits(),
        );
        cadmpeg_core::decode::insert_unique(&mut profiles, key, circle);
    }
    b2_revolutions_from_records(data, records)
        .enumerate()
        .filter_map(|(revolution_index, revolution)| {
            let key = (
                revolution.profile_range.lower().to_bits(),
                revolution.profile_range.upper().to_bits(),
            );
            let profile = profiles.get(&key)?.as_ref()?;
            Some(B2ResolvedRevolution {
                revolution_index,
                revolution,
                profile: profile.clone(),
            })
        })
        .collect()
}

#[must_use]
#[cfg(test)]
fn b2_line_profiles(data: &[u8]) -> Vec<B2LineProfile> {
    let records = consolidated_records(data);
    b2_line_profiles_from_records(data, &records).collect()
}

pub(crate) fn b2_line_profiles_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2LineProfile> + 'a {
    b2_line_profiles_with_refusals(data, records, None).into_iter()
}

pub(in crate::families) fn b2_line_profiles_with_refusals(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: Option<&mut crate::nurbs::LaneRefusals>,
) -> Vec<B2LineProfile> {
    parse_b2_analytic(
        data,
        records,
        0x0e,
        "line profile",
        refusal,
        |frame, payload| {
            if payload.len() != 9 * 8 {
                return None;
            }
            let parse = || -> Option<B2LineProfile> {
                let values = read_f64_array::<9>(payload, 0)?;
                let origin = FinitePoint3::from_coordinates(values[0], values[1], values[2]);
                let values = values.map(FiniteReal::get);
                let direction = ExactUnitVector3::new([values[3], values[4], values[5]])?;
                let range = IncreasingParameterInterval::new([values[7], values[8]])?;
                (values[6].to_bits() == 1.0_f64.to_bits()).then_some(B2LineProfile {
                    pos: frame.pos,
                    origin,
                    direction,
                    range,
                })
            };
            Some(parse())
        },
    )
}

/// Decode `b2 03 2b` doubly periodic torus charts.
#[must_use]
#[cfg(test)]
fn b2_tori(data: &[u8]) -> Vec<TorusChart> {
    let records = consolidated_records(data);
    b2_tori_from_records(data, &records).collect()
}

/// The torus charts of either handedness (`docs/formats/catia.md` §5.14).
pub(crate) fn b2_tori_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = TorusChart> + 'a {
    b2_tori_with_refusals(data, records, None).into_iter()
}

pub(in crate::families) fn b2_tori_with_refusals(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: Option<&mut crate::nurbs::LaneRefusals>,
) -> Vec<TorusChart> {
    parse_b2_analytic(data, records, 0x2b, "torus", refusal, |frame, payload| {
        if payload.len() != 200 {
            return None;
        }
        Some(TorusChart::read(frame.pos, payload))
    })
}

pub(in crate::families) fn b2_torus_charts<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = TorusChart> + 'a {
    b2_tori_with_refusals(data, records, None).into_iter()
}

/// Decode `b2 03 2a` radius-scaled sphere charts.
#[must_use]
#[cfg(test)]
fn b2_spheres(data: &[u8]) -> Vec<SphereChart> {
    let records = consolidated_records(data);
    b2_spheres_from_records(data, &records).collect()
}

pub(crate) fn b2_spheres_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = SphereChart> + 'a {
    b2_spheres_with_refusals(data, records, None).into_iter()
}

pub(in crate::families) fn b2_spheres_with_refusals(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: Option<&mut crate::nurbs::LaneRefusals>,
) -> Vec<SphereChart> {
    parse_b2_analytic(data, records, 0x2a, "sphere", refusal, |frame, payload| {
        if !matches!(payload.len(), 144 | 152) {
            return None;
        }
        Some(SphereChart::read(frame.pos, payload))
    })
}

#[must_use]
pub(in crate::families) fn b2_cone_geometry(cone: &ConeChart) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone.surface))
}

#[must_use]
pub(in crate::families) fn b2_sphere_geometry(sphere: &SphereChart) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere.surface()))
}

#[must_use]
pub(in crate::families) fn b2_torus_geometry(torus: &TorusChart) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus.surface()))
}

/// Decode standalone `b2 03 28` analytic cylinder supports.
#[must_use]
#[cfg(test)]
pub(in crate::families) fn b2_cylinders(data: &[u8]) -> Vec<B2Cylinder> {
    let records = consolidated_records(data);
    b2_cylinders_from_records(data, &records).collect()
}

pub(crate) fn b2_cylinders_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2Cylinder> + 'a {
    b2_cylinders_with_refusals(data, records, None).into_iter()
}

pub(in crate::families) fn b2_cylinders_with_refusals(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: Option<&mut crate::nurbs::LaneRefusals>,
) -> Vec<B2Cylinder> {
    parse_b2_analytic(
        data,
        records,
        0x28,
        "cylinder",
        refusal,
        |frame, payload| {
            let carrier = match CylinderChart::read_framed(payload) {
                crate::analytic::charts::FramedRecord::NotAFrame => return None,
                crate::analytic::charts::FramedRecord::Invalid => return Some(None),
                crate::analytic::charts::FramedRecord::Valid(chart) => chart,
            };
            let parse_header = || -> Option<B2Cylinder> {
                let width = frame.payload.checked_sub(frame.pos.checked_add(4)?)?;
                let width = ConsolidatedFrameWidth::try_from(u8::try_from(width).ok()?).ok()?;
                Some(B2Cylinder {
                    header: crate::wire::records::WidthCodedToken::new(width, frame.header_token)
                        .ok()?,
                    pos: frame.pos,
                    carrier,
                })
            };
            Some(parse_header())
        },
    )
}

pub(crate) fn b2_circles_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2Circle> + 'a {
    b2_circles_with_refusals(data, records, None).into_iter()
}

pub(in crate::families) fn b2_circles_with_refusals(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: Option<&mut crate::nurbs::LaneRefusals>,
) -> Vec<B2Circle> {
    parse_b2_analytic(data, records, 0x19, "circle", refusal, |frame, payload| {
        let len = u8::try_from(payload.len()).ok()?;
        let layout = crate::families::b2::records::CatiaCircleLayout::try_from(len).ok()?;
        let mut at = 0_usize;
        let record_id = compact_int(payload, &mut at)?;
        let values_end = at.checked_add(5 * 8)?;
        if values_end.checked_add(9) != Some(payload.len())
            || payload.get(values_end) != Some(&0x01)
        {
            return None;
        }
        let parse = || -> Option<B2Circle> {
            let frame_token = u8::try_from(frame.header_token).ok()?;
            let values = read_f64_array::<5>(payload, at)?;
            let chart_shift = f64_le(payload, values_end.checked_add(1)?)?;
            let center_pair = FiniteVector::from([values[0], values[1]]);
            let [c1, c2, radius, lo, hi] = values.map(FiniteReal::get);
            let radius = PositiveLength::new(radius)?;
            let range = IncreasingParameterInterval::new([lo, hi])?;
            (c1.abs() <= 1e6 && c2.abs() <= 1e6).then_some(B2Circle {
                pos: frame.pos,
                layout,
                record_id,
                frame_token,
                center_pair,
                radius,
                range,
                chart_shift,
            })
        };
        Some(parse())
    })
}

pub(crate) fn circle_range_is_full_turn(radius: f64, range: [f64; 2]) -> bool {
    let error = (range[1] * 0.5 - range[0] * 0.5) - std::f64::consts::PI * radius;
    error.is_finite() && error.abs() <= EPS_B2_RECORD_COARSE_GEOMETRY * 0.5
}

/// Decode structurally repeated `b2 03 23` edge-range packets.
#[must_use]
#[cfg(test)]
fn b2_edge_parameters(data: &[u8]) -> Vec<B2EdgeParameters> {
    let records = consolidated_records(data);
    b2_edge_parameters_from_records(data, &records).collect()
}

pub(in crate::families) fn b2_edge_parameters_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2EdgeParameters> + 'a {
    family_frames_from_records(records, ConsolidatedFamily::B, 0x23).filter_map(move |frame| {
        let pos = frame.pos;
        if frame.end.checked_sub(frame.payload) != Some(0x4e) {
            return None;
        }
        let values = read_f64_array::<9>(data, frame.payload.checked_add(6_usize)?)?;
        let tolerance = values[2];
        let values = values.map(FiniteReal::get);
        let range = IncreasingParameterInterval::new([values[0], values[1]])?;
        if values[0] == values[3]
            && values[0] == values[6]
            && values[1] == values[4]
            && values[1] == values[7]
            && values[5] == 1.0
            && values[2] == values[8]
        {
            Some(B2EdgeParameters {
                pos,
                range,
                tolerance,
            })
        } else {
            None
        }
    })
}

pub(in crate::families) fn b2_offset_supports_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<B2OffsetSupport> {
    const PRECEDING_RECORD: AllocationReference = AllocationReference {
        value: 1,
        encoding: AllocationReferenceEncoding::BackwardDistance,
    };
    let mut offsets = records
        .iter()
        .filter(|record| record.family() == ConsolidatedFamily::B && record.header_token() == 5)
        .filter_map(|record| {
            let offset = OffsetRecord::read(record.class(), data.get(record.payload()?)?)?;
            let scalars = offset.scalars?;
            if offset.support.encoding != AllocationReferenceEncoding::WidthCoded
                || offset
                    .result
                    .is_some_and(|result| result != PRECEDING_RECORD)
                || scalars
                    .result_class
                    .is_some_and(|class| class != (ConsolidatedFamily::B, 0x31))
            {
                return None;
            }
            let [u_range, v_range] = scalars.limits;
            Some(B2OffsetSupport {
                pos: record.byte_offset(),
                support_id: offset.support.value,
                distance: scalars.distance,
                u_range,
                v_range,
            })
        })
        .collect::<Vec<_>>();
    offsets.sort_unstable_by_key(|offset| offset.pos);
    offsets
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::families) enum OffsetSupportBinding {
    Bound(usize),
    Missing,
    Ambiguous,
}

pub(in crate::families) fn offset_support_carriers(
    offsets: &[B2OffsetSupport],
    carriers: &[FreeformSurface],
) -> Vec<OffsetSupportBinding> {
    const RELATIVE_PARAMETER_TOLERANCE: f64 = 1e-3;
    let mut bindings = Vec::new();
    for offset in offsets {
        let [u0, u1] = offset.u_range.endpoints();
        let [v0, v1] = offset.v_range.endpoints();
        let mut selected = None;
        let mut ambiguous = false;
        for (index, carrier) in carriers.iter().enumerate() {
            let surface = &carrier.geometry;
            let (Some(&u_min), Some(&u_max), Some(&v_min), Some(&v_max)) = (
                surface.u_knots().first(),
                surface.u_knots().last(),
                surface.v_knots().first(),
                surface.v_knots().last(),
            ) else {
                continue;
            };
            let u_span = u_max - u_min;
            let v_span = v_max - v_min;
            if !u_span.is_finite() || u_span <= 0.0 || !v_span.is_finite() || v_span <= 0.0 {
                continue;
            }
            let u_tolerance = RELATIVE_PARAMETER_TOLERANCE * u_span;
            let v_tolerance = RELATIVE_PARAMETER_TOLERANCE * v_span;
            let contains = u0 >= u_min - u_tolerance
                && u1 <= u_max + u_tolerance
                && v0 >= v_min - v_tolerance
                && v1 <= v_max + v_tolerance;
            let has_v_limit = |limit: f64| {
                surface
                    .v_knots()
                    .iter()
                    .any(|knot| (*knot - limit).abs() <= v_tolerance)
            };
            if contains && has_v_limit(v0) && has_v_limit(v1) && selected.replace(index).is_some() {
                ambiguous = true;
            }
        }
        bindings.push(if ambiguous {
            OffsetSupportBinding::Ambiguous
        } else {
            selected.map_or(OffsetSupportBinding::Missing, OffsetSupportBinding::Bound)
        });
    }
    bindings
}

/// Selected class of a fixed-nine owner identity target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[wire(repr = u8, error_fmt = "target_class {value:#x} is not 0x5d or 0x5e")]
pub(crate) enum CatiaOwnerIdentityClass {
    /// Class-`0x5d` vertex record.
    #[wire(code = 0x5d)]
    Vertex,
    /// Class-`0x5e` edge record.
    #[wire(code = 0x5e)]
    Edge,
}

/// Payload-layout discriminator of a consolidated arc-length circle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[wire(repr = u8, start = 0x32, error_fmt = "layout {value:#x} is not 0x32..=0x34")]
pub(crate) enum CatiaCircleLayout {
    /// Identity packed in six bits (`0x32`).
    PackedSix,
    /// Identity packed in one byte (`0x33`).
    Byte,
    /// Identity packed in two bytes (`0x34`).
    Word,
}

/// Reference-token dialect of a consolidated surface of revolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[wire(repr = u8, error_fmt = "reference_token {value:#x} is not 0x08 or 0x0a")]
pub(crate) enum CatiaRevolutionReferenceToken {
    /// Reference lead `0x08` followed by a two-byte value.
    #[wire(code = 0x08)]
    Lead08,
    /// Reference lead `0x0a` followed by a two-byte value.
    #[wire(code = 0x0a)]
    Lead0a,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CatiaOwnerChartMiddleControl {
    Control03,
    Control05,
}

impl CatiaOwnerChartMiddleControl {
    pub(crate) fn from_byte(value: u8) -> Option<Self> {
        match value {
            0x03 => Some(Self::Control03),
            0x05 => Some(Self::Control05),
            _ => None,
        }
    }

    pub(crate) fn as_byte(self) -> u8 {
        match self {
            Self::Control03 => 0x03,
            Self::Control05 => 0x05,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CatiaOwnerChartTerminalControl {
    Control01,
    Control05,
}

impl CatiaOwnerChartTerminalControl {
    pub(crate) fn from_byte(value: u8) -> Option<Self> {
        match value {
            0x01 => Some(Self::Control01),
            0x05 => Some(Self::Control05),
            _ => None,
        }
    }

    pub(crate) fn as_byte(self) -> u8 {
        match self {
            Self::Control01 => 0x01,
            Self::Control05 => 0x05,
        }
    }
}

/// Record class of a consolidated B-family class-`0x5b` or class-`0x5c` frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[wire(repr = u8, start = 0x5b, error_fmt = "class {value:#x} is not 0x5b or 0x5c")]
pub(crate) enum CatiaClass5b5c {
    /// Class `0x5b`.
    Class5b,
    /// Class `0x5c`.
    Class5c,
}

pub(crate) struct PackedRoster<'a> {
    pub(crate) count: usize,
    pub(crate) zero_prefix: bool,
    pub(crate) packed: &'a [u8],
}

impl PackedRoster<'_> {
    pub(crate) fn control(&self) -> u8 {
        self.packed[0] & 0x0f
    }

    pub(crate) fn member_bit(&self, index: usize) -> bool {
        let Some(bit) = index.checked_add(4_usize) else {
            return false;
        };
        let Some(&byte) = self.packed.get(bit / 8) else {
            return false;
        };
        let Ok(shift) = u32::try_from(bit % 8) else {
            return false;
        };
        1_u8.checked_shl(shift).is_some_and(|mask| byte & mask != 0)
    }
}

pub(crate) fn packed_roster(payload: &[u8]) -> Option<PackedRoster<'_>> {
    if payload.len() > usize::from(u8::MAX) {
        return None;
    }
    let count = usize::from(payload.first()?.checked_sub(0x80)?);
    if count == 0 {
        return None;
    }
    let mut at = 1_usize;
    for _ in 0..count {
        allocation_reference(payload, &mut at)?;
    }
    let total_bits = count.checked_add(4_usize)?;
    let width = total_bits.div_ceil(8);
    let tail = payload.get(at..)?;
    let zero_prefix = Some(tail.len()) == width.checked_add(2_usize) && tail.first() == Some(&0);
    let tail = if zero_prefix { tail.get(1..)? } else { tail };
    let (&terminal, packed) = tail.split_last()?;
    let used_last_bits = u32::try_from(total_bits % 8).ok()?;
    let has_trailing_bits = used_last_bits != 0
        && packed
            .last()?
            .checked_shr(used_last_bits)
            .is_none_or(|bits| bits != 0);
    if terminal != 0x03 || packed.len() != width || has_trailing_bits {
        return None;
    }
    Some(PackedRoster {
        count,
        zero_prefix,
        packed,
    })
}

pub(crate) fn singleton_face_orientation_bit(
    bytes: &[u8],
    record: &ConsolidatedRecord,
) -> Option<bool> {
    if record.family() != ConsolidatedFamily::B
        || record.class() != 0x61
        || record.flag() != ConsolidatedFrameFlag::Flag03
    {
        return None;
    }
    let payload = bytes.get(record.payload()?)?;
    let roster = packed_roster(payload)?;
    (roster.count == 1 && roster.control() == 3).then(|| roster.member_bit(0))
}

#[cfg(test)]
mod tests;
