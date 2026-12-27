// SPDX-License-Identifier: Apache-2.0
//! B2/B3/B4-family consolidated record vocabulary.
//!
//! Decodes analytic circle, cylinder, cone, and revolution charts, offset and
//! construction-use supports, class-`0x5e`/`0x62` owner and link records,
//! parameter-space packets, consolidated plane carriers, and consolidated UV
//! pcurves.

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::ConeSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, NonNegativeLength, NonZeroLength, PositiveLength, PositiveReal,
};
use cadmpeg_ir::scalar::{FiniteVector, OrthonormalFrame3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::mem::size_of;

use crate::analytic::{
    angular_range_is_in_turn, azimuth_sense, cone_radius_at, periodic_angular_range_is_valid,
    sphere_chart_origin, ChartMap,
};
use crate::checked::{
    ExactDeviation, ExactHypotUnitVector3, ExactNormUnitVector3, ExactUnitVector3, HypotLength,
    RelaxedDeviation, RelaxedUnitVector2, RelaxedUnitVector3, SquaredLength, UnitFrame3,
};
use crate::families::a5a8::records::FreeformSurface;
use crate::families::chart_curve::LineRecord;
use crate::families::offset_record::OffsetRecord;
use crate::families::owner_numeric_tail::CatiaOwnerNumericTail;
use crate::wire::bytes::persistent_ref;
use crate::wire::bytes::{
    allocation_reference, compact_int, f64_le, f64_point, finite_f64_lane, read_f64_array,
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
const EPS_B2_RECORD_EXACT_GEOMETRY: f64 = 1.0e-12;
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
    /// Unsplit five-scalar layout.
    FiveScalars {
        /// Stored scalar payload.
        values: FiniteVector<5>,
    },
}

impl B2ParameterPointPayload {
    pub(crate) const fn byte_len(&self, operand: CompactUnsigned) -> u8 {
        let count = match self {
            Self::Scalar { .. } => 1,
            Self::TwoScalars { .. } => 2,
            Self::ThreeScalars { .. } => 3,
            Self::FiveScalars { .. } => 5,
        };
        operand.byte_len() + 1 + 8 * count
    }

    fn line(&self, control: u8) -> Option<LineRecord> {
        let (scalars, count) = match self {
            Self::Scalar { value } => ([value.get(), 0.0, 0.0, 0.0, 0.0], 1),
            Self::TwoScalars { values } => ([values[0], values[1], 0.0, 0.0, 0.0], 2),
            Self::ThreeScalars { values } => ([values[0], values[1], values[2], 0.0, 0.0], 3),
            Self::FiveScalars { values } => (values.get(), 5),
        };
        LineRecord::compact(control, &scalars[..count])
    }

    pub(crate) fn matches_control(&self, control: u8) -> bool {
        self.line(control).is_some_and(|line| match line {
            LineRecord::Directed { direction, .. } => {
                (direction[0].hypot(direction[1]) - 1.0).abs() <= EPS_PARAMETER_LINE
            }
            LineRecord::Constant { .. } | LineRecord::Axial { .. } => true,
        })
    }
}

/// Stored scalar layout of a consolidated class-`0x27` plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub(crate) enum B2PlaneCarrierLayout {
    /// Point and bounds; U is implicit +X.
    ImplicitX,
    /// Point, stored U-X component, and bounds; U-Y is zero.
    DirectionX,
    /// Point, both stored XY components of U, and bounds.
    DirectionXY,
    /// Point and bounds; U is implicit +Y.
    ImplicitY,
    /// Point, stored U-Y component, and bounds; U-X is zero.
    DirectionY,
    /// Origin XYZ and bounds; U is implicit +Y.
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

impl From<B2PlaneCarrierLayout> for u8 {
    fn from(value: B2PlaneCarrierLayout) -> Self {
        match value {
            B2PlaneCarrierLayout::ImplicitX => 0xec,
            B2PlaneCarrierLayout::DirectionX => 0xe4,
            B2PlaneCarrierLayout::DirectionXY => 0xc4,
            B2PlaneCarrierLayout::ImplicitY => 0xdc,
            B2PlaneCarrierLayout::DirectionY => 0xd4,
            B2PlaneCarrierLayout::SpatialImplicitY => 0xd8,
        }
    }
}

impl TryFrom<u8> for B2PlaneCarrierLayout {
    type Error = String;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0xec => Ok(Self::ImplicitX),
            0xe4 => Ok(Self::DirectionX),
            0xc4 => Ok(Self::DirectionXY),
            0xdc => Ok(Self::ImplicitY),
            0xd4 => Ok(Self::DirectionY),
            0xd8 => Ok(Self::SpatialImplicitY),
            other => Err(format!("unknown plane selector {other:#04x}")),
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
                    let mut at = frame.payload + 1;
                    let mut parsed = [0u32; 127];
                    let mut valid = true;
                    for value in parsed.iter_mut().take(count) {
                        let Some(reference) = compact_int(data, &mut at) else {
                            valid = false;
                            break;
                        };
                        *value = reference;
                    }
                    if valid && at == end {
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
        let references = [
            allocation_reference(data, &mut at)?,
            allocation_reference(data, &mut at)?,
            allocation_reference(data, &mut at)?,
            allocation_reference(data, &mut at)?,
            allocation_reference(data, &mut at)?,
        ];
        let [curve_ref, start_vertex_ref, end_vertex_ref, start_parameter_ref, end_parameter_ref] =
            references.map(|reference| reference.value);
        let reference_encodings = references.map(|reference| reference.encoding);
        let terminal_at = at;
        let tail = *data.get(terminal_at)?;
        let terminal = allocation_reference(data, &mut at)?;
        let terminal_allowed = at == frame.end
            && at == terminal_at + 1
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
            || !matches!(frame.end - frame.payload, 0x22 | 0x24 | 0x26)
            || frame.end.checked_sub(8).and_then(|at| f64_le(data, at)) != Some(FiniteReal::ONE)
        {
            continue;
        }
        let refs_end = frame.end - 8;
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

pub(in crate::families) fn b2_counted_owner_payload(
    payload: &[u8],
) -> Option<Vec<(u32, AllocationReferenceEncoding)>> {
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
    let tail = payload.get(at..)?;
    if tail.is_empty() {
        return None;
    }
    super::counted_owner_tail::CountedOwnerTail::new(tail.to_vec())?;
    Some(refs)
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
        let Some(count) = data
            .get(frame.payload)
            .and_then(|lead| lead.checked_sub(0x80))
        else {
            continue;
        };
        if count == 0 {
            continue;
        }
        let mut at = frame.payload + 1;
        let mut references = Vec::new();
        let mut reference_encodings = Vec::new();
        let mut valid = true;
        for _ in 0..count {
            let Some(reference) = allocation_reference(data, &mut at) else {
                valid = false;
                break;
            };
            references.push(reference.value);
            reference_encodings.push(reference.encoding);
        }
        if !valid || at >= frame.end {
            continue;
        }
        let Some(tail) =
            super::counted_owner_tail::CountedOwnerTail::new(data[at..frame.end].to_vec())
        else {
            continue;
        };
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
        if index > 0 && !crate::wire::records::records_are_contiguous(&records[index - 1..=index]) {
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
            let bridge = owner_chart_bridge(data, references, carrier_kind)?;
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

fn owner_chart_bridge(
    data: &[u8],
    record: &ConsolidatedRecord,
    carrier: B2OwnerChartCarrier,
) -> Option<B2OwnerChartBridge> {
    let mut frames =
        family_frames_from_records(std::slice::from_ref(record), ConsolidatedFamily::B, 0x37);
    let frame = frames.next()?;
    if frames.next().is_some() {
        return None;
    }
    if frame.header_token != 5 {
        return None;
    }
    let count = match *data.get(frame.payload)? {
        0x85 => 5,
        0x88 => 8,
        _ => return None,
    };
    let mut at = frame.payload + 1;
    let mut references = [None; 8];
    for slot in references.iter_mut().take(count) {
        let reference = allocation_reference(data, &mut at)?;
        *slot = Some(B2OwnerChartBridgeReference {
            value: reference.value,
            encoding: reference.encoding,
        });
    }
    let carrier_reference = references[0]?;
    if carrier_reference.value != 1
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
    at += 1;
    if count == 5 {
        let unit_token = *data.get(at)?;
        let construction_radius = PositiveLength::new(f64_le(data, at + 1)?.get())?;
        let middle_controls = [
            CatiaOwnerChartMiddleControl::from_byte(*data.get(at + 9)?)?,
            CatiaOwnerChartMiddleControl::from_byte(*data.get(at + 10)?)?,
        ];
        let zeros = data.get(at + 11..at + 19)?;
        let terminal_control = CatiaOwnerChartTerminalControl::from_byte(*data.get(at + 19)?)?;
        if unit_token != 0x05
            || zeros != [0; 8]
            || data.get(at + 20) != Some(&0x05)
            || at + 21 != frame.end
        {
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
        let control_tokens: [u8; 3] = data.get(at..at + 3)?.try_into().ok()?;
        let zeros = data.get(at + 3..at + 11)?;
        let terminal_control = *data.get(at + 11)?;
        if control_tokens != [0x09, 0x05, 0x05]
            || zeros != [0; 8]
            || terminal_control != 0x01
            || data.get(at + 12) != Some(&0x05)
            || at + 13 != frame.end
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
            if record.family() != ConsolidatedFamily::B
                || record.class() != 0x37
                || record.header_token() != 5
            {
                return None;
            }
            let payload = record.payload()?;
            if payload.len() != 28 || data.get(payload.start) != Some(&0x85) {
                return None;
            }
            let mut at = payload.start + 1;
            let references = [
                allocation_reference(data, &mut at)?,
                allocation_reference(data, &mut at)?,
                allocation_reference(data, &mut at)?,
                allocation_reference(data, &mut at)?,
                allocation_reference(data, &mut at)?,
            ];
            if references.iter().any(|reference| {
                reference.encoding != AllocationReferenceEncoding::BackwardDistance
                    || reference.value == 0
            }) {
                return None;
            }
            if data.get(at..at + 2) != Some(&[0x11, 0x05][..])
                || data.get(at + 12..at + 20) != Some(&[0; 8][..])
                || data.get(at + 20..at + 22) != Some(&[0x01, 0x05][..])
                || at + 22 != payload.end
            {
                return None;
            }
            let construction_radius = PositiveLength::new(f64_le(data, at + 2)?.get())?;
            let middle_controls = [
                CatiaOwnerChartMiddleControl::from_byte(*data.get(at + 10)?)?,
                CatiaOwnerChartMiddleControl::from_byte(*data.get(at + 11)?)?,
            ];
            let terminal_control = CatiaOwnerChartTerminalControl::from_byte(*data.get(at + 20)?)?;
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
                pos: record.byte_offset(),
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
    if is_constant_line(point, 1 - side_axis, [boundary, range[0], range[1]]) {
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
                && near(origin[1 - axis], boundary)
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
    let mut at = frame.payload + 1;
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
                at += 1;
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

    let values = read_f64_array::<4>(data, 5)?.map(FiniteReal::get);
    let lower = [values[0], values[1]];
    let upper = [values[2], values[3]];
    if data.get(37) != Some(&0x01) {
        return None;
    }
    let mut view = View::over_retained(data);
    view.seek(38)?;
    let mut bounds = [[0.0; 2]; 3];
    for bound in &mut bounds {
        bound[0] = view.f32_le()?;
        bound[1] = view.f32_le()?;
    }
    CatiaOwnerNumericTail::new(header, lower, upper, bounds)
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
        let mut at = frame.payload + 1;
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
        let terminal_is_admitted = face_node.terminal == [0x03, 0x05]
            || (face_node.terminal == [0x03, 0x03]
                && owner.reference_encoding == B2OwnerReferenceEncoding::AllCompact);
        if terminal_is_admitted && face_node.target.checked_add(1) == Some(owner.references[8]) {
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
        if let Some(next_record) = records.get(face_index + 1) {
            if next_record.source_index() == source_index
                && records_are_contiguous(&records[face_index..=face_index + 1])
            {
                let owner_pos = (source_index, next_record.byte_offset());
                if let Some((_, owner)) = owners.get(&owner_pos) {
                    if (face_node.terminal == [0x03, 0x05]
                        || face_node.terminal == [0x03, 0x03]
                            && face_node.target_encoding == B2FaceNode5fTargetEncoding::Compact
                            && owner.reference_encodings.last()
                                == Some(&AllocationReferenceEncoding::WidthCoded))
                        && face_node.target.checked_add(1) == owner.references.last().copied()
                    {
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
            if let Some(target_loop_idx) = face_index.checked_add(1 + loop_ordinal) {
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
                        let target_surf_idx =
                            surf_ordinal.and_then(|ordinal| face_index.checked_add(1 + ordinal));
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

pub(crate) fn b2_parameter_points_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2ParameterPoint> + 'a {
    family_frames_from_records(records, ConsolidatedFamily::B, 0x18).filter_map(move |frame| {
        if frame.header_token != 5 {
            return None;
        }
        let bytes = data.get(frame.payload..frame.end)?;
        let mut at = 0;
        let operand = CompactUnsigned::read(bytes, &mut at)?;
        let control = *bytes.get(at)?;
        at += 1;
        let payload = match bytes.len() - at {
            8 => B2ParameterPointPayload::Scalar {
                value: f64_le(bytes, at)?,
            },
            16 => B2ParameterPointPayload::TwoScalars {
                values: read_f64_array::<2>(bytes, at)?.into(),
            },
            24 => B2ParameterPointPayload::ThreeScalars {
                values: read_f64_array::<3>(bytes, at)?.into(),
            },
            40 => B2ParameterPointPayload::FiveScalars {
                values: read_f64_array::<5>(bytes, at)?.into(),
            },
            _ => return None,
        };
        if !payload.matches_control(control) {
            return None;
        }
        Some(B2ParameterPoint {
            pos: frame.pos,
            end: frame.end,
            operand,
            control,
            payload,
        })
    })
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
        let Some(&selector) = data.get(range.start + 1) else {
            continue;
        };
        if marker != 0xb4 {
            continue;
        }
        let Some(lane) = data.get(range.start + 2..range.end) else {
            continue;
        };
        let payload = if let Ok(layout) = B2PlaneCarrierLayout::try_from(selector) {
            let count = layout.scalar_count();
            if lane.len() != count * size_of::<f64>() {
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
    let mut descriptors = Vec::new();
    for frame in family_frames_from_records(records, ConsolidatedFamily::B, 0x18) {
        let parsed = (|| {
            if frame.header_token != 5 {
                return None;
            }
            let mut at = frame.payload;
            let record_id = compact_int(data, &mut at)?;
            let control = *data.get(at)?;
            at += 1;
            if !matches!(control, 0x02 | 0x0a) {
                return None;
            }
            let lane = data.get(at..frame.end)?;
            matches!(lane.len(), 16 | 24).then_some((record_id, control, lane))
        })();
        let Some((record_id, control, lane)) = parsed else {
            continue;
        };
        let Some(values) = finite_f64_lane(lane) else {
            continue;
        };
        descriptors.push(B2Class25Descriptor {
            pos: frame.pos,
            record_id,
            control,
            values,
        });
    }
    descriptors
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

pub(in crate::families) fn b2_cone_point(cone: &B2Cone, uv: [f64; 2]) -> Option<Point3> {
    if !parameter_in_closed_range(uv[1], cone.slant_range.endpoints()) {
        return None;
    }
    let phi = uv[0] / cone.angular_scale.get();
    let (t1, t2, axis) = (
        cone.frame.reference().get(),
        cone.t2.get(),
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
    if !parameter_in_closed_range(uv[0], cylinder.u_range.endpoints())
        || !parameter_in_closed_range(uv[1], cylinder.v_range.endpoints())
    {
        return None;
    }
    let radius = cylinder.radius.get();
    let angle = uv[0] / radius;
    let axis = Vector3::from(cylinder.frame.axis().get());
    let ref_direction = Vector3::from(cylinder.frame.reference().get());
    let perpendicular = axis.cross(ref_direction);
    let origin = cylinder.origin.get();
    Some(Point3::new(
        origin.x
            + uv[1] * axis.x
            + radius * (angle.cos() * ref_direction.x + angle.sin() * perpendicular.x),
        origin.y
            + uv[1] * axis.y
            + radius * (angle.cos() * ref_direction.y + angle.sin() * perpendicular.y),
        origin.z
            + uv[1] * axis.z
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
    if frame.end.checked_sub(frame.payload)? != 14 * size_of::<f64>() {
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
    pub(crate) origin: FinitePoint3,
    pub(crate) frame: UnitFrame3<RelaxedDeviation, HypotLength>,
    pub(crate) radius: PositiveLength,
    pub(crate) u_range: IncreasingParameterInterval,
    pub(crate) v_range: IncreasingParameterInterval,
    pub(crate) layout: B2CylinderLayout,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum B2CylinderLayout {
    /// Layout `0x5a` with a stored frame token.
    Full5a { frame_token: u8 },
    /// Layout `0x52` with a fixed X-axis frame.
    Full52,
    /// Layout `0x62` with a stored planar vector.
    RangeOrigin { stored_vector: RelaxedUnitVector2 },
}

impl B2Cylinder {
    pub(crate) fn frame_token(&self) -> u8 {
        match self.layout {
            B2CylinderLayout::Full5a { frame_token } => frame_token,
            B2CylinderLayout::Full52 => 0x1d,
            B2CylinderLayout::RangeOrigin { .. } => 0x0e,
        }
    }

    pub(crate) fn range_origin(&self) -> Option<f64> {
        matches!(self.layout, B2CylinderLayout::RangeOrigin { .. })
            .then(|| cylinder_range_origin(self.radius.get(), self.u_range.endpoints()))
    }

    pub(in crate::families) fn surface_geometry(&self) -> SurfaceGeometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::new(
                self.origin,
                self.frame.into(),
                self.radius,
            ),
        ))
    }
}

/// Slant-coordinate cone chart stored in a `b2 03 29` record.
#[derive(Debug, Clone)]
pub(crate) struct B2Cone {
    pub(crate) pos: usize,
    pub(crate) origin: FinitePoint3,
    pub(crate) frame: UnitFrame3<RelaxedDeviation, SquaredLength>,
    pub(crate) t2: RelaxedUnitVector3,
    pub(crate) radial_angle: Angle,
    pub(crate) reference_radius: FiniteReal,
    pub(crate) angular_range: IncreasingParameterInterval,
    pub(crate) slant_range: IncreasingParameterInterval,
    pub(crate) angular_scale: PositiveReal,
    pub(crate) angular_domain: IncreasingParameterInterval,
    pub(crate) surface: ConeSurface,
}

impl B2Cone {
    pub(in crate::families) fn chart(&self) -> ChartMap {
        ChartMap::cone(
            azimuth_sense(self.surface.frame(), Vector3::from(self.t2.get())),
            self.angular_scale,
            self.slant_range.lower(),
            self.radial_angle.get(),
        )
    }

    /// The cone at `distance` outside this one, on the same chart.
    pub(in crate::families) fn offset(self, distance: f64) -> Option<Self> {
        let moved = SolvedSurfaceGeometry::Cone(self.surface).analytic_offset(distance)?;
        let SolvedSurfaceGeometry::Cone(surface) = moved else {
            return None;
        };
        let shift = surface
            .origin()
            .get()
            .vector_from(self.surface.origin().get());
        let growth = surface.radius().get() - self.surface.radius().get();
        Some(Self {
            origin: FinitePoint3::new(self.origin.get().translated(shift, 1.0))?,
            reference_radius: FiniteReal::new(self.reference_radius.get() + growth)?,
            surface,
            ..self
        })
    }

    pub(in crate::families) fn surface_from_apex(&self) -> Option<ConeSurface> {
        let height = self.reference_radius.get() * self.radial_angle.get().tan();
        let apex = self
            .origin
            .get()
            .translated(Vector3::from(self.frame.axis().get()), -height);
        Some(ConeSurface::new(
            FinitePoint3::new(apex)?,
            self.frame.into(),
            NonNegativeLength::ZERO,
            PositiveReal::ONE,
            self.surface.half_angle(),
        ))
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

/// Radius-scaled sphere chart stored in a `b2 03 2a` record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2Sphere {
    pub(crate) pos: usize,
    pub(crate) center: FinitePoint3,
    pub(crate) frame: UnitFrame3<ExactDeviation, HypotLength>,
    pub(crate) direction_y: ExactHypotUnitVector3,
    pub(crate) radius: PositiveLength,
    pub(crate) construction_radius: PositiveLength,
    pub(crate) azimuth_range: IncreasingParameterInterval,
    pub(crate) latitude_range: IncreasingParameterInterval,
}

/// Doubly periodic torus chart stored in a `b2 03 2b` record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct B2Torus {
    pub(crate) pos: usize,
    pub(crate) center: FinitePoint3,
    pub(crate) frame: UnitFrame3<ExactDeviation, SquaredLength>,
    pub(crate) direction_y: ExactUnitVector3,
    pub(crate) major_radius: PositiveLength,
    pub(crate) minor_radius: PositiveLength,
    pub(crate) major_angular_range: IncreasingParameterInterval,
    pub(crate) major_angular_domain: IncreasingParameterInterval,
    pub(crate) minor_angular_range: IncreasingParameterInterval,
    pub(crate) minor_angular_domain: IncreasingParameterInterval,
    pub(crate) major_scale: PositiveReal,
    pub(crate) minor_scale: PositiveReal,
}

impl B2Sphere {
    pub(in crate::families) fn chart(&self) -> ChartMap {
        ChartMap::arc_lengths(1.0, [self.construction_radius.get(); 2])
    }
}

impl B2Torus {
    pub(in crate::families) fn chart(&self) -> ChartMap {
        ChartMap::arc_lengths(
            azimuth_sense(&self.frame.into(), Vector3::from(self.direction_y.get())),
            [self.major_scale.get(), self.minor_scale.get()],
        )
    }
}

/// Decode `b2 03 29` analytic cone charts.
#[must_use]
#[cfg(test)]
fn b2_cones(data: &[u8]) -> Vec<B2Cone> {
    let records = consolidated_records(data);
    b2_cones_from_records(data, &records).collect()
}

pub(crate) fn b2_cones_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2Cone> + 'a {
    b2_cone_charts(data, records).map(|(cone, _)| cone)
}

/// The cone charts, each with whether its azimuth runs clockwise about the axis.
pub(in crate::families) fn b2_cone_charts<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = (B2Cone, bool)> + 'a {
    let mut frames = family_frames_from_records(records, ConsolidatedFamily::B, 0x29);
    std::iter::from_fn(move || loop {
        let frame = frames.next()?;
        let pos = frame.pos;
        let p = frame.payload;
        if frame.end - p != 0xb8 {
            continue;
        }
        let Some(stored) = read_f64_array::<23>(data, p) else {
            continue;
        };
        let origin = FinitePoint3::from_coordinates(stored[0], stored[1], stored[2]);
        let radial_angle = Angle::from_assigned_real(stored[12]);
        let reference_radius = stored[13];
        let values = stored.map(FiniteReal::get);
        let t1: [f64; 3] = [values[3], values[4], values[5]];
        let t2: [f64; 3] = [values[6], values[7], values[8]];
        let axis: [f64; 3] = [values[9], values[10], values[11]];
        let angular_range = [values[14], values[15]];
        let mut slant_range = [values[16], values[17]];
        let angular_scale = values[18];
        let angular_domain = [values[21], values[22]];
        if slant_range[0].abs() <= EPS_B2_RECORD_EXACT_GEOMETRY {
            slant_range[0] = 0.0;
        }
        let unit = RelaxedUnitVector3::new;
        let (Some(t1), Some(t2), Some(axis)) = (unit(t1), unit(t2), unit(axis)) else {
            continue;
        };
        let (Some(slant_range), Some(angular_scale)) = (
            IncreasingParameterInterval::new(slant_range),
            PositiveReal::new(angular_scale),
        ) else {
            continue;
        };
        let Some((frame, reversed)) = UnitFrame3::either_handed(axis, t1, t2) else {
            continue;
        };
        if !(0.0 < radial_angle.get()
            && radial_angle.get() < std::f64::consts::FRAC_PI_2
            && angular_range_is_in_turn(angular_range, angular_domain)
            && values[19] == 1.0
            && values[20] == 0.0)
        {
            continue;
        }
        let (Some(angular_range), Some(angular_domain)) = (
            IncreasingParameterInterval::new(angular_range),
            IncreasingParameterInterval::new(angular_domain),
        ) else {
            continue;
        };
        let (Some(half_angle), Some(radius)) = (
            Angle::new(std::f64::consts::FRAC_PI_2 - radial_angle.get()),
            cone_radius_at(reference_radius.get(), radial_angle, slant_range.lower()),
        ) else {
            continue;
        };
        let start = origin.get().translated(
            Vector3::from(axis.get()),
            slant_range.lower() * radial_angle.get().sin(),
        );
        let Some(start) = FinitePoint3::new(start) else {
            continue;
        };
        return Some((
            B2Cone {
                pos,
                origin,
                frame,
                t2,
                radial_angle,
                reference_radius,
                angular_range,
                slant_range,
                angular_scale,
                angular_domain,
                surface: ConeSurface::new(
                    start,
                    frame.into(),
                    radius,
                    PositiveReal::ONE,
                    half_angle,
                ),
            },
            reversed,
        ));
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
    let mut frames = family_frames_from_records(records, ConsolidatedFamily::B, 0x2d);
    std::iter::from_fn(move || loop {
        let frame = frames.next()?;
        let p = frame.payload;
        let Ok(reference_token) = data.get(p).copied().ok_or(()).and_then(|token| {
            crate::families::b2::records::CatiaRevolutionReferenceToken::try_from(token)
                .map_err(|_| ())
        }) else {
            continue;
        };
        if frame.end - p != 0xae
            || data.get(p + 131..p + 133) != Some(&[0x05, 0x05])
            || f64_le(data, p + 141) != Some(FiniteReal::ONE)
            || f64_le(data, p + 149) != Some(FiniteReal::ONE)
            || f64_le(data, p + 157) != Some(FiniteReal::ZERO)
            || data.get(p + 165) != Some(&0x01)
        {
            continue;
        }
        let Some(profile_reference) = View::u16_le_at(data, p + 1) else {
            continue;
        };
        let Some(axis_frame) = read_f64_array::<12>(data, p + 3) else {
            continue;
        };
        let Some(bounds) = read_f64_array::<4>(data, p + 99) else {
            continue;
        };
        let Some(angular_scale) = f64_le(data, p + 133) else {
            continue;
        };
        let Some(mean_angle_parameter) = f64_le(data, p + 166) else {
            continue;
        };
        let origin = FinitePoint3::from_coordinates(axis_frame[0], axis_frame[1], axis_frame[2]);
        let axis_frame = axis_frame.map(FiniteReal::get);
        let bounds = bounds.map(FiniteReal::get);
        let mean_angle_parameter = mean_angle_parameter.get();
        let direction_x: [f64; 3] = [axis_frame[3], axis_frame[4], axis_frame[5]];
        let direction_y: [f64; 3] = [axis_frame[6], axis_frame[7], axis_frame[8]];
        let axis: [f64; 3] = [axis_frame[9], axis_frame[10], axis_frame[11]];
        let unit = ExactUnitVector3::new;
        let (Some(direction_x), Some(direction_y), Some(axis)) =
            (unit(direction_x), unit(direction_y), unit(axis))
        else {
            continue;
        };
        let Some(profile_frame) = UnitFrame3::right_handed(direction_x, direction_y, axis) else {
            continue;
        };
        let (Some(angular_range), Some(profile_range), Some(angular_scale)) = (
            IncreasingParameterInterval::new([bounds[0], bounds[1]]),
            IncreasingParameterInterval::new([bounds[2], bounds[3]]),
            PositiveReal::new(angular_scale.get()),
        ) else {
            continue;
        };
        let Some(angular_interval) = IncreasingParameterInterval::new([
            bounds[0] / angular_scale.get(),
            bounds[1] / angular_scale.get(),
        ]) else {
            continue;
        };
        if profile_reference == 0
            || angular_interval.lower() != 0.5
            || (bounds[1] - bounds[0]) / angular_scale.get() != std::f64::consts::TAU
            || mean_angle_parameter / angular_scale.get() != std::f64::consts::PI + 0.5
        {
            continue;
        }
        return Some(B2Revolution {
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
        });
    })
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
    let mut profiles = std::collections::BTreeMap::new();
    for circle in b2_circles_from_records(data, records) {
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
    family_frames_from_records(records, ConsolidatedFamily::B, 0x0e).filter_map(|frame| {
        if frame.end - frame.payload != 9 * 8 {
            return None;
        }
        let values = read_f64_array::<9>(data, frame.payload)?;
        let origin = FinitePoint3::from_coordinates(values[0], values[1], values[2]);
        let values = values.map(FiniteReal::get);
        let direction: [f64; 3] = [values[3], values[4], values[5]];
        let direction = ExactUnitVector3::new(direction)?;
        let range = IncreasingParameterInterval::new([values[7], values[8]])?;
        (values[6].to_bits() == 1.0_f64.to_bits()).then_some(B2LineProfile {
            pos: frame.pos,
            origin,
            direction,
            range,
        })
    })
}

/// Decode `b2 03 2b` doubly periodic torus charts.
#[must_use]
#[cfg(test)]
fn b2_tori(data: &[u8]) -> Vec<B2Torus> {
    let records = consolidated_records(data);
    b2_tori_from_records(data, &records).collect()
}

pub(crate) fn b2_tori_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2Torus> + 'a {
    torus_charts(data, records, false).map(|(torus, _)| torus)
}

pub(in crate::families) fn owned_torus_charts<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = (B2Torus, bool)> + 'a {
    torus_charts(data, records, true)
}

fn torus_charts<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
    allow_reversed: bool,
) -> impl Iterator<Item = (B2Torus, bool)> + 'a {
    family_frames_from_records(records, ConsolidatedFamily::B, 0x2b).filter_map(move |frame| {
        let p = frame.payload;
        (frame.end.checked_sub(p) == Some(200)).then_some(())?;
        let values = read_f64_array::<25>(data, p)?;
        let center = FinitePoint3::from_coordinates(values[0], values[1], values[2]);
        let values = values.map(FiniteReal::get);
        let direction_x: [f64; 3] = [values[3], values[4], values[5]];
        let direction_y: [f64; 3] = [values[6], values[7], values[8]];
        let axis: [f64; 3] = [values[9], values[10], values[11]];
        let major_radius = values[12];
        let minor_radius = values[13];
        let major_angular_range = [values[14], values[15]];
        let major_angular_domain = [values[16], values[17]];
        let minor_angular_range = [values[18], values[19]];
        let minor_angular_domain = [values[20], values[21]];
        let major_scale = values[22];
        let minor_scale = values[23];
        let direction_x = ExactUnitVector3::new(direction_x)?;
        let direction_y = ExactUnitVector3::new(direction_y)?;
        let axis = ExactUnitVector3::new(axis)?;
        let (axis_frame, reversed) = UnitFrame3::either_handed(axis, direction_x, direction_y)
            .filter(|(_, reversed)| allow_reversed || !reversed)?;
        let major_radius = PositiveLength::new(major_radius)?;
        let minor_radius = PositiveLength::new(minor_radius)?;
        let major_scale = PositiveReal::new(major_scale)?;
        let minor_scale = PositiveReal::new(minor_scale)?;
        (periodic_angular_range_is_valid(major_angular_range, major_angular_domain)
            && periodic_angular_range_is_valid(minor_angular_range, minor_angular_domain)
            && values[24] == 0.0)
            .then_some(())?;
        Some((
            B2Torus {
                pos: frame.pos,
                center,
                frame: axis_frame,
                direction_y,
                major_radius,
                minor_radius,
                major_angular_range: IncreasingParameterInterval::new(major_angular_range)?,
                major_angular_domain: IncreasingParameterInterval::new(major_angular_domain)?,
                minor_angular_range: IncreasingParameterInterval::new(minor_angular_range)?,
                minor_angular_domain: IncreasingParameterInterval::new(minor_angular_domain)?,
                major_scale,
                minor_scale,
            },
            reversed,
        ))
    })
}

/// Decode `b2 03 2a` radius-scaled sphere charts.
#[must_use]
#[cfg(test)]
fn b2_spheres(data: &[u8]) -> Vec<B2Sphere> {
    let records = consolidated_records(data);
    b2_spheres_from_records(data, &records).collect()
}

pub(crate) fn b2_spheres_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2Sphere> + 'a {
    family_frames_from_records(records, ConsolidatedFamily::B, 0x2a).filter_map(move |frame| {
        let p = frame.payload;
        (frame.end.checked_sub(p) == Some(152)).then_some(())?;
        let values = read_f64_array::<19>(data, p)?;
        let center = FinitePoint3::from_coordinates(values[0], values[1], values[2]);
        let values = values.map(FiniteReal::get);
        let stored_x: [f64; 3] = [values[3], values[4], values[5]];
        let stored_y: [f64; 3] = [values[6], values[7], values[8]];
        let stored_axis: [f64; 3] = [values[9], values[10], values[11]];
        let radius = values[12];
        let azimuth_range = [values[13], values[14]];
        let latitude_range = [values[15], values[16]];
        let construction_radius = PositiveLength::new(values[17])?;
        let chart_origin = values[18];
        let expected_chart_origin =
            sphere_chart_origin(azimuth_range, latitude_range, construction_radius)?;
        let chart_origin_tolerance = (construction_radius.get()
            * (azimuth_range[0].abs() + azimuth_range[1].abs() + std::f64::consts::PI)
            + expected_chart_origin.abs())
            * f64::EPSILON;
        ((chart_origin - expected_chart_origin).abs() <= chart_origin_tolerance).then_some(())?;
        let radius = PositiveLength::new(radius)?;
        let unit_direction =
            |stored: [f64; 3]| ExactHypotUnitVector3::from_scaled(stored, radius.get());
        let direction_x = unit_direction(stored_x)?;
        let direction_y = unit_direction(stored_y)?;
        let axis = unit_direction(stored_axis)?;
        Some(B2Sphere {
            pos: frame.pos,
            center,
            frame: UnitFrame3::right_handed(axis, direction_x, direction_y)?,
            direction_y,
            radius,
            construction_radius,
            azimuth_range: IncreasingParameterInterval::new(azimuth_range)?,
            latitude_range: IncreasingParameterInterval::new(latitude_range)?,
        })
    })
}

#[must_use]
pub(in crate::families) fn b2_cone_geometry(cone: &B2Cone) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone.surface))
}

#[must_use]
pub(in crate::families) fn b2_sphere_geometry(sphere: &B2Sphere) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::new(
            sphere.center,
            sphere.frame.into(),
            NonZeroLength::from(sphere.radius),
        ),
    ))
}

#[must_use]
pub(in crate::families) fn b2_torus_geometry(torus: &B2Torus) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
        cadmpeg_ir::geometry::analytic::TorusSurface::new(
            torus.center,
            torus.frame.into(),
            torus.major_radius,
            NonZeroLength::from(torus.minor_radius),
        ),
    ))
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
    family_frames_from_records(records, ConsolidatedFamily::B, 0x28)
        .filter_map(move |frame| parse_b2_cylinder(data, frame))
}

fn parse_b2_cylinder(data: &[u8], frame: ConsolidatedFrame) -> Option<B2Cylinder> {
    let width = u8::try_from(frame.payload.checked_sub(frame.pos.checked_add(4)?)?).ok()?;
    let width = ConsolidatedFrameWidth::try_from(width).ok()?;
    let header = crate::wire::records::WidthCodedToken::new(width, frame.header_token).ok()?;
    let pos = frame.pos;
    let layout = u8::try_from(frame.end.checked_sub(frame.payload)?).ok()?;
    let p = frame.payload;
    let origin = f64_point(data, p)?;
    let frame_token = *data.get(p + 24)?;
    match layout {
        0x5a => {
            if data.get(p + 89) != Some(&0x07) {
                return None;
            }
            let vector = read_f64_array::<2>(data, p + 25)?.map(FiniteReal::get);
            let one = f64_le(data, p + 41)?.get();
            let radius = f64_le(data, p + 49)?.get();
            let u_range = read_f64_array::<2>(data, p + 57)?.map(FiniteReal::get);
            let v_range = read_f64_array::<2>(data, p + 73)?.map(FiniteReal::get);
            if one != 1.0 || !circle_range_is_full_turn(radius, u_range) {
                return None;
            }
            let vector = RelaxedUnitVector2::from_hypot(vector)?;
            let radius = PositiveLength::new(radius)?;
            let u_range = IncreasingParameterInterval::new(u_range)?;
            let v_range = IncreasingParameterInterval::new(v_range)?;
            let axis = match frame_token {
                0x19 => vector,
                0x1c => vector.reverse_quarter_turn(),
                _ => return None,
            };
            Some(B2Cylinder {
                header,
                pos,
                origin,
                frame: UnitFrame3::in_xy_plane(axis),
                radius,
                u_range,
                v_range,
                layout: B2CylinderLayout::Full5a { frame_token },
            })
        }
        0x52 => {
            if frame_token != 0x1d
                || f64_le(data, p + 25)? != FiniteReal::ONE
                || f64_le(data, p + 33)? != FiniteReal::ONE
                || data.get(p + 81) != Some(&0x07)
            {
                return None;
            }
            let radius = f64_le(data, p + 41)?.get();
            let u_range = read_f64_array::<2>(data, p + 49)?.map(FiniteReal::get);
            let v_range = read_f64_array::<2>(data, p + 65)?.map(FiniteReal::get);
            if !circle_range_is_full_turn(radius, u_range) {
                return None;
            }
            let radius = PositiveLength::new(radius)?;
            let u_range = IncreasingParameterInterval::new(u_range)?;
            let v_range = IncreasingParameterInterval::new(v_range)?;
            Some(B2Cylinder {
                header,
                pos,
                origin,
                frame: UnitFrame3::X_AXIS_Y_REFERENCE,
                radius,
                u_range,
                v_range,
                layout: B2CylinderLayout::Full52,
            })
        }
        0x62 if frame_token == 0x0e && data.get(p + 89) == Some(&0x03) => {
            let vector = read_f64_array::<2>(data, p + 25)?.map(FiniteReal::get);
            let one = f64_le(data, p + 41)?.get();
            let radius = f64_le(data, p + 49)?.get();
            let u_range = read_f64_array::<2>(data, p + 57)?.map(FiniteReal::get);
            let v_range = read_f64_array::<2>(data, p + 73)?.map(FiniteReal::get);
            let range_origin = f64_le(data, p + 90)?.get();
            let expected_range_origin = cylinder_range_origin(radius, u_range);
            if one != 1.0
                || range_origin.to_bits() != expected_range_origin.to_bits()
                || !circle_range_is_within_full_turn(radius, u_range)
            {
                return None;
            }
            let vector = RelaxedUnitVector2::from_hypot(vector)?;
            let radius = PositiveLength::new(radius)?;
            let u_range = IncreasingParameterInterval::new(u_range)?;
            let v_range = IncreasingParameterInterval::new(v_range)?;
            Some(B2Cylinder {
                header,
                pos,
                origin,
                frame: UnitFrame3::about_y_axis(vector),
                radius,
                u_range,
                v_range,
                layout: B2CylinderLayout::RangeOrigin {
                    stored_vector: vector,
                },
            })
        }
        _ => None,
    }
}

pub(crate) fn cylinder_range_origin(radius: f64, u_range: [f64; 2]) -> f64 {
    (u_range[0] + u_range[1]) * 0.5 - std::f64::consts::PI * radius
}

pub(crate) fn b2_circles_from_records<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = B2Circle> + 'a {
    let mut frames = family_frames_from_records(records, ConsolidatedFamily::B, 0x19);
    std::iter::from_fn(move || loop {
        let frame = frames.next()?;
        let pos = frame.pos;
        let Some(layout) = u8::try_from(frame.end - frame.payload)
            .ok()
            .and_then(|layout| {
                crate::families::b2::records::CatiaCircleLayout::try_from(layout).ok()
            })
        else {
            continue;
        };
        let Ok(frame_token) = u8::try_from(frame.header_token) else {
            continue;
        };
        let mut at = frame.payload;
        let Some(record_id) = compact_int(data, &mut at) else {
            continue;
        };
        let Some(values) = read_f64_array::<5>(data, at) else {
            continue;
        };
        let values_end = at + 5 * size_of::<f64>();
        if values_end + 9 != frame.end || data.get(values_end) != Some(&0x01) {
            continue;
        }
        let Some(chart_shift) = f64_le(data, values_end + 1) else {
            continue;
        };
        let center_pair = FiniteVector::from([values[0], values[1]]);
        let [c1, c2, radius, lo, hi] = values.map(FiniteReal::get);
        let (Some(radius), Some(range)) = (
            PositiveLength::new(radius),
            IncreasingParameterInterval::new([lo, hi]),
        ) else {
            continue;
        };
        if c1.abs() <= 1e6 && c2.abs() <= 1e6 {
            return Some(B2Circle {
                pos,
                layout,
                record_id,
                frame_token,
                center_pair,
                radius,
                range,
                chart_shift,
            });
        }
    })
}

pub(crate) fn circle_range_is_full_turn(radius: f64, range: [f64; 2]) -> bool {
    let error = circle_half_turn_error(radius, range);
    error.is_finite() && error.abs() <= EPS_B2_RECORD_COARSE_GEOMETRY * 0.5
}

pub(crate) fn circle_range_is_within_full_turn(radius: f64, range: [f64; 2]) -> bool {
    let error = circle_half_turn_error(radius, range);
    error.is_finite() && error <= EPS_B2_RECORD_COARSE_GEOMETRY * 0.5
}

fn circle_half_turn_error(radius: f64, range: [f64; 2]) -> f64 {
    (range[1] * 0.5 - range[0] * 0.5) - std::f64::consts::PI * radius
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
        if frame.end - frame.payload != 0x4e {
            return None;
        }
        let values = read_f64_array::<9>(data, frame.payload + 6)?;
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

pub(in crate::families) fn offset_support_carriers(
    offsets: &[B2OffsetSupport],
    carriers: &[FreeformSurface],
) -> Vec<Option<usize>> {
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
        bindings.push(if ambiguous { None } else { selected });
    }
    bindings
}

/// Selected class of a fixed-nine owner identity target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub(crate) enum CatiaOwnerIdentityClass {
    /// Class-`0x5d` vertex record.
    Vertex,
    /// Class-`0x5e` edge record.
    Edge,
}

impl From<CatiaOwnerIdentityClass> for u8 {
    fn from(value: CatiaOwnerIdentityClass) -> Self {
        match value {
            CatiaOwnerIdentityClass::Vertex => 0x5d,
            CatiaOwnerIdentityClass::Edge => 0x5e,
        }
    }
}

impl TryFrom<u8> for CatiaOwnerIdentityClass {
    type Error = String;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x5d => Ok(Self::Vertex),
            0x5e => Ok(Self::Edge),
            other => Err(format!("target_class {other:#x} is not 0x5d or 0x5e")),
        }
    }
}

/// Payload-layout discriminator of a consolidated arc-length circle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub(crate) enum CatiaCircleLayout {
    /// Identity packed in six bits (`0x32`).
    PackedSix,
    /// Identity packed in one byte (`0x33`).
    Byte,
    /// Identity packed in two bytes (`0x34`).
    Word,
}

impl From<CatiaCircleLayout> for u8 {
    fn from(value: CatiaCircleLayout) -> Self {
        match value {
            CatiaCircleLayout::PackedSix => 0x32,
            CatiaCircleLayout::Byte => 0x33,
            CatiaCircleLayout::Word => 0x34,
        }
    }
}

impl TryFrom<u8> for CatiaCircleLayout {
    type Error = String;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x32 => Ok(Self::PackedSix),
            0x33 => Ok(Self::Byte),
            0x34 => Ok(Self::Word),
            other => Err(format!("layout {other:#x} is not 0x32..=0x34")),
        }
    }
}

