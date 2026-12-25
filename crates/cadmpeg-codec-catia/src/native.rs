// SPDX-License-Identifier: Apache-2.0
//! CATIA-native ownership and design records retained outside the neutral model.

use cadmpeg_core::text::is_decimal_digits;
use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_core::decode::u64_from_index;

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

use crate::checked::Extents;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::catalogue::{Catalogue, FamilyRow, Phase};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::FiniteVector;

cadmpeg_core::named_optional_field!(deserialize_active<T>, T, "active");
cadmpeg_core::named_optional_field!(deserialize_allocation_owner<T>, T, "allocation_owner");
cadmpeg_core::named_optional_field!(deserialize_boundary_cycle<T>, T, "boundary_cycle");
cadmpeg_core::named_optional_field!(
    deserialize_canonical_surface_tag<T>,
    T,
    "canonical_surface_tag"
);
cadmpeg_core::named_optional_field!(deserialize_catalog<T>, T, "catalog");
cadmpeg_core::named_optional_field!(deserialize_catalog_byte_offset<T>, T, "catalog_byte_offset");
cadmpeg_core::named_optional_field!(deserialize_class_entry<T>, T, "class_entry");
cadmpeg_core::named_optional_field!(deserialize_class_name<T>, T, "class_name");
cadmpeg_core::named_optional_field!(deserialize_design_object<T>, T, "design_object");
cadmpeg_core::named_optional_field!(deserialize_endpoint_loci<T>, T, "endpoint_loci");
cadmpeg_core::named_optional_field!(deserialize_endpoint_record<T>, T, "endpoint_record");
cadmpeg_core::named_optional_field!(deserialize_entity<T>, T, "entity");
cadmpeg_core::named_optional_field!(deserialize_entity_id<T>, T, "entity_id");
cadmpeg_core::named_optional_field!(deserialize_entity_record<T>, T, "entity_record");
cadmpeg_core::named_optional_field!(deserialize_entry<T>, T, "entry");
cadmpeg_core::named_optional_field!(deserialize_face<T>, T, "face");
cadmpeg_core::named_optional_field!(deserialize_face_node<T>, T, "face_node");
cadmpeg_core::named_optional_field!(deserialize_field<T>, T, "field");
cadmpeg_core::named_optional_field!(deserialize_field_class<T>, T, "field_class");
cadmpeg_core::named_optional_field!(deserialize_finjpl_segment<T>, T, "finjpl_segment");
cadmpeg_core::named_optional_field!(deserialize_group<T>, T, "group");
cadmpeg_core::named_optional_field!(deserialize_inline_body<T>, T, "inline_body");
cadmpeg_core::named_optional_field!(
    deserialize_lead12_context_entity<T>,
    T,
    "lead12_context_entity"
);
cadmpeg_core::named_optional_field!(
    deserialize_lead54_trailing_entity<T>,
    T,
    "lead54_trailing_entity"
);
cadmpeg_core::named_optional_field!(
    deserialize_matching_design_object<T>,
    T,
    "matching_design_object"
);
cadmpeg_core::named_optional_field!(deserialize_model_curve<T>, T, "model_curve");
cadmpeg_core::named_optional_field!(
    deserialize_model_curve_construction<T>,
    T,
    "model_curve_construction"
);
cadmpeg_core::named_optional_field!(deserialize_model_endpoints<T>, T, "model_endpoints");
cadmpeg_core::named_optional_field!(deserialize_model_midpoint<T>, T, "model_midpoint");
cadmpeg_core::named_optional_field!(deserialize_model_parameters<T>, T, "model_parameters");
cadmpeg_core::named_optional_field!(deserialize_name<T>, T, "name");
cadmpeg_core::named_optional_field!(deserialize_object_graph<T>, T, "object_graph");
cadmpeg_core::named_optional_field!(deserialize_object_record<T>, T, "object_record");
cadmpeg_core::named_optional_field!(deserialize_legacy_run<T>, T, "legacy_run");
cadmpeg_core::named_optional_field!(deserialize_outer_container<T>, T, "outer_container");
cadmpeg_core::named_optional_field!(deserialize_output<T>, T, "output");
cadmpeg_core::named_optional_field!(deserialize_owner<T>, T, "owner");
cadmpeg_core::named_optional_field!(deserialize_owner_chart<T>, T, "owner_chart");
cadmpeg_core::named_optional_field!(deserialize_owner_class<T>, T, "owner_class");
cadmpeg_core::named_optional_field!(deserialize_owner_design_object<T>, T, "owner_design_object");
cadmpeg_core::named_optional_field!(deserialize_owner_record<T>, T, "owner_record");
cadmpeg_core::named_optional_field!(deserialize_owner_storage_ref<T>, T, "owner_storage_ref");
cadmpeg_core::named_optional_field!(
    deserialize_parallel_reference_table<T>,
    T,
    "parallel_reference_table"
);
cadmpeg_core::named_optional_field!(deserialize_pcurve<T>, T, "pcurve");
cadmpeg_core::named_optional_field!(deserialize_profile_circle<T>, T, "profile_circle");
cadmpeg_core::named_optional_field!(deserialize_role<T>, T, "role");
cadmpeg_core::named_optional_field!(deserialize_role_entry<T>, T, "role_entry");
cadmpeg_core::named_optional_field!(deserialize_schema_program<T>, T, "schema_program");
cadmpeg_core::named_optional_field!(deserialize_shared_loci<T>, T, "shared_loci");
cadmpeg_core::named_optional_field!(deserialize_source_class<T>, T, "source_class");
cadmpeg_core::named_optional_field!(
    deserialize_storage_design_object<T>,
    T,
    "storage_design_object"
);
cadmpeg_core::named_optional_field!(deserialize_storage_record<T>, T, "storage_record");
cadmpeg_core::named_optional_field!(deserialize_target<T>, T, "target");
cadmpeg_core::named_optional_field!(deserialize_target_class<T>, T, "target_class");
cadmpeg_core::named_optional_field!(deserialize_type_name<T>, T, "type_name");
cadmpeg_core::named_optional_field!(deserialize_value<T>, T, "value");
cadmpeg_core::named_optional_field!(
    deserialize_target_design_object<T>,
    T,
    "target_design_object"
);
cadmpeg_core::named_optional_field!(deserialize_uv_endpoints<T>, T, "uv_endpoints");
cadmpeg_core::named_optional_field!(deserialize_vertex_record<T>, T, "vertex_record");

pub(crate) mod projection;
use projection::{
    consolidated_edge_nodes, consolidated_edge_runs, consolidated_owner_packets,
    containing_finjpl_segment, external_reference_views, finjpl_family, preview_views,
    resolve_alias_surface_tags, resolve_owner_chart_support_aliases, zero_entity_record,
    zero_entity_vertex_owner,
};

pub(crate) mod class5b5c;
mod class60;
mod rolling_ball_continuation;
use rolling_ball_continuation::CatiaRollingBallContinuation;
mod four_reference_edge;
use four_reference_edge::CatiaConsolidatedFourReferenceEdge;
pub(crate) mod class61;
mod owner_frames;
use class5b5c::CatiaConsolidatedClass5b5cRecord;
use class60::CatiaConsolidatedClass60Record;

pub(crate) mod edge_definition;

pub(crate) mod chamfer;
use chamfer::{
    consolidated_chamfers, object_chamfers, CatiaConsolidatedChamfer, CatiaObjectChamfer,
};

mod parameter_map;
use parameter_map::CatiaSampledParameterMap;

mod domain_relation;
use domain_relation::CatiaConsolidatedDomainRelation;

mod a_class25_map;
use a_class25_map::CatiaConsolidatedAClass25Map;

pub(crate) mod a5_chart;
use a5_chart::CatiaConsolidatedA5Chart;

mod edge_node;
use edge_node::{
    consolidated_vertex_identities, edge_node_wires, load_edge_nodes, CatiaConsolidatedEdgeNode,
    CatiaConsolidatedEdgeNodeWire,
};

mod e5_curve_support;
mod e5_edge;
mod e5_nurbs_limits;
mod e5_surface_wrapper;
use e5_curve_support::CatiaE5CurveSupportRecord;
use e5_edge::CatiaE5EdgeRecord;
use e5_nurbs_limits::CatiaE5NurbsLimitRecord;
use e5_surface_wrapper::CatiaE5SurfaceWrapperRecord;

pub(crate) mod feature_tree;
use feature_tree::CatiaFeatureContainer;

pub(crate) mod entity_record;
use entity_record::{CatiaEntityRecord, CatiaEntityRecordBody, CatiaEntityRecordWire};

pub(crate) mod zero_entity_allocation;
use zero_entity_allocation::CatiaZeroEntityAllocationEdge;

pub(crate) mod inline_field;
use inline_field::CatiaInlineField;
pub(crate) mod inline_location;

pub(crate) mod display;
pub(crate) mod material;
pub(crate) mod object_layer;
use object_layer::{GraphPlace, ObjectLayer};
pub(crate) mod named_records;
pub(crate) mod named_value;
pub(crate) mod paired_records;
pub(crate) mod properties;

pub(crate) mod owner_chart;
pub(crate) mod owner_numeric_tail;
use owner_chart::{
    CatiaOwnerChartAddress, CatiaOwnerChartAliasBinding, CatiaOwnerChartBridge,
    CatiaOwnerChartBridgeReference, CatiaOwnerChartCarrier, CatiaOwnerChartRelation,
};
use owner_numeric_tail::CatiaOwnerNumericTail;

use crate::container;
use crate::entity_table;
use crate::families::b2::records::B2ParameterPointPayload;
use crate::families::zero_entity::records::ZeroEntityRecord;
use crate::legacy_entity;
use crate::legacy_entity::design_records::{self, DesignRecord, Name, Scalar};
use crate::legacy_entity::restatement::DesignSource;
use crate::legacy_entity::StoredRun;
use crate::object_graph::{
    self, AliasGroupMembership, AliasLead, HeadToken, ListItem, ObjectPayload, PayloadField,
    PayloadSubtype,
};
use crate::storage_property::{self, CatiaStoragePropertyMember};
use crate::value_block;
use crate::wire::records::{ConsolidatedFrameFlag, ConsolidatedFrameWidth, ConsolidatedRecord};
use crate::wire::tokens::ordinal_entry;

mod wire_views;

/// Collects source records with fallible growth, charging each on arrival.
fn admit_records<T>(
    ctx: &DecodeContext<'_>,
    records: impl Iterator<Item = Result<T, CodecError>>,
    operation: &'static str,
) -> Result<Vec<T>, CodecError> {
    let mut admitted = Vec::new();
    for record in records {
        ctx.charge_entities(1, operation)?;
        admitted.try_reserve(1).map_err(|_| {
            CodecError::ResourceLimit(cadmpeg_core::decode::ResourceLimit::allocation_failed(
                cadmpeg_core::decode::ResourceDimension::RetainedBytes,
                ctx.policy().limits.max_retained_bytes,
                1,
                operation,
            ))
        })?;
        admitted.push(record?);
    }
    Ok(admitted)
}

fn slice_is_empty<T>(values: &&[T]) -> bool {
    values.is_empty()
}

/// Consolidated pcurve framing family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CatiaConsolidatedFamily {
    /// A-family frame with a u32 payload length.
    A,
    /// B-family frame with a u8 payload length.
    B,
}

/// Reference dialect used by a consolidated class-`0x62` owner packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CatiaOwnerReferenceEncoding {
    /// Strong identities use tagged little-endian `u16` values.
    TaggedU16Strong,
    /// Strong identities use width-coded compact integers.
    WidthCodedStrong,
    /// All nine identities use the compact-integer reference grammar.
    AllCompact,
}

impl From<crate::families::b2::records::B2OwnerReferenceEncoding> for CatiaOwnerReferenceEncoding {
    fn from(value: crate::families::b2::records::B2OwnerReferenceEncoding) -> Self {
        match value {
            crate::families::b2::records::B2OwnerReferenceEncoding::TaggedU16Strong => {
                Self::TaggedU16Strong
            }
            crate::families::b2::records::B2OwnerReferenceEncoding::WidthCodedStrong => {
                Self::WidthCodedStrong
            }
            crate::families::b2::records::B2OwnerReferenceEncoding::AllCompact => Self::AllCompact,
        }
    }
}

/// Target encoding of a consolidated class-`0x5f` face node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CatiaFaceNodeTargetEncoding {
    /// Width-coded compact target.
    Compact,
    /// Zero-based ordinal in the face node's owned allocation.
    OwnedChild,
    /// Strong persistent target encoded as `0x0a <u16le>`.
    TaggedU16Strong,
}

/// Source-local class-`0x5f` occurrence within its owner's bounded source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "CatiaFaceNodeRelationWire")]
struct CatiaFaceNodeRelation {
    source_offset: u64,
    frame: crate::wire::records::ConsolidatedRawFrame<u64>,
    target_encoding: CatiaFaceNodeTargetEncoding,
    target: u32,
    terminal: NativeBytes<[u8; 2]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CatiaFaceNodeRelationWire {
    source_offset: u64,
    frame: crate::wire::records::ConsolidatedRawFrame<u64>,
    target_encoding: CatiaFaceNodeTargetEncoding,
    target: u32,
    terminal: NativeBytes<[u8; 2]>,
}

impl TryFrom<CatiaFaceNodeRelationWire> for CatiaFaceNodeRelation {
    type Error = &'static str;
    fn try_from(wire: CatiaFaceNodeRelationWire) -> Result<Self, Self::Error> {
        let record = Self {
            source_offset: wire.source_offset,
            frame: wire.frame,
            target_encoding: wire.target_encoding,
            target: wire.target,
            terminal: wire.terminal,
        };
        if !owner_frames::valid_face_node(&record) {
            return Err("face-node fields disagree with the complete frame");
        }
        Ok(record)
    }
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

/// One fixed-nine owner identity resolved within its allocation source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct CatiaOwnerIdentityTarget {
    /// Zero-based identity slot in the fixed-nine packet.
    slot: u8,
    /// Decoded backward distance.
    distance: u32,
    /// Byte offset of the selected class-`0x5d` or class-`0x5e` record.
    target_byte_offset: u64,
    /// Selected record class.
    target_class: CatiaOwnerIdentityClass,
}

/// Structurally decoded payload of a class-`0x62` consolidated owner packet.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum CatiaOwnerPacketPayload {
    /// Nine alternating strong/weak identities followed by a fixed numeric tail.
    FixedNine {
        /// Reference encoding selected by the packet.
        reference_encoding: CatiaOwnerReferenceEncoding,
        /// Nine persistent identities in serialization order.
        references: [u32; 9],
        /// Exact wire addressing form of each identity in source order.
        identity_encodings: [CatiaOwnerIdentityEncoding; 9],
        /// Structurally decoded 62-byte class-specific numeric tail.
        numeric_tail: CatiaOwnerNumericTail,
        /// Backward-distance identities resolved within this packet's contiguous
        /// class-`0x5d`/`0x5e` allocation sequence.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        identity_targets: Vec<CatiaOwnerIdentityTarget>,
        /// Complete carrier/reference/side chart that this packet terminates.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner_chart: Option<Box<CatiaOwnerChartRelation>>,
        /// Closed owner-local four-edge boundary, when all four resolved targets
        /// form one simple cycle in the bounded record source.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        boundary_cycle: Option<Box<CatiaOwnerBoundaryCycle>>,
    },
    /// Count-selected persistent identities followed by a nonempty tail.
    Counted {
        /// Persistent identities in serialization order.
        references: Vec<u32>,
        /// Addressing form of each serialized occurrence.
        reference_encodings: Vec<CatiaAllocationReferenceEncoding>,
        /// Complete nonempty class-specific tail.
        tail: crate::families::b2::counted_owner_tail::CountedOwnerTail,
        /// Parameter rectangle and Cartesian bounds in a complete numeric tail.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        numeric_bounds: Option<crate::families::b2::counted_owner_tail::CountedOwnerBounds>,
    },
}

impl CatiaOwnerPacketPayload {
    fn final_reference(&self) -> Option<u32> {
        match self {
            Self::FixedNine { references, .. } => references.last().copied(),
            Self::Counted { references, .. } => references.last().copied(),
        }
    }
}

/// One fixed-nine boundary edge retained when four resolved class-`0x5e`
/// targets close one simple owner-local cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct CatiaOwnerBoundaryEdge {
    /// Identity slot in the fixed-nine packet.
    slot: u8,
    /// Resolved class-`0x5e` edge-record offset.
    byte_offset: u64,
    /// Resolved class-`0x5d` endpoint-record offsets, in edge order.
    endpoint_records: [u64; 2],
}

/// Owner-local boundary evidence derived from a closed fixed-nine cycle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CatiaOwnerBoundaryCycle {
    /// Source-scoped class-`0x5f` face node that precedes this boundary
    /// allocation and closes its checked identity, when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_face_node"
    )]
    face_node: Option<CatiaFaceNodeRelation>,
    /// Four edge targets in fixed-nine slot order.
    edges: [CatiaOwnerBoundaryEdge; 4],
}

/// Exact class-`0x62` consolidated owner packet.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "CatiaConsolidatedOwnerPacketWire")]
pub(crate) struct CatiaConsolidatedOwnerPacket {
    /// Stable source identity.
    id: String,
    /// Logical offset within the bounded record source.
    source_offset: u64,
    /// Complete source frame.
    frame: crate::wire::records::ConsolidatedRawFrame<u64>,
    /// Zero-based bounded record-source ordinal.
    source_index: usize,
    /// Count-specific reference lane and tail.
    payload: CatiaOwnerPacketPayload,
    /// Source-scoped class-`0x5f` face node, when the packet relation closes.
    face_node: Option<CatiaFaceNodeRelation>,
}

impl CatiaConsolidatedOwnerPacket {
    #[cfg(test)]
    fn identity_targets(&self) -> &[CatiaOwnerIdentityTarget] {
        match &self.payload {
            CatiaOwnerPacketPayload::FixedNine {
                identity_targets, ..
            } => identity_targets,
            CatiaOwnerPacketPayload::Counted { .. } => &[],
        }
    }

    #[cfg(test)]
    pub(crate) fn owner_chart(&self) -> Option<&CatiaOwnerChartRelation> {
        match &self.payload {
            CatiaOwnerPacketPayload::FixedNine { owner_chart, .. } => owner_chart.as_deref(),
            CatiaOwnerPacketPayload::Counted { .. } => None,
        }
    }

    fn owner_chart_mut(&mut self) -> Option<&mut CatiaOwnerChartRelation> {
        match &mut self.payload {
            CatiaOwnerPacketPayload::FixedNine { owner_chart, .. } => owner_chart.as_deref_mut(),
            CatiaOwnerPacketPayload::Counted { .. } => None,
        }
    }

    #[cfg(test)]
    fn boundary_cycle(&self) -> Option<&CatiaOwnerBoundaryCycle> {
        match &self.payload {
            CatiaOwnerPacketPayload::FixedNine { boundary_cycle, .. } => boundary_cycle.as_deref(),
            CatiaOwnerPacketPayload::Counted { .. } => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct CatiaConsolidatedOwnerPacketWire {
    id: String,
    source_offset: u64,
    source_index: usize,
    frame: crate::wire::records::ConsolidatedRawFrame<u64>,
    payload: CatiaOwnerPacketPayload,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    identity_targets: Vec<CatiaOwnerIdentityTarget>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_face_node"
    )]
    face_node: Option<CatiaFaceNodeRelation>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owner_chart"
    )]
    owner_chart: Option<CatiaOwnerChartRelation>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_boundary_cycle"
    )]
    boundary_cycle: Option<CatiaOwnerBoundaryCycle>,
}

#[cfg(test)]
impl From<CatiaConsolidatedOwnerPacket> for CatiaConsolidatedOwnerPacketWire {
    fn from(value: CatiaConsolidatedOwnerPacket) -> Self {
        let (identity_targets, owner_chart, boundary_cycle, payload) = match value.payload {
            CatiaOwnerPacketPayload::FixedNine {
                reference_encoding,
                references,
                identity_encodings,
                numeric_tail,
                identity_targets,
                owner_chart,
                boundary_cycle,
            } => (
                identity_targets,
                owner_chart.map(|chart| *chart),
                boundary_cycle.map(|cycle| *cycle),
                CatiaOwnerPacketPayload::FixedNine {
                    reference_encoding,
                    references,
                    identity_encodings,
                    numeric_tail,
                    identity_targets: Vec::new(),
                    owner_chart: None,
                    boundary_cycle: None,
                },
            ),
            payload @ CatiaOwnerPacketPayload::Counted { .. } => (Vec::new(), None, None, payload),
        };
        Self {
            id: value.id,
            source_offset: value.source_offset,
            source_index: value.source_index,
            frame: value.frame,
            payload,
            identity_targets,
            face_node: value.face_node,
            owner_chart,
            boundary_cycle,
        }
    }
}

impl TryFrom<CatiaConsolidatedOwnerPacketWire> for CatiaConsolidatedOwnerPacket {
    type Error = String;

    fn try_from(wire: CatiaConsolidatedOwnerPacketWire) -> Result<Self, Self::Error> {
        let payload = match wire.payload {
            CatiaOwnerPacketPayload::FixedNine {
                reference_encoding,
                references,
                identity_encodings,
                numeric_tail,
                identity_targets,
                owner_chart,
                boundary_cycle,
            } => {
                if !identity_targets.is_empty() || owner_chart.is_some() || boundary_cycle.is_some()
                {
                    return Err(
                        "fixed-nine metadata must occur only at the packet level".to_owned()
                    );
                }
                CatiaOwnerPacketPayload::FixedNine {
                    reference_encoding,
                    references,
                    identity_encodings,
                    numeric_tail,
                    identity_targets: wire.identity_targets,
                    owner_chart: wire.owner_chart.map(Box::new),
                    boundary_cycle: wire.boundary_cycle.map(Box::new),
                }
            }
            counted @ CatiaOwnerPacketPayload::Counted { .. } => {
                if !wire.identity_targets.is_empty()
                    || wire.owner_chart.is_some()
                    || wire.boundary_cycle.is_some()
                {
                    return Err(
                        "counted owner packets cannot carry fixed-nine chart or boundary data"
                            .to_owned(),
                    );
                }
                counted
            }
        };
        let record = Self {
            id: wire.id,
            source_offset: wire.source_offset,
            source_index: wire.source_index,
            frame: wire.frame,
            payload,
            face_node: wire.face_node,
        };
        if !owner_frames::valid_owner_packet(&record) {
            return Err(
                "owner fields or incidence disagree with the complete source frames".into(),
            );
        }
        Ok(record)
    }
}

/// One structurally complete consolidated `B:29` cone chart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "CatiaConsolidatedConeWire")]
pub(crate) struct CatiaConsolidatedCone {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// The axis point at the reference radius, where the slant coordinate is zero.
    origin: FiniteVector<3>,
    /// First transverse unit direction.
    direction_x: crate::checked::RelaxedUnitVector3,
    /// Second transverse unit direction.
    direction_y: crate::checked::RelaxedUnitVector3,
    /// Cone-axis unit direction.
    axis: crate::checked::RelaxedUnitVector3,
    /// The angle of a ruling from the radial plane in radians.
    radial_angle: cadmpeg_ir::scalar::Angle,
    /// The radius of the cross-section at the origin.
    reference_radius: FiniteReal,
    /// Active azimuth interval.
    angular_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Native slant-coordinate interval.
    slant_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Scale from azimuth to stored U parameter.
    angular_scale: cadmpeg_ir::scalar::PositiveReal,
    /// Full-turn azimuth chart domain.
    angular_domain: cadmpeg_ir::topology::IncreasingParameterInterval,
}

#[derive(Deserialize)]
struct CatiaConsolidatedConeWire {
    id: String,
    byte_offset: u64,
    origin: FiniteVector<3>,
    direction_x: crate::checked::RelaxedUnitVector3,
    direction_y: crate::checked::RelaxedUnitVector3,
    axis: crate::checked::RelaxedUnitVector3,
    radial_angle: cadmpeg_ir::scalar::Angle,
    reference_radius: FiniteReal,
    angular_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    slant_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    angular_scale: cadmpeg_ir::scalar::PositiveReal,
    angular_domain: cadmpeg_ir::topology::IncreasingParameterInterval,
}

impl TryFrom<CatiaConsolidatedConeWire> for CatiaConsolidatedCone {
    type Error = &'static str;

