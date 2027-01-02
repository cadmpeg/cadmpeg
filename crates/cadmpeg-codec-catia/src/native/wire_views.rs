// SPDX-License-Identifier: Apache-2.0
//! Borrowed JSON wire views for consolidated CATIA native records.

use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::FiniteVector;
use serde::{Deserialize, Serialize};

use super::owner_chart::CatiaOwnerChartRelation;
use super::{
    slice_is_empty, CatiaConsolidatedCircle, CatiaConsolidatedOwnerPacket,
    CatiaConsolidatedParameterPoint, CatiaConsolidatedPlaneCarrier, CatiaFaceNodeRelation,
    CatiaOwnerBoundaryCycle, CatiaOwnerIdentityEncoding, CatiaOwnerIdentityTarget,
    CatiaOwnerNumericTail, CatiaOwnerPacketPayload, CatiaOwnerReferenceEncoding,
    ConsolidatedFrameFlag, ConsolidatedFrameWidth,
};
use crate::families::b2::records::CatiaCircleLayout;

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum CatiaOwnerPacketPayloadWireRef<'a> {
    FixedNine {
        reference_encoding: CatiaOwnerReferenceEncoding,
        references: &'a [u32; 9],
        identity_encodings: &'a [CatiaOwnerIdentityEncoding; 9],
        numeric_tail: &'a CatiaOwnerNumericTail,
    },
    Counted {
        references: &'a [u32],
        reference_encodings: &'a [super::CatiaAllocationReferenceEncoding],
        tail: NativeBytes<&'a [u8]>,
        #[serde(skip_serializing_if = "Option::is_none")]
        numeric_bounds: &'a Option<crate::families::b2::counted_owner_tail::CountedOwnerBounds>,
    },
}

#[derive(Serialize)]
struct CatiaConsolidatedOwnerPacketWireRef<'a> {
    id: &'a str,
    source_offset: u64,
    source_index: usize,
    frame: &'a crate::wire::records::ConsolidatedRawFrame<u64>,
    payload: CatiaOwnerPacketPayloadWireRef<'a>,
    #[serde(skip_serializing_if = "slice_is_empty")]
    identity_targets: &'a [CatiaOwnerIdentityTarget],
    #[serde(skip_serializing_if = "Option::is_none")]
    face_node: &'a Option<CatiaFaceNodeRelation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner_chart: Option<&'a CatiaOwnerChartRelation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    boundary_cycle: Option<&'a CatiaOwnerBoundaryCycle>,
}

impl Serialize for CatiaConsolidatedOwnerPacket {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let (payload, identity_targets, owner_chart, boundary_cycle) = match &self.payload {
            CatiaOwnerPacketPayload::FixedNine {
                reference_encoding,
                references,
                identity_encodings,
                numeric_tail,
                identity_targets,
                owner_chart,
                boundary_cycle,
            } => (
                CatiaOwnerPacketPayloadWireRef::FixedNine {
                    reference_encoding: *reference_encoding,
                    references,
                    identity_encodings,
                    numeric_tail,
                },
                identity_targets.as_slice(),
                owner_chart.as_deref(),
                boundary_cycle.as_deref(),
            ),
            CatiaOwnerPacketPayload::Counted {
                references,
                reference_encodings,
                tail,
                numeric_bounds,
            } => (
                CatiaOwnerPacketPayloadWireRef::Counted {
                    references,
                    reference_encodings,
                    tail: tail.as_slice().into(),
                    numeric_bounds,
                },
                &[][..],
                None,
                None,
            ),
        };
        CatiaConsolidatedOwnerPacketWireRef {
            id: &self.id,
            source_offset: self.source_offset,
            source_index: self.source_index,
            frame: &self.frame,
            payload,
            identity_targets,
            face_node: &self.face_node,
            owner_chart,
            boundary_cycle,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize)]
struct CatiaConsolidatedCircleWireRef<'a> {
    id: &'a str,
    byte_offset: u64,
    layout: CatiaCircleLayout,
    record_id: u32,
    frame_token: u32,
    center_pair: &'a FiniteVector<2>,
    radius: &'a cadmpeg_ir::scalar::PositiveLength,
    range: &'a cadmpeg_ir::scalar::IncreasingParameterInterval,
    full_circle: bool,
    chart_shift: &'a FiniteReal,
}
impl Serialize for CatiaConsolidatedCircle {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        CatiaConsolidatedCircleWireRef {
            id: &self.id,
            byte_offset: self.byte_offset,
            layout: self.layout,
            record_id: self.record_id,
            frame_token: self.frame_token,
            center_pair: &self.center_pair,
            radius: &self.radius,
            range: &self.range,
            full_circle: self.full_circle(),
            chart_shift: &self.chart_shift,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize)]
struct CatiaConsolidatedParameterPointWireRef<'a> {
    id: &'a str,
    byte_offset: u64,
    byte_len: u64,
    operand: crate::wire::compact_unsigned::CompactUnsigned,
    control: u8,
    payload: &'a crate::families::b2::records::B2ParameterPointPayload,
}

impl Serialize for CatiaConsolidatedParameterPoint {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        CatiaConsolidatedParameterPointWireRef {
            id: &self.id,
            byte_offset: self.byte_offset,
            byte_len: self.byte_len,
            operand: self.operand,
            control: self.control,
            payload: &self.payload,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct ConsolidatedFrameHeaderWire {
    pub(super) byte_offset: u64,
    pub(super) width: ConsolidatedFrameWidth,
    pub(super) flag: ConsolidatedFrameFlag,
    pub(super) header_token: u32,
}

impl ConsolidatedFrameHeaderWire {
    pub(super) fn from_frame(frame: &crate::wire::records::ConsolidatedRawFrame<u64>) -> Self {
        Self {
            byte_offset: frame.pos,
            width: frame.width(),
            flag: frame.flag,
            header_token: frame.header_token(),
        }
    }
}

#[derive(Serialize)]
struct CatiaConsolidatedPlaneCarrierWireRef<'a> {
    id: &'a str,
    #[serde(flatten)]
    header: ConsolidatedFrameHeaderWire,
    byte_len: u64,
    selector: u8,
    payload: &'a crate::families::b2::records::B2PlaneCarrierPayload,
}

impl Serialize for CatiaConsolidatedPlaneCarrier {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        CatiaConsolidatedPlaneCarrierWireRef {
            id: &self.id,
            header: ConsolidatedFrameHeaderWire {
                byte_offset: self.byte_offset,
                width: self.width,
                flag: self.flag,
                header_token: self.header_token,
            },
            byte_len: self.byte_len,
            selector: self.payload.selector(),
            payload: &self.payload,
        }
        .serialize(serializer)
    }
}