/// Reference-token dialect of a consolidated surface of revolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub(crate) enum CatiaRevolutionReferenceToken {
    /// Reference lead `0x08` followed by a two-byte value.
    Lead08,
    /// Reference lead `0x0a` followed by a two-byte value.
    Lead0a,
}

impl From<CatiaRevolutionReferenceToken> for u8 {
    fn from(value: CatiaRevolutionReferenceToken) -> Self {
        match value {
            CatiaRevolutionReferenceToken::Lead08 => 0x08,
            CatiaRevolutionReferenceToken::Lead0a => 0x0a,
        }
    }
}

impl TryFrom<u8> for CatiaRevolutionReferenceToken {
    type Error = String;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x08 => Ok(Self::Lead08),
            0x0a => Ok(Self::Lead0a),
            other => Err(format!("reference_token {other:#x} is not 0x08 or 0x0a")),
        }
    }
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub(crate) enum CatiaClass5b5c {
    /// Class `0x5b`.
    Class5b,
    /// Class `0x5c`.
    Class5c,
}

impl From<CatiaClass5b5c> for u8 {
    fn from(value: CatiaClass5b5c) -> Self {
        match value {
            CatiaClass5b5c::Class5b => 0x5b,
            CatiaClass5b5c::Class5c => 0x5c,
        }
    }
}

impl TryFrom<u8> for CatiaClass5b5c {
    type Error = String;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x5b => Ok(Self::Class5b),
            0x5c => Ok(Self::Class5c),
            other => Err(format!("class {other:#x} is not 0x5b or 0x5c")),
        }
    }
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
        let bit = index + 4;
        self.packed[bit / 8] & (1 << (bit % 8)) != 0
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
    let mut at = 1;
    for _ in 0..count {
        allocation_reference(payload, &mut at)?;
    }
    let width = (count + 4).div_ceil(8);
    let tail = payload.get(at..)?;
    let zero_prefix = tail.len() == width + 2 && tail.first() == Some(&0);
    let tail = if zero_prefix { tail.get(1..)? } else { tail };
    let (&terminal, packed) = tail.split_last()?;
    let used_last_bits = (count + 4) % 8;
    if terminal != 0x03
        || packed.len() != width
        || used_last_bits != 0 && packed.last()? >> used_last_bits != 0
    {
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