    fn try_from(wire: CatiaConsolidatedConeWire) -> Result<Self, Self::Error> {
        if crate::checked::UnitFrame3::either_handed(wire.axis, wire.direction_x, wire.direction_y)
            .is_none()
            || !(0.0 < wire.radial_angle.get()
                && wire.radial_angle.get() < std::f64::consts::FRAC_PI_2)
            || !crate::analytic::angular_range_is_in_turn(
                wire.angular_range.endpoints(),
                wire.angular_domain.endpoints(),
            )
            || crate::analytic::cone_radius_at(
                wire.reference_radius.get(),
                wire.radial_angle,
                wire.slant_range.lower(),
            )
            .is_none()
        {
            return Err("invalid consolidated cone frame or chart");
        }
        Ok(Self {
            id: wire.id,
            byte_offset: wire.byte_offset,
            origin: wire.origin,
            direction_x: wire.direction_x,
            direction_y: wire.direction_y,
            axis: wire.axis,
            radial_angle: wire.radial_angle,
            reference_radius: wire.reference_radius,
            angular_range: wire.angular_range,
            slant_range: wire.slant_range,
            angular_scale: wire.angular_scale,
            angular_domain: wire.angular_domain,
        })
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

/// One complete consolidated `B:19` arc-length circle support.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "CatiaConsolidatedCircleWire")]
pub(crate) struct CatiaConsolidatedCircle {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// Payload-layout discriminator.
    layout: CatiaCircleLayout,
    /// Compact persistent record identity.
    record_id: u32,
    /// Width-coded frame token.
    frame_token: u8,
    /// Two centre coordinates in the host-implied carrier plane.
    pub(crate) center_pair: FiniteVector<2>,
    /// Circle radius in millimetres.
    radius: cadmpeg_ir::scalar::PositiveLength,
    /// Arc-length parameter interval.
    pub(crate) range: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Length-valued angular chart shift.
    chart_shift: FiniteReal,
}

impl CatiaConsolidatedCircle {
    /// Whether the interval spans one complete circumference.
    fn full_circle(&self) -> bool {
        crate::families::b2::records::circle_range_is_full_turn(
            self.radius.get(),
            self.range.endpoints(),
        )
    }
}
#[derive(Serialize, Deserialize)]
struct CatiaConsolidatedCircleWire {
    id: String,
    byte_offset: u64,
    layout: CatiaCircleLayout,
    record_id: u32,
    frame_token: u8,
    center_pair: FiniteVector<2>,
    radius: cadmpeg_ir::scalar::PositiveLength,
    range: cadmpeg_ir::topology::IncreasingParameterInterval,
    full_circle: bool,
    chart_shift: FiniteReal,
}
impl TryFrom<CatiaConsolidatedCircleWire> for CatiaConsolidatedCircle {
    type Error = String;
    fn try_from(wire: CatiaConsolidatedCircleWire) -> Result<Self, Self::Error> {
        let circle = Self {
            id: wire.id,
            byte_offset: wire.byte_offset,
            layout: wire.layout,
            record_id: wire.record_id,
            frame_token: wire.frame_token,
            center_pair: wire.center_pair,
            radius: wire.radius,
            range: wire.range,
            chart_shift: wire.chart_shift,
        };
        if wire.full_circle != circle.full_circle() {
            return Err("full_circle does not match radius and range".into());
        }
        Ok(circle)
    }
}
#[cfg(test)]
impl From<CatiaConsolidatedCircle> for CatiaConsolidatedCircleWire {
    fn from(circle: CatiaConsolidatedCircle) -> Self {
        let full_circle = circle.full_circle();
        Self {
            full_circle,
            id: circle.id,
            byte_offset: circle.byte_offset,
            layout: circle.layout,
            record_id: circle.record_id,
            frame_token: circle.frame_token,
            center_pair: circle.center_pair,
            radius: circle.radius,
            range: circle.range,
            chart_shift: circle.chart_shift,
        }
    }
}

/// Frame-specific payload of one consolidated `B:28` cylinder chart.
#[derive(Debug, Clone, PartialEq)]
enum CatiaConsolidatedCylinderPayload {
    /// Complete three-dimensional frame reconstructed from layout `0x52`.
    Layout52 {
        /// Token selecting the serialized frame-vector role.
        frame_token: u8,
        /// Cylinder-axis unit direction.
        axis: crate::checked::RelaxedHypotUnitVector3,
        /// Unit direction from which the circumferential parameter is measured.
        reference_direction: crate::checked::RelaxedHypotUnitVector3,
    },
    /// Complete three-dimensional frame reconstructed from layout `0x5a`.
    Layout5a {
        /// Token selecting the serialized frame-vector role.
        frame_token: u8,
        /// Cylinder-axis unit direction.
        axis: crate::checked::RelaxedHypotUnitVector3,
        /// Unit direction from which the circumferential parameter is measured.
        reference_direction: crate::checked::RelaxedHypotUnitVector3,
    },
    /// Complete layout-`0x62` frame and its redundant range origin.
    RangeOrigin {
        /// Stored unit vector in the token-defined carrier plane.
        stored_vector: crate::checked::RelaxedUnitVector2,
        /// Cylinder-axis unit direction.
        axis: crate::checked::RelaxedHypotUnitVector3,
        /// Unit direction from which the circumferential parameter is measured.
        reference_direction: crate::checked::RelaxedHypotUnitVector3,
        /// Origin of the stored partial circumferential interval.
        range_origin: f64,
    },
}

impl CatiaConsolidatedCylinderPayload {
    const fn layout(&self) -> u8 {
        match self {
            Self::Layout52 { .. } => 0x52,
            Self::Layout5a { .. } => 0x5a,
            Self::RangeOrigin { .. } => 0x62,
        }
    }

    fn resolved_5a(
        radius: cadmpeg_ir::scalar::PositiveLength,
        u_range: cadmpeg_ir::topology::IncreasingParameterInterval,
        frame_token: u8,
        axis: crate::checked::RelaxedHypotUnitVector3,
        reference_direction: crate::checked::RelaxedHypotUnitVector3,
    ) -> Result<Self, String> {
        let direction = axis.get();
        if !matches!(frame_token, 0x19 | 0x1c)
            || direction[2] != 0.0
            || reference_direction.get() != [-direction[1], direction[0], 0.0]
            || !crate::families::b2::records::circle_range_is_full_turn(
                radius.get(),
                u_range.endpoints(),
            )
        {
            return Err("invalid layout-0x5a cylinder chart".to_owned());
        }
        Ok(Self::Layout5a {
            frame_token,
            axis,
            reference_direction,
        })
    }
}

/// One structurally complete consolidated `B:28` cylinder chart.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "CatiaConsolidatedCylinderWire")]
pub(crate) struct CatiaConsolidatedCylinder {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    header: crate::wire::records::WidthCodedToken,
    /// Cylinder-axis origin.
    origin: FiniteVector<3>,
    /// Cylinder radius.
    radius: cadmpeg_ir::scalar::PositiveLength,
    /// Arc-length circumferential interval.
    u_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Axial interval.
    v_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Layout-specific frame data.
    payload: CatiaConsolidatedCylinderPayload,
}

#[derive(Serialize, Deserialize)]
struct CatiaConsolidatedCylinderWire {
    id: String,
    byte_offset: u64,
    header: crate::wire::records::WidthCodedToken,
    layout: u8,
    origin: FiniteVector<3>,
    radius: cadmpeg_ir::scalar::PositiveLength,
    u_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    v_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    payload: CatiaConsolidatedCylinderPayloadWire,
}

#[derive(Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum CatiaConsolidatedCylinderPayloadWire {
    Resolved {
        frame_token: u8,
        axis: crate::checked::RelaxedHypotUnitVector3,
        reference_direction: crate::checked::RelaxedHypotUnitVector3,
    },
    RangeOrigin {
        stored_vector: crate::checked::RelaxedUnitVector2,
        axis: crate::checked::RelaxedHypotUnitVector3,
        reference_direction: crate::checked::RelaxedHypotUnitVector3,
        range_origin: f64,
    },
}

#[cfg(test)]
impl From<CatiaConsolidatedCylinder> for CatiaConsolidatedCylinderWire {
    fn from(value: CatiaConsolidatedCylinder) -> Self {
        let layout = value.payload.layout();
        let payload = match value.payload {
            CatiaConsolidatedCylinderPayload::Layout52 {
                frame_token,
                axis,
                reference_direction,
            }
            | CatiaConsolidatedCylinderPayload::Layout5a {
                frame_token,
                axis,
                reference_direction,
            } => CatiaConsolidatedCylinderPayloadWire::Resolved {
                frame_token,
                axis,
                reference_direction,
            },
            CatiaConsolidatedCylinderPayload::RangeOrigin {
                stored_vector,
                axis,
                reference_direction,
                range_origin,
            } => CatiaConsolidatedCylinderPayloadWire::RangeOrigin {
                stored_vector,
                axis,
                reference_direction,
                range_origin,
            },
        };
        Self {
            id: value.id,
            byte_offset: value.byte_offset,
            header: value.header,
            layout,
            origin: value.origin,
            radius: value.radius,
            u_range: value.u_range,
            v_range: value.v_range,
            payload,
        }
    }
}

impl TryFrom<CatiaConsolidatedCylinderWire> for CatiaConsolidatedCylinder {
    type Error = String;

    fn try_from(wire: CatiaConsolidatedCylinderWire) -> Result<Self, Self::Error> {
        let payload = match (wire.layout, wire.payload) {
            (
                0x52,
                CatiaConsolidatedCylinderPayloadWire::Resolved {
                    frame_token,
                    axis,
                    reference_direction,
                },
            ) => {
                if frame_token != 0x1d
                    || axis.get() != [1.0, 0.0, 0.0]
                    || reference_direction.get() != [0.0, 1.0, 0.0]
                    || !crate::families::b2::records::circle_range_is_full_turn(
                        wire.radius.get(),
                        wire.u_range.endpoints(),
                    )
                {
                    return Err("invalid layout-0x52 cylinder chart".to_owned());
                }
                CatiaConsolidatedCylinderPayload::Layout52 {
                    frame_token,
                    axis,
                    reference_direction,
                }
            }
            (
                0x5a,
                CatiaConsolidatedCylinderPayloadWire::Resolved {
                    frame_token,
                    axis,
                    reference_direction,
                },
            ) => CatiaConsolidatedCylinderPayload::resolved_5a(
                wire.radius,
                wire.u_range,
                frame_token,
                axis,
                reference_direction,
            )?,
            (
                0x62,
                CatiaConsolidatedCylinderPayloadWire::RangeOrigin {
                    stored_vector,
                    axis,
                    reference_direction,
                    range_origin,
                },
            ) => {
                let vector = stored_vector.get();
                if axis.get() != [0.0, 1.0, 0.0]
                    || reference_direction.get() != [vector[0], 0.0, vector[1]]
                    || !crate::families::b2::records::circle_range_is_within_full_turn(
                        wire.radius.get(),
                        wire.u_range.endpoints(),
                    )
                    || !range_origin.is_finite()
                    || range_origin.to_bits()
                        != crate::families::b2::records::cylinder_range_origin(
                            wire.radius.get(),
                            wire.u_range.endpoints(),
                        )
                        .to_bits()
                {
                    return Err("invalid layout-0x62 cylinder chart".to_owned());
                }
                CatiaConsolidatedCylinderPayload::RangeOrigin {
                    stored_vector,
                    axis,
                    reference_direction,
                    range_origin,
                }
            }
            (layout, _) => {
                return Err(format!(
                    "cylinder layout {layout:#04x} does not match payload"
                ));
            }
        };
        Ok(Self {
            id: wire.id,
            byte_offset: wire.byte_offset,
            header: wire.header,
            origin: wire.origin,
            radius: wire.radius,
            u_range: wire.u_range,
            v_range: wire.v_range,
            payload,
        })
    }
}

/// One complete consolidated `B:18` parameter-space record.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "CatiaConsolidatedParameterPointWire")]
pub(crate) struct CatiaConsolidatedParameterPoint {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// Complete framed-record length.
    byte_len: u64,
    /// Source-local representation operand with its compact encoding.
    operand: crate::wire::compact_unsigned::CompactUnsigned,
    /// Scalar control immediately following the operand.
    control: u8,
    /// Layout-specific finite scalar lane.
    payload: B2ParameterPointPayload,
}

#[derive(Serialize, Deserialize)]
struct CatiaConsolidatedParameterPointWire {
    id: String,
    byte_offset: u64,
    byte_len: u64,
    operand: crate::wire::compact_unsigned::CompactUnsigned,
    control: u8,
    payload: B2ParameterPointPayload,
}

#[cfg(test)]
impl From<CatiaConsolidatedParameterPoint> for CatiaConsolidatedParameterPointWire {
    fn from(value: CatiaConsolidatedParameterPoint) -> Self {
        Self {
            id: value.id,
            byte_offset: value.byte_offset,
            byte_len: value.byte_len,
            operand: value.operand,
            control: value.control,
            payload: value.payload,
        }
    }
}

impl TryFrom<CatiaConsolidatedParameterPointWire> for CatiaConsolidatedParameterPoint {
    type Error = String;

    fn try_from(wire: CatiaConsolidatedParameterPointWire) -> Result<Self, Self::Error> {
        let overhead = wire
            .byte_len
            .checked_sub(u64::from(wire.payload.byte_len(wire.operand)));
        if !matches!(overhead, Some(5..=7)) || !wire.payload.matches_control(wire.control) {
            return Err("parameter-point frame length or control does not match payload".into());
        }
        Ok(Self {
            id: wire.id,
            byte_offset: wire.byte_offset,
            byte_len: wire.byte_len,
            operand: wire.operand,
            control: wire.control,
            payload: wire.payload,
        })
    }
}

/// One complete consolidated `B:27` plane-carrier record.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "CatiaConsolidatedPlaneCarrierWire")]
pub(crate) struct CatiaConsolidatedPlaneCarrier {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// Complete framed-record length.
    byte_len: u64,
    /// Header-token width in bytes.
    width: ConsolidatedFrameWidth,
    /// Independent frame flag.
    flag: ConsolidatedFrameFlag,
    /// Width-coded frame header token.
    header_token: u32,
    /// Selector-specific finite scalar payload.
    payload: crate::families::b2::records::B2PlaneCarrierPayload,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CatiaConsolidatedPlaneCarrierWire {
    id: String,
    byte_offset: u64,
    byte_len: u64,
    width: ConsolidatedFrameWidth,
    flag: ConsolidatedFrameFlag,
    header_token: u32,
    selector: u8,
    payload: crate::families::b2::records::B2PlaneCarrierPayload,
}

#[cfg(test)]
impl From<CatiaConsolidatedPlaneCarrier> for CatiaConsolidatedPlaneCarrierWire {
    fn from(value: CatiaConsolidatedPlaneCarrier) -> Self {
        Self {
            id: value.id,
            byte_offset: value.byte_offset,
            byte_len: value.byte_len,
            width: value.width,
            flag: value.flag,
            header_token: value.header_token,
            selector: value.payload.selector(),
            payload: value.payload,
        }
    }
}

impl TryFrom<CatiaConsolidatedPlaneCarrierWire> for CatiaConsolidatedPlaneCarrier {
    type Error = String;

    fn try_from(mut wire: CatiaConsolidatedPlaneCarrierWire) -> Result<Self, Self::Error> {
        if let crate::families::b2::records::B2PlaneCarrierPayload::ScalarLane {
            selector, ..
        } = &mut wire.payload
        {
            *selector = wire.selector;
            if crate::families::b2::records::B2PlaneCarrierLayout::try_from(*selector).is_ok() {
                return Err("known plane selector requires a plane payload".to_owned());
            }
        } else if wire.payload.selector() != wire.selector {
            return Err(format!(
                "plane-carrier selector {:#04x} does not match payload",
                wire.selector
            ));
        }
        if matches!(
            wire.payload,
            crate::families::b2::records::B2PlaneCarrierPayload::Plane { .. }
        ) && !wire.payload.valid_plane()
        {
            return Err("plane direction does not match its scalar layout".to_owned());
        }
        Ok(Self {
            id: wire.id,
            byte_offset: wire.byte_offset,
            byte_len: wire.byte_len,
            width: wire.width,
            flag: wire.flag,
            header_token: wire.header_token,
            payload: wire.payload,
        })
    }
}

/// One complete consolidated `B:37` persistent-reference list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaConsolidatedReferenceList {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// Compact persistent identities in serialization order.
    references: Vec<u32>,
}

/// One structurally complete consolidated `A/B:20` pcurve jet whose support
/// identity has not necessarily been resolved to a native surface record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatiaConsolidatedPcurve {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// Consolidated framing family.
    family: CatiaConsolidatedFamily,
    /// Absolute persistent support-surface identity.
    support_id: u32,
    /// Parametric curve degree.
    degree: u32,
    /// Number of leading extrapolation sites.
    extrapolation_sites: u32,
    /// Native parameter sites; the decoder stores them strictly increasing.
    knots: Vec<FiniteReal>,
    /// Surface-chart positions at the parameter sites.
    points: Vec<FiniteVector<2>>,
    /// First derivatives at the parameter sites.
    first_derivatives: Vec<FiniteVector<2>>,
    /// Second derivatives at the parameter sites.
    second_derivatives: Vec<FiniteVector<2>>,
    /// Native evaluation interval.
    range: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Bytes following the evaluation interval in the framed payload.
    tail: NativeBytes<Vec<u8>>,
}

/// One source-closed five-reference rolling-ball construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatiaConsolidatedRollingBallConstruction {
    id: String,
    byte_offset: u64,
    source_index: u64,
    carrier_byte_offset: u64,
    support_surface_byte_offsets: [u64; 2],
    support_pcurve_byte_offsets: [u64; 2],
    construction_radius: cadmpeg_ir::scalar::PositiveLength,
}

/// One structurally complete consolidated `B:2a` sphere chart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatiaConsolidatedSphere {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// Sphere centre.
    center: FiniteVector<3>,
    /// First transverse unit direction.
    direction_x: crate::checked::ExactHypotUnitVector3,
    /// Second transverse unit direction.
    direction_y: crate::checked::ExactHypotUnitVector3,
    /// Sphere-axis unit direction.
    axis: crate::checked::ExactHypotUnitVector3,
    /// Sphere radius.
    radius: cadmpeg_ir::scalar::PositiveLength,
    /// Active azimuth interval.
    azimuth_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Active latitude interval.
    latitude_range: cadmpeg_ir::topology::IncreasingParameterInterval,
}

/// One structurally complete consolidated `B:2b` torus chart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatiaConsolidatedTorus {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// Torus centre.
    center: FiniteVector<3>,
    /// First transverse unit direction.
    direction_x: crate::checked::ExactUnitVector3,
    /// Second transverse unit direction.
    direction_y: crate::checked::ExactUnitVector3,
    /// Torus-axis unit direction.
    axis: crate::checked::ExactUnitVector3,
    /// Major radius.
    major_radius: cadmpeg_ir::scalar::PositiveLength,
    /// Minor radius.
    minor_radius: cadmpeg_ir::scalar::PositiveLength,
    /// Active major-angle interval.
    major_angular_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Full-turn major-angle chart domain.
    major_angular_domain: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Active minor-angle interval.
    minor_angular_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Full-turn minor-angle chart domain.
    minor_angular_domain: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Scale from major angle to stored U parameter.
    major_scale: cadmpeg_ir::scalar::PositiveReal,
    /// Scale from minor angle to stored V parameter.
    minor_scale: cadmpeg_ir::scalar::PositiveReal,
}

/// One exact consolidated B-family metric line profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatiaConsolidatedLineProfile {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// Stored line origin.
    origin: FiniteVector<3>,
    /// Unit line direction.
    direction: crate::checked::ExactUnitVector3,
    /// Increasing stored parameter interval.
    range: cadmpeg_ir::topology::IncreasingParameterInterval,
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

/// One structurally complete consolidated `B:2d` surface-of-revolution record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatiaConsolidatedRevolution {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// Reference-token dialect.
    reference_token: CatiaRevolutionReferenceToken,
    /// Stored nonzero profile reference; its namespace is unresolved.
    profile_reference: u16,
    /// Axis-frame origin.
    origin: FiniteVector<3>,
    /// First transverse unit direction.
    direction_x: crate::checked::ExactUnitVector3,
    /// Second transverse unit direction.
    direction_y: crate::checked::ExactUnitVector3,
    /// Revolution-axis unit direction.
    axis: crate::checked::ExactUnitVector3,
    /// Stored full-turn angular parameter interval.
    angular_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Stored profile parameter interval.
    profile_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Unique consolidated circle with the same stored profile interval.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_profile_circle"
    )]
    profile_circle: Option<String>,
    /// Positive scale from revolution angle to stored angular parameter.
    angular_scale: cadmpeg_ir::scalar::PositiveReal,
}

/// One complete consolidated historical edge run referencing two retained
/// pcurve records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatiaConsolidatedEdgeRun {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the first pcurve frame.
    byte_offset: u64,
    /// Retained pcurve identities in serialized side order.
    pcurves: [String; 2],
    /// Shared native parameter interval.
    parameter_range: cadmpeg_ir::topology::IncreasingParameterInterval,
    /// Shared geometric tolerance.
    tolerance: FiniteReal,
    /// Exact terminal edge node.
    node: String,
    /// Uniquely resolved support carrier for each pcurve side.
    #[serde(default)]
    pub(crate) support_bindings: [Option<CatiaConsolidatedSupportBinding>; 2],
    /// Index-aligned 3D loci shared by every resolved support side.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_shared_loci"
    )]
    pub(crate) shared_loci: Option<Vec<[f64; 3]>>,
    /// First and last shared loci in endpoint pair direction.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_endpoint_loci"
    )]
    pub(crate) endpoint_loci: Option<[[f64; 3]; 2]>,
}

/// Wire addressing form of one width-coded allocation reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CatiaAllocationReferenceEncoding {
    /// `4n+1` backward framed-record distance.
    BackwardDistance,
    /// `4n+3` zero-based ordinal in the immediately owned allocation.
    OwnedChild,
    /// `4w` followed by a `w`-byte little-endian value.
    WidthCoded,
    /// Untagged `4n+2` selector form.
    Selector2,
    /// `06 <u8>`.
    TaggedU8,
    /// `0a <u16le>`.
    TaggedU16,
    /// `0e <u24le>`.
    TaggedU24,
}

/// Wire addressing form of one fixed-nine owner identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CatiaOwnerIdentityEncoding {
    /// One token from the allocation-reference grammar.
    Allocation(CatiaAllocationReferenceEncoding),
    /// Raw one-byte weak identity in the width-coded alternating dialect.
    RawU8,
}

impl From<crate::families::b2::records::B2OwnerIdentityEncoding> for CatiaOwnerIdentityEncoding {
    fn from(value: crate::families::b2::records::B2OwnerIdentityEncoding) -> Self {
        match value {
            crate::families::b2::records::B2OwnerIdentityEncoding::Allocation(encoding) => {
                Self::Allocation(projection::native_allocation_reference_encoding(encoding))
            }
            crate::families::b2::records::B2OwnerIdentityEncoding::RawU8 => Self::RawU8,
        }
    }
}

/// Typed class-`0x18` descriptor bound to a class-`0x25` edge definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatiaConsolidatedClass25Descriptor {
    /// Record byte offset.
    byte_offset: u64,
    /// Width-coded allocation identity.
    record_id: u32,
    /// Descriptor control byte.
    pub(crate) control: u8,
    /// Complete finite scalar lane.
    values: Vec<FiniteReal>,
}

/// Descriptor and circle relation structurally bound to an analytic edge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatiaConsolidatedAnalyticCircleBinding {
    /// Exact class-`0x18` descriptor frame.
    descriptor: crate::wire::records::ConsolidatedRawFrame<u64>,
    /// Referenced consolidated circle support.
    pub(crate) circle: String,
}

/// Exact oriented-use allocation chain owned by one consolidated edge node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    try_from = "CatiaConsolidatedEdgeUsesWire",
    into = "CatiaConsolidatedEdgeUsesWire"
)]
struct CatiaConsolidatedEdgeUses {
    /// Counted allocation-reference vectors in side order.
    references: [[u32; 2]; 2],
}

#[derive(Serialize, Deserialize)]
struct CatiaConsolidatedEdgeUsesWire {
    references: [[u32; 2]; 2],
    senses: NativeBytes<[u8; 2]>,
}

impl From<CatiaConsolidatedEdgeUses> for CatiaConsolidatedEdgeUsesWire {
    fn from(value: CatiaConsolidatedEdgeUses) -> Self {
        Self {
            references: value.references,
            senses: ([0x88, 0x84]).into(),
        }
    }
}

impl TryFrom<CatiaConsolidatedEdgeUsesWire> for CatiaConsolidatedEdgeUses {
    type Error = String;

    fn try_from(wire: CatiaConsolidatedEdgeUsesWire) -> Result<Self, Self::Error> {
        if wire.senses != [0x88, 0x84] {
            return Err("consolidated edge uses require senses [0x88, 0x84]".to_owned());
        }
        Ok(Self {
            references: wire.references,
        })
    }
}

/// One endpoint identity retained by consolidated topology edge nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaConsolidatedVertexIdentity {
    /// Stable native-record identity assigned in first-incidence order.
    id: String,
    /// First raw endpoint-address operand associated with this identity.
    identity: u32,
    /// Bounded record source that owns this identity namespace.
    source_index: usize,
    /// Resolved structural endpoint record, when available.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_endpoint_record"
    )]
    endpoint_record: Option<u64>,
    /// Raw endpoint-address operands associated with this identity.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reference_values: Vec<u32>,
    /// Compact allocation scope for the identity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_allocation_owner"
    )]
    allocation_owner: Option<String>,
    /// Incident consolidated edge nodes in source order.
    incident_edge_nodes: Vec<String>,
}

/// Exact carrier selected for one side of a consolidated historical edge.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub(crate) enum CatiaConsolidatedSupportBinding {
    /// Standalone `b2 03 28` cylinder.
    Cylinder {
        /// Carrier record byte offset.
        byte_offset: u64,
    },
    /// Arc-length `b2 03 19` circle.
    Circle {
        /// Carrier record byte offset.
        byte_offset: u64,
    },
    /// `b2 03 29` cone.
    Cone {
        /// Carrier record byte offset.
        byte_offset: u64,
    },
    /// `b2 03 2a` sphere.
    Sphere {
        /// Carrier record byte offset.
        byte_offset: u64,
    },
    /// Doubly periodic `b2 03 2b` torus.
    Torus {
        /// Carrier record byte offset.
        byte_offset: u64,
    },
    /// Direction-bearing consolidated `b2/b3/b4 03 27` plane carrier.
    Plane {
        /// Carrier record byte offset.
        byte_offset: u64,
    },
    /// Consolidated NURBS carrier with an optional constant normal offset.
    NurbsCarrier {
        /// Carrier record byte offset.
        byte_offset: u64,
        /// Signed normal offset in millimetres.
        offset: FiniteReal,
    },
}

/// One complete outer FINJPL segment retained with its framing identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaFinjplSegment {
    /// Globally unique segment identity.
    pub(crate) id: String,
    /// FINJPL marker offset in the complete file.
    pub(crate) byte_offset: u64,
    /// Complete segment byte length.
    pub(crate) byte_len: u64,
    /// Big-endian segment type word.
    type_word: u32,
    /// Structural type family.
    family: String,
    /// Stored primary name, when the printable-ASCII name form is present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    name: Option<String>,
    /// Complete segment bytes from marker through the byte before the next segment.
    data: NativeBytes<Vec<u8>>,
}

/// One external CATIA document selected by a storage-property record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaExternalReference {
    /// Globally unique reference identity.
    id: String,
    /// File offset of the length-prefixed target string.
    pub(crate) byte_offset: u64,
    /// Referenced CATIA document name or path.
    pub(crate) target: String,
    /// Containing project-flags FINJPL segment.
    pub(crate) segment: String,
}

/// Metadata of one valid JPEG preview from the outer `CATPreview` stream.
/// The encoded image bytes live once in `model.assets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaPreviewImage {
    /// Globally unique preview identity.
    id: String,
    /// JPEG SOI byte offset in the complete file, when the stream is contiguous.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    byte_offset: Option<u64>,
    /// Exact encoded length through JPEG EOI.
    byte_len: u64,
    /// Pixel width from the JPEG start-of-frame segment.
    width: u16,
    /// Pixel height from the JPEG start-of-frame segment.
    height: u16,
    /// JPEG component count.
    components: u8,
}

/// One exact outer `01 00 04 00` alias-row core.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "CatiaAliasRowWire")]
pub(crate) struct CatiaAliasRow {
    /// Globally unique alias-row identity.
    id: String,
    /// Byte offset of the four-byte alias marker.
    byte_offset: u64,
    /// Complete preceding four-byte word.
    lead_raw: u32,
    /// Complete stored tag word.
    tag_raw: u32,
    /// Single-byte row flag.
    flag: u8,
    /// Complete three-byte F1 field.
    f1: NativeBytes<[u8; 3]>,
    /// Primary object graph selected by the valid F1 ordinal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    object_graph: Option<String>,
    /// One-based F1 ordinal resolved to its exact `7C09` record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    object_record: Option<String>,
    /// Design object owning the selected record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    design_object: Option<String>,
    /// First trailing fixed-width field.
    f2: u32,
    /// Second trailing fixed-width field.
    f3: u32,
    /// Group-allocation header immediately preceding this alias core.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<AliasGroupMembership>,
    /// Canonical persistent surface-roster tag selected by this alias row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    canonical_surface_tag: Option<u32>,
}

impl CatiaAliasRow {
    /// Classification of the stored alias lead word.
    fn lead(&self) -> AliasLead {
        AliasLead::from_raw(self.lead_raw)
    }
    /// Low 24 bits of the stored tag word.
    fn tag(&self) -> u32 {
        self.tag_raw & 0x00ff_ffff
    }
    /// Entity-table ordinal from the F1 field.
    fn entity_record_ordinal(&self) -> u8 {
        self.f1[2]
    }

    /// Byte offset of the 24-byte row frame.
    ///
    /// `byte_offset` names the four-byte marker, which sits at
    /// `outer_alias_row::MARKER` inside the row. A marker inside the first
    /// `MARKER` bytes of the image has no row frame, so this answers `None`
    /// instead of aliasing the frame with the head of the file.
    fn row_byte_offset(&self) -> Option<u64> {
        self.byte_offset
            .checked_sub(u64_from_index(crate::layout::outer_alias_row::MARKER))
    }
}

#[derive(Serialize, Deserialize)]
struct CatiaAliasRowWire {
    id: String,
    byte_offset: u64,
    lead: AliasLead,
    lead_raw: u32,
    tag: u32,
    tag_raw: u32,
    flag: u8,
    f1: NativeBytes<[u8; 3]>,
    entity_record_ordinal: u8,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_object_graph"
    )]
    object_graph: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_object_record"
    )]
    object_record: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_design_object"
    )]
    design_object: Option<String>,
    f2: u32,
    f3: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_group"
    )]
    group: Option<AliasGroupMembership>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_canonical_surface_tag"
    )]
    canonical_surface_tag: Option<u32>,
}

#[derive(Serialize)]
struct CatiaAliasRowWireRef<'a> {
    id: &'a str,
    byte_offset: u64,
    lead: AliasLead,
    lead_raw: u32,
    tag: u32,
    tag_raw: u32,
    flag: u8,
    f1: NativeBytes<[u8; 3]>,
    entity_record_ordinal: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    object_graph: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    object_record: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    design_object: Option<&'a str>,
    f2: u32,
    f3: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    group: &'a Option<AliasGroupMembership>,
    #[serde(skip_serializing_if = "Option::is_none")]
    canonical_surface_tag: Option<u32>,
}

impl Serialize for CatiaAliasRow {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        CatiaAliasRowWireRef {
            id: &self.id,
            byte_offset: self.byte_offset,
            lead: self.lead(),
            lead_raw: self.lead_raw,
            tag: self.tag(),
            tag_raw: self.tag_raw,
            flag: self.flag,
            f1: (self.f1),
            entity_record_ordinal: self.entity_record_ordinal(),
            object_graph: self.object_graph.as_deref(),
            object_record: self.object_record.as_deref(),
            design_object: self.design_object.as_deref(),
            f2: self.f2,
            f3: self.f3,
            group: &self.group,
            canonical_surface_tag: self.canonical_surface_tag,
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
impl From<CatiaAliasRow> for CatiaAliasRowWire {
    fn from(value: CatiaAliasRow) -> Self {
        Self {
            lead: value.lead(),
            tag: value.tag(),
            entity_record_ordinal: value.entity_record_ordinal(),
            id: value.id,
            byte_offset: value.byte_offset,
            lead_raw: value.lead_raw,
            tag_raw: value.tag_raw,
            flag: value.flag,
            f1: (value.f1),
            object_graph: value.object_graph,
            object_record: value.object_record,
            design_object: value.design_object,
            f2: value.f2,
            f3: value.f3,
            group: value.group,
            canonical_surface_tag: value.canonical_surface_tag,
        }
    }
}

impl TryFrom<CatiaAliasRowWire> for CatiaAliasRow {
    type Error = &'static str;
    fn try_from(wire: CatiaAliasRowWire) -> Result<Self, Self::Error> {
        if wire.lead != AliasLead::from_raw(wire.lead_raw) {
            return Err("lead disagrees with source bytes");
        }
        if wire.tag != wire.tag_raw & 0x00ff_ffff {
            return Err("tag disagrees with source bytes");
        }
        if wire.entity_record_ordinal != wire.f1[2] {
            return Err("entity_record_ordinal disagrees with source bytes");
        }
        if wire.byte_offset < u64_from_index(crate::layout::outer_alias_row::MARKER) {
            return Err("byte_offset places the alias marker before its row frame");
        }
        Ok(Self {
            id: wire.id,
            byte_offset: wire.byte_offset,
            lead_raw: wire.lead_raw,
            tag_raw: wire.tag_raw,
            flag: wire.flag,
            f1: (wire.f1),
            object_graph: wire.object_graph,
            object_record: wire.object_record,
            design_object: wire.design_object,
            f2: wire.f2,
            f3: wire.f3,
            group: wire.group,
            canonical_surface_tag: wire.canonical_surface_tag,
        })
    }
}

/// One exact `7C0B` value block adjacent to its source-schema catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "CatiaValueBlockWire", into = "CatiaValueBlockWire")]
pub(crate) struct CatiaValueBlock {
    /// Globally unique value-block identity.
    pub(crate) id: String,
    /// Byte offset of the `7C0B` marker.
    pub(crate) byte_offset: u64,
    /// Object graph ending exactly where this value block begins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) object_graph: Option<String>,
    /// Source-schema catalog that begins immediately after this block.
    pub(crate) catalog: String,
    /// Value payload in serialized order.
    pub(crate) payload: Vec<u8>,
    /// Schema selectors in payload order, resolved against the adjacent catalog.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) schema_selections: Vec<CatiaValueSchemaSelection>,
}

impl CatiaValueBlock {
    fn declared_len(&self) -> u64 {
        u64_from_index(self.payload.len()) + u64_from_index(crate::layout::value_block_7c0b::LEN)
    }

    fn byte_len(&self) -> u64 {
        self.declared_len() + 1
    }

    pub(crate) fn fields(&self) -> Vec<value_block::ValueField> {
        value_block::tokenize(&self.payload)
    }
}

// Compatibility fields are derived on output and checked once on input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CatiaValueBlockWire {
    /// Globally unique value-block identity.
    id: String,
    /// Byte offset of the `7C0B` marker.
    byte_offset: u64,
    /// Complete framed extent including the trailing terminator.
    byte_len: u64,
    /// Stored length from the marker through the byte before the terminator.
    declared_len: u64,
    /// Object graph ending exactly where this value block begins.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_object_graph"
    )]
    object_graph: Option<String>,
    /// Source-schema catalog that begins immediately after this block.
    catalog: String,
    /// Value payload in serialized order.
    payload: NativeBytes<Vec<u8>>,
    /// Lossless typed fields in payload order.
    #[serde(default)]
    fields: Vec<value_block::ValueField>,
    /// Schema selectors in payload order, resolved against the adjacent catalog.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    schema_selections: Vec<CatiaValueSchemaSelection>,
}

impl From<CatiaValueBlock> for CatiaValueBlockWire {
    fn from(block: CatiaValueBlock) -> Self {
        Self {
            byte_len: block.byte_len(),
            declared_len: block.declared_len(),
            fields: block.fields(),
            id: block.id,
            byte_offset: block.byte_offset,
            object_graph: block.object_graph,
            catalog: block.catalog,
            payload: (block.payload).into(),
            schema_selections: block.schema_selections,
        }
    }
}

impl TryFrom<CatiaValueBlockWire> for CatiaValueBlock {
    type Error = &'static str;

    fn try_from(wire: CatiaValueBlockWire) -> Result<Self, Self::Error> {
        let block = Self {
            id: wire.id,
            byte_offset: wire.byte_offset,
            object_graph: wire.object_graph,
            catalog: wire.catalog,
            payload: wire.payload.into_inner(),
            schema_selections: wire.schema_selections,
        };
        if wire.byte_len != block.byte_len()
            || wire.declared_len != block.declared_len()
            || wire.fields != block.fields()
        {
            return Err("value block lengths or fields disagree with payload");
        }
        Ok(block)
    }
}

/// One `0x32` selector from a value block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaValueSchemaSelection {
    /// Globally unique schema-selection identity.
    id: String,
    /// Containing [`CatiaValueBlock`] identity.
    parent: String,
    /// Byte offset within the value payload.
    offset: u64,
    /// Stored one-based source-schema ordinal.
    ordinal: u32,
    /// Selected catalog entry.
    entry: String,
    /// UTF-8 source-schema name stored by the selected entry.
    name: String,
    /// Complete encoded value after this selector and before the next selector.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    encoded_value: Vec<value_block::ValueField>,
}

/// One exact `7C02` source-schema catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "CatiaCatalogWire", into = "CatiaCatalogWire")]
pub(crate) struct CatiaCatalog {
    /// Globally unique catalog identity.
    pub(crate) id: String,
    /// Byte offset of the `7C02` marker.
    byte_offset: u64,
    /// Total framed byte length.
    byte_len: u64,
    /// Catalog entries in serialized order.
    #[serde(default)]
    pub(crate) entries: Vec<CatiaCatalogEntry>,
}

// The stored header carries no entries until the entry arena is joined.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CatiaCatalogWire {
    /// Globally unique catalog identity.
    id: String,
    /// Byte offset of the `7C02` marker.
    byte_offset: u64,
    /// Total framed byte length.
    byte_len: u64,
    /// Catalog entries in serialized order.
    #[serde(default)]
    entries: Vec<CatiaCatalogEntry>,
}

impl CatiaCatalogWire {
    fn header(catalog: &CatiaCatalog) -> Self {
        Self {
            id: catalog.id.clone(),
            byte_offset: catalog.byte_offset,
            byte_len: catalog.byte_len,
            entries: Vec::new(),
        }
    }
}

impl From<CatiaCatalog> for CatiaCatalogWire {
    fn from(catalog: CatiaCatalog) -> Self {
        Self {
            id: catalog.id,
            byte_offset: catalog.byte_offset,
            byte_len: catalog.byte_len,
            entries: catalog.entries,
        }
    }
}

impl From<CatiaCatalogWire> for CatiaCatalog {
    fn from(wire: CatiaCatalogWire) -> Self {
        Self {
            id: wire.id,
            byte_offset: wire.byte_offset,
            byte_len: wire.byte_len,
            entries: wire.entries,
        }
    }
}

/// One source-schema name from a [`CatiaCatalog`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaCatalogEntry {
    /// Globally unique catalog-entry identity.
    pub(crate) id: String,
    /// Containing [`CatiaCatalog`] identity.
    parent: String,
    /// Stable serialized order within the catalog.
    pub(crate) ordinal: u32,
    /// Byte offset of the inclusive length field.
    byte_offset: u64,
    /// Decoded ASCII schema name.
    pub(crate) value: String,
}

/// One definition selector resolved against an object graph's source schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaDefinitionSchemaSelection {
    /// Byte offset of the selector marker within the definition prefix.
    pub(crate) offset: u64,
    /// Stored one-based source-schema ordinal.
    pub(crate) ordinal: u32,
    /// Selected catalog entry when the ordinal is in range.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_entry"
    )]
    pub(crate) entry: Option<String>,
    /// UTF-8 source-schema name stored by the selected entry.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub(crate) name: Option<String>,
}

/// One schema selector and its following encoded `7C07` value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaEntityValueSchemaSelection {
    /// Byte offset of the selector marker within the value payload.
    pub(crate) offset: u64,
    /// Stored one-based source-schema ordinal.
    pub(crate) ordinal: u32,
    /// Selected catalog entry.
    pub(crate) entry: String,
    /// UTF-8 source-schema name stored by the selected entry.
    pub(crate) name: String,
    /// Complete token sequence after this selector and before the next selector.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) encoded_value: Vec<value_block::ValueField>,
    /// Exact packets wholly contained by `encoded_value`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) packets: Vec<entity_table::EntityValuePacket>,
}

/// The text that one property of a value payload selects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaPropertyText {
    /// Byte offset of the field token within the value payload.
    pub(crate) offset: u64,
    /// Selected catalog entry.
    pub(crate) entry: String,
    /// UTF-8 text stored by the entry.
    pub(crate) value: String,
}

/// Source text and type signature of one `Formula`, `Program`, or `Check`
/// entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaRelationExpression {
    /// Text of the `body` property.
    pub(crate) expression: CatiaPropertyText,
    /// Text of the `param` property.
    pub(crate) type_signature: CatiaPropertyText,
}

impl CatiaRelationExpression {
    /// Parameter and value types when the signature has the typed form.
    pub(crate) fn signature(&self) -> Option<CatiaRelationTypeSignature> {
        relation_type_signature(&self.type_signature.value)
    }
}

/// Typed roles in a relation-expression source signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaRelationTypeSignature {
    /// Ordered expression-local inputs named inside the signature.
    pub(crate) inputs: Vec<CatiaRelationTypeInput>,
    /// Ordered expression-local outputs named inside the signature.
    pub(crate) outputs: Vec<CatiaRelationTypeInput>,
    /// Source result type named after the closing parenthesis.
    pub(crate) result_type: String,
}

/// One typed clause in a relation-expression source signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaRelationTypeInput {
    /// Expression-local parameter named before `#In` or `#Out`.
    pub(crate) parameter: String,
    /// Source type named after `#In` or `#Out`.
    pub(crate) input_type: String,
}

/// State byte following one escaped word in an entity-record suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum CatiaEntitySuffixEscapedWordState {
    /// Stored state byte `00`.
    State00,
    /// Stored state byte `01`.
    State01,
    /// Stored state byte `03`.
    State03,
    /// Stored state byte `04`.
    State04,
    /// Stored state byte `09`.
    State09,
}

/// One complete escaped-word entity-record suffix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaEntitySuffixEscapedWord {
    /// Fixed-width little-endian word following the `80` escape.
    word: u32,
    /// Exact trailing state.
    state: CatiaEntitySuffixEscapedWordState,
}

/// One complete non-value entity-record suffix framing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CatiaEntitySuffixFraming {
    /// One escaped fixed-width word followed by an exact state.
    EscapedWord(CatiaEntitySuffixEscapedWord),
    /// Standalone token `81 49`.
    Token8149,
    /// Standalone fixed frame `FE F6 <payload[16]>`.
    FixedFeF6 {
        /// Exact fixed-width payload.
        payload: NativeBytes<Vec<u8>>,
    },
    /// One paged compact atom followed by state byte `01`.
    PagedAtomState01 {
        /// Decoded compact-atom value.
        value: u32,
    },
}

/// One complete formula relation stored by an entity and its object payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaFormulaRelation {
    /// Expression entity of the `expression` field.
    #[serde(
        default = "default_payload_entity_reference",
        deserialize_with = "deserialize_payload_entity_reference"
    )]
    pub(crate) expression_entity: CatiaPayloadEntityReference,
    /// Driven parameter of the `paramout` field.
    #[serde(
        default = "default_payload_entity_reference",
        deserialize_with = "deserialize_payload_entity_reference"
    )]
    pub(crate) output_entity: CatiaPayloadEntityReference,
    /// Read parameters of the `paramin` field, in signature order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) inputs: Vec<CatiaPayloadEntityReference>,
    /// `Boolean` value of the `active` field.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_active"
    )]
    pub(crate) active: Option<CatiaPayloadEntityReference>,
    /// Symbol occurrences of the expression and the input each one names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) parameter_dependencies: Vec<CatiaRelationParameterDependency>,
}

/// One relation-expression symbol and every matching named parameter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaRelationParameterDependency {
    /// UTF-8 byte offset of this occurrence within the source expression.
    #[serde(default)]
    pub(crate) source_offset: u64,
    /// Exact expression-local symbol occurrence.
    pub(crate) symbol: String,
    /// Entity incidences carrying matching named parameter bindings.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "deserialize_relation_dependency_candidates"
    )]
    pub(crate) candidates: Vec<CatiaEntityReference>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CatiaRelationDependencyCandidate {
    Reference(CatiaEntityReference),
    LegacyEntity(String),
}

fn deserialize_relation_dependency_candidates<'de, D>(
    deserializer: D,
) -> Result<Vec<CatiaEntityReference>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Vec::<CatiaRelationDependencyCandidate>::deserialize(deserializer).map(|candidates| {
        candidates
            .into_iter()
            .map(|candidate| match candidate {
                CatiaRelationDependencyCandidate::Reference(reference) => reference,
                CatiaRelationDependencyCandidate::LegacyEntity(entity) => {
                    CatiaEntityReference::resolved_or_unresolved(0, Some(entity), None)
                }
            })
            .collect()
    })
}

/// One exact entity-reference occurrence in an object payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaPayloadEntityReference {
    /// Byte offset of the reference field within the object payload.
    payload_offset: u64,
    /// Stored entity identity and its same-graph resolution.
    pub(crate) reference: CatiaEntityReference,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredCatiaPayloadEntityReference {
    Current(CatiaPayloadEntityReference),
    Legacy(CatiaEntityReference),
}

fn deserialize_payload_entity_reference<'de, D>(
    deserializer: D,
) -> Result<CatiaPayloadEntityReference, D::Error>
where
    D: serde::Deserializer<'de>,
{
    StoredCatiaPayloadEntityReference::deserialize(deserializer)
        .map(stored_payload_entity_reference)
}

fn default_payload_entity_reference() -> CatiaPayloadEntityReference {
    CatiaPayloadEntityReference {
        payload_offset: 0,
        reference: CatiaEntityReference::Unresolved { entity_id: 0 },
    }
}

fn stored_payload_entity_reference(
    incidence: StoredCatiaPayloadEntityReference,
) -> CatiaPayloadEntityReference {
    match incidence {
        StoredCatiaPayloadEntityReference::Current(incidence) => incidence,
        StoredCatiaPayloadEntityReference::Legacy(reference) => CatiaPayloadEntityReference {
            payload_offset: 0,
            reference,
        },
    }
}

/// One stored entity identity and its optional same-graph resolution.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "CatiaEntityReferenceWire")]
pub(crate) enum CatiaEntityReference {
    /// The stored identity is zero and names no entity.
    Null { entity_id: u32 },
    /// Stored identity with no same-graph entity.
    Unresolved { entity_id: u32 },
    /// Same-graph entity selected by that identity.
    Resolved {
        entity_id: u32,
        entity: String,
        class_name: Option<String>,
    },
}

impl CatiaEntityReference {
    /// Stored identity with optional same-graph resolution.
    pub(crate) fn resolved_or_unresolved(
        entity_id: u32,
        entity: Option<String>,
        class_name: Option<String>,
    ) -> Self {
        match entity {
            None => Self::Unresolved { entity_id },
            Some(entity) => Self::Resolved {
                entity_id,
                entity,
                class_name,
            },
        }
    }

    pub(crate) fn entity_id(&self) -> u32 {
        match *self {
            Self::Null { entity_id }
            | Self::Unresolved { entity_id }
            | Self::Resolved { entity_id, .. } => entity_id,
        }
    }

    pub(crate) fn is_null(&self) -> bool {
        matches!(self, Self::Null { .. })
    }

    pub(crate) fn entity(&self) -> Option<&str> {
        match self {
            Self::Resolved { entity, .. } => Some(entity.as_str()),
            Self::Null { .. } | Self::Unresolved { .. } => None,
        }
    }

    pub(crate) fn class_name(&self) -> Option<&str> {
        match self {
            Self::Resolved { class_name, .. } => class_name.as_deref(),
            Self::Null { .. } | Self::Unresolved { .. } => None,
        }
    }

    /// Bytes of entity and class text the reference holds.
    fn text_len(&self) -> Option<usize> {
        self.entity()
            .map_or(0, str::len)
            .checked_add(self.class_name().map_or(0, str::len))
    }

    #[cfg(test)]
    fn with_entity_id(self, entity_id: u32) -> Self {
        match self {
            Self::Null { .. } => Self::Null { entity_id },
            Self::Unresolved { .. } => Self::Unresolved { entity_id },
            Self::Resolved {
                entity, class_name, ..
            } => Self::Resolved {
                entity_id,
                entity,
                class_name,
            },
        }
    }
}

#[derive(Serialize, Deserialize)]
struct CatiaEntityReferenceWire {
    entity_id: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_null: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_entity"
    )]
    entity: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_class_name"
    )]
    class_name: Option<String>,
}

#[derive(Serialize)]
struct CatiaEntityReferenceWireRef<'a> {
    entity_id: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    is_null: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    entity: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    class_name: Option<&'a str>,
}

impl Serialize for CatiaEntityReference {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        CatiaEntityReferenceWireRef {
            entity_id: self.entity_id(),
            is_null: self.is_null(),
            entity: self.entity(),
            class_name: self.class_name(),
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
impl From<CatiaEntityReference> for CatiaEntityReferenceWire {
    fn from(value: CatiaEntityReference) -> Self {
        match value {
            CatiaEntityReference::Null { entity_id } => Self {
                entity_id,
                is_null: true,
                entity: None,
                class_name: None,
            },
            CatiaEntityReference::Unresolved { entity_id } => Self {
                entity_id,
                is_null: false,
                entity: None,
                class_name: None,
            },
            CatiaEntityReference::Resolved {
                entity_id,
                entity,
                class_name,
            } => Self {
                entity_id,
                is_null: false,
                entity: Some(entity),
                class_name,
            },
        }
    }
}

impl From<CatiaEntityReferenceWire> for CatiaEntityReference {
    fn from(wire: CatiaEntityReferenceWire) -> Self {
        match (wire.is_null, wire.entity) {
            (true, _) => Self::Null {
                entity_id: wire.entity_id,
            },
            (false, None) => Self::Unresolved {
                entity_id: wire.entity_id,
            },
            (false, Some(entity)) => Self::Resolved {
                entity_id: wire.entity_id,
                entity,
                class_name: wire.class_name,
            },
        }
    }
}

/// One outer `7C08` ownership graph in source order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaObjectGraph {
    /// Globally unique graph identity.
    pub(crate) id: String,
    /// Byte offset of the `7C08` root.
    pub(crate) byte_offset: u64,
    /// Total framed byte length.
    pub(crate) byte_len: u64,
    /// Physically containing FINJPL segment, when the graph is not in the outer preamble.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_finjpl_segment"
    )]
    pub(crate) finjpl_segment: Option<String>,
    /// Exact declared outer container whose physical stream contains this graph.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_outer_container"
    )]
    pub(crate) outer_container: Option<CatiaOuterContainerBinding>,
    /// Byte offset of the associated schema catalog.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_catalog_byte_offset"
    )]
    pub(crate) catalog_byte_offset: Option<u64>,
    /// Associated schema catalog.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_catalog"
    )]
    pub(crate) catalog: Option<String>,
    /// Catalog offset of the legacy run that this graph restates. The offsets
    /// of such a graph, of its records, and of its catalog count in a stream
    /// that has them after the last byte of the file.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_legacy_run"
    )]
    pub(crate) legacy_run: Option<u64>,
    /// Consecutive `7C09` records in serialized order.
    #[serde(default)]
    pub(crate) records: Vec<CatiaObjectRecord>,
}

/// Outer `Data` declaration and its selected physical stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaOuterContainerBinding {
    /// Byte offset of the declaration in the reconstructed outer `Data` stream.
    pub(crate) data_offset: u64,
    /// Source ordinal stored by the declaration.
    pub(crate) ordinal: u32,
    /// Concrete container class.
    pub(crate) class_name: String,
    /// Declared base container class.
    pub(crate) base_class: String,
    /// Raw descriptor key of the content stream referenced by the UUID metadata.
    pub(crate) stream_name: String,
}

/// Paired entity-table identity for one object record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CatiaObjectEntity {
    /// Positionally paired `7C05` entity-table record.
    pub(crate) record: String,
    /// Stored entity-table identity used to select this record.
    pub(crate) id: u32,
}

/// Class of one object record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CatiaObjectClass {
    /// Runtime class number of the head.
    pub(crate) ordinal: u32,
    /// UTF-8 name of the compact class of the paired entity.
    pub(crate) name: Option<String>,
    /// Schema-catalog entry of that compact class.
    pub(crate) entry: Option<String>,
}

/// Containing root resolved through the same graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CatiaObjectStorage {
    /// Identity of the containing root entity.
    pub(crate) reference: u32,
    /// Same-graph record of the containing root.
    pub(crate) record: Option<String>,
    /// Design object containing the root record.
    pub(crate) design_object: Option<String>,
}

/// One `7C09` object record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "CatiaObjectRecordWire", into = "CatiaObjectRecordWire")]
pub(crate) struct CatiaObjectRecord {
    /// Globally unique record identity.
    pub(crate) id: String,
    /// Containing [`CatiaObjectGraph`] identity.
    pub(crate) parent: String,
    /// Design object selected by this record's owner entity identity.
    pub(crate) design_object: Option<String>,
    /// Paired entity-table identity.
    pub(crate) entity: Option<CatiaObjectEntity>,
    /// Stable serialized order within the graph.
    pub(crate) ordinal: u64,
    /// Byte offset of the `7C09` record.
    pub(crate) byte_offset: u64,
    /// Total framed byte length.
    pub(crate) byte_len: u64,
    /// First head byte.
    pub(crate) lead: u8,
    /// Decoded head tokens in serialized order.
    pub(crate) head: Vec<HeadToken>,
    /// Complete alternate inline body when the record has no nested `7C0A`.
    pub(crate) inline_body: Option<Vec<u8>>,
    /// Structurally assigned owner slot.
    pub(crate) owner: Option<CatiaObjectOwner>,
    /// Class role when the head grammar covers the head.
    pub(crate) class: Option<CatiaObjectClass>,
    /// Containing root when the head carries one.
    pub(crate) storage: Option<CatiaObjectStorage>,
    /// Typed nested payload, empty for an inline record.
    pub(crate) payload: ObjectPayload,
    /// Ordered same-graph payload-reference links.
    pub(crate) references: Vec<CatiaObjectRecordReference>,
}

/// Owner role of a `7C09` head.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CatiaObjectOwner {
    /// Entity identity selecting the design object.
    Entity(u32),
}

impl CatiaObjectRecord {
    /// Structural payload classification.
    pub(crate) fn subtype(&self) -> PayloadSubtype {
        object_graph::classify(&self.payload.fields)
    }
    pub(crate) fn entity_record(&self) -> Option<&str> {
        self.entity.as_ref().map(|entity| entity.record.as_str())
    }

    pub(crate) fn entity_id(&self) -> Option<u32> {
        self.entity.as_ref().map(|entity| entity.id)
    }

    #[cfg(test)]
    fn class_ref(&self) -> Option<u32> {
        self.class.as_ref().map(|class| class.ordinal)
    }

    pub(crate) fn class_name(&self) -> Option<&str> {
        self.class.as_ref().and_then(|class| class.name.as_deref())
    }

    pub(crate) fn class_entry(&self) -> Option<&str> {
        self.class.as_ref().and_then(|class| class.entry.as_deref())
    }

    pub(crate) fn storage_ref(&self) -> Option<u32> {
        self.storage.as_ref().map(|storage| storage.reference)
    }

    pub(crate) fn storage_record(&self) -> Option<&str> {
        self.storage
            .as_ref()
            .and_then(|storage| storage.record.as_deref())
    }

    fn storage_design_object(&self) -> Option<&str> {
        self.storage
            .as_ref()
            .and_then(|storage| storage.design_object.as_deref())
    }

    pub(crate) fn owner_entity_id(&self) -> Option<u32> {
        self.owner
            .map(|CatiaObjectOwner::Entity(entity_id)| entity_id)
    }
}

#[derive(Serialize, Deserialize)]
struct CatiaObjectRecordWire {
    id: String,
    parent: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_design_object"
    )]
    design_object: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_entity_record"
    )]
    entity_record: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_entity_id"
    )]
    entity_id: Option<u32>,
    ordinal: u64,
    byte_offset: u64,
    byte_len: u64,
    lead: u8,
    head: Vec<HeadToken>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_inline_body"
    )]
    inline_body: Option<NativeBytes<Vec<u8>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owner"
    )]
    owner: Option<CatiaObjectOwner>,
    class_ref: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_class_name"
    )]
    class_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_class_entry"
    )]
    class_entry: Option<String>,
    storage_ref: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_storage_record"
    )]
    storage_record: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_storage_design_object"
    )]
    storage_design_object: Option<String>,
    payload: ObjectPayload,
    subtype: PayloadSubtype,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    references: Vec<CatiaObjectRecordReference>,
}

impl From<CatiaObjectRecord> for CatiaObjectRecordWire {
    fn from(value: CatiaObjectRecord) -> Self {
        let subtype = value.subtype();
        Self::from_parts(value, subtype)
    }
}

impl CatiaObjectRecordWire {
    fn from_parts(value: CatiaObjectRecord, subtype: PayloadSubtype) -> Self {
        let (entity_record, entity_id) = match value.entity {
            Some(entity) => (Some(entity.record), Some(entity.id)),
            None => (None, None),
        };
        let (class_ref, class_name, class_entry) = match value.class {
            Some(class) => (Some(class.ordinal), class.name, class.entry),
            None => (None, None, None),
        };
        let (storage_ref, storage_record, storage_design_object) = match value.storage {
            Some(storage) => (
                Some(storage.reference),
                storage.record,
                storage.design_object,
            ),
            None => (None, None, None),
        };
        Self {
            id: value.id,
            parent: value.parent,
            design_object: value.design_object,
            entity_record,
            entity_id,
            ordinal: value.ordinal,
            byte_offset: value.byte_offset,
            byte_len: value.byte_len,
            lead: value.lead,
            head: value.head,
            inline_body: (value.inline_body).map(Into::into),
            owner: value.owner,
            class_ref,
            class_name,
            class_entry,
            storage_ref,
            storage_record,
            storage_design_object,
            payload: value.payload,
            subtype,
            references: value.references,
        }
    }
}

impl TryFrom<CatiaObjectRecordWire> for CatiaObjectRecord {
    type Error = String;

    fn try_from(wire: CatiaObjectRecordWire) -> Result<Self, Self::Error> {
        if wire.subtype != object_graph::classify(&wire.payload.fields) {
            return Err("subtype disagrees with payload".to_owned());
        }
        let entity = match (wire.entity_record, wire.entity_id) {
            (None, None) => None,
            (Some(record), Some(id)) => Some(CatiaObjectEntity { record, id }),
            _ => {
                return Err(
                    "object record entity_record and entity_id must both be present or both absent"
                        .to_owned(),
                );
            }
        };
        let class = match wire.class_ref {
            Some(class_ref) => Some(CatiaObjectClass {
                ordinal: class_ref,
                name: wire.class_name,
                entry: wire.class_entry,
            }),
            None if wire.class_name.is_some() || wire.class_entry.is_some() => {
                return Err("object record class name/entry requires class_ref".to_owned());
            }
            None => None,
        };
        let storage = match wire.storage_ref {
            Some(storage_ref) => Some(CatiaObjectStorage {
                reference: storage_ref,
                record: wire.storage_record,
                design_object: wire.storage_design_object,
            }),
            None if wire.storage_record.is_some() || wire.storage_design_object.is_some() => {
                return Err("object record storage links require storage_ref".to_owned());
            }
            None => None,
        };
        Ok(Self {
            id: wire.id,
            parent: wire.parent,
            design_object: wire.design_object,
            entity,
            ordinal: wire.ordinal,
            byte_offset: wire.byte_offset,
            byte_len: wire.byte_len,
            lead: wire.lead,
            head: wire.head,
            inline_body: wire.inline_body.map(NativeBytes::into_inner),
            owner: wire.owner,
            class,
            storage,
            payload: wire.payload,
            references: wire.references,
        })
    }
}

/// One typed payload reference from a `7C09` record.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "CatiaObjectRecordReferenceWire")]
pub(crate) enum CatiaObjectRecordReference {
    /// The stored identity is zero and names no entity.
    Null {
        entity_id: u32,
        payload_offset: u64,
        source: CatiaObjectRecordReferenceSource,
    },
    /// Stored identity with no same-graph target.
    Unresolved {
        entity_id: u32,
        payload_offset: u64,
        source: CatiaObjectRecordReferenceSource,
    },
    /// Same-graph record selected by that identity.
    Resolved {
        entity_id: u32,
        payload_offset: u64,
        source: CatiaObjectRecordReferenceSource,
        target: String,
        design_object: Option<String>,
    },
}

impl CatiaObjectRecordReference {
    pub(crate) fn from_parts(
        entity_id: u32,
        payload_offset: u64,
        source: CatiaObjectRecordReferenceSource,
        is_null: bool,
        target: Option<String>,
        design_object: Option<String>,
    ) -> Self {
        match (is_null, target) {
            (true, _) => Self::Null {
                entity_id,
                payload_offset,
                source,
            },
            (false, None) => Self::Unresolved {
                entity_id,
                payload_offset,
                source,
            },
            (false, Some(target)) => Self::Resolved {
                entity_id,
                payload_offset,
                source,
                target,
                design_object,
            },
        }
    }

    pub(crate) fn entity_id(&self) -> u32 {
        match *self {
            Self::Null { entity_id, .. }
            | Self::Unresolved { entity_id, .. }
            | Self::Resolved { entity_id, .. } => entity_id,
        }
    }

    pub(crate) fn payload_offset(&self) -> u64 {
        match *self {
            Self::Null { payload_offset, .. }
            | Self::Unresolved { payload_offset, .. }
            | Self::Resolved { payload_offset, .. } => payload_offset,
        }
    }

    pub(crate) fn source(&self) -> &CatiaObjectRecordReferenceSource {
        match self {
            Self::Null { source, .. }
            | Self::Unresolved { source, .. }
            | Self::Resolved { source, .. } => source,
        }
    }

    pub(crate) fn is_null(&self) -> bool {
        matches!(self, Self::Null { .. })
    }

    pub(crate) fn target(&self) -> Option<&str> {
        match self {
            Self::Resolved { target, .. } => Some(target.as_str()),
            Self::Null { .. } | Self::Unresolved { .. } => None,
        }
    }

    pub(crate) fn design_object(&self) -> Option<&str> {
        match self {
            Self::Resolved { design_object, .. } => design_object.as_deref(),
            Self::Null { .. } | Self::Unresolved { .. } => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct CatiaObjectRecordReferenceWire {
    entity_id: u32,
    payload_offset: u64,
    source: CatiaObjectRecordReferenceSource,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_null: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target"
    )]
    target: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_design_object"
    )]
    design_object: Option<String>,
}

#[derive(Serialize)]
struct CatiaObjectRecordReferenceWireRef<'a> {
    entity_id: u32,
    payload_offset: u64,
    source: &'a CatiaObjectRecordReferenceSource,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    is_null: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    design_object: Option<&'a str>,
}

impl Serialize for CatiaObjectRecordReference {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        CatiaObjectRecordReferenceWireRef {
            entity_id: self.entity_id(),
            payload_offset: self.payload_offset(),
            source: self.source(),
            is_null: self.is_null(),
            target: self.target(),
            design_object: self.design_object(),
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
impl From<CatiaObjectRecordReference> for CatiaObjectRecordReferenceWire {
    fn from(value: CatiaObjectRecordReference) -> Self {
        match value {
            CatiaObjectRecordReference::Null {
                entity_id,
                payload_offset,
                source,
            } => Self {
                entity_id,
                payload_offset,
                source,
                is_null: true,
                target: None,
                design_object: None,
            },
            CatiaObjectRecordReference::Unresolved {
                entity_id,
                payload_offset,
                source,
            } => Self {
                entity_id,
                payload_offset,
                source,
                is_null: false,
                target: None,
                design_object: None,
            },
            CatiaObjectRecordReference::Resolved {
                entity_id,
                payload_offset,
                source,
                target,
                design_object,
            } => Self {
                entity_id,
                payload_offset,
                source,
                is_null: false,
                target: Some(target),
                design_object,
            },
        }
    }
}

impl From<CatiaObjectRecordReferenceWire> for CatiaObjectRecordReference {
    fn from(wire: CatiaObjectRecordReferenceWire) -> Self {
        Self::from_parts(
            wire.entity_id,
            wire.payload_offset,
            wire.source,
            wire.is_null,
            wire.target,
            wire.design_object,
        )
    }
}

/// Structural container of one payload-reference occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CatiaObjectRecordReferenceSource {
    /// Standalone compact or fixed-width payload field.
    Field,
    /// Item in one count-framed list.
    ListItem {
        /// Byte offset of the list's `0x3b` tag within the payload.
        list_payload_offset: u64,
        /// Zero-based item position within the list, including atom items.
        item_ordinal: u64,
    },
}

/// One exact schema class retained on a grouped design object.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct CatiaDesignClass {
    /// Selected source-schema entry.
    pub(crate) entry: String,
    /// UTF-8 class name stored by the entry.
    pub(crate) name: String,
}

/// One exact outbound relation occurrence in a grouped design object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaDesignObjectRelation {
    /// Field record containing the relation.
    pub(crate) source_field: String,
    /// Exact schema class of the source field.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_class"
    )]
    pub(crate) source_class: Option<CatiaDesignClass>,
    /// Structural source of the relation occurrence.
    pub(crate) source: CatiaDesignObjectRelationSource,
    /// Stored target entity identity.
    pub(crate) target_entity_id: u32,
    /// Exact field record selected by the stored identity.
    pub(crate) target_field: String,
    /// Exact schema class of the selected target field.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_class"
    )]
    pub(crate) target_class: Option<CatiaDesignClass>,
    /// Design object containing the selected field record, when it has an owner group.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_design_object"
    )]
    pub(crate) target_design_object: Option<String>,
}

/// Structural source of one exact outbound relation occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CatiaDesignObjectRelationSource {
    /// Class-specific storage selector in the field-record head.
    Storage,
    /// Reference occurrence in the field-record payload.
    Payload {
        /// Byte offset of the reference occurrence within the payload.
        payload_offset: u64,
        /// Structural container of the payload reference occurrence.
        container: CatiaObjectRecordReferenceSource,
    },
}

/// One cell in a row-aligned design-object reference table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "CatiaDesignReferenceCellWire")]
pub(crate) enum CatiaDesignReferenceCell {
    /// The stored identity is zero and names no entity.
    Null { payload_offset: u64, entity_id: u32 },
    /// Stored identity with no same-graph field.
    Unresolved { payload_offset: u64, entity_id: u32 },
    /// Same-graph field selected by that identity.
    Resolved {
        payload_offset: u64,
        entity_id: u32,
        field: String,
        field_class: Option<CatiaDesignClass>,
        design_object: Option<String>,
    },
}

impl CatiaDesignReferenceCell {
    fn from_parts(
        payload_offset: u64,
        entity_id: u32,
        is_null: bool,
        field: Option<String>,
        field_class: Option<CatiaDesignClass>,
        design_object: Option<String>,
    ) -> Self {
        match (is_null, field) {
            (true, _) => Self::Null {
                payload_offset,
                entity_id,
            },
            (false, None) => Self::Unresolved {
                payload_offset,
                entity_id,
            },
            (false, Some(field)) => Self::Resolved {
                payload_offset,
                entity_id,
                field,
                field_class,
                design_object,
            },
        }
    }

    #[cfg(test)]
    fn payload_offset(&self) -> u64 {
        match *self {
            Self::Null { payload_offset, .. }
            | Self::Unresolved { payload_offset, .. }
            | Self::Resolved { payload_offset, .. } => payload_offset,
        }
    }

    #[cfg(test)]
    fn entity_id(&self) -> u32 {
        match *self {
            Self::Null { entity_id, .. }
            | Self::Unresolved { entity_id, .. }
            | Self::Resolved { entity_id, .. } => entity_id,
        }
    }

    pub(crate) fn is_null(&self) -> bool {
        matches!(self, Self::Null { .. })
    }

    pub(crate) fn field(&self) -> Option<&str> {
        match self {
            Self::Resolved { field, .. } => Some(field.as_str()),
            Self::Null { .. } | Self::Unresolved { .. } => None,
        }
    }

    pub(crate) fn field_class(&self) -> Option<&CatiaDesignClass> {
        match self {
            Self::Resolved { field_class, .. } => field_class.as_ref(),
            Self::Null { .. } | Self::Unresolved { .. } => None,
        }
    }

    fn design_object(&self) -> Option<&str> {
        match self {
            Self::Resolved { design_object, .. } => design_object.as_deref(),
            Self::Null { .. } | Self::Unresolved { .. } => None,
        }
    }

    #[cfg(test)]
    fn with_payload_offset(self, payload_offset: u64) -> Self {
        match self {
            Self::Null { entity_id, .. } => Self::Null {
                payload_offset,
                entity_id,
            },
            Self::Unresolved { entity_id, .. } => Self::Unresolved {
                payload_offset,
                entity_id,
            },
            Self::Resolved {
                entity_id,
                field,
                field_class,
                design_object,
                ..
            } => Self::Resolved {
                payload_offset,
                entity_id,
                field,
                field_class,
                design_object,
            },
        }
    }

    #[cfg(test)]
    fn with_entity_id(self, entity_id: u32) -> Self {
        match self {
            Self::Null { payload_offset, .. } => Self::Null {
                payload_offset,
                entity_id,
            },
            Self::Unresolved { payload_offset, .. } => Self::Unresolved {
                payload_offset,
                entity_id,
            },
            Self::Resolved {
                payload_offset,
                field,
                field_class,
                design_object,
                ..
            } => Self::Resolved {
                payload_offset,
                entity_id,
                field,
                field_class,
                design_object,
            },
        }
    }
}

#[derive(Serialize, Deserialize)]
struct CatiaDesignReferenceCellWire {
    #[serde(default)]
    payload_offset: u64,
    entity_id: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_null: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_field"
    )]
    field: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_field_class"
    )]
    field_class: Option<CatiaDesignClass>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_design_object"
    )]
    design_object: Option<String>,
}

#[derive(Serialize)]
struct CatiaDesignReferenceCellWireRef<'a> {
    payload_offset: u64,
    entity_id: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    is_null: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    field: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    field_class: Option<&'a CatiaDesignClass>,
    #[serde(skip_serializing_if = "Option::is_none")]
    design_object: Option<&'a str>,
}

impl Serialize for CatiaDesignReferenceCell {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let (payload_offset, entity_id) = match self {
            Self::Null {
                payload_offset,
                entity_id,
            }
            | Self::Unresolved {
                payload_offset,
                entity_id,
            }
            | Self::Resolved {
                payload_offset,
                entity_id,
                ..
            } => (*payload_offset, *entity_id),
        };
        CatiaDesignReferenceCellWireRef {
            payload_offset,
            entity_id,
            is_null: self.is_null(),
            field: self.field(),
            field_class: self.field_class(),
            design_object: self.design_object(),
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
impl From<CatiaDesignReferenceCell> for CatiaDesignReferenceCellWire {
    fn from(value: CatiaDesignReferenceCell) -> Self {
        match value {
            CatiaDesignReferenceCell::Null {
                payload_offset,
                entity_id,
            } => Self {
                payload_offset,
                entity_id,
                is_null: true,
                field: None,
                field_class: None,
                design_object: None,
            },
            CatiaDesignReferenceCell::Unresolved {
                payload_offset,
                entity_id,
            } => Self {
                payload_offset,
                entity_id,
                is_null: false,
                field: None,
                field_class: None,
                design_object: None,
            },
            CatiaDesignReferenceCell::Resolved {
                payload_offset,
                entity_id,
                field,
                field_class,
                design_object,
            } => Self {
                payload_offset,
                entity_id,
                is_null: false,
                field: Some(field),
                field_class,
                design_object,
            },
        }
    }
}

impl From<CatiaDesignReferenceCellWire> for CatiaDesignReferenceCell {
    fn from(wire: CatiaDesignReferenceCellWire) -> Self {
        Self::from_parts(
            wire.payload_offset,
            wire.entity_id,
            wire.is_null,
            wire.field,
            wire.field_class,
            wire.design_object,
        )
    }
}

/// One source-ordered row in a parallel design-object reference table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaDesignReferenceRow {
    /// Cells in the order of the table's source fields.
    pub(crate) cells: Vec<CatiaDesignReferenceCell>,
    /// Design object containing distinct selected fields whose classes equal every column class.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_matching_design_object"
    )]
    pub(crate) matching_design_object: Option<String>,
}

/// One source field and list framing forming a parallel-reference table column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaDesignReferenceColumn {
    /// Source field record containing the reference list.
    field: String,
    /// Exact source field class when its schema ordinal resolves.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_field_class"
    )]
    pub(crate) field_class: Option<CatiaDesignClass>,
    /// Byte offset of the list tag within the source field's payload.
    #[serde(default)]
    list_payload_offset: u64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredCatiaDesignReferenceColumn {
    Current(CatiaDesignReferenceColumn),
    LegacyField(String),
}

fn deserialize_design_reference_columns<'de, D>(
    deserializer: D,
) -> Result<Vec<CatiaDesignReferenceColumn>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Vec::<StoredCatiaDesignReferenceColumn>::deserialize(deserializer).map(|columns| {
        columns
            .into_iter()
            .map(|column| match column {
                StoredCatiaDesignReferenceColumn::Current(column) => column,
                StoredCatiaDesignReferenceColumn::LegacyField(field) => {
                    CatiaDesignReferenceColumn {
                        field,
                        field_class: None,
                        list_payload_offset: 0,
                    }
                }
            })
            .collect()
    })
}

/// Equal-cardinality reference lists aligned by list-item ordinal.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "CatiaDesignParallelReferenceTableWire")]
pub(crate) struct CatiaDesignParallelReferenceTable {
    columns: Vec<CatiaDesignReferenceColumn>,
    rows: Vec<CatiaDesignReferenceRow>,
}

#[derive(Serialize, Deserialize)]
struct CatiaDesignParallelReferenceTableWire {
    #[serde(deserialize_with = "deserialize_design_reference_columns")]
    columns: Vec<CatiaDesignReferenceColumn>,
    rows: Vec<CatiaDesignReferenceRow>,
}

#[derive(Serialize)]
struct CatiaDesignParallelReferenceTableWireRef<'a> {
    columns: &'a [CatiaDesignReferenceColumn],
    rows: &'a [CatiaDesignReferenceRow],
}

impl Serialize for CatiaDesignParallelReferenceTable {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        CatiaDesignParallelReferenceTableWireRef {
            columns: &self.columns,
            rows: &self.rows,
        }
        .serialize(serializer)
    }
}

impl CatiaDesignParallelReferenceTable {
    fn new(
        columns: Vec<CatiaDesignReferenceColumn>,
        rows: Vec<CatiaDesignReferenceRow>,
    ) -> Option<Self> {
        rows.iter()
            .all(|row| row.cells.len() == columns.len())
            .then_some(Self { columns, rows })
    }

    pub(crate) fn columns(&self) -> &[CatiaDesignReferenceColumn] {
        &self.columns
    }

    pub(crate) fn rows(&self) -> &[CatiaDesignReferenceRow] {
        &self.rows
    }
}

#[cfg(test)]
impl From<CatiaDesignParallelReferenceTable> for CatiaDesignParallelReferenceTableWire {
    fn from(value: CatiaDesignParallelReferenceTable) -> Self {
        Self {
            columns: value.columns,
            rows: value.rows,
        }
    }
}

impl TryFrom<CatiaDesignParallelReferenceTableWire> for CatiaDesignParallelReferenceTable {
    type Error = String;

    fn try_from(wire: CatiaDesignParallelReferenceTableWire) -> Result<Self, Self::Error> {
        Self::new(wire.columns, wire.rows)
            .ok_or_else(|| "parallel reference row width disagrees with column count".to_owned())
    }
}

/// One serialized design object formed by a shared `7C09` owner identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaDesignObject {
    /// Globally unique design-object identity.
    pub(crate) id: String,
    /// Containing [`CatiaObjectGraph`] identity.
    pub(crate) parent: String,
    /// Zero-based order of this owner group by its first field in the graph.
    pub(crate) ordinal: u64,
    /// Byte offset of the first field carrying this owner identity.
    pub(crate) first_field_byte_offset: u64,
    /// Owner entity identity stored by every field record.
    pub(crate) owner_entity_id: u32,
    /// Record selected by `owner_entity_id` when it lies inside the graph.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owner_record"
    )]
    pub(crate) owner_record: Option<String>,
    /// Design object whose field set contains `owner_record`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owner_design_object"
    )]
    pub(crate) owner_design_object: Option<String>,
    /// Exact class of a separator-form owner declaration.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owner_class"
    )]
    pub(crate) owner_class: Option<CatiaDesignClass>,
    /// Class-specific storage selector of a separator-form owner declaration.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owner_storage_ref"
    )]
    pub(crate) owner_storage_ref: Option<u32>,
    /// Field records carrying this owner identity, in serialized order.
    pub(crate) fields: Vec<String>,
    /// Distinct exact field classes, in first field order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) field_classes: Vec<CatiaDesignClass>,
    /// Exact inter-object reference occurrences in field and payload order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) relations: Vec<CatiaDesignObjectRelation>,
    /// Complete row-aligned table formed by parallel all-reference list fields.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_parallel_reference_table"
    )]
    pub(crate) parallel_reference_table: Option<CatiaDesignParallelReferenceTable>,
}

fn design_objects(
    ctx: &DecodeContext<'_>,
    graphs: &[CatiaObjectGraph],
) -> Result<Vec<CatiaDesignObject>, CodecError> {
    let mut objects = Vec::new();
    for graph in graphs {
        let record_indices = graph
            .records
            .iter()
            .enumerate()
            .filter_map(|(index, record)| Some((record.entity_id()?, index)))
            .collect::<std::collections::HashMap<_, _>>();
        let mut fields = Vec::<(u32, Vec<&CatiaObjectRecord>)>::new();
        let mut owner_indices = HashMap::<u32, usize>::new();
        for record in &graph.records {
            if let Some(owner) = record.owner_entity_id() {
                let index = if let Some(index) = owner_indices.get(&owner) {
                    *index
                } else {
                    let index = fields.len();
                    fields.push((owner, Vec::new()));
                    owner_indices.insert(owner, index);
                    index
                };
                fields[index].1.push(record);
            }
        }
        for (ordinal, (owner_entity_id, records)) in fields.into_iter().enumerate() {
            let Some(first_record) = records.first() else {
                continue;
            };
            let owner_record = record_indices
                .get(&owner_entity_id)
                .and_then(|index| graph.records.get(*index));
            let id = design_object_id(graph.byte_offset, owner_entity_id);
            let owner_design_object = owner_record
                .and_then(CatiaObjectRecord::owner_entity_id)
                .filter(|owner| *owner != owner_entity_id && owner_indices.contains_key(owner))
                .map(|owner| design_object_id(graph.byte_offset, owner));
            let owner_class = match owner_record.filter(|record| record_has_separator_roles(record))
            {
                Some(record) => design_class(ctx, record)?,
                None => None,
            };
            let mut field_ids = Vec::new();
            let mut field_classes = Vec::new();
            let mut distinct_field_classes = HashSet::new();
            let mut relations = Vec::new();
            for record in &records {
                field_ids.push(record.id.clone());
                if let Some(class) = design_class(ctx, record)? {
                    if distinct_field_classes.insert(class.clone()) {
                        field_classes.push(class);
                    }
                }
                if let (Some(target_field), Some(storage_ref)) =
                    (record.storage_record(), record.storage_ref())
                {
                    if let Some(target_record) = record_indices
                        .get(&storage_ref)
                        .and_then(|index| graph.records.get(*index))
                    {
                        let relation = CatiaDesignObjectRelation {
                            source_field: record.id.clone(),
                            source_class: design_class(ctx, record)?,
                            source: CatiaDesignObjectRelationSource::Storage,
                            target_entity_id: storage_ref,
                            target_field: target_field.to_owned(),
                            target_class: design_class(ctx, target_record)?,
                            target_design_object: record
                                .storage_design_object()
                                .map(std::borrow::ToOwned::to_owned),
                        };
                        relations.push(relation);
                    }
                }
                for reference in &record.references {
                    let Some(target_field) = reference.target() else {
                        continue;
                    };
                    let Some(target_record) = record_indices
                        .get(&reference.entity_id())
                        .and_then(|index| graph.records.get(*index))
                    else {
                        continue;
                    };
                    let relation = CatiaDesignObjectRelation {
                        source_field: record.id.clone(),
                        source_class: design_class(ctx, record)?,
                        source: CatiaDesignObjectRelationSource::Payload {
                            payload_offset: reference.payload_offset(),
                            container: reference.source().clone(),
                        },
                        target_entity_id: reference.entity_id(),
                        target_field: target_field.to_owned(),
                        target_class: design_class(ctx, target_record)?,
                        target_design_object: reference
                            .design_object()
                            .map(std::borrow::ToOwned::to_owned),
                    };
                    relations.push(relation);
                }
            }
            let parallel_reference_table =
                design_parallel_reference_table(ctx, &records, graph, &record_indices)?;
            let object = CatiaDesignObject {
                id,
                parent: graph.id.clone(),
                ordinal: u64_from_index(ordinal),
                first_field_byte_offset: first_record.byte_offset,
                owner_entity_id,
                owner_record: owner_record.map(|record| record.id.clone()),
                owner_design_object,
                owner_class,
                owner_storage_ref: owner_record
                    .filter(|record| record_has_separator_roles(record))
                    .and_then(CatiaObjectRecord::storage_ref),
                fields: field_ids,
                field_classes,
                relations,
                parallel_reference_table,
            };
            objects.push(object);
        }
    }
    Ok(objects)
}

fn design_parallel_reference_table(
    ctx: &DecodeContext<'_>,
    records: &[&CatiaObjectRecord],
    graph: &CatiaObjectGraph,
    record_indices: &HashMap<u32, usize>,
) -> Result<Option<CatiaDesignParallelReferenceTable>, CodecError> {
    if records.len() < 2 {
        return Ok(None);
    }
    let mut columns = Vec::new();
    for record in records {
        let [PayloadField::List {
            declared_count,
            items,
            offset: list_offset,
            ..
        }, middle @ .., PayloadField::Terminator] = record.payload.fields.as_slice()
        else {
            return Ok(None);
        };
        if items.len() < 2
            || object_graph::complete_list_members(*declared_count, items).is_none()
            || !middle
                .iter()
                .all(|field| matches!(field, PayloadField::Atom { .. }))
            || !items
                .iter()
                .all(|item| matches!(item, ListItem::Reference { .. }))
        {
            return Ok(None);
        }
        let column = (
            CatiaDesignReferenceColumn {
                field: record.id.clone(),
                field_class: design_class(ctx, record)?,
                list_payload_offset: u64_from_index(*list_offset),
            },
            items.as_slice(),
        );
        columns.push(column);
    }
    let Some((_, first_items)) = columns.first() else {
        return Ok(None);
    };
    let row_count = first_items.len();
    if columns
        .iter()
        .any(|(_, references)| references.len() != row_count)
    {
        return Ok(None);
    }
    let mut rows = Vec::new();
    for row in 0..row_count {
        let mut cells = Vec::new();
        for (_, references) in &columns {
            let ListItem::Reference {
                value: target_entity_id,
                offset: payload_offset,
            } = &references[row]
            else {
                return Ok(None);
            };
            let target = record_indices
                .get(target_entity_id)
                .and_then(|index| graph.records.get(*index));
            let target_class = match target {
                Some(record) => design_class(ctx, record)?,
                None => None,
            };
            let cell = CatiaDesignReferenceCell::from_parts(
                u64_from_index(*payload_offset),
                *target_entity_id,
                *target_entity_id == NULL_ENTITY_ID,
                target.map(|record| record.id.clone()),
                target_class,
                target
                    .and_then(|record| record.design_object.as_deref())
                    .map(std::borrow::ToOwned::to_owned),
            );
            cells.push(cell);
        }
        let matching_design_object = cells
            .first()
            .and_then(|cell| cell.design_object())
            .filter(|member| {
                columns.iter().zip(&cells).all(|((column, _), cell)| {
                    column.field_class.is_some()
                        && cell.field().is_some()
                        && cell.field_class() == column.field_class.as_ref()
                        && cell.design_object() == Some(*member)
                }) && {
                    let mut fields = HashSet::new();
                    cells.iter().all(|cell| fields.insert(cell.field()))
                }
            })
            .map(std::borrow::ToOwned::to_owned);
        let reference_row = CatiaDesignReferenceRow {
            cells,
            matching_design_object,
        };
        rows.push(reference_row);
    }
    let columns = columns
        .into_iter()
        .map(|(column, _)| column)
        .collect::<Vec<_>>();
    Ok(CatiaDesignParallelReferenceTable::new(columns, rows))
}

const CLASS_TEXT_OPERATION: &str = "retain CATIA schema class text";

/// Charge one retained copy of a schema class's entry identity and name. A
/// catalog entry is shared by every record, reference and selector that names
/// its ordinal, so each copy is charged before it is made.
fn charge_class_text(ctx: &DecodeContext<'_>, entry: &str, name: &str) -> Result<(), CodecError> {
    ctx.retain_bytes(
        u64_from_index(entry.len() + name.len()),
        CLASS_TEXT_OPERATION,
    )
}

/// Copy a class name that an entity reference keeps, charging the copy like
/// [`charge_class_text`] does. Many references can name one class.
fn retained_class_name(
    ctx: &DecodeContext<'_>,
    name: Option<&str>,
) -> Result<Option<String>, CodecError> {
    let Some(name) = name else {
        return Ok(None);
    };
    ctx.retain_bytes(u64_from_index(name.len()), CLASS_TEXT_OPERATION)?;
    Ok(Some(name.to_owned()))
}

fn design_class(
    ctx: &DecodeContext<'_>,
    record: &CatiaObjectRecord,
) -> Result<Option<CatiaDesignClass>, CodecError> {
    let (Some(entry), Some(name)) = (record.class_entry(), record.class_name()) else {
        return Ok(None);
    };
    charge_class_text(ctx, entry, name)?;
    Ok(Some(CatiaDesignClass {
        entry: entry.to_owned(),
        name: name.to_owned(),
    }))
}

fn record_has_separator_roles(record: &CatiaObjectRecord) -> bool {
    matches!(record.head.get(1), Some(HeadToken::Separator))
}

pub(crate) fn design_object_id(graph_offset: u64, owner_entity_id: u32) -> String {
    format!("catia:outer:design-object#{graph_offset:010}-{owner_entity_id:010}")
}

fn payload_references(
    payload: &ObjectPayload,
) -> impl Iterator<Item = (u32, usize, CatiaObjectRecordReferenceSource)> + '_ {
    payload.fields.iter().flat_map(|field| {
        let single = match field {
            PayloadField::Reference { value, offset } if *value != NULL_ENTITY_ID => {
                Some((*value, *offset, CatiaObjectRecordReferenceSource::Field))
            }
            _ => None,
        };
        let list = match field {
            PayloadField::List {
                declared_count,
                items,
                offset,
                ..
            } => object_graph::complete_list_members(*declared_count, items)
                .map(|members| (members, *offset)),
            _ => None,
        };
        single
            .into_iter()
            .chain(list.into_iter().flat_map(|(members, list_offset)| {
                members
                    .enumerate()
                    .filter_map(move |(item_ordinal, (value, offset))| {
                        Some((
                            value?,
                            offset,
                            CatiaObjectRecordReferenceSource::ListItem {
                                list_payload_offset: u64_from_index(list_offset),
                                item_ordinal: u64_from_index(item_ordinal),
                            },
                        ))
                    })
            }))
    })
}

fn resolved_payload_references(
    payload: &ObjectPayload,
    records: &[CatiaObjectRecord],
    record_indices: &HashMap<u32, usize>,
) -> Vec<CatiaObjectRecordReference> {
    let mut references = Vec::new();
    for (entity_id, payload_offset, source) in payload_references(payload) {
        let target = record_indices
            .get(&entity_id)
            .and_then(|index| records.get(*index));
        let record = CatiaObjectRecordReference::from_parts(
            entity_id,
            u64_from_index(payload_offset),
            source,
            entity_id == NULL_ENTITY_ID,
            target.map(|record| record.id.clone()),
            target
                .and_then(|record| record.design_object.as_deref())
                .map(std::borrow::ToOwned::to_owned),
        );
        references.push(record);
    }
    references
}

/// The entity identity that names no entity.
const NULL_ENTITY_ID: u32 = 0;

fn resolved_storage_link(
    storage_ref: Option<u32>,
    records: &[CatiaObjectRecord],
    record_indices: &HashMap<u32, usize>,
) -> (Option<String>, Option<String>) {
    let Some(index) = storage_ref.and_then(|identity| record_indices.get(&identity).copied())
    else {
        return (None, None);
    };
    let target = records.get(index);
    (
        target.map(|record| record.id.clone()),
        target
            .and_then(|record| record.design_object.as_deref())
            .map(std::borrow::ToOwned::to_owned),
    )
}

fn definition_schema_selections(
    ctx: &DecodeContext<'_>,
    selectors: &[entity_table::DefinitionSchemaSelector],
    catalog: Option<&CatiaCatalog>,
) -> Result<Vec<CatiaDefinitionSchemaSelection>, CodecError> {
    let mut selections = Vec::new();
    for selector in selectors {
        let catalog_entry =
            ordinal_entry(selector.value).and_then(|entry| catalog?.entries.get(entry));
        if let Some(entry) = catalog_entry {
            charge_class_text(ctx, &entry.id, &entry.value)?;
        }
        let selection = CatiaDefinitionSchemaSelection {
            offset: u64_from_index(selector.offset),
            ordinal: selector.value,
            entry: catalog_entry.map(|entry| entry.id.clone()),
            name: catalog_entry.map(|entry| entry.value.clone()),
        };
        selections.push(selection);
    }
    Ok(selections)
}

fn entity_value_schema_selections(
    ctx: &DecodeContext<'_>,
    fields: &[value_block::ValueField],
    catalog: Option<&CatiaCatalog>,
    packets: &[entity_table::EntityValuePacket],
) -> Result<Vec<CatiaEntityValueSchemaSelection>, CodecError> {
    let Some(catalog) = catalog else {
        return Ok(Vec::new());
    };
    let selector_indices = fields
        .iter()
        .enumerate()
        .filter_map(|(index, field)| {
            let value_block::ValueField::SchemaSelector { ordinal, .. } = field else {
                return None;
            };
            ordinal_entry(*ordinal)
                .filter(|entry| *entry < catalog.entries.len())
                .map(|_| index)
        })
        .collect::<Vec<_>>();
    let mut packets_by_start = packets
        .iter()
        .enumerate()
        .filter_map(|(packet, value)| value.byte_range().map(|range| (range, packet)))
        .collect::<Vec<_>>();
    packets_by_start.sort_unstable_by_key(|(range, packet)| (range.start, *packet));
    let mut selections = Vec::new();
    for (rank, index) in selector_indices.iter().enumerate() {
        let value_block::ValueField::SchemaSelector { ordinal, offset } = &fields[*index] else {
            continue;
        };
        let Some(catalog_entry) =
            ordinal_entry(*ordinal).and_then(|entry| catalog.entries.get(entry))
        else {
            continue;
        };
        let value_end = selector_indices
            .get(rank + 1)
            .copied()
            .unwrap_or(fields.len());
        let value_start_offset = fields.get(index + 1).map(value_field_offset);
        let value_end_offset = fields.get(value_end).map(value_field_offset);
        let mut selected = Vec::new();
        if let Some(start) = value_start_offset {
            let first = packets_by_start.partition_point(|(range, _)| range.start < start);
            // A packet range never ends before it starts, so a packet that
            // starts past the value end cannot end inside it.
            selected.extend(
                packets_by_start[first..]
                    .iter()
                    .take_while(|(range, _)| value_end_offset.is_none_or(|end| range.start <= end))
                    .filter(|(range, _)| value_end_offset.is_none_or(|end| range.end <= end))
                    .map(|(_, packet)| *packet),
            );
            selected.sort_unstable();
        }
        let selected_packets = selected
            .into_iter()
            .map(|packet| packets[packet].clone())
            .collect();
        charge_class_text(ctx, &catalog_entry.id, &catalog_entry.value)?;
        let selection = CatiaEntityValueSchemaSelection {
            offset: u64_from_index(*offset),
            ordinal: *ordinal,
            entry: catalog_entry.id.clone(),
            name: catalog_entry.value.clone(),
            encoded_value: fields[index + 1..value_end].to_vec(),
            packets: selected_packets,
        };
        selections.push(selection);
    }
    Ok(selections)
}

/// Classes of the entities that hold the text of a relation: a formula, a rule
/// or a law, and a check.
const EXPRESSION_CLASSES: [&str; 3] = ["Formula", "Program", "Check"];

fn relation_expression(
    ctx: &DecodeContext<'_>,
    entity: &CatiaEntityRecord,
    catalog: Option<&CatiaCatalog>,
) -> Result<Option<CatiaRelationExpression>, CodecError> {
    let Some(catalog) = catalog.filter(|_| {
        entity
            .compact_class
            .as_ref()
            .is_some_and(|class| EXPRESSION_CLASSES.contains(&class.name.as_str()))
    }) else {
        return Ok(None);
    };
    let properties = properties::Properties::read(entity, catalog);
    let (Some(expression), Some(type_signature)) =
        (properties.text("body"), properties.text("param"))
    else {
        return Ok(None);
    };
    let retained = |text: properties::Text<'_>| {
        charge_class_text(ctx, &text.entry.id, &text.entry.value)?;
        Ok::<_, CodecError>(CatiaPropertyText {
            offset: u64_from_index(text.offset),
            entry: text.entry.id.clone(),
            value: text.entry.value.clone(),
        })
    };
    Ok(Some(CatiaRelationExpression {
        expression: retained(expression)?,
        type_signature: retained(type_signature)?,
    }))
}

fn relation_type_signature(source: &str) -> Option<CatiaRelationTypeSignature> {
    let source = source.strip_suffix('\n').unwrap_or(source);
    let (clauses, result_type) = source.rsplit_once(") : ")?;
    let clauses = clauses.strip_prefix('(')?;
    if result_type.is_empty() || result_type.trim() != result_type {
        return None;
    }
    let mut signature = CatiaRelationTypeSignature {
        inputs: Vec::new(),
        outputs: Vec::new(),
        result_type: result_type.to_string(),
    };
    let mut parameters = HashSet::new();
    for clause in clauses.split(',').filter(|_| !clauses.is_empty()) {
        let (parameter, role) = clause.split_once(':')?;
        let (parameter, role) = (parameter.trim(), role.trim());
        let (stated, value_type) = match role.strip_prefix("#In") {
            Some(value_type) => (&mut signature.inputs, value_type),
            None => (&mut signature.outputs, role.strip_prefix("#Out")?),
        };
        let value_type = value_type.trim();
        if !relation_parameter_symbol(parameter)
            || value_type.is_empty()
            || !parameters.insert(parameter)
        {
            return None;
        }
        stated.push(CatiaRelationTypeInput {
            parameter: parameter.to_string(),
            input_type: value_type.to_string(),
        });
    }
    Some(signature)
}

fn relation_parameter_symbol(parameter: &str) -> bool {
    parameter
        .strip_prefix('#')
        .and_then(|parameter| parameter.strip_suffix('_'))
        .is_some_and(is_decimal_digits)
}

fn entity_suffix_framing(suffix: &[u8]) -> Option<CatiaEntitySuffixFraming> {
    let framing = match suffix {
        [0x80, _, _, _, _, state] => {
            let state = match state {
                0x00 => CatiaEntitySuffixEscapedWordState::State00,
                0x01 => CatiaEntitySuffixEscapedWordState::State01,
                0x03 => CatiaEntitySuffixEscapedWordState::State03,
                0x04 => CatiaEntitySuffixEscapedWordState::State04,
                0x09 => CatiaEntitySuffixEscapedWordState::State09,
                _ => return None,
            };
            CatiaEntitySuffixFraming::EscapedWord(CatiaEntitySuffixEscapedWord {
                word: View::u32_le_at(suffix, 1)?,
                state,
            })
        }
        [0x81, 0x49] => CatiaEntitySuffixFraming::Token8149,
        [0xfe, 0xf6, payload @ ..] if payload.len() == 16 => CatiaEntitySuffixFraming::FixedFeF6 {
            payload: payload.to_vec().into(),
        },
        [lead @ 0xd1..=0xe4, low, 0x01] => CatiaEntitySuffixFraming::PagedAtomState01 {
            value: u32::from(*lead - 0xd1) * 256 + u32::from(*low) + 1,
        },
        _ => return None,
    };
    Some(framing)
}

/// The class of an object that applies a relation expression to parameters.
const RELATION_CLASS: &str = "RelationExpFct";

/// The formula relation of an object of the relation class: the expression
/// entity, the parameters it reads in signature order, and the parameter it
/// drives.
fn formula_relation(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    entity: &CatiaEntityRecord,
    object: &CatiaObjectRecord,
    catalog: Option<&CatiaCatalog>,
    references: &CatiaEntityReferenceIndex<'_>,
    dependencies: &mut RelationDependencies<'_>,
) -> Result<Option<CatiaFormulaRelation>, CodecError> {
    if entity
        .compact_class
        .as_ref()
        .is_none_or(|class| class.name != RELATION_CLASS)
    {
        return Ok(None);
    }
    let Some(fields) =
        catalog.and_then(|catalog| feature_tree::relation_fields(bytes, object, catalog))
    else {
        return Ok(None);
    };
    let reference = |(offset, entity_id): (usize, u32)| {
        Ok::<_, CodecError>(CatiaPayloadEntityReference {
            payload_offset: u64_from_index(offset),
            reference: references.reference(ctx, &object.parent, entity_id)?,
        })
    };
    let expression_entity = reference(fields.expression)?;
    let output_entity = reference(fields.output)?;
    let inputs = fields
        .inputs
        .into_iter()
        .map(reference)
        .collect::<Result<Vec<_>, _>>()?;
    let active = fields.active.map(reference).transpose()?;
    let parameter_dependencies = match expression_entity.reference.entity() {
        Some(expression) => dependencies.of(ctx, expression, &inputs)?,
        None => Vec::new(),
    };
    Ok(Some(CatiaFormulaRelation {
        expression_entity,
        output_entity,
        inputs,
        active,
        parameter_dependencies,
    }))
}

type CatiaRelationExpressionIndex = HashMap<String, String>;
type CatiaEntityByGraphIdentityIndex = HashMap<(String, u32), String>;
type CatiaEntityClassByGraphIdentityIndex = HashMap<(String, u32), String>;

struct CatiaEntityReferenceIndex<'a> {
    entities: &'a CatiaEntityByGraphIdentityIndex,
    classes: &'a CatiaEntityClassByGraphIdentityIndex,
}

impl CatiaEntityReferenceIndex<'_> {
    /// The same-graph reference that `entity_id` makes in `graph_id`.
    fn reference(
        &self,
        ctx: &DecodeContext<'_>,
        graph_id: &str,
        entity_id: u32,
    ) -> Result<CatiaEntityReference, CodecError> {
        if entity_id == NULL_ENTITY_ID {
            return Ok(CatiaEntityReference::Null { entity_id });
        }
        let key = (graph_id.to_owned(), entity_id);
        let Some(entity) = self.entities.get(&key) else {
            return Ok(CatiaEntityReference::Unresolved { entity_id });
        };
        Ok(CatiaEntityReference::Resolved {
            entity_id,
            entity: entity.to_owned(),
            class_name: retained_class_name(ctx, self.classes.get(&key).map(String::as_str))?,
        })
    }
}

fn entity_class_index<'a>(
    records: impl IntoIterator<Item = &'a CatiaObjectRecord>,
) -> CatiaEntityClassByGraphIdentityIndex {
    let mut classes = HashMap::new();
    for record in records {
        let (Some(entity_id), Some(class_name)) = (record.entity_id(), record.class_name()) else {
            continue;
        };
        let graph = record.parent.clone();
        let class_name = class_name.to_owned();
        classes.insert((graph, entity_id), class_name);
    }
    classes
}

/// The source text of each relation expression by entity record, and the
/// entity record of each graph identity.
fn semantic_entity_indices(
    entities: &[CatiaEntityRecord],
) -> (
    CatiaRelationExpressionIndex,
    CatiaEntityByGraphIdentityIndex,
) {
    let relation_expressions = entities
        .iter()
        .filter_map(|entity| {
            let expression = entity.relation_expression.as_ref()?;
            Some((entity.id.clone(), expression.expression.value.clone()))
        })
        .collect();
    let entities_by_graph_identity = entities
        .iter()
        .map(|entity| {
            (
                (entity.object_graph.clone(), entity.entity_id),
                entity.id.clone(),
            )
        })
        .collect();
    (relation_expressions, entities_by_graph_identity)
}

/// Dependency text all relations may keep, per input byte. Many relations can
/// share one expression and one symbol can bind many same-named parameters, so
/// the copies grow with the product of those counts.
// resource-cap: MAX_RELATION_DEPENDENCY_BYTES_PER_INPUT_BYTE = 4
pub(crate) const MAX_RELATION_DEPENDENCY_BYTES_PER_INPUT_BYTE: usize = 4;

/// Parameter dependencies of relation expressions.
///
/// Each expression is scanned for symbols once. Every relation copies the
/// dependencies into its own record, so each copy charges its text as
/// retained bytes before it is built. A copy past the remaining allowance is
/// not made.
struct RelationDependencies<'a> {
    expressions: &'a CatiaRelationExpressionIndex,
    symbols: HashMap<&'a str, Vec<(u64, String)>>,
    remaining_bytes: usize,
    bounded_relations: usize,
}

impl<'a> RelationDependencies<'a> {
    fn new(expressions: &'a CatiaRelationExpressionIndex, allowance_bytes: usize) -> Self {
        Self {
            expressions,
            symbols: HashMap::new(),
            remaining_bytes: allowance_bytes,
            bounded_relations: 0,
        }
    }

    /// The symbol occurrences of the expression entity `expression` and the
    /// input each one names. The list is empty past the allowance.
    fn of(
        &mut self,
        ctx: &DecodeContext<'_>,
        expression: &str,
        inputs: &[CatiaPayloadEntityReference],
    ) -> Result<Vec<CatiaRelationParameterDependency>, CodecError> {
        let Some((expression, source)) = self.expressions.get_key_value(expression) else {
            return Ok(Vec::new());
        };
        let symbols = self
            .symbols
            .entry(expression.as_str())
            .or_insert_with(|| relation_symbols(source));
        let bound = |symbol: &str| {
            relation_symbol_input(symbol)
                .and_then(|index| inputs.get(index))
                .map(|input| &input.reference)
                .filter(|reference| !reference.is_null())
        };
        let mut retained = Some(0usize);
        for (_, symbol) in symbols.iter() {
            retained = retained.and_then(|total| total.checked_add(symbol.len()));
            if let Some(input) = bound(symbol) {
                retained = retained
                    .zip(input.text_len())
                    .and_then(|(total, text)| total.checked_add(text));
            }
        }
        let Some((retained, remaining)) = retained
            .and_then(|retained| Some((retained, self.remaining_bytes.checked_sub(retained)?)))
        else {
            self.bounded_relations += 1;
            return Ok(Vec::new());
        };
        self.remaining_bytes = remaining;
        ctx.retain_bytes(
            u64_from_index(retained),
            "retain CATIA relation parameter dependencies",
        )?;
        Ok(symbols
            .iter()
            .map(|(source_offset, symbol)| CatiaRelationParameterDependency {
                source_offset: *source_offset,
                symbol: symbol.clone(),
                candidates: bound(symbol).cloned().into_iter().collect(),
            })
            .collect())
    }
}

/// Zero-based input that the expression symbol `#<ordinal>_` names.
pub(crate) fn relation_symbol_input(symbol: &str) -> Option<usize> {
    let ordinal = symbol.strip_prefix('#')?.strip_suffix('_')?;
    ordinal.parse::<usize>().ok()?.checked_sub(1)
}

/// The length of the comment `/* ... */` that opens `source`. A comment
/// without its end holds the rest of the text.
pub(crate) fn comment_length(source: &str) -> Option<usize> {
    let body = source.strip_prefix("/*")?;
    Some(body.find("*/").map_or(source.len(), |end| end + 4))
}

/// The symbols `#<digits>_` of an expression outside its string literals and
/// its comments, each with its byte offset.
pub(crate) fn relation_symbols(source: &str) -> Vec<(u64, String)> {
    let bytes = source.as_bytes();
    let mut symbols = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'"' {
            at += 1;
            while bytes.get(at).is_some_and(|byte| *byte != b'"') {
                at += 1;
            }
            at += usize::from(at < bytes.len());
            continue;
        }
        if let Some(length) = source.get(at..).and_then(comment_length) {
            at += length;
            continue;
        }
        if bytes[at] != b'#' {
            at += 1;
            continue;
        }
        let start = at;
        at += 1;
        let digits_start = at;
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        if at == digits_start || bytes.get(at) != Some(&b'_') {
            at = start + 1;
            continue;
        }
        at += 1;
        symbols.push((u64_from_index(start), source[start..at].to_owned()));
    }
    symbols
}

fn value_field_offset(field: &value_block::ValueField) -> usize {
    match field {
        value_block::ValueField::SchemaSelector { offset, .. }
        | value_block::ValueField::Binary64 { offset, .. }
        | value_block::ValueField::Marker { offset, .. }
        | value_block::ValueField::Opcode { offset, .. }
        | value_block::ValueField::Separator { offset }
        | value_block::ValueField::Inline { offset, .. }
        | value_block::ValueField::ByteString { offset, .. }
        | value_block::ValueField::Atom { offset, .. }
        | value_block::ValueField::Terminator { offset }
        | value_block::ValueField::Literal { offset, .. } => *offset,
    }
}

/// One stored entity identity in a pre-`7C05` design stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaLegacyEntityIdentity {
    /// Offset of the `EA` identity delimiter.
    pub(crate) byte_offset: u64,
    /// Little-endian identity following the delimiter.
    pub(crate) entity_id: u32,
    /// Stored record lead following the identity.
    pub(crate) lead: legacy_entity::CatiaLegacyIdentityLead,
}

/// One complete compact legacy schema program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaLegacySchemaProgram {
    /// Offset of the first program byte after the fixed prefix.
    pub(crate) byte_offset: u64,
    /// Offset of the production following the program.
    #[serde(alias = "footer_byte_offset")]
    pub(crate) boundary_byte_offset: u64,
    /// Production that closes the program.
    #[serde(default)]
    pub(crate) boundary: CatiaLegacySchemaProgramBoundary,
    /// Exact program bytes, including the terminal `FE`.
    pub(crate) data: NativeBytes<Vec<u8>>,
    /// Complete inclusive-length identifier packets in source order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) identifiers: Vec<CatiaLegacySchemaIdentifier>,
}

/// Production that closes a compact legacy schema program.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CatiaLegacySchemaProgramBoundary {
    /// Fixed vendor footer preceded by the terminal `FE`.
    #[default]
    VendorFooter,
    /// Validated outer stream directory preceded by the terminal `FE`.
    StreamDirectory,
}

/// One complete inclusive-length identifier packet in a compact schema program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaLegacySchemaIdentifier {
    /// Offset of the inclusive-length byte.
    pub(crate) byte_offset: u64,
    /// Stored identifier.
    pub(crate) value: String,
}

/// One value of a legacy field or type descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CatiaLegacyValue {
    /// A real.
    Real {
        /// Exact IEEE-754 bits.
        bits: u64,
    },
    /// A signed integer, or the number of an enumeration value.
    Integer {
        /// Stored value.
        value: i32,
    },
    /// UTF-8 text.
    Text {
        /// Stored text.
        value: String,
    },
    /// A text that the string table does not state.
    Entry {
        /// The selected table entry.
        ordinal: u32,
    },
}

/// One schema field of a legacy record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaLegacyField {
    /// Offset of the role name.
    pub(crate) byte_offset: u64,
    /// Offset of the first item of the value.
    pub(crate) value_byte_offset: u64,
    /// Stored containing identity.
    pub(crate) entity_id: u32,
    /// The role name, unless the string table does not state it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_role"
    )]
    pub(crate) role: Option<String>,
    /// The table entry that a role stored as a reference selects.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_role_entry"
    )]
    pub(crate) role_entry: Option<u32>,
    /// Stored selector.
    pub(crate) selector: u32,
    /// Opener lead, `E8` or `E9`.
    pub(crate) lead: u8,
    /// Stored flags.
    pub(crate) flags: u8,
    /// Stored value kind.
    pub(crate) kind: u8,
    /// The one real, integer, or text of a field that stores no list.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_value"
    )]
    pub(crate) value: Option<CatiaLegacyValue>,
    /// Exact bytes from the opener to the next field, descriptor, or record
    /// head.
    pub(crate) payload: NativeBytes<Vec<u8>>,
}

/// One typed parameter role in a legacy relation signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaLegacyRelationParameter {
    /// Expression-local parameter.
    pub(crate) parameter: String,
    /// Source value type.
    pub(crate) value_type: String,
}

/// One complete legacy expression and type-signature pair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaLegacyRelation {
    /// Stored owner identity.
    entity_id: u32,
    /// Offset of the `body` field.
    pub(crate) expression_offset: u64,
    /// Exact expression or rule program.
    pub(crate) expression: String,
    /// Offset of the `param` field.
    signature_offset: u64,
    /// Exact stored type signature.
    type_signature: String,
    /// Ordered input parameters.
    pub(crate) inputs: Vec<CatiaLegacyRelationParameter>,
    /// Output parameter for a `VoidType` relation.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_output"
    )]
    pub(crate) output: Option<CatiaLegacyRelationParameter>,
    /// Source result type.
    pub(crate) result_type: String,
}

/// One typed value of a legacy record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaLegacyTypedValue {
    /// Stable native identity derived from the containing run and descriptor offset.
    pub(crate) id: String,
    /// Offset of the type descriptor.
    pub(crate) byte_offset: u64,
    /// Stored containing identity.
    pub(crate) entity_id: u32,
    /// Stored type byte.
    pub(crate) kind: u8,
    /// Stored type name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_type_name"
    )]
    pub(crate) type_name: Option<String>,
    /// The `name` text of a record that stores no other typed value.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub(crate) name: Option<String>,
    /// Stored value. A string can store none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_value"
    )]
    pub(crate) value: Option<CatiaLegacyValue>,
}

/// A monotonically identified pre-`7C05` run and its terminating catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaLegacyEntityRun {
    /// Stable native identity.
    pub(crate) id: String,
    /// Offset of the first identity delimiter.
    pub(crate) byte_offset: u64,
    /// Bytes from the first identity delimiter to the catalog opener.
    byte_len: u64,
    /// Offset of the fixed schema-catalog opening production.
    pub(crate) catalog_offset: u64,
    /// Complete compact schema program following the catalog opener.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_schema_program"
    )]
    pub(crate) schema_program: Option<CatiaLegacySchemaProgram>,
    /// Exact declared outer container whose physical stream contains this run.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_outer_container"
    )]
    pub(crate) outer_container: Option<CatiaOuterContainerBinding>,
    /// Stored identities in source order.
    pub(crate) identities: Vec<CatiaLegacyEntityIdentity>,
    /// Schema fields in source order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) fields: Vec<CatiaLegacyField>,
    /// Complete expression/signature pairs.
    pub(crate) relations: Vec<CatiaLegacyRelation>,
    /// Typed values in source order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) typed_values: Vec<CatiaLegacyTypedValue>,
}

/// One zero-entity face-local surface-support occurrence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatiaZeroEntitySupportOccurrence {
    /// Byte offset of the framed `21xx` record.
    byte_offset: u64,
    /// One-based global record ordinal in the zero-entity stream.
    pub(crate) record_ordinal: u32,
    /// Complete two-byte record tag.
    pub(crate) tag: NativeBytes<[u8; 2]>,
    /// Face-local support slot stored at record offset 12.
    pub(crate) face_local_slot: u32,
    /// Stored UV endpoints when the record family carries them inline.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_uv_endpoints"
    )]
    pub(crate) uv_endpoints: Option<[[FiniteReal; 2]; 2]>,
    /// Complete parameter-space curve carried by the support record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_pcurve"
    )]
    pub(crate) pcurve: Option<cadmpeg_ir::geometry::pcurve::PcurveGeometry>,
    /// Exact model-space carrier derived from the pcurve and owning surface.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_model_curve"
    )]
    pub(crate) model_curve: Option<cadmpeg_ir::geometry::CurveGeometry>,
    /// Exact procedural model-space carrier derived from the pcurve and owning surface.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_model_curve_construction"
    )]
    pub(crate) model_curve_construction:
        Option<cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition>,
    /// Model-carrier parameters at the two stored UV endpoints.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_model_parameters"
    )]
    pub(crate) model_parameters: Option<[FiniteReal; 2]>,
    /// Surface point at the midpoint of the bounded pcurve parameter interval.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_model_midpoint"
    )]
    pub(crate) model_midpoint: Option<FinitePoint3>,
    /// UV endpoints lifted through the owning surface carrier.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_model_endpoints"
    )]
    pub(crate) model_endpoints: Option<[FinitePoint3; 2]>,
}

/// One counted zero-entity `5fxx` face record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatiaZeroEntityFace {
    /// Byte offset of the framed face record.
    byte_offset: u64,
    /// One-based global record ordinal.
    pub(crate) record_ordinal: u32,
    /// Complete two-byte record tag.
    tag: NativeBytes<[u8; 2]>,
    /// Counted allocation values in storage order.
    pub(crate) allocations: Vec<u32>,
    /// Ordered loop terminals derived from the allocation lane.
    pub(crate) loop_terminals: Vec<u32>,
    /// Positionally aligned loop records.
    pub(crate) loops: Vec<CatiaZeroEntityLoop>,
    /// Terminal control byte following the allocation lane.
    pub(crate) terminal_control: u8,
}

/// One counted zero-entity `62xx` loop record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatiaZeroEntityLoop {
    /// Byte offset of the framed loop record.
    byte_offset: u64,
    /// One-based global record ordinal.
    record_ordinal: u32,
    /// Complete two-byte record tag.
    tag: NativeBytes<[u8; 2]>,
    /// Nonterminal even-lane logical member identifiers.
    pub(crate) member_ids: Vec<u32>,
    /// Backward distances from the loop to physical-edge stride records.
    pub(crate) edge_stride_distances: Vec<u32>,
    /// Physical-edge stride records selected by the backward distances.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) edge_stride_records: Vec<String>,
    /// Face-local support record ordinals selected by the logical members.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) support_record_ordinals: Vec<u32>,
    /// Terminal even-lane logical identifier.
    pub(crate) terminal_id: u32,
    /// Difference between the terminal and first member identifiers.
    pub(crate) gap: u32,
    /// Stored loop-class byte.
    pub(crate) loop_class: u8,
    /// Absolute coedge senses in member order; `true` is forward.
    pub(crate) forward_senses: Vec<bool>,
    /// Complete sense-oriented model-space endpoint pairs in member order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) oriented_model_endpoints: Vec<[FinitePoint3; 2]>,
}

/// One zero-entity surface carrier and its maximal following support run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatiaZeroEntitySupportRun {
    /// Stable native-run identity.
    id: String,
    /// Byte offset of the owning surface-carrier record.
    pub(crate) carrier_byte_offset: u64,
    /// One-based global record ordinal of the owning surface carrier.
    pub(crate) carrier_record_ordinal: u32,
    /// Positionally aligned face record when the complete rosters agree.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_face"
    )]
    pub(crate) face: Option<CatiaZeroEntityFace>,
    /// Face-local support occurrences in storage order.
    pub(crate) supports: Vec<CatiaZeroEntitySupportOccurrence>,
}

/// One zero-entity `5e1a` allocation tuple.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaZeroEntityEdgeStride {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// One-based global record ordinal in the zero-entity stream.
    pub(crate) record_ordinal: u32,
    /// Five allocation values following the fixed tagged-one prefix.
    pub(crate) allocations: [u32; 5],
}

/// One positional zero-entity `0638` oriented use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaZeroEntityOrientedUse {
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// One-based global record ordinal in the zero-entity stream.
    record_ordinal: u32,
    /// Positional side number.
    side: u32,
    /// Two stored allocation values.
    pub(crate) allocations: [u32; 2],
}

/// One zero-entity `2569` header and its two positional uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaZeroEntityOrientedUsePair {
    /// Stable native-pair identity.
    id: String,
    /// Byte offset of the `2569` header.
    header_byte_offset: u64,
    /// One-based global record ordinal of the `2569` header.
    pub(crate) header_record_ordinal: u32,
    /// Stored base columns.
    pub(crate) base_columns: [u32; 2],
    /// Side-one then side-two oriented uses.
    pub(crate) uses: [CatiaZeroEntityOrientedUse; 2],
}

/// One counted zero-entity `05xx` vertex-incidence record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaZeroEntityVertexIncidence {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    byte_offset: u64,
    /// One-based global record ordinal in the zero-entity stream.
    pub(crate) record_ordinal: u32,
    /// Complete two-byte record tag.
    tag: NativeBytes<[u8; 2]>,
    /// Stored allocation values.
    pub(crate) allocations: Vec<u32>,
    /// Immediately following `5d06` vertex-owner record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_vertex_record"
    )]
    pub(crate) vertex_record: Option<String>,
}

/// One complete zero-entity face-roster, shell, and body ownership hierarchy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaZeroEntityOwnershipRoot {
    /// Stable native-root identity.
    pub(crate) id: String,
    /// Byte offset of the counted `6142` face-roster record.
    face_roster_byte_offset: u64,
    /// One-based global record ordinal of the face-roster record.
    pub(crate) face_roster_record_ordinal: u32,
    /// Descending one-based face-allocation slots.
    pub(crate) face_slots: Vec<u32>,
    /// Byte offset of the `6006` shell root.
    pub(crate) shell_byte_offset: u64,
    /// One-based global record ordinal of the shell root.
    pub(crate) shell_record_ordinal: u32,
    /// Byte offset of the `6508` body root.
    body_byte_offset: u64,
    /// One-based global record ordinal of the body root.
    pub(crate) body_record_ordinal: u32,
}

/// One framed record in the zero-entity global identity namespace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaZeroEntityRecord {
    /// Stable native-record identity.
    id: String,
    /// Byte offset of the framed record.
    pub(crate) byte_offset: u64,
    /// Exclusive logical byte end, including any inline continuation.
    pub(crate) logical_end: u64,
    /// Complete two-byte record tag.
    pub(crate) tag: NativeBytes<[u8; 2]>,
    /// One-based global record ordinal.
    pub(crate) record_ordinal: u32,
}

macro_rules! define_catia_arenas {
    (
        $(
            $field:ident: $record:ty {
                $(
                    $(#[$attr:meta])*
                    $vis:vis $stored:ident;
                )?
                $(
                    => $owner:ident.$children:ident;
                )?
            }
        ),+ $(,)?
    ) => {
        /// Complete CATIA native arena manifest in stable order.
        ///
        /// The manifest states what `native_store_paths_cover_every_declared_arena`
        /// checks the store against, and nothing in the decode reads it, so it is
        /// built for that test alone.
        #[cfg(test)]
        const CATIA_ARENA_NAMES: &[&str] = &[
            $(stringify!($field)),+
        ];

        /// CATIA-native records retained outside the format-neutral model.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(try_from = "CatiaNativeWire", into = "CatiaNativeWire")]
        pub(crate) struct CatiaNative {
            $(
                $(
                    $(#[$attr])*
                    #[serde(default)]
                    $vis $field: Vec<$record>,
                )?
            )*
        }

        #[derive(Serialize, Deserialize)]
        struct CatiaNativeWire {
            $($( $(#[$attr])* #[serde(default)]
                $field: define_catia_arenas!(@native_type $field, $stored, $record),
            )?)*
        }

        impl From<CatiaNative> for CatiaNativeWire {
            fn from(mut native: CatiaNative) -> Self {
                let nodes = edge_node_wires(std::mem::take(&mut native.consolidated_edge_nodes), &native.consolidated_vertex_identities);
                Self {
                    $($( $field: define_catia_arenas!(@native_value $field, $stored, native, nodes), )?)*
                }
            }
        }

        impl TryFrom<CatiaNativeWire> for CatiaNative {
            type Error = String;
            fn try_from(mut wire: CatiaNativeWire) -> Result<Self, Self::Error> {
                let nodes = load_edge_nodes(std::mem::take(&mut wire.consolidated_edge_nodes), &wire.consolidated_vertex_identities)?;
                Ok(Self {
                    $($( $field: define_catia_arenas!(@native_value $field, $stored, wire, nodes), )?)*
                })
            }
        }

        /// Owning, flattened arena payload shared by borrowed and consuming stores.
        struct CatiaArenaProjection {
            $(
                $(
                    $field: define_catia_arenas!(@type $field, $stored, $record),
                )?
            )*
            $(
                $(
                    $field: define_catia_arenas!(
                        @flattened_type $field, $owner, $children, $record
                    ),
                )?
            )*
        }

        impl CatiaArenaProjection {
            fn from_owned(mut native: CatiaNative) -> Self {
                $(
                    $(
                        define_catia_arenas!(
                            @flattened_prepare native, $field, $owner, $children
                        );
                    )?
                )*
                $(
                    $(
                        define_catia_arenas!(@prepare $field, native, $stored, $field);
                    )?
                )*
                Self {
                    $(
                        $(
                            $field: define_catia_arenas!(
                                @stored_value $stored, native, $field, $field
                            ),
                        )?
                    )*
                    $(
                        $(
                            $field: define_catia_arenas!(
                                @flattened_value $owner, $children, $field
                            ),
                        )?
                    )*
                }
            }

            /// The number of records in every arena.
            fn record_count(&self) -> usize {
                0 $($(
                    + define_catia_arenas!(@len self, $field, $stored)
                )?)* $($(
                    + define_catia_arenas!(@len self, $field, $owner)
                )?)*
            }

            /// Keep only the records whose identity `keep` accepts.
            fn retain_identities(&mut self, keep: impl Fn(&str) -> bool) {
                $($(
                    define_catia_arenas!(@retain self, $field, $stored, keep);
                )?)*
                $($(
                    define_catia_arenas!(@retain self, $field, $owner, keep);
                )?)*
            }
        }

        type CatiaFamilyRow =
            FamilyRow<CatiaArenaProjection, (), cadmpeg_ir::NativeNamespace, ()>;

        /// Declarative CATIA native-family catalogue.
        const CATIA_FAMILIES: &[CatiaFamilyRow] = &[
            $(
                $(
                    define_catia_arenas!(@family $stored, $field),
                )?
            )*
            $(
                $(
                    define_catia_arenas!(@flattened_family $owner, $children, $field),
                )?
            )*
        ];

        impl Default for CatiaNative {
            fn default() -> Self {
                Self {
                    $(
                        $(
                            $field: define_catia_arenas!(@default $stored),
                        )?
                    )*
                }
            }
        }
    };
    (@len $projection:ident, $field:ident, $kind:ident) => { $projection.$field.len() };
    (@retain $projection:ident, $field:ident, $kind:ident, $keep:ident) => {
        $projection.$field.retain(|record| $keep(record.id.as_str()))
    };
    (@native_type consolidated_edge_nodes, $kind:ident, $record:ty) => { Vec<CatiaConsolidatedEdgeNodeWire> };
    (@native_type $field:ident, $kind:ident, $record:ty) => { Vec<$record> };
    (@native_value consolidated_edge_nodes, $kind:ident, $owner:ident, $nodes:ident) => { $nodes };
    (@native_value $field:ident, $kind:ident, $owner:ident, $nodes:ident) => { $owner.$field };
    (@type consolidated_edge_nodes, $kind:ident, $record:ty) => { Vec<CatiaConsolidatedEdgeNodeWire> };
    (@type entity_records, $kind:ident, $record:ty) => { Vec<CatiaEntityRecordWire> };
    (@type object_graph_records, $kind:ident, $record:ty) => { Vec<CatiaObjectRecordWire> };
    (@type value_blocks, $kind:ident, $record:ty) => { Vec<CatiaValueBlockWire> };
    (@prepare consolidated_edge_nodes, $native:ident, $kind:ident, $binding:ident) => {
        let $binding = edge_node_wires(std::mem::take(&mut $native.consolidated_edge_nodes), &$native.consolidated_vertex_identities);
    };
    (@prepare entity_records, $native:ident, $kind:ident, $binding:ident) => {
        let $binding = std::mem::take(&mut $native.entity_records).into_iter()
                .map(CatiaEntityRecordWire::from).collect::<Vec<_>>();
    };
    (@prepare object_graph_records, $native:ident, $kind:ident, $binding:ident) => {
        let $binding = std::mem::take(&mut $native.object_graph_records).into_iter()
                .map(CatiaObjectRecordWire::from).collect::<Vec<_>>();
    };
    (@prepare value_blocks, $native:ident, $kind:ident, $binding:ident) => {
        let $binding = std::mem::take(&mut $native.value_blocks).into_iter()
                .map(CatiaValueBlockWire::from).collect::<Vec<_>>();
    };
    (@stored_value stored, $native:ident, consolidated_edge_nodes, $binding:ident) => { $binding };
    (@stored_value stored, $native:ident, entity_records, $binding:ident) => { $binding };
    (@stored_value stored, $native:ident, object_graph_records, $binding:ident) => { $binding };
    (@stored_value stored, $native:ident, value_blocks, $binding:ident) => { $binding };
    (@type catalogs, $kind:ident, $record:ty) => {
        Vec<CatiaCatalogWire>
    };
    (@type $field:ident, $kind:ident, $record:ty) => {
        Vec<$record>
    };
    (@flattened_type object_graph_records, $owner:ident, $children:ident, $record:ty) => {
        Vec<CatiaObjectRecordWire>
    };
    (@flattened_type $field:ident, $owner:ident, $children:ident, $record:ty) => {
        Vec<$record>
    };
    (@flattened_collect $native:ident, object_graph_records, $owner:ident, $children:ident) => {
        $native.$owner.iter_mut()
                .flat_map(|parent| std::mem::take(&mut parent.$children))
                .map(CatiaObjectRecordWire::from)
                .collect::<Vec<_>>()
    };
    (@flattened_collect $native:ident, $field:ident, $owner:ident, $children:ident) => {
        $native.$owner.iter_mut()
                .flat_map(|parent| std::mem::take(&mut parent.$children))
                .collect::<Vec<_>>()
    };
    (@flattened_prepare $native:ident, $field:ident, $owner:ident, $children:ident) => {
        let $field = define_catia_arenas!(
            @flattened_collect $native, $field, $owner, $children
        );
    };
    (@prepare catalogs, $native:ident, $kind:ident, $binding:ident) => {
        let $binding = ($native.catalogs.iter().map(|catalog| CatiaCatalogWire::header(catalog))).collect::<Vec<_>>();
    };
    (@prepare $field:ident, $native:ident, $kind:ident, $binding:ident) => {};
    (@stored_value stored, $native:ident, catalogs, $binding:ident) => {
        $binding
    };
    (@stored_value stored, $native:ident, $field:ident, $binding:ident) => {
        $native.$field
    };
    (@flattened_value $owner:ident, $children:ident, $field:ident) => {
        $field
    };
    (@family $kind:ident, $field:ident) => {
        CatiaFamilyRow {
            arena: stringify!($field),
            exactness: (),
            phase: Phase::ArenaOnly,
            emit: |ctx, projection, row, namespace| {
                namespace.set_arena(ctx, row.arena, &projection.$field)
            },
            len: |projection| projection.$field.len(),
            counts_toward_emptiness: true,
        }
    };
    (@flattened_family $owner:ident, $children:ident, $field:ident) => {
        define_catia_arenas!(@family flattened, $field)
    };
    (@default stored) => {
        Vec::new()
    };
}

define_catia_arenas! {
    alias_rows: CatiaAliasRow {
        /// Exact outer alias-row cores in source order.
        pub(crate) stored;
    },
    inline_fields: CatiaInlineField {
        /// Strict inline field incidences and complete wide schema paths.
        pub(crate) stored;
    },
    storage_property_members: CatiaStoragePropertyMember {
        /// Complete bounded storage-property members in source order.
        pub(crate) stored;
    },
    catalog_entries: CatiaCatalogEntry {
        => catalogs.entries;
    },
    catalogs: CatiaCatalog {
        /// Framed source-schema name catalogs.
        pub(crate) stored;
    },
    consolidated_circles: CatiaConsolidatedCircle {
        /// Exact consolidated arc-length circle supports.
        pub(crate) stored;
    },
    consolidated_class61_records: class61::CatiaConsolidatedClass61Record {
        /// Complete consolidated class-`0x61` records.
        pub(crate) stored;
    },
    consolidated_class5b5c_records: CatiaConsolidatedClass5b5cRecord {
        /// Complete source-local consolidated class-`0x5b`/`0x5c` records.
        pub(crate) stored;
    },
    consolidated_chamfers: CatiaConsolidatedChamfer {
        /// Complete compact two-support chamfer constructions.
        pub(crate) stored;
    },
    object_chamfers: CatiaObjectChamfer {
        /// Complete object-id two-support chamfer constructions.
        pub(crate) stored;
    },
    consolidated_cones: CatiaConsolidatedCone {
        /// Exact consolidated cone charts.
        pub(crate) stored;
    },
    consolidated_cylinders: CatiaConsolidatedCylinder {
        /// Exact consolidated cylinder charts.
        pub(crate) stored;
    },
    consolidated_a5_charts: CatiaConsolidatedA5Chart {
        /// Source-framed freeform chart sides.
        pub(crate) stored;
    },
    consolidated_domain_relations: CatiaConsolidatedDomainRelation {
        /// Complete source-local class-24 and class-25 scalar parameter relations.
        pub(crate) stored;
    },
    consolidated_a_class25_maps: CatiaConsolidatedAClass25Map {
        /// Complete source-local A-family class-25 sampled parameter maps.
        pub(crate) stored;
    },
    consolidated_edge_nodes: CatiaConsolidatedEdgeNode {
        /// Structurally complete consolidated edge nodes.
        pub(crate) stored;
    },
    consolidated_four_reference_edges: CatiaConsolidatedFourReferenceEdge {
        /// Complete compact class-0x5e records with four unassigned operands.
        pub(crate) stored;
    },
    consolidated_edge_runs: CatiaConsolidatedEdgeRun {
        /// Complete consolidated historical edge runs.
        pub(crate) stored;
    },
    consolidated_class60_records: CatiaConsolidatedClass60Record {
        /// Complete counted allocation-reference lists.
        pub(crate) stored;
    },
    consolidated_line_profiles: CatiaConsolidatedLineProfile {
        /// Exact consolidated B-family metric line profiles.
        pub(crate) stored;
    },
    consolidated_owner_packets: CatiaConsolidatedOwnerPacket {
        /// Exact consolidated owner packets and their allocation links.
        pub(crate) stored;
    },
    consolidated_parameter_points: CatiaConsolidatedParameterPoint {
        /// Exact consolidated parameter-space records.
        pub(crate) stored;
    },
    consolidated_plane_carriers: CatiaConsolidatedPlaneCarrier {
        /// Structurally complete consolidated class-`0x27` plane carriers.
        pub(crate) stored;
    },
    consolidated_pcurves: CatiaConsolidatedPcurve {
        /// Consolidated pcurve jets retained before support resolution.
        pub(crate) stored;
    },
    consolidated_reference_lists: CatiaConsolidatedReferenceList {
        /// Exact consolidated persistent-reference lists.
        pub(crate) stored;
    },
    consolidated_revolutions: CatiaConsolidatedRevolution {
        /// Consolidated revolution carriers retained before profile resolution.
        pub(crate) stored;
    },
    consolidated_rolling_ball_constructions: CatiaConsolidatedRollingBallConstruction {
        /// Source-closed rolling-ball constructions and their support records.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pub(crate) stored;
    },
    consolidated_rolling_ball_continuations: CatiaRollingBallContinuation {
        /// Exact numeric continuation limits and optional scalar jets.
        pub(crate) stored;
    },
    consolidated_spheres: CatiaConsolidatedSphere {
        /// Exact consolidated sphere charts.
        pub(crate) stored;
    },
    consolidated_tori: CatiaConsolidatedTorus {
        /// Exact consolidated torus charts.
        pub(crate) stored;
    },
    consolidated_vertex_identities: CatiaConsolidatedVertexIdentity {
        /// Scoped endpoint identities and their consolidated edge incidence.
        pub(crate) stored;
    },
    design_objects: CatiaDesignObject {
        /// Design objects grouped by their serialized owner entity identity.
        pub(crate) stored;
    },
    e5_edges: CatiaE5EdgeRecord {
        /// Source-bounded E5 edge operands and allocation terminals.
        pub(crate) stored;
    },
    e5_curve_supports: CatiaE5CurveSupportRecord {
        /// Complete E5 reference/co-facet correspondence programs.
        pub(crate) stored;
    },
    e5_nurbs_limit_programs: CatiaE5NurbsLimitRecord {
        /// Complete source limit programs retained before geometry admission.
        pub(crate) stored;
    },
    e5_surface_wrappers: CatiaE5SurfaceWrapperRecord {
        /// Class-`0xf1` references and tail words retained for an editable fillet.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pub(crate) stored;
    },
    entity_records: CatiaEntityRecord {
        /// Exact `7C05` entity-table records paired with object records.
        pub(crate) stored;
    },
    external_references: CatiaExternalReference {
        /// External CATIA document references in source order.
        pub(crate) stored;
    },
    feature_containers: CatiaFeatureContainer {
        /// Part roots, bodies, geometrical sets, and Boolean features with
        /// their stored feature-tree fields.
        pub(crate) stored;
    },
    finjpl_segments: CatiaFinjplSegment {
        /// Complete bounded outer FINJPL segments.
        pub(crate) stored;
    },
    legacy_entity_runs: CatiaLegacyEntityRun {
        /// Monotone entity identities in pre-`7C05` design streams.
        pub(crate) stored;
    },
    object_graph_records: CatiaObjectRecord {
        => object_graphs.records;
    },
    object_graphs: CatiaObjectGraph {
        /// Outer ownership graphs.
        pub(crate) stored;
    },
    preview_images: CatiaPreviewImage {
        /// Metadata of JPEG previews extracted from the outer `CATPreview` stream.
        pub(crate) stored;
    },
    sampled_parameter_maps: CatiaSampledParameterMap {
        /// Complete source-local A8 sampled parameter correspondences.
        pub(crate) stored;
    },
    value_blocks: CatiaValueBlock {
        /// Framed value blocks adjacent to source-schema catalogs.
        pub(crate) stored;
    },
    value_schema_selections: CatiaValueSchemaSelection {
        => value_blocks.schema_selections;
    },
    zero_entity_allocation_edges: CatiaZeroEntityAllocationEdge {
        /// Complete source edge/use/support/vertex allocation chains.
        pub(crate) stored;
    },
    zero_entity_edge_strides: CatiaZeroEntityEdgeStride {
        /// Zero-entity edge-stride allocation tuples.
        pub(crate) stored;
    },
    zero_entity_oriented_use_pairs: CatiaZeroEntityOrientedUsePair {
        /// Zero-entity side-pair headers and positional oriented uses.
        pub(crate) stored;
    },
    zero_entity_ownership_roots: CatiaZeroEntityOwnershipRoot {
        /// Complete zero-entity face-roster, shell, and body roots.
        pub(crate) stored;
    },
    zero_entity_records: CatiaZeroEntityRecord {
        /// Complete zero-entity framed-record identity namespace.
        pub(crate) stored;
    },
    zero_entity_support_runs: CatiaZeroEntitySupportRun {
        /// Zero-entity surface carriers and their face-local support tapes.
        pub(crate) stored;
    },
    zero_entity_vertex_incidences: CatiaZeroEntityVertexIncidence {
        /// Zero-entity counted vertex-incidence records.
        pub(crate) stored;
    },
}
const CATIA_CATALOGUE: Catalogue<
    'static,
    CatiaArenaProjection,
    (),
    cadmpeg_ir::NativeNamespace,
    (),
> = Catalogue::new(CATIA_FAMILIES);

fn store_projection(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    projection: &CatiaArenaProjection,
    namespace: &mut cadmpeg_ir::NativeNamespace,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    CATIA_CATALOGUE.emit_all(ctx, projection, namespace)?;
    Ok(())
}

fn consolidated_circles(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<CatiaConsolidatedCircle> {
    let mut circles = Vec::new();
    for (index, circle) in
        crate::families::b2::records::b2_circles_from_records(bytes, records).enumerate()
    {
        let value = CatiaConsolidatedCircle {
            id: format!("catia:consolidated:circle#{index:00}"),
            byte_offset: u64_from_index(circle.pos),
            layout: circle.layout,
            record_id: circle.record_id,
            frame_token: circle.frame_token,
            center_pair: circle.center_pair,
            radius: circle.radius,
            range: circle.range,
            chart_shift: circle.chart_shift,
        };
        circles.push(value);
    }
    circles
}

fn legacy_value(value: Scalar<'_>) -> Option<CatiaLegacyValue> {
    Some(match value {
        Scalar::Real(value) => CatiaLegacyValue::Real {
            bits: value.to_bits(),
        },
        Scalar::Integer(value) => CatiaLegacyValue::Integer { value },
        Scalar::Text(Name::Entry {
            ordinal,
            text: None,
        }) => CatiaLegacyValue::Entry { ordinal },
        Scalar::Text(text) => CatiaLegacyValue::Text {
            value: text.utf8()?.to_owned(),
        },
    })
}

fn legacy_field(entity_id: u32, field: &design_records::Field<'_>) -> CatiaLegacyField {
    CatiaLegacyField {
        byte_offset: u64_from_index(field.offset),
        value_byte_offset: u64_from_index(field.value_offset),
        entity_id,
        role: field.role.utf8().map(str::to_owned),
        role_entry: match field.role {
            Name::Text(_) => None,
            Name::Entry { ordinal, .. } => Some(ordinal),
        },
        selector: field.selector,
        lead: field.lead,
        flags: field.flags,
        kind: field.kind,
        value: field.scalar().and_then(legacy_value),
        payload: field.payload.to_vec().into(),
    }
}

/// The relation of a record whose `body` text has a complete type signature in
/// its `param` text.
fn legacy_relation(record: &DesignRecord<'_>) -> Option<CatiaLegacyRelation> {
    let type_signature = record.text("param")?;
    let (inputs, output, result_type) =
        legacy_entity::parse_relation_signature(type_signature)?.into_parts();
    let parameter =
        |parameter: legacy_entity::LegacyRelationParameter| CatiaLegacyRelationParameter {
            parameter: parameter.parameter,
            value_type: parameter.value_type,
        };
    Some(CatiaLegacyRelation {
        entity_id: record.entity_id,
        expression_offset: u64_from_index(record.field("body")?.offset),
        expression: record.text("body")?.to_owned(),
        signature_offset: u64_from_index(record.field("param")?.offset),
        type_signature: type_signature.to_owned(),
        inputs: inputs.into_iter().map(parameter).collect(),
        output: output.map(parameter),
        result_type,
    })
}

fn legacy_typed_values(run: usize, record: &DesignRecord<'_>) -> Vec<CatiaLegacyTypedValue> {
    record
        .typed
        .iter()
        .map(|typed| CatiaLegacyTypedValue {
            id: format!("catia:legacy:value#{run:08}-{:016}", typed.offset),
            byte_offset: u64_from_index(typed.offset),
            entity_id: record.entity_id,
            kind: typed.kind,
            type_name: typed.name().map(str::to_owned),
            name: record
                .typed()
                .and_then(|_| record.text("name"))
                .map(str::to_owned),
            value: typed.value.and_then(legacy_value),
        })
        .collect()
}

fn legacy_entity_runs(
    stored_runs: &[StoredRun<'_>],
    container: impl Fn(&StoredRun<'_>) -> Option<CatiaOuterContainerBinding>,
) -> Vec<CatiaLegacyEntityRun> {
    let mut converted = Vec::<CatiaLegacyEntityRun>::new();
    for stored in stored_runs {
        let index = converted.len();
        let mut fields = Vec::new();
        let mut relations = Vec::new();
        let mut typed_values = Vec::new();
        for record in stored
            .records()
            .into_iter()
            .flat_map(|design| &design.records)
        {
            fields.extend(
                record
                    .fields
                    .iter()
                    .map(|field| legacy_field(record.entity_id, field)),
            );
            relations.extend(legacy_relation(record));
            typed_values.extend(legacy_typed_values(index, record));
        }
        let Some(run) = stored.at_file_offsets() else {
            continue;
        };
        let byte_offset = run.first_identity.offset;
        let Some(identities) = run
            .identities()
            .map(|identity| {
                Some(CatiaLegacyEntityIdentity {
                    byte_offset: u64_from_index(identity.offset),
                    entity_id: identity.entity_id,
                    lead: identity.lead?,
                })
            })
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let schema_program = run.schema_program.map(|program| CatiaLegacySchemaProgram {
            byte_offset: u64_from_index(program.offset),
            boundary_byte_offset: u64_from_index(program.boundary_offset),
            boundary: match program.boundary {
                legacy_entity::LegacySchemaProgramBoundary::VendorFooter => {
                    CatiaLegacySchemaProgramBoundary::VendorFooter
                }
                legacy_entity::LegacySchemaProgramBoundary::StreamDirectory => {
                    CatiaLegacySchemaProgramBoundary::StreamDirectory
                }
            },
            data: (program.bytes).into(),
            identifiers: program
                .identifiers
                .into_iter()
                .map(|identifier| CatiaLegacySchemaIdentifier {
                    byte_offset: u64_from_index(identifier.offset),
                    value: identifier.value,
                })
                .collect::<Vec<_>>(),
        });
        converted.push(CatiaLegacyEntityRun {
            id: format!("catia:legacy:entity-run#{index:08}"),
            byte_offset: u64_from_index(byte_offset),
            byte_len: u64_from_index(run.catalog_offset - byte_offset),
            catalog_offset: u64_from_index(run.catalog_offset),
            schema_program,
            outer_container: container(stored),
            identities,
            fields,
            relations,
            typed_values,
        });
    }
    converted
}

fn consolidated_class5b5c_records(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
) -> Result<Vec<CatiaConsolidatedClass5b5cRecord>, CodecError> {
    let mut control_records =
        crate::families::b2::records::b2_class5b5c_records_from_records(bytes, records)?;
    control_records.sort_by(|left, right| {
        (left.source_index, left.source_offset).cmp(&(right.source_index, right.source_offset))
    });
    let mut output = Vec::new();
    for (index, record) in control_records.into_iter().enumerate() {
        let value = CatiaConsolidatedClass5b5cRecord {
            id: format!("catia:consolidated:class5b5c-record#{index:00}"),
            frame: record.frame.into(),
            source_index: u64_from_index(record.source_index),
            source_offset: u64_from_index(record.source_offset),
            class: record.class,
        };
        output.push(value);
    }
    Ok(output)
}

fn consolidated_cones(bytes: &[u8], records: &[ConsolidatedRecord]) -> Vec<CatiaConsolidatedCone> {
    let mut cones = Vec::new();
    for (index, cone) in
        crate::families::b2::records::b2_cones_from_records(bytes, records).enumerate()
    {
        let value = CatiaConsolidatedCone {
            id: format!("catia:consolidated:cone#{index:00}"),
            byte_offset: u64_from_index(cone.pos),
            origin: cone.origin.coordinates().into(),
            direction_x: cone.frame.reference(),
            direction_y: cone.t2,
            axis: cone.frame.axis(),
            radial_angle: cone.radial_angle,
            reference_radius: cone.reference_radius,
            angular_range: cone.angular_range,
            slant_range: cone.slant_range,
            angular_scale: cone.angular_scale,
            angular_domain: cone.angular_domain,
        };
        cones.push(value);
    }
    cones
}

fn consolidated_cylinders(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<CatiaConsolidatedCylinder> {
    let mut cylinders = Vec::new();
    for (index, cylinder) in
        crate::families::b2::records::b2_cylinders_from_records(bytes, records).enumerate()
    {
        let payload = match cylinder.layout {
            crate::families::b2::records::B2CylinderLayout::RangeOrigin { stored_vector } => {
                CatiaConsolidatedCylinderPayload::RangeOrigin {
                    stored_vector,
                    axis: cylinder.frame.axis(),
                    reference_direction: cylinder.frame.reference(),
                    range_origin: cylinder.range_origin().unwrap_or_else(|| {
                        crate::families::b2::records::cylinder_range_origin(
                            cylinder.radius.get(),
                            cylinder.u_range.endpoints(),
                        )
                    }),
                }
            }
            crate::families::b2::records::B2CylinderLayout::Full52 => {
                CatiaConsolidatedCylinderPayload::Layout52 {
                    frame_token: cylinder.frame_token(),
                    axis: cylinder.frame.axis(),
                    reference_direction: cylinder.frame.reference(),
                }
            }
            crate::families::b2::records::B2CylinderLayout::Full5a { frame_token } => {
                CatiaConsolidatedCylinderPayload::Layout5a {
                    frame_token,
                    axis: cylinder.frame.axis(),
                    reference_direction: cylinder.frame.reference(),
                }
            }
        };
        let value = CatiaConsolidatedCylinder {
            id: format!("catia:consolidated:cylinder#{index:00}"),
            byte_offset: u64_from_index(cylinder.pos),
            header: cylinder.header,
            origin: cylinder.origin.coordinates().into(),
            radius: cylinder.radius,
            u_range: cylinder.u_range,
            v_range: cylinder.v_range,
            payload,
        };
        cylinders.push(value);
    }
    cylinders
}

fn consolidated_parameter_points(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<CatiaConsolidatedParameterPoint> {
    let mut points = Vec::new();
    for (index, point) in
        crate::families::b2::records::b2_parameter_points_from_records(bytes, records).enumerate()
    {
        let value = CatiaConsolidatedParameterPoint {
            id: format!("catia:consolidated:parameter-point#{index:00}"),
            byte_offset: u64_from_index(point.pos),
            byte_len: u64_from_index(point.end - point.pos),
            operand: point.operand,
            control: point.control,
            payload: point.payload,
        };
        points.push(value);
    }
    points
}

fn consolidated_plane_carriers(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<CatiaConsolidatedPlaneCarrier> {
    let mut carriers = Vec::new();
    for (index, carrier) in
        crate::families::b2::records::b2_plane_carriers_from_records(bytes, records)
            .into_iter()
            .enumerate()
    {
        let value = CatiaConsolidatedPlaneCarrier {
            id: format!("catia:consolidated:plane-carrier#{index:00}"),
            byte_offset: u64_from_index(carrier.pos),
            byte_len: u64_from_index(carrier.end - carrier.pos),
            width: carrier.width,
            flag: carrier.flag,
            header_token: carrier.header_token,
            payload: carrier.payload,
        };
        carriers.push(value);
    }
    carriers
}

fn consolidated_reference_lists(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<CatiaConsolidatedReferenceList> {
    let mut lists = Vec::new();
    for (index, list) in
        crate::families::b2::records::b2_reference_lists_from_records(bytes, records)
            .into_iter()
            .enumerate()
    {
        let value = CatiaConsolidatedReferenceList {
            id: format!("catia:consolidated:reference-list#{index:00}"),
            byte_offset: u64_from_index(list.pos),
            references: list.references,
        };
        lists.push(value);
    }
    lists
}

fn consolidated_pcurves(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<CatiaConsolidatedPcurve> {
    let a = crate::wire::records::family_pcurves_from_records(
        bytes,
        records,
        crate::wire::records::ConsolidatedFamily::A,
    );
    let b = crate::wire::records::family_pcurves_from_records(
        bytes,
        records,
        crate::wire::records::ConsolidatedFamily::B,
    );
    let mut pcurves = a
        .into_iter()
        .map(|pcurve| (pcurve, CatiaConsolidatedFamily::A))
        .chain(
            b.into_iter()
                .map(|pcurve| (pcurve, CatiaConsolidatedFamily::B)),
        )
        .collect::<Vec<_>>();
    pcurves.sort_by_key(|(left, _)| left.pos);
    let mut native = Vec::new();
    for (index, (pcurve, family)) in pcurves.into_iter().enumerate() {
        let (knots, points, first_derivatives, second_derivatives) = pcurve.native_lanes();
        let value = CatiaConsolidatedPcurve {
            id: format!("catia:consolidated:pcurve#{index:00}"),
            byte_offset: u64_from_index(pcurve.pos),
            family,
            support_id: pcurve.support_id,
            degree: crate::wire::records::ConsolidatedPcurve::DEGREE,
            extrapolation_sites: pcurve.extrapolation_sites,
            knots,
            points,
            first_derivatives,
            second_derivatives,
            range: pcurve.range,
            tail: (pcurve.tail).into(),
        };
        native.push(value);
    }
    native
}

fn consolidated_rolling_ball_constructions(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<CatiaConsolidatedRollingBallConstruction> {
    crate::families::b2::records::b2_rolling_ball_constructions_from_records(bytes, records)
        .into_iter()
        .enumerate()
        .map(
            |(index, construction)| CatiaConsolidatedRollingBallConstruction {
                id: format!("catia:consolidated:rolling-ball-construction#{index:00}"),
                byte_offset: u64_from_index(construction.pos),
                source_index: u64_from_index(construction.source_index),
                carrier_byte_offset: u64_from_index(construction.carrier_pos),
                support_surface_byte_offsets: construction
                    .support_surface_positions
                    .map(u64_from_index),
                support_pcurve_byte_offsets: construction
                    .support_pcurve_positions
                    .map(u64_from_index),
                construction_radius: construction.construction_radius,
            },
        )
        .collect()
}

fn consolidated_revolutions(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
    circles: &[CatiaConsolidatedCircle],
) -> Vec<CatiaConsolidatedRevolution> {
    let mut resolved_profiles = HashMap::new();
    for resolved in
        crate::families::b2::records::b2_resolved_revolutions_from_records(bytes, records)
    {
        resolved_profiles.insert(
            u64_from_index(resolved.revolution.pos),
            u64_from_index(resolved.profile.pos),
        );
    }
    let mut circle_ids = HashMap::new();
    for circle in circles {
        let id = circle.id.clone();
        circle_ids.insert(circle.byte_offset, id);
    }
    let mut revolutions = Vec::new();
    for (index, revolution) in
        crate::families::b2::records::b2_revolutions_from_records(bytes, records).enumerate()
    {
        let profile_circle = resolved_profiles
            .get(&(u64_from_index(revolution.pos)))
            .and_then(|offset| circle_ids.get(offset))
            .cloned();
        let value = CatiaConsolidatedRevolution {
            id: format!("catia:consolidated:revolution#{index:00}"),
            byte_offset: u64_from_index(revolution.pos),
            reference_token: revolution.reference_token,
            profile_reference: revolution.profile_reference,
            origin: revolution.origin.coordinates().into(),
            direction_x: revolution.profile_frame.axis(),
            direction_y: revolution.profile_frame.reference(),
            axis: revolution.axis,
            angular_range: revolution.angular_range,
            profile_range: revolution.profile_range,
            profile_circle,
            angular_scale: revolution.angular_scale,
        };
        revolutions.push(value);
    }
    revolutions
}

fn consolidated_line_profiles(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<CatiaConsolidatedLineProfile> {
    let mut profiles = Vec::new();
    for (index, line) in
        crate::families::b2::records::b2_line_profiles_from_records(bytes, records).enumerate()
    {
        let value = CatiaConsolidatedLineProfile {
            id: format!("catia:consolidated:line-profile#{index:00}"),
            byte_offset: u64_from_index(line.pos),
            origin: line.origin.coordinates().into(),
            direction: line.direction,
            range: line.range,
        };
        profiles.push(value);
    }
    profiles
}

fn consolidated_spheres(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<CatiaConsolidatedSphere> {
    let mut spheres = Vec::new();
    for (index, sphere) in
        crate::families::b2::records::b2_spheres_from_records(bytes, records).enumerate()
    {
        let value = CatiaConsolidatedSphere {
            id: format!("catia:consolidated:sphere#{index:00}"),
            byte_offset: u64_from_index(sphere.pos),
            center: sphere.center.coordinates().into(),
            direction_x: sphere.frame.reference(),
            direction_y: sphere.direction_y,
            axis: sphere.frame.axis(),
            radius: sphere.radius,
            azimuth_range: sphere.azimuth_range,
            latitude_range: sphere.latitude_range,
        };
        spheres.push(value);
    }
    spheres
}

fn consolidated_tori(bytes: &[u8], records: &[ConsolidatedRecord]) -> Vec<CatiaConsolidatedTorus> {
    let mut tori = Vec::new();
    for (index, torus) in
        crate::families::b2::records::b2_tori_from_records(bytes, records).enumerate()
    {
        let value = CatiaConsolidatedTorus {
            id: format!("catia:consolidated:torus#{index:00}"),
            byte_offset: u64_from_index(torus.pos),
            center: torus.center.coordinates().into(),
            direction_x: torus.frame.reference(),
            direction_y: torus.direction_y,
            axis: torus.frame.axis(),
            major_radius: torus.major_radius,
            minor_radius: torus.minor_radius,
            major_angular_range: torus.major_angular_range,
            major_angular_domain: torus.major_angular_domain,
            minor_angular_range: torus.minor_angular_range,
            minor_angular_domain: torus.minor_angular_domain,
            major_scale: torus.major_scale,
            minor_scale: torus.minor_scale,
        };
        tori.push(value);
    }
    tori
}

fn zero_entity_support_runs(
    runs: Vec<crate::families::zero_entity::records::ZeroEntitySupportRun>,
    records: &[CatiaZeroEntityRecord],
) -> Vec<CatiaZeroEntitySupportRun> {
    let mut output = Vec::new();

    for (index, run) in runs.into_iter().enumerate() {
        let face = if let Some(face) = run.face {
            let mut loop_terminals = Vec::new();
            if let Some(&first) = face.allocations.first() {
                for allocation in &face.allocations[1..] {
                    if let Some(terminal) = first.checked_sub(*allocation) {
                        loop_terminals.push(terminal);
                    }
                }
            }
            let terminal_control = face.terminal_control.as_byte();
            let loops = face.loops.unwrap_or_default();
            let mut native_loops = Vec::new();

            for loop_record in loops {
                let mut edge_stride_records = Vec::new();
                for distance in &loop_record.edge_stride_distances {
                    let Some(record) = loop_record
                        .record_ordinal
                        .checked_sub(*distance)
                        .and_then(|ordinal| zero_entity_record(records, ordinal))
                        .filter(|record| record.tag == [0x5e, 0x1a])
                    else {
                        edge_stride_records.clear();
                        break;
                    };
                    edge_stride_records.push(record.id.clone());
                }
                let mut member_ids = Vec::new();

                member_ids.extend(loop_record.members.member_ids());
                native_loops.push(CatiaZeroEntityLoop {
                    byte_offset: u64_from_index(loop_record.pos),
                    record_ordinal: loop_record.record_ordinal,
                    tag: (loop_record.tag).into(),
                    member_ids,
                    edge_stride_distances: loop_record.edge_stride_distances,
                    edge_stride_records,
                    support_record_ordinals: loop_record.support_record_ordinals,
                    terminal_id: loop_record.members.terminal_id(),
                    gap: loop_record.members.gap(),
                    loop_class: loop_record.loop_class.as_byte(),
                    forward_senses: loop_record.forward_senses,
                    oriented_model_endpoints: loop_record.oriented_model_endpoints,
                });
            }
            Some(CatiaZeroEntityFace {
                byte_offset: u64_from_index(face.pos),
                record_ordinal: face.record_ordinal,
                tag: (face.tag).into(),
                allocations: face.allocations,
                loop_terminals,
                loops: native_loops,
                terminal_control,
            })
        } else {
            None
        };
        let mut supports = Vec::new();

        for support in run.supports {
            supports.push(CatiaZeroEntitySupportOccurrence {
                byte_offset: u64_from_index(support.pos),
                record_ordinal: support.record_ordinal,
                tag: (support.tag).into(),
                face_local_slot: support.face_local_slot,
                uv_endpoints: support.uv_endpoints,
                pcurve: support.pcurve,
                model_curve: support.model_curve,
                model_curve_construction: support.model_curve_construction,
                model_parameters: support.model_parameters,
                model_midpoint: support.model_midpoint,
                model_endpoints: support.model_endpoints,
            });
        }
        output.push(CatiaZeroEntitySupportRun {
            id: format!("catia:zero-entity:support-run#{index}"),
            carrier_byte_offset: u64_from_index(run.carrier_pos),
            carrier_record_ordinal: run.carrier_record_ordinal,
            face,
            supports,
        });
    }
    output
}

fn zero_entity_edge_strides(
    bytes: &[u8],
    framed: &[ZeroEntityRecord],
) -> Vec<CatiaZeroEntityEdgeStride> {
    let records =
        crate::families::zero_entity::records::zero_entity_edge_strides_from_records(bytes, framed);
    let mut output = Vec::new();

    for (index, record) in records.into_iter().enumerate() {
        output.push(CatiaZeroEntityEdgeStride {
            id: format!("catia:zero-entity:edge-stride#{index}"),
            byte_offset: u64_from_index(record.pos),
            record_ordinal: record.record_ordinal,
            allocations: record.allocations,
        });
    }
    output
}

fn zero_entity_oriented_use_pairs(
    bytes: &[u8],
    framed: &[ZeroEntityRecord],
) -> Vec<CatiaZeroEntityOrientedUsePair> {
    use crate::families::zero_entity::records::ZeroEntityUseSlot;

    let pairs = crate::families::zero_entity::records::zero_entity_oriented_use_pairs_from_records(
        bytes, framed,
    );
    let mut output = Vec::new();

    for (index, pair) in pairs.into_iter().enumerate() {
        output.push(CatiaZeroEntityOrientedUsePair {
            id: format!("catia:zero-entity:oriented-use-pair#{index}"),
            header_byte_offset: u64_from_index(pair.header_pos),
            header_record_ordinal: pair.header_record_ordinal,
            base_columns: pair.base_columns(),
            uses: [
                (ZeroEntityUseSlot::First, &pair.uses[0]),
                (ZeroEntityUseSlot::Second, &pair.uses[1]),
            ]
            .map(|(slot, use_)| CatiaZeroEntityOrientedUse {
                byte_offset: u64_from_index(use_.pos),
                record_ordinal: use_.record_ordinal,
                side: slot.side(),
                allocations: pair.allocations(slot),
            }),
        });
    }
    output
}

fn zero_entity_ownership_roots(
    bytes: &[u8],
    framed: &[ZeroEntityRecord],
) -> Result<Vec<CatiaZeroEntityOwnershipRoot>, CodecError> {
    let roots = crate::families::zero_entity::records::zero_entity_ownership_roots_from_records(
        bytes, framed,
    );
    let mut output = Vec::new();

    for (index, root) in roots.into_iter().enumerate() {
        let shell_record_ordinal = root.shell_record_ordinal()?;
        let body_record_ordinal = root.body_record_ordinal()?;
        output.push(CatiaZeroEntityOwnershipRoot {
            id: format!("catia:zero-entity:ownership-root#{index}"),
            face_roster_byte_offset: u64_from_index(root.face_roster_pos),
            face_roster_record_ordinal: root.face_roster_record_ordinal,
            face_slots: root.face_slots,
            shell_byte_offset: u64_from_index(root.shell_pos),
            shell_record_ordinal,
            body_byte_offset: u64_from_index(root.body_pos),
            body_record_ordinal,
        });
    }
    Ok(output)
}

fn zero_entity_vertex_incidences(
    bytes: &[u8],
    framed: &[ZeroEntityRecord],
    records: &[CatiaZeroEntityRecord],
) -> Vec<CatiaZeroEntityVertexIncidence> {
    let incidences =
        crate::families::zero_entity::records::zero_entity_vertex_incidences_from_records(
            bytes, framed,
        );
    let mut output = Vec::new();

    for (index, record) in incidences.into_iter().enumerate() {
        let vertex_record =
            zero_entity_vertex_owner(records, record.record_ordinal).map(|owner| owner.id.clone());
        output.push(CatiaZeroEntityVertexIncidence {
            id: format!("catia:zero-entity:vertex-incidence#{index}"),
            byte_offset: u64_from_index(record.pos),
            record_ordinal: record.record_ordinal,
            tag: (record.tag()).into(),
            allocations: record.allocations.as_slice().to_vec(),
            vertex_record,
        });
    }
    output
}

fn zero_entity_records(framed: &[ZeroEntityRecord]) -> Vec<CatiaZeroEntityRecord> {
    let records =
        crate::families::zero_entity::records::zero_entity_record_inventory_from_records(framed);
    let mut output = Vec::new();

    for record in records {
        output.push(CatiaZeroEntityRecord {
            id: format!("catia:zero-entity:record#{}", record.record_ordinal),
            byte_offset: u64_from_index(record.pos),
            logical_end: u64_from_index(record.end),
            tag: (record.tag).into(),
            record_ordinal: record.record_ordinal,
        });
    }
    output
}

impl CatiaNative {
    /// Decode CATIA-native records using container-bounded consolidated
    /// record sources.
    #[cfg(test)]
    pub(crate) fn decode_with_record_ranges(
        bytes: &[u8],
        ranges: &[std::ops::Range<usize>],
    ) -> Self {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("test record source fits the service profile");
        let sources: Vec<_> = ranges
            .iter()
            .map(|range| {
                vec![
                    crate::wire::records::SourceExtent::within(bytes, range.start, range.end)
                        .expect("bounded test source"),
                ]
            })
            .collect();
        let streams = legacy_entity::RunStreams::of(bytes);
        let runs = streams.runs();
        Self::decode_with_record_sources(
            &ctx,
            bytes,
            &DesignSource::new(&ctx, bytes, &runs, None).expect("restate the legacy runs"),
            &sources,
            &runs,
            &crate::families::consolidated::records::EdgeBlockCache::default(),
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("decode the records")
    }

    /// Decode CATIA-native records from descriptor-scoped logical sources.
    pub(crate) fn decode_with_record_sources(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        bytes: &[u8],
        design: &DesignSource<'_>,
        sources: &[Vec<crate::wire::records::SourceExtent>],
        legacy: &[StoredRun<'_>],
        edge_blocks: &crate::families::consolidated::records::EdgeBlockCache,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        let consolidated_records = crate::wire::records::consolidated_records_in_sources(
            bytes,
            sources.iter().map(|source| source.iter()),
        )?;
        let mut native = Self::decode_with_records(
            ctx,
            bytes,
            design,
            &consolidated_records,
            legacy,
            edge_blocks,
            refusal,
        )?;
        native.sampled_parameter_maps =
            parameter_map::derive(ctx, bytes, sources, &consolidated_records)?;
        Ok(native)
    }

    fn decode_with_records(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        bytes: &[u8],
        design: &DesignSource<'_>,
        consolidated_records: &[ConsolidatedRecord],
        legacy: &[StoredRun<'_>],
        edge_blocks: &crate::families::consolidated::records::EdgeBlockCache,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        let outer_directory = container::parse_outer_stream_directory(bytes);
        let outer_container_declarations = match outer_directory.as_ref() {
            Some(outer) => container::outer_container_declarations(bytes, outer),
            None => Vec::new(),
        };
        let parsed_finjpl = container::finjpl_segments(&container::BodyExtent::whole(bytes));
        let storage_property_members = storage_property::parse(bytes, &parsed_finjpl)?;
        let parsed_alias_rows = object_graph::surface_aliases(bytes, &parsed_finjpl);
        let mut finjpl_segments = Vec::new();
        for (index, segment) in parsed_finjpl.into_iter().enumerate() {
            let id = format!("catia:outer:finjpl#{index}");
            let family = finjpl_family(segment.kind()).to_owned();
            let data = bytes[segment.range.clone()].to_vec();
            finjpl_segments.push(CatiaFinjplSegment {
                id,
                byte_offset: u64_from_index(segment.range.start),
                byte_len: u64_from_index(segment.range.end - segment.range.start),
                type_word: segment.type_word,
                family,
                name: segment.name,
                data: (data).into(),
            });
        }
        let mut alias_rows = parsed_alias_rows
            .into_iter()
            .map(CatiaAliasRow::from_source)
            .collect::<Vec<_>>();
        let legacy_entity_runs = legacy_entity_runs(legacy, |run| {
            let declaration =
                run.container(outer_directory.as_ref()?, &outer_container_declarations)?;
            Some(CatiaOuterContainerBinding::from_source(declaration))
        });
        let ObjectLayer {
            catalogs,
            object_graphs,
            mut entity_records,
            value_blocks: parsed_value_blocks,
            bounded_catalogs,
            bounded_graphs,
            assumed_heads,
        } = ObjectLayer::read(ctx, design.bytes(), |byte_offset, byte_len| {
            if let Some(run) = design.run_of(byte_offset) {
                return GraphPlace {
                    finjpl_segment: None,
                    outer_container: legacy_entity_runs
                        .iter()
                        .find(|stored| stored.catalog_offset == run)
                        .and_then(|stored| stored.outer_container.clone()),
                    legacy_run: Some(run),
                };
            }
            GraphPlace {
                finjpl_segment: containing_finjpl_segment(byte_offset, byte_len, &finjpl_segments)
                    .map(std::borrow::ToOwned::to_owned),
                outer_container: outer_directory
                    .as_ref()
                    .and_then(|outer| {
                        container::outer_container_for_extent(
                            outer,
                            &outer_container_declarations,
                            byte_offset,
                            byte_len,
                        )
                    })
                    .map(CatiaOuterContainerBinding::from_source),
                legacy_run: None,
            }
        })?;
        refusal.push_catalog_scan_bounded(bounded_catalogs);
        refusal.push_object_graph_scan_bounded(bounded_graphs);
        refusal.push_object_head_form_assumed(assumed_heads);
        let catalogs_by_graph = named_records::graph_catalogs(&catalogs, &object_graphs);
        for entity in &mut entity_records {
            let catalog = catalogs_by_graph.get(entity.object_graph.as_str()).copied();
            entity.definition_schema_selections = definition_schema_selections(
                ctx,
                &entity_table::parse_definition_schema_selectors(entity.definition_prefix()),
                catalog,
            )?;
            let value_fields = entity.value_fields();
            let value_packets = entity.value_packets(&value_fields);
            entity.value_schema_selections =
                entity_value_schema_selections(ctx, &value_fields, catalog, &value_packets)?;
            entity.suffix_framing = entity_suffix_framing(entity.record_suffix());
            entity.relation_expression = relation_expression(ctx, entity, catalog)?;
            entity.cache_value_views(value_fields, value_packets);
        }
        let entity_classes_by_graph_identity =
            entity_class_index(object_graphs.iter().flat_map(|graph| &graph.records));
        let (relation_expressions, entities_by_graph_identity) =
            semantic_entity_indices(&entity_records);
        let entity_references = CatiaEntityReferenceIndex {
            entities: &entities_by_graph_identity,
            classes: &entity_classes_by_graph_identity,
        };
        // The first graph with an id owns it, and within that graph the first
        // record with an id, as front-to-back searches resolve them.
        let mut object_records = HashMap::<&str, HashMap<&str, &CatiaObjectRecord>>::new();
        for graph in &object_graphs {
            if let std::collections::hash_map::Entry::Vacant(slot) =
                object_records.entry(graph.id.as_str())
            {
                let records = slot.insert(HashMap::new());
                for record in &graph.records {
                    records.entry(record.id.as_str()).or_insert(record);
                }
            }
        }
        let mut relation_dependencies = RelationDependencies::new(
            &relation_expressions,
            bytes
                .len()
                .checked_mul(MAX_RELATION_DEPENDENCY_BYTES_PER_INPUT_BYTE)
                .unwrap_or(bytes.len()),
        );
        for entity in &mut entity_records {
            let Some(object) = object_records
                .get(entity.object_graph.as_str())
                .and_then(|records| records.get(entity.object_record.as_str()).copied())
            else {
                continue;
            };
            entity.formula_relation = formula_relation(
                ctx,
                design.bytes(),
                entity,
                object,
                catalogs_by_graph.get(entity.object_graph.as_str()).copied(),
                &entity_references,
                &mut relation_dependencies,
            )?;
        }
        let inline_fields = inline_field::derive(&object_graphs, &entity_records, &catalogs);
        refusal.push_relation_dependencies_bounded(relation_dependencies.bounded_relations);
        let framed = [
            Extents::new(
                object_graphs
                    .iter()
                    .map(|graph| (graph.byte_offset, graph.byte_len)),
            ),
            Extents::new(
                parsed_value_blocks
                    .iter()
                    .map(|block| (u64_from_index(block.pos), u64_from_index(block.total_len()))),
            ),
            Extents::new(
                catalogs
                    .iter()
                    .map(|catalog| (catalog.byte_offset, catalog.byte_len)),
            ),
        ];
        alias_rows.retain(|row| {
            // A marker inside the first four bytes of the image has no row
            // frame, so the row is not an independent alias core. Refuse it
            // here rather than aliasing its frame with the file head.
            let Some(row_start) = row.row_byte_offset() else {
                return false;
            };
            !framed.iter().any(|extents| extents.overlap(row_start, 24))
        });
        resolve_alias_surface_tags(&mut alias_rows);
        let design_objects = design_objects(ctx, &object_graphs)?;
        let feature_containers = feature_tree::derive(
            ctx,
            design.bytes(),
            &object_graphs,
            &entity_records,
            &catalogs,
        )?;
        let part_graph = {
            let mut graphs = object_graphs.iter().filter(|graph| {
                graph
                    .outer_container
                    .as_ref()
                    .is_some_and(|container| container.class_name == "CATPrtCont")
            });
            match (graphs.next(), graphs.next()) {
                (Some(graph), None) => Some(graph),
                _ => None,
            }
        };
        if let Some(graph) = part_graph {
            for row in &mut alias_rows {
                let Some(index) = usize::from(row.entity_record_ordinal()).checked_sub(1) else {
                    continue;
                };
                let Some(record) = graph.records.get(index) else {
                    continue;
                };
                row.object_graph = Some(graph.id.clone());
                row.object_record = Some(record.id.clone());
                row.design_object = record
                    .design_object
                    .as_ref()
                    .map(std::borrow::ToOwned::to_owned);
            }
        }
        let catalogs_by_offset = catalogs
            .iter()
            .rev()
            .map(|catalog| (catalog.byte_offset, catalog))
            .collect::<HashMap<_, _>>();
        let graphs_by_end = object_graphs
            .iter()
            .rev()
            .filter_map(|graph| Some((graph.byte_offset.checked_add(graph.byte_len)?, graph)))
            .collect::<HashMap<_, _>>();
        let mut value_blocks = Vec::new();
        for block in parsed_value_blocks {
            let Some(catalog_pos) = block.pos.checked_add(block.total_len()).map(u64_from_index)
            else {
                continue;
            };
            let Some(catalog) = catalogs_by_offset.get(&catalog_pos).copied() else {
                continue;
            };
            let object_graph = graphs_by_end.get(&u64_from_index(block.pos)).copied();
            let value = CatiaValueBlock::from_parts(block, catalog, object_graph);
            value_blocks.push(value);
        }
        let preview_images = preview_views(bytes, outer_directory.as_ref());
        let external_references = external_reference_views(&finjpl_segments);
        let consolidated_circles = consolidated_circles(bytes, consolidated_records);
        let consolidated_a5_charts = a5_chart::derive(bytes, consolidated_records)?;
        let consolidated_class61_records = class61::records(bytes, consolidated_records)?;
        let consolidated_class5b5c_records =
            consolidated_class5b5c_records(bytes, consolidated_records)?;
        let consolidated_parameter_points =
            consolidated_parameter_points(bytes, consolidated_records);
        let consolidated_chamfers =
            consolidated_chamfers(bytes, consolidated_records, &consolidated_parameter_points);
        let object_chamfers = object_chamfers(bytes);
        let consolidated_cones = consolidated_cones(bytes, consolidated_records);
        let consolidated_cylinders = consolidated_cylinders(bytes, consolidated_records);
        let consolidated_class60_records = class60::records(bytes, consolidated_records)?;
        let consolidated_line_profiles = consolidated_line_profiles(bytes, consolidated_records);
        let compact_endpoints =
            crate::families::consolidated::records::consolidated_compact_edge_endpoints_from_records(
                bytes,
                consolidated_records,
            );
        let mut consolidated_owner_packets =
            consolidated_owner_packets(bytes, consolidated_records, &compact_endpoints)?;
        resolve_owner_chart_support_aliases(&mut consolidated_owner_packets, &alias_rows);
        let consolidated_pcurves = consolidated_pcurves(bytes, consolidated_records);
        let consolidated_plane_carriers = consolidated_plane_carriers(bytes, consolidated_records);
        let consolidated_reference_lists =
            consolidated_reference_lists(bytes, consolidated_records);
        let consolidated_revolutions =
            consolidated_revolutions(bytes, consolidated_records, &consolidated_circles);
        let consolidated_rolling_ball_constructions =
            consolidated_rolling_ball_constructions(bytes, consolidated_records);
        let consolidated_spheres = consolidated_spheres(bytes, consolidated_records);
        let consolidated_tori = consolidated_tori(bytes, consolidated_records);
        let consolidated_domain_relations = domain_relation::derive(bytes, consolidated_records)?;
        let consolidated_a_class25_maps = a_class25_map::derive(bytes, consolidated_records)?;
        let zero_entity_range = container::outer_preamble_range(bytes).unwrap_or_else(|| {
            if bytes.starts_with(container::OUTER_MAGIC) {
                0..0
            } else {
                0..bytes.len()
            }
        });
        let framed_zero_entity_records =
            crate::families::zero_entity::records::zero_entity_records_in_range(
                bytes,
                zero_entity_range,
            );
        let zero_entity_records = zero_entity_records(&framed_zero_entity_records);
        let zero_entity_edge_strides = zero_entity_edge_strides(bytes, &framed_zero_entity_records);
        let zero_entity_oriented_use_pairs =
            zero_entity_oriented_use_pairs(bytes, &framed_zero_entity_records);
        let zero_entity_ownership_roots =
            zero_entity_ownership_roots(bytes, &framed_zero_entity_records)?;
        let parsed_zero_entity_support_runs =
            crate::families::zero_entity::records::zero_entity_support_runs_from_records(
                ctx,
                bytes,
                &framed_zero_entity_records,
                refusal,
            )?;
        let zero_entity_allocation_edges = zero_entity_allocation::derive(
            crate::families::zero_entity::allocation::parse(
                bytes,
                &framed_zero_entity_records,
                &parsed_zero_entity_support_runs,
            )?,
            &zero_entity_records,
        )?;
        let zero_entity_support_runs =
            zero_entity_support_runs(parsed_zero_entity_support_runs, &zero_entity_records);
        let zero_entity_vertex_incidences =
            zero_entity_vertex_incidences(bytes, &framed_zero_entity_records, &zero_entity_records);
        let consolidated_edge_nodes = consolidated_edge_nodes(
            bytes,
            consolidated_records,
            &compact_endpoints,
            &consolidated_circles,
        )?;
        let consolidated_edge_runs = consolidated_edge_runs(
            ctx,
            bytes,
            consolidated_records,
            &consolidated_pcurves,
            &consolidated_edge_nodes,
            edge_blocks,
            refusal,
        )?;
        let consolidated_vertex_identities =
            consolidated_vertex_identities(&consolidated_edge_nodes);
        let e5_curve_supports = e5_curve_support::derive(ctx, bytes)?;
        let e5_edges = e5_edge::derive(ctx, bytes)?;
        let e5_nurbs_limit_programs = e5_nurbs_limits::derive(ctx, bytes)?;
        let e5_surface_wrappers = e5_surface_wrapper::derive(ctx, bytes)?;
        let consolidated_four_reference_edges =
            four_reference_edge::derive(ctx, bytes, consolidated_records)?;
        let consolidated_rolling_ball_continuations =
            rolling_ball_continuation::derive(ctx, bytes, consolidated_records)?;
        Ok(Self {
            sampled_parameter_maps: Vec::new(),
            alias_rows,
            inline_fields,
            storage_property_members,
            catalogs,
            consolidated_circles,
            consolidated_class61_records,
            consolidated_class5b5c_records,
            consolidated_chamfers,
            object_chamfers,
            consolidated_cones,
            consolidated_cylinders,
            consolidated_a5_charts,
            consolidated_domain_relations,
            consolidated_a_class25_maps,
            consolidated_four_reference_edges,
            consolidated_edge_nodes,
            consolidated_edge_runs,
            consolidated_class60_records,
            consolidated_line_profiles,
            consolidated_owner_packets,
            consolidated_parameter_points,
            consolidated_plane_carriers,
            consolidated_pcurves,
            consolidated_reference_lists,
            consolidated_revolutions,
            consolidated_rolling_ball_constructions,
            consolidated_rolling_ball_continuations,
            consolidated_spheres,
            consolidated_tori,
            consolidated_vertex_identities,
            design_objects,
            e5_curve_supports,
            e5_edges,
            e5_nurbs_limit_programs,
            e5_surface_wrappers,
            entity_records,
            external_references,
            feature_containers,
            finjpl_segments,
            legacy_entity_runs,
            object_graphs,
            preview_images,
            value_blocks,
            zero_entity_allocation_edges,
            zero_entity_edge_strides,
            zero_entity_oriented_use_pairs,
            zero_entity_ownership_roots,
            zero_entity_records,
            zero_entity_support_runs,
            zero_entity_vertex_incidences,
        })
    }

    /// Store this namespace while moving child arenas out of their typed owners.
    pub(crate) fn store_owned(
        self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut cadmpeg_ir::NativeNamespace,
    ) -> Result<(), cadmpeg_ir::NativeConvertError> {
        let projection = CatiaArenaProjection::from_owned(self);
        store_projection(ctx, &projection, namespace)
    }

    /// Store only the records whose identity `referenced` holds, and return
    /// the number stored and the number of records this namespace holds.
    pub(crate) fn store_referenced(
        self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut cadmpeg_ir::NativeNamespace,
        referenced: &HashSet<&str, cadmpeg_ir::index::FastBuildHasher>,
    ) -> Result<(usize, usize), cadmpeg_ir::NativeConvertError> {
        let mut projection = CatiaArenaProjection::from_owned(self);
        let held = projection.record_count();
        projection.retain_identities(|id| referenced.contains(id));
        store_projection(ctx, &projection, namespace)?;
        Ok((projection.record_count(), held))
    }
}

#[cfg(test)]
mod test_only;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod consolidated_cylinder_tests {
    use super::consolidated_cylinders;

    #[test]
    fn cylinder_stream_yields_one_standalone_cylinder() {
        let bytes = crate::test_support::test_b2::b2_cylinder_stream();
        let records = crate::wire::records::consolidated_records(&bytes);
        let cylinders = consolidated_cylinders(&bytes, &records);
        assert_eq!(cylinders.len(), 1);
    }
}

#[cfg(test)]
mod consolidated_pcurve_tests {

    #[test]
    fn a5_pcurve_stream_yields_one_two_point_pcurve() {
        let bytes = crate::test_support::test_a5a8::a5_pcurve_stream();
        let records = crate::wire::records::consolidated_records(&bytes);
        let pcurves = super::consolidated_pcurves(&bytes, &records);
        assert_eq!(pcurves.len(), 1);
        assert_eq!(pcurves[0].points.len(), 2);
    }
}
