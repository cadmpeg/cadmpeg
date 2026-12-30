// SPDX-License-Identifier: Apache-2.0
//! JT display-model record extractors and their record types.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod admission;
#[cfg(test)]
mod document_admission_tests;
#[cfg(test)]
mod index_admission_tests;
#[cfg(test)]
mod segment_admission_tests;

use cadmpeg_core::decode::unique_index;
use cadmpeg_core::error::readable;
use cadmpeg_ir::native::bytes::NativeBytes;

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::Hash;

use serde::{Deserialize, Serialize};

use crate::container::Container;
use cadmpeg_core::CodecError;

use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_jt::container::{
    parse_file_header, ByteOrder, JtCompressionEnvelope, JtSegmentType, TOC_ENTRY_LEN_PRE_V10,
};
use cadmpeg_jt::elements::{
    decode_raw_u32_vec, jt9_topology_packet_frames, jt_rgba_from_wire, parse_base_node_body,
    parse_element_sequence, parse_jt9_geometric_transform_body, parse_jt9_group_node_body,
    parse_jt9_instance_node_body, parse_jt9_late_loaded_property_atom_body,
    parse_jt9_material_body, parse_jt9_partition_node_body, parse_jt9_range_lod_node_body,
    parse_jt9_string_property_atom_body, parse_jt9_tri_strip_lod_header,
    parse_jt9_tri_strip_shape_node_body, read_object_ids, Jt9TriStripLodHeader, JtArea, JtBounds,
    JtMaterialVersion, JtPartitionBounds, JtPartitionBox, JtRangeLimits, JtShininess,
    JtTransformMatrix, JtVertexVersion, ParsedJtElement, GEOMETRIC_TRANSFORM_TYPE,
    INSTANCE_NODE_TYPE, JT9_SEGMENT_TAIL, LATE_LOADED_PROPERTY_ATOM_TYPE, MATERIAL_ATTRIBUTE_TYPE,
    PARTITION_NODE_TYPE, PREFIX_PACKET_COUNT, RANGE_LOD_NODE_TYPE, SHAPE_IMPLEMENTATION_KEY,
    SPLIT_PACKET_COUNT, STRING_PROPERTY_ATOM_TYPE, TRI_STRIP_LOD_TYPE, TRI_STRIP_SHAPE_NODE_TYPE,
};
use cadmpeg_jt::packet_role::{TopologyContext, TopologyPacketRole};
use cadmpeg_jt::packets::{
    decode_int32_cdp2, decode_vertex_colors, decode_vertex_coordinates, decode_vertex_flags,
    decode_vertex_normals, decode_vertex_texture_coordinates, unpack_predictor,
    ArithmeticWorkBound, DecodedVertexArray, Predictor, QuantizedRange,
};
use cadmpeg_jt::topology::{self, AttributeMaskLanes, Polygon, SplitLanes};
use cadmpeg_jt::version::JtVersionField;

use crate::loss::NxLossCode;
use cadmpeg_container::compression::inflate_zlib_exact_owned;
use cadmpeg_core::bytes::{assemble_f32_le, assemble_u32_le, assemble_u64_le};
use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteBinary32, FiniteReal, PositiveReal, UnitBinary32};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{Tessellation, TessellationChannel};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{topology::Color, SourceObjectAssociation};

use std::num::NonZeroU64;

use cadmpeg_core::nonempty::NonEmpty;

fn jt_tessellation_id(
    offset: u64,
    object_id: u32,
    path: Option<&str>,
) -> Result<cadmpeg_ir::ids::TessellationId, CodecError> {
    let id = match path {
        Some(path) => format!("nx:display-jt:tessellation#{offset}-{object_id}-path-{path}"),
        None => format!("nx:display-jt:tessellation#{offset}-{object_id}"),
    };
    cadmpeg_ir::ids::TessellationId::mint(id)
        .map_err(|error| CodecError::malformed(format_args!("display-jt tessellation: {error}")))
}

/// Per-document reasons an embedded JT document was not read or was read only in part.
#[derive(Debug, Default)]
pub(super) struct DisplayJtUnreadReasons(BTreeMap<String, Vec<String>>);

impl DisplayJtUnreadReasons {
    pub(super) fn note(&mut self, document_id: impl Into<String>, reason: impl Into<String>) {
        let reason = reason.into();
        let reasons = self.0.entry(document_id.into()).or_default();
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }

    pub(super) fn losses(&self) -> Vec<LossNote> {
        self.0
            .iter()
            .map(|(document_id, reasons)| {
                NxLossCode::DisplayJtUnread.note(format!(
                    "Embedded DisplayJT document {document_id} was not fully read: {}.",
                    reasons.join(", ")
                ))
            })
            .collect()
    }
}

pub(super) type DisplayJtInflations = BTreeMap<(u64, usize), DisplayJtInflation>;

pub(super) struct DisplayJtInflation {
    bytes: Vec<u8>,
    charges: cadmpeg_core::decode::DecodeTrace,
    sequence: OnceCell<Option<(Vec<ParsedJtElement>, usize)>>,
}

impl DisplayJtInflation {
    fn elements(&self) -> Option<(&[ParsedJtElement], usize)> {
        self.sequence
            .get_or_init(|| parse_element_sequence(&self.bytes))
            .as_ref()
            .map(|(elements, end)| (elements.as_slice(), *end))
    }
}

fn inflate_display_jt<'a>(
    cache: &'a mut DisplayJtInflations,
    offset: u64,
    ctx: &DecodeContext<'_>,
    member: View<'_>,
) -> Result<Option<&'a DisplayJtInflation>, CodecError> {
    let key = (offset, member.window().len());
    let entry = match cache.entry(key) {
        std::collections::btree_map::Entry::Occupied(hit)
            if ctx.accept_trace(&hit.get().charges) =>
        {
            return Ok(Some(hit.into_mut()));
        }
        entry => entry,
    };
    let (result, charges) = ctx.record_trace(|| {
        inflate_zlib_exact_owned(ctx, member, cadmpeg_core::decode::ExpandSpec::Unknown)
    });
    let Some(buffer) = readable(result.map_err(CodecError::from))? else {
        return Ok(None);
    };
    Ok(Some(entry.or_insert(DisplayJtInflation {
        bytes: buffer,
        charges,
        sequence: OnceCell::new(),
    })))
}

fn inflate_display_jt_segment<'a>(
    cache: &'a mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    segment: &DisplayJtSegment,
) -> Result<Option<&'a DisplayJtInflation>, CodecError> {
    let Some(bytes) =
        container.bounded_entry_bytes(segment.source_offset, u64::from(segment.segment_byte_len))
    else {
        return Ok(None);
    };
    let Some(compressed) = bytes.get(33..) else {
        return Ok(None);
    };
    let Some(member) = segment
        .source_offset
        .checked_add(33)
        .and_then(cadmpeg_core::decode::index_from_u64)
        .and_then(|start| {
            start
                .checked_add(compressed.len())
                .and_then(|end| container.data.view().child(start, end))
        })
    else {
        return Ok(None);
    };
    inflate_display_jt(cache, segment.source_offset, ctx, member)
}

/// Outer index of the embedded JT display-model stream.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DisplayJtIndexWire")]
pub(super) struct DisplayJtIndex {
    /// Globally unique index identity.
    pub(super) id: String,
    /// Serialized index version.
    version: u32,
    /// Indexed document rows in serialized order.
    rows: NonEmpty<DisplayJtIndexRow>,
    /// Absolute source offset of the `DisplayJT` payload.
    pub(super) source_offset: u64,
}

impl DisplayJtIndex {
    fn new(
        id: String,
        version: u32,
        rows: Vec<DisplayJtIndexRow>,
        source_offset: u64,
    ) -> Result<Self, &'static str> {
        u32::try_from(rows.len()).map_err(|_| "rows: count exceeds u32")?;
        let rows = NonEmpty::from_admitted_vec(rows).ok_or("rows: at least one row is required")?;
        Ok(Self {
            id,
            version,
            rows,
            source_offset,
        })
    }

    fn declared_count(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn rows(&self) -> impl Iterator<Item = &DisplayJtIndexRow> {
        self.rows.iter()
    }
}

struct DisplayJtIndexRows<'a>(&'a NonEmpty<DisplayJtIndexRow>);

impl Serialize for DisplayJtIndexRows<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter())
    }
}

#[derive(Serialize)]
struct DisplayJtIndexRef<'a> {
    id: &'a str,
    version: u32,
    declared_count: usize,
    rows: DisplayJtIndexRows<'a>,
    source_offset: u64,
}

impl Serialize for DisplayJtIndex {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DisplayJtIndexRef {
            id: &self.id,
            version: self.version,
            declared_count: self.declared_count(),
            rows: DisplayJtIndexRows(&self.rows),
            source_offset: self.source_offset,
        }
        .serialize(serializer)
    }
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct DisplayJtIndexWire {
    id: String,
    version: u32,
    declared_count: usize,
    rows: Vec<DisplayJtIndexRow>,
    source_offset: u64,
}

#[cfg(test)]
impl From<DisplayJtIndex> for DisplayJtIndexWire {
    fn from(value: DisplayJtIndex) -> Self {
        let declared_count = value.declared_count();
        Self {
            id: value.id,
            version: value.version,
            declared_count,
            rows: value.rows.into_iter().collect(),
            source_offset: value.source_offset,
        }
    }
}

impl TryFrom<DisplayJtIndexWire> for DisplayJtIndex {
    type Error = &'static str;

    fn try_from(wire: DisplayJtIndexWire) -> Result<Self, Self::Error> {
        if wire.declared_count != wire.rows.len() {
            return Err("declared_count: count must match rows");
        }
        Self::new(wire.id, wire.version, wire.rows, wire.source_offset)
    }
}

/// One physical-header offset and associated value in a `DisplayJT` index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native) struct DisplayJtIndexRow {
    /// Globally unique row identity.
    pub(super) id: String,
    /// Zero-based row index.
    ordinal: u32,
    /// Payload-relative physical JT-header offset.
    header_offset: u32,
    /// Nonzero serialized row value whose semantic role is unassigned.
    value: NonZeroU64,
    /// Absolute source offset of the row.
    pub(super) source_offset: u64,
}

/// One bounded embedded JT document and its table of contents.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DisplayJtDocumentWire")]
pub(in crate::native) struct DisplayJtDocument {
    /// Globally unique document identity.
    pub(super) id: String,
    /// Owning outer-index row.
    index_row: String,
    /// Exact admitted 80-byte version field.
    version: JtVersionField,
    /// Payload-relative table-of-contents offset.
    toc_offset: u32,
    /// Exact 16-byte logical scene-graph segment identifier.
    lsg_segment_id: NativeBytes<[u8; 16]>,
    /// Ordered table-of-contents entries.
    pub(super) toc_entries: Vec<DisplayJtTocEntry>,
    /// Physical byte length ending at the next indexed header or stream boundary.
    physical_byte_len: u64,
    /// Absolute source offset of the JT version field.
    pub(super) source_offset: u64,
}

#[derive(Serialize)]
struct DisplayJtDocumentRef<'a> {
    id: &'a str,
    index_row: &'a str,
    version_field: &'a str,
    format_major: u16,
    format_minor: u16,
    byte_order: u8,
    toc_offset: u32,
    lsg_segment_id: NativeBytes<&'a [u8]>,
    toc_entries: &'a [DisplayJtTocEntry],
    physical_byte_len: u64,
    source_offset: u64,
}

impl Serialize for DisplayJtDocument {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DisplayJtDocumentRef {
            id: &self.id,
            index_row: &self.index_row,
            version_field: self.version.as_str(),
            format_major: self.version.major(),
            format_minor: self.version.minor(),
            byte_order: 0,
            toc_offset: self.toc_offset,
            lsg_segment_id: (&self.lsg_segment_id).into(),
            toc_entries: &self.toc_entries,
            physical_byte_len: self.physical_byte_len,
            source_offset: self.source_offset,
        }
        .serialize(serializer)
    }
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct DisplayJtDocumentWire {
    id: String,
    index_row: String,
    version_field: String,
    format_major: u16,
    format_minor: u16,
    byte_order: u8,
    toc_offset: u32,
    lsg_segment_id: NativeBytes<[u8; 16]>,
    toc_entries: Vec<DisplayJtTocEntry>,
    physical_byte_len: u64,
    source_offset: u64,
}

#[cfg(test)]
impl From<DisplayJtDocument> for DisplayJtDocumentWire {
    fn from(value: DisplayJtDocument) -> Self {
        let format_major = value.version.major();
        let format_minor = value.version.minor();
        Self {
            id: value.id,
            index_row: value.index_row,
            version_field: value.version.into_string(),
            format_major,
            format_minor,
            byte_order: 0,
            toc_offset: value.toc_offset,
            lsg_segment_id: (value.lsg_segment_id),
            toc_entries: value.toc_entries,
            physical_byte_len: value.physical_byte_len,
            source_offset: value.source_offset,
        }
    }
}

impl TryFrom<DisplayJtDocumentWire> for DisplayJtDocument {
    type Error = &'static str;
    fn try_from(wire: DisplayJtDocumentWire) -> Result<Self, Self::Error> {
        if wire.byte_order != 0 {
            return Err("DisplayJtDocument.byte_order must be 0");
        }
        let version = JtVersionField::new(wire.version_field)?;
        if wire.format_major != version.major() || wire.format_minor != version.minor() {
            return Err("DisplayJtDocument.format_major/format_minor disagree with version_field");
        }
        Ok(Self {
            id: wire.id,
            index_row: wire.index_row,
            version,
            toc_offset: wire.toc_offset,
            lsg_segment_id: (wire.lsg_segment_id),
            toc_entries: wire.toc_entries,
            physical_byte_len: wire.physical_byte_len,
            source_offset: wire.source_offset,
        })
    }
}

/// One fixed-width entry in an embedded JT document table of contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native) struct DisplayJtTocEntry {
    /// Globally unique TOC-entry identity.
    pub(super) id: String,
    /// Zero-based serialized entry order.
    ordinal: u32,
    /// Exact 16-byte segment identifier.
    segment_id: NativeBytes<[u8; 16]>,
    /// Document-relative segment offset.
    segment_offset: u32,
    /// Physical segment byte length.
    segment_byte_len: u32,
    /// Exact four-byte segment attribute field.
    attributes: NativeBytes<[u8; 4]>,
    /// Absolute source offset of the TOC entry.
    pub(super) source_offset: u64,
}

/// One physically bounded segment in an embedded JT document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayJtSegment {
    /// Globally unique segment identity.
    pub(super) id: String,
    /// Owning JT document.
    document: String,
    /// Owning table-of-contents entry.
    toc_entry: String,
    /// Exact 16-byte segment identifier.
    segment_id: NativeBytes<[u8; 16]>,
    /// Segment type repeated by the table-of-contents attribute word.
    segment_type: u32,
    /// Physical segment byte length, including its 24-byte header.
    segment_byte_len: u32,
    /// SHA-256 of the bytes following the segment header.
    payload_sha256: Sha256Digest,
    /// Complete compressed-data envelope when the payload is compressed.
    compression: Option<DisplayJtCompression>,
    /// Absolute source offset of the segment header.
    pub(super) source_offset: u64,
}

/// Validated compressed-data envelope following a JT segment header.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DisplayJtCompressionWire")]
struct DisplayJtCompression {
    envelope: JtCompressionEnvelope,
    /// SHA-256 of the completely inflated payload.
    inflated_sha256: Sha256Digest,
}

#[derive(Serialize)]
struct DisplayJtCompressionRef<'a> {
    flag: u32,
    compressed_data_byte_len: u32,
    algorithm: u8,
    compressed_byte_len: u32,
    inflated_sha256: &'a Sha256Digest,
}

impl Serialize for DisplayJtCompression {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let compressed_data_byte_len = self
            .envelope
            .compressed_byte_len
            .checked_add(1_u32)
            .ok_or_else(|| {
                serde::ser::Error::custom(
                    "DisplayJtCompression.compressed_data_byte_len overflows u32",
                )
            })?;
        DisplayJtCompressionRef {
            flag: 2,
            compressed_data_byte_len,
            algorithm: 2,
            compressed_byte_len: self.envelope.compressed_byte_len,
            inflated_sha256: &self.inflated_sha256,
        }
        .serialize(serializer)
    }
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct DisplayJtCompressionWire {
    flag: u32,
    compressed_data_byte_len: u32,
    algorithm: u8,
    compressed_byte_len: u32,
    inflated_sha256: Sha256Digest,
}

impl TryFrom<DisplayJtCompressionWire> for DisplayJtCompression {
    type Error = &'static str;
    fn try_from(wire: DisplayJtCompressionWire) -> Result<Self, Self::Error> {
        let envelope = JtCompressionEnvelope::try_new_zlib(
            wire.flag,
            wire.compressed_data_byte_len,
            wire.algorithm,
            wire.compressed_byte_len,
        )?;
        Ok(Self {
            envelope,
            inflated_sha256: wire.inflated_sha256,
        })
    }
}

#[cfg(test)]
impl From<DisplayJtCompression> for DisplayJtCompressionWire {
    fn from(value: DisplayJtCompression) -> Self {
        Self {
            flag: 2,
            compressed_data_byte_len: value.envelope.compressed_byte_len + 1,
            algorithm: 2,
            compressed_byte_len: value.envelope.compressed_byte_len,
            inflated_sha256: value.inflated_sha256,
        }
    }
}

/// One length-bounded object element in a JT shape-LOD segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayJtShapeLodElement {
    /// Globally unique element identity.
    pub(super) id: String,
    /// Owning type-7 segment.
    segment: String,
    /// Zero-based serialized element order.
    ordinal: u32,
    /// Exact 16-byte object-type identifier.
    object_type_id: NativeBytes<[u8; 16]>,
    /// Fixed shape-LOD base type marker (`4`).
    object_base_type: super::ConstU8<4>,
    /// Serialized object identifier.
    object_id: u32,
    /// Bytes following the common element header.
    body_byte_len: u32,
    /// SHA-256 of the bytes following the common element header.
    body_sha256: Sha256Digest,
    /// Absolute source offset of the element length.
    pub(super) source_offset: u64,
}

/// Fixed version and binding header of a JT 9 tri-strip shape-LOD element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayJtTriStripLodHeader {
    /// Globally unique header identity.
    pub(super) id: String,
    /// Owning shape-LOD element.
    element: String,
    /// Base shape-LOD data version.
    base_version: u16,
    /// Vertex shape-LOD data version.
    vertex_version: u16,
    /// Packed vertex-channel binding mask.
    vertex_bindings: u64,
    /// Topological mesh LOD data version.
    topological_mesh_version: u16,
    /// Serialized object identifier shared by the vertex records.
    vertex_records_object_id: u32,
    /// Compressed topological-mesh representation version.
    compressed_lod_version: u16,
    /// Bytes following the fixed header.
    compressed_representation_byte_len: u32,
    /// SHA-256 of the bytes following the fixed header.
    compressed_representation_sha256: Sha256Digest,
    /// Absolute source offset of the fixed header.
    pub(super) source_offset: u64,
}

/// Decoded context-zero face-degree symbols from a JT topological mesh.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayJtInitialFaceDegreeSymbols {
    /// Globally unique symbol-vector identity.
    pub(super) id: String,
    /// Owning tri-strip shape-LOD element.
    element: String,
    /// Decoded symbols in topology-coder visit order.
    degrees: Vec<i32>,
    /// Complete compressed-packet byte length.
    packet_byte_len: u32,
    /// SHA-256 of the complete compressed packet.
    packet_sha256: Sha256Digest,
    /// Absolute source offset of the compressed packet.
    pub(super) source_offset: u64,
}

/// One structurally bounded compressed topology vector in a JT 9 mesh.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DisplayJtTopologyPacket {
    /// Stable semantic lane name.
    role: TopologyPacketRole,
    /// Number of values represented by the packet.
    value_count: u32,
    /// Serialized compression codec identifier; zero denotes an empty vector.
    codec: u8,
    /// Complete packet length in bytes.
    byte_len: u32,
    /// Digest of the complete packet bytes.
    sha256: Sha256Digest,
    /// Mesh-representation-relative packet offset.
    representation_offset: u32,
    /// Reconstructed primal values when the packet codec is decoded.
    values: Option<Vec<i32>>,
}

/// Complete compressed-topology envelope preceding JT 9 vertex records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayJtTopologyPacketSequence {
    /// Globally unique sequence identity.
    pub(super) id: String,
    /// Owning tri-strip shape-LOD element.
    element: String,
    /// Ordered topology vectors.
    packets: Vec<DisplayJtTopologyPacket>,
    /// Integrity hash serialized after the topology vectors.
    composite_hash: u32,
    /// Total topology-envelope length including the hash.
    topology_byte_len: u32,
    /// Absolute source offset of the compressed representation.
    pub(super) source_offset: u64,
}

/// Polygon connectivity reconstructed from one JT topological dual mesh.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DisplayJtPolygonMeshWire")]
pub(super) struct DisplayJtPolygonMesh {
    /// Globally unique polygon-mesh identity.
    pub(super) id: String,
    /// Owning topology packet sequence.
    topology: String,
    /// Coordinate-array header indexed by the polygons.
    coordinate_header: String,
    /// Ordered polygons with paired coordinate and attribute indices.
    polygons: Vec<Polygon>,
    /// Absolute source offset of the topology packet sequence.
    pub(super) source_offset: u64,
}

struct PolygonVertices<'a>(&'a [Polygon]);
struct PolygonAttributes<'a>(&'a [Polygon]);
struct PolygonVertexRow<'a>(&'a [(u32, Option<u32>)]);
struct PolygonAttributeRow<'a>(&'a [(u32, Option<u32>)]);

impl Serialize for PolygonVertices<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            self.0
                .iter()
                .map(|polygon| PolygonVertexRow(&polygon.corners)),
        )
    }
}

impl Serialize for PolygonAttributes<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            self.0
                .iter()
                .map(|polygon| PolygonAttributeRow(&polygon.corners)),
        )
    }
}

impl Serialize for PolygonVertexRow<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|(vertex, _)| vertex))
    }
}

impl Serialize for PolygonAttributeRow<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|(_, attribute)| attribute))
    }
}

impl Serialize for DisplayJtPolygonMesh {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut wire = serializer.serialize_struct("DisplayJtPolygonMeshWire", 8)?;
        wire.serialize_field("id", &self.id)?;
        wire.serialize_field("topology", &self.topology)?;
        wire.serialize_field("coordinate_header", &self.coordinate_header)?;
        wire.serialize_field("polygons", &PolygonVertices(&self.polygons))?;
        wire.serialize_field(
            "vertex_attribute_indices",
            &PolygonAttributes(&self.polygons),
        )?;
        wire.serialize_field("polygon_groups", &PolygonGroups(&self.polygons))?;
        wire.serialize_field("polygon_flags", &PolygonFlags(&self.polygons))?;
        wire.serialize_field("source_offset", &self.source_offset)?;
        wire.end()
    }
}

struct PolygonGroups<'a>(&'a [Polygon]);
struct PolygonFlags<'a>(&'a [Polygon]);

impl Serialize for PolygonGroups<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|polygon| &polygon.group))
    }
}

impl Serialize for PolygonFlags<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|polygon| &polygon.flags))
    }
}

#[derive(Serialize, Deserialize)]
struct DisplayJtPolygonMeshWire {
    id: String,
    topology: String,
    coordinate_header: String,
    polygons: Vec<Vec<u32>>,
    vertex_attribute_indices: Vec<Vec<Option<u32>>>,
    polygon_groups: Vec<i32>,
    polygon_flags: Vec<u16>,
    source_offset: u64,
}
impl TryFrom<DisplayJtPolygonMeshWire> for DisplayJtPolygonMesh {
    type Error = &'static str;
    fn try_from(wire: DisplayJtPolygonMeshWire) -> Result<Self, Self::Error> {
        let count = wire.polygons.len();
        if wire.vertex_attribute_indices.len() != count
            || wire.polygon_groups.len() != count
            || wire.polygon_flags.len() != count
        {
            return Err("polygons/vertex_attribute_indices/polygon_groups/polygon_flags: lengths must agree");
        }
        let polygons = wire
            .polygons
            .into_iter()
            .zip(wire.vertex_attribute_indices)
            .zip(wire.polygon_groups)
            .zip(wire.polygon_flags)
            .map(|(((vertices, attributes), group), flags)| {
                if vertices.len() != attributes.len() {
                    return Err("polygon vertices and attributes: corner counts must agree");
                }
                Ok(Polygon {
                    corners: vertices.into_iter().zip(attributes).collect(),
                    group,
                    flags,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            id: wire.id,
            topology: wire.topology,
            coordinate_header: wire.coordinate_header,
            polygons,
            source_offset: wire.source_offset,
        })
    }
}
#[cfg(test)]
impl From<DisplayJtPolygonMesh> for DisplayJtPolygonMeshWire {
    fn from(value: DisplayJtPolygonMesh) -> Self {
        let mut polygons = Vec::with_capacity(value.polygons.len());
        let mut vertex_attribute_indices = Vec::with_capacity(value.polygons.len());
        let mut polygon_groups = Vec::with_capacity(value.polygons.len());
        let mut polygon_flags = Vec::with_capacity(value.polygons.len());
        for polygon in value.polygons {
            let (vertices, attributes) = polygon.corners.into_iter().unzip();
            polygons.push(vertices);
            vertex_attribute_indices.push(attributes);
            polygon_groups.push(polygon.group);
            polygon_flags.push(polygon.flags);
        }
        Self {
            id: value.id,
            topology: value.topology,
            coordinate_header: value.coordinate_header,
            polygons,
            vertex_attribute_indices,
            polygon_groups,
            polygon_flags,
            source_offset: value.source_offset,
        }
    }
}

/// Fixed header of the vertex records following a JT 9 topology envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayJtCompressedVertexRecordsHeader {
    /// Globally unique header identity.
    pub(super) id: String,
    /// Owning tri-strip shape-LOD element.
    element: String,
    /// Packed vertex-channel binding mask.
    vertex_bindings: u64,
    /// Quantization bits per vertex coordinate component.
    vertex_quantization_bits: u8,
    /// Normal quantization factor.
    normal_quantization_factor: u8,
    /// Quantization bits per texture-coordinate component.
    texture_quantization_bits: u8,
    /// Quantization bits per color component.
    color_quantization_bits: u8,
    /// Number of unique topological vertices.
    topological_vertex_count: u32,
    /// Number of vertex-attribute records.
    vertex_attribute_count: u32,
    /// Remaining compressed vertex-array length.
    compressed_arrays_byte_len: u32,
    /// Digest of the remaining compressed vertex arrays.
    compressed_arrays_sha256: Sha256Digest,
    /// Absolute source offset of this header.
    pub(super) source_offset: u64,
}

/// Fixed quantization envelope of a JT 9 compressed coordinate array.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct DisplayJtVertexCoordinateArrayHeader {
    /// Globally unique header identity.
    pub(super) id: String,
    /// Owning tri-strip shape-LOD element.
    element: String,
    /// Number of unique coordinate records.
    unique_vertex_count: u32,
    /// Number of coordinate components per record.
    component_count: u8,
    /// Inclusive component ranges as minimum and maximum pairs for X, Y, and Z.
    component_ranges: [QuantizedRange; 3],
    /// Quantization bits for X, Y, and Z.
    component_quantization_bits: NativeBytes<[u8; 3]>,
    /// Remaining compressed component-data length.
    compressed_components_byte_len: u32,
    /// Digest of the remaining compressed component data.
    compressed_components_sha256: Sha256Digest,
    /// Absolute source offset of this header.
    pub(super) source_offset: u64,
}

/// Model-space coordinates decoded from one JT 9 vertex array.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct DisplayJtVertexCoordinates {
    /// Globally unique coordinate-array identity.
    pub(super) id: String,
    /// Owning coordinate-array header.
    header: String,
    /// XYZ coordinates in the JT model's serialized metre unit.
    points_m: Vec<[FiniteBinary32; 3]>,
    /// Combined hash serialized after the component vectors.
    coordinate_hash: u32,
    /// Complete byte length of the component packets and hash.
    byte_len: u32,
    /// Absolute source offset of the first component packet.
    pub(super) source_offset: u64,
}

/// Normal vectors decoded from one JT 9 vertex-attribute array.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct DisplayJtVertexNormals {
    /// Globally unique normal-array identity.
    pub(super) id: String,
    /// Owning compressed vertex-record header.
    vertex_records_header: String,
    /// Ordered unit normal vectors in attribute-record order.
    normals: Vec<[FiniteBinary32; 3]>,
    /// Combined hash serialized after the component vectors.
    normal_hash: u32,
    /// Complete byte length of the normal-array header, packets, and hash.
    byte_len: u32,
    /// Absolute source offset of the normal-array count.
    pub(super) source_offset: u64,
}

/// Colors decoded from one JT 9 vertex-attribute array.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct DisplayJtVertexColors {
    /// Globally unique color-array identity.
    pub(super) id: String,
    /// Owning compressed vertex-record header.
    vertex_records_header: String,
    /// Ordered RGBA colors in vertex-attribute record order.
    colors: Vec<[FiniteBinary32; 4]>,
    /// Combined hash serialized after the component vectors.
    color_hash: u32,
    /// Complete byte length of the color-array header, packets, and hash.
    byte_len: u32,
    /// Absolute source offset of the color-array count.
    pub(super) source_offset: u64,
}

/// One decoded JT 9 vertex texture-coordinate channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct DisplayJtVertexTextureCoordinates {
    /// Globally unique channel identity.
    pub(super) id: String,
    /// Owning compressed vertex-record header.
    vertex_records_header: String,
    /// Zero-based texture-coordinate channel selected by the binding nibble.
    channel: u8,
    /// Ordered component vectors in vertex-attribute record order.
    values: Vec<Vec<FiniteBinary32>>,
    /// Combined hash serialized after the component vectors.
    texture_coordinate_hash: u32,
    /// Complete byte length of the array header, packets, and hash.
    byte_len: u32,
    /// Absolute source offset of the texture-coordinate count.
    pub(super) source_offset: u64,
}

/// One decoded JT 9 vertex-flag array.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayJtVertexFlags {
    /// Globally unique flag-array identity.
    pub(super) id: String,
    /// Owning compressed vertex-record header.
    vertex_records_header: String,
    /// Ordered zero-or-one flag values in vertex-attribute record order.
    values: Vec<u32>,
    /// Complete byte length of the count and compressed packet.
    byte_len: u32,
    /// Absolute source offset of the vertex-flag count.
    pub(super) source_offset: u64,
}

/// Complete JT 9 tri-strip shape node controlling one late-loaded mesh.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "DisplayJtTriStripShapeNodeWire")]
pub(super) struct DisplayJtTriStripShapeNode {
    /// Globally unique shape-node identity.
    pub(super) id: String,
    /// Owning common node-data record.
    base_node: String,
    /// Serialized node object identifier.
    object_id: u32,
    /// Reserved model-coordinate bounds.
    reserved_bounds: JtBounds,
    /// Untransformed model-coordinate bounds.
    untransformed_bounds: JtBounds,
    /// Surface area in normalized coordinate space.
    area: JtArea,
    /// Minimum and maximum vertex counts.
    vertex_count_range: [i32; 2],
    /// Minimum and maximum scene-node counts.
    node_count_range: [i32; 2],
    /// Minimum and maximum polygon counts.
    polygon_count_range: [i32; 2],
    /// Expected in-memory byte size of the late-loaded LOD.
    memory_byte_len: u32,
    /// Qualitative compression level in the inclusive range zero through one.
    compression_level: UnitBinary32,
    /// Vertex-shape data version.
    vertex_version: JtVertexVersion,
    /// Packed vertex-channel binding mask.
    vertex_bindings: u64,
    /// Quantization bits per vertex coordinate component.
    vertex_quantization_bits: u8,
    /// Normal quantization factor.
    normal_quantization_factor: u8,
    /// Quantization bits per texture-coordinate component.
    texture_quantization_bits: u8,
    /// Quantization bits per color component.
    color_quantization_bits: u8,
    /// Absolute source offset of the owning compressed envelope.
    pub(super) source_offset: u64,
}

impl Serialize for DisplayJtTriStripShapeNode {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (vertex_version, version_2_vertex_bindings) = self.vertex_version.into_wire();
        DisplayJtTriStripShapeNodeWire {
            id: self.id.as_str(),
            base_node: self.base_node.as_str(),
            object_id: self.object_id,
            reserved_bounds: self.reserved_bounds.get(),
            untransformed_bounds: self.untransformed_bounds.get(),
            area: self.area.get(),
            vertex_count_range: self.vertex_count_range,
            node_count_range: self.node_count_range,
            polygon_count_range: self.polygon_count_range,
            memory_byte_len: self.memory_byte_len,
            compression_level: self.compression_level.get(),
            vertex_version,
            vertex_bindings: self.vertex_bindings,
            vertex_quantization_bits: self.vertex_quantization_bits,
            normal_quantization_factor: self.normal_quantization_factor,
            texture_quantization_bits: self.texture_quantization_bits,
            color_quantization_bits: self.color_quantization_bits,
            version_2_vertex_bindings,
            source_offset: self.source_offset,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
struct DisplayJtTriStripShapeNodeWire<S = String> {
    id: S,
    base_node: S,
    object_id: u32,
    reserved_bounds: [[f32; 3]; 2],
    untransformed_bounds: [[f32; 3]; 2],
    area: f32,
    vertex_count_range: [i32; 2],
    node_count_range: [i32; 2],
    polygon_count_range: [i32; 2],
    memory_byte_len: u32,
    compression_level: f32,
    vertex_version: u16,
    vertex_bindings: u64,
    vertex_quantization_bits: u8,
    normal_quantization_factor: u8,
    texture_quantization_bits: u8,
    color_quantization_bits: u8,
    version_2_vertex_bindings: Option<u64>,
    source_offset: u64,
}
impl TryFrom<DisplayJtTriStripShapeNodeWire> for DisplayJtTriStripShapeNode {
    type Error = &'static str;
    fn try_from(wire: DisplayJtTriStripShapeNodeWire) -> Result<Self, Self::Error> {
        let vertex_version =
            JtVertexVersion::try_from((wire.vertex_version, wire.version_2_vertex_bindings))?;
        Ok(Self {
            id: wire.id,
            base_node: wire.base_node,
            object_id: wire.object_id,
            reserved_bounds: wire.reserved_bounds.try_into()?,
            untransformed_bounds: wire.untransformed_bounds.try_into()?,
            area: wire.area.try_into()?,
            vertex_count_range: wire.vertex_count_range,
            node_count_range: wire.node_count_range,
            polygon_count_range: wire.polygon_count_range,
            memory_byte_len: wire.memory_byte_len,
            compression_level: UnitBinary32::try_from(wire.compression_level).map_err(|_| {
                "DisplayJtTriStripShapeNode.compression_level: expected a finite fraction in 0..=1"
            })?,
            vertex_version,
            vertex_bindings: wire.vertex_bindings,
            vertex_quantization_bits: wire.vertex_quantization_bits,
            normal_quantization_factor: wire.normal_quantization_factor,
            texture_quantization_bits: wire.texture_quantization_bits,
            color_quantization_bits: wire.color_quantization_bits,
            source_offset: wire.source_offset,
        })
    }
}
#[cfg(test)]
impl From<DisplayJtTriStripShapeNode> for DisplayJtTriStripShapeNodeWire {
    fn from(value: DisplayJtTriStripShapeNode) -> Self {
        let (vertex_version, version_2_vertex_bindings) = value.vertex_version.into_wire();
        Self {
            id: value.id,
            base_node: value.base_node,
            object_id: value.object_id,
            reserved_bounds: value.reserved_bounds.into(),
            untransformed_bounds: value.untransformed_bounds.into(),
            area: value.area.get(),
            vertex_count_range: value.vertex_count_range,
            node_count_range: value.node_count_range,
            polygon_count_range: value.polygon_count_range,
            memory_byte_len: value.memory_byte_len,
            compression_level: value.compression_level.into(),
            vertex_version,
            vertex_bindings: value.vertex_bindings,
            vertex_quantization_bits: value.vertex_quantization_bits,
            normal_quantization_factor: value.normal_quantization_factor,
            texture_quantization_bits: value.texture_quantization_bits,
            color_quantization_bits: value.color_quantization_bits,
            version_2_vertex_bindings,
            source_offset: value.source_offset,
        }
    }
}

/// Byte length of a compressed JT element body bounded so the 21-byte header fits in `u32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
struct JtCompressedBodyLen(u32);

impl TryFrom<u32> for JtCompressedBodyLen {
    type Error = &'static str;
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        if value.checked_add(21).is_none() {
            return Err(
                "DisplayJtCompressedElement.body_byte_len exceeds the element length range",
            );
        }
        Ok(Self(value))
    }
}

impl From<JtCompressedBodyLen> for u32 {
    fn from(value: JtCompressedBodyLen) -> Self {
        value.0
    }
}

/// One object element decoded from a compressed JT segment payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayJtCompressedElement {
    /// Globally unique element identity.
    pub(super) id: String,
    /// Owning compressed segment.
    segment: String,
    /// Owning segment type.
    segment_type: u32,
    /// Zero-based serialized element order.
    ordinal: u32,
    /// Exact 16-byte object-type identifier.
    object_type_id: NativeBytes<[u8; 16]>,
    /// Serialized object-base-type discriminator.
    object_base_type: u8,
    /// Serialized object identifier.
    object_id: u32,
    /// Bytes following the common element header.
    body_byte_len: JtCompressedBodyLen,
    /// SHA-256 of the bytes following the common element header.
    body_sha256: Sha256Digest,
    /// Offset of the element length in the inflated payload.
    inflated_offset: u32,
    /// Absolute source offset of the owning compressed envelope.
    pub(super) source_offset: u64,
}

impl DisplayJtCompressedElement {
    fn body_byte_len(&self) -> u32 {
        self.body_byte_len.0
    }
}

/// Complete element sequence and post-marker tail of one compressed JT segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "DisplayJtCompressedElementSequenceWire")]
pub(super) struct DisplayJtCompressedElementSequence {
    /// Globally unique sequence identity.
    pub(super) id: String,
    /// Owning compressed segment.
    segment: String,
    /// Owning segment type.
    segment_type: u32,
    /// Ordered decoded element identities.
    elements: Vec<String>,
    /// Inflated byte length through the end-object marker.
    framed_byte_len: u32,
    /// Exact bytes following the end-object marker.
    tail: NativeBytes<Vec<u8>>,
    /// SHA-256 of the exact post-marker tail.
    tail_sha256: Sha256Digest,
    /// Absolute source offset of the owning compressed envelope.
    pub(super) source_offset: u64,
}

impl DisplayJtCompressedElementSequence {
    fn elements(&self) -> &[String] {
        &self.elements
    }

    fn framed_byte_len(&self) -> u32 {
        self.framed_byte_len
    }
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct DisplayJtCompressedElementSequenceWire {
    id: String,
    segment: String,
    segment_type: u32,
    elements: Vec<String>,
    framed_byte_len: u32,
    tail: NativeBytes<Vec<u8>>,
    tail_sha256: Sha256Digest,
    source_offset: u64,
}

impl TryFrom<DisplayJtCompressedElementSequenceWire> for DisplayJtCompressedElementSequence {
    type Error = &'static str;
    fn try_from(wire: DisplayJtCompressedElementSequenceWire) -> Result<Self, Self::Error> {
        if wire.tail_sha256 != Sha256Digest::digest(&wire.tail) {
            return Err("DisplayJtCompressedElementSequence.tail_sha256 disagrees with tail");
        }
        let minimum = u64::try_from(wire.elements.len())
            .ok()
            .and_then(|count| count.checked_mul(25))
            .and_then(|bytes| bytes.checked_add(20));
        if minimum.is_none_or(|minimum| minimum > u64::from(wire.framed_byte_len)) {
            return Err("DisplayJtCompressedElementSequence.framed_byte_len cannot contain its elements and end marker");
        }
        Ok(Self {
            id: wire.id,
            segment: wire.segment,
            segment_type: wire.segment_type,
            elements: wire.elements,
            framed_byte_len: wire.framed_byte_len,
            tail: (wire.tail),
            tail_sha256: wire.tail_sha256,
            source_offset: wire.source_offset,
        })
    }
}

#[cfg(test)]
impl From<DisplayJtCompressedElementSequence> for DisplayJtCompressedElementSequenceWire {
    fn from(value: DisplayJtCompressedElementSequence) -> Self {
        let tail_sha256 = Sha256Digest::digest(&value.tail);
        Self {
            id: value.id,
            segment: value.segment,
            segment_type: value.segment_type,
            elements: value.elements,
            framed_byte_len: value.framed_byte_len,
            tail: (value.tail),
            tail_sha256,
            source_offset: value.source_offset,
        }
    }
}

/// One UTF-16 string property atom in a type-31 JT segment.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DisplayJtStringPropertyAtomWire")]
pub(super) struct DisplayJtStringPropertyAtom {
    /// Globally unique property-atom identity.
    pub(super) id: String,
    /// Owning compressed element.
    element: String,
    /// Serialized object identifier.
    object_id: u32,
    /// Decoded string value.
    value: String,
    /// Absolute source offset of the owning compressed envelope.
    pub(super) source_offset: u64,
}

use super::Utf16CodeUnits;

#[derive(Serialize)]
struct DisplayJtStringPropertyAtomRef<'a> {
    id: &'a str,
    element: &'a str,
    object_id: u32,
    code_units: Utf16CodeUnits<'a>,
    value: &'a str,
    source_offset: u64,
}

impl Serialize for DisplayJtStringPropertyAtom {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DisplayJtStringPropertyAtomRef {
            id: &self.id,
            element: &self.element,
            object_id: self.object_id,
            code_units: Utf16CodeUnits(&self.value),
            value: &self.value,
            source_offset: self.source_offset,
        }
        .serialize(serializer)
    }
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct DisplayJtStringPropertyAtomWire {
    id: String,
    element: String,
    object_id: u32,
    code_units: Vec<u16>,
    value: String,
    source_offset: u64,
}

#[cfg(test)]
impl From<DisplayJtStringPropertyAtom> for DisplayJtStringPropertyAtomWire {
    fn from(value: DisplayJtStringPropertyAtom) -> Self {
        let code_units = value.value.encode_utf16().collect();
        Self {
            id: value.id,
            element: value.element,
            object_id: value.object_id,
            code_units,
            value: value.value,
            source_offset: value.source_offset,
        }
    }
}

impl TryFrom<DisplayJtStringPropertyAtomWire> for DisplayJtStringPropertyAtom {
    type Error = &'static str;
    fn try_from(wire: DisplayJtStringPropertyAtomWire) -> Result<Self, Self::Error> {
        if !wire
            .value
            .encode_utf16()
            .eq(wire.code_units.iter().copied())
        {
            return Err("DisplayJtStringPropertyAtom.code_units disagrees with value");
        }
        Ok(Self {
            id: wire.id,
            element: wire.element,
            object_id: wire.object_id,
            value: wire.value,
            source_offset: wire.source_offset,
        })
    }
}

/// Property-table link from a logical shape node to a late-loaded LOD segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayJtShapeLodBinding {
    /// Globally unique binding identity.
    pub(super) id: String,
    /// Owning type-1 logical scene-graph segment.
    scene_segment: String,
    /// Serialized property-table version.
    table_version: u16,
    /// Shape-node object identifier owning the property pair.
    shape_node_object_id: u32,
    /// String-property object identifier used as the key.
    key_object_id: u32,
    /// Exact decoded property key.
    key: String,
    /// Late-loaded-property object identifier used as the value.
    value_object_id: u32,
    /// Base-property state flags.
    state_flags: u32,
    /// Late-loaded-property version.
    property_version: u16,
    /// Resolved type-7 shape-LOD segment.
    shape_segment: String,
    /// Serialized payload object identifier within the shape-LOD segment.
    payload_object_id: u32,
    /// Serialized positive late-loaded-property reserved value.
    reserved_value: u32,
    /// Absolute source offset of the owning compressed envelope.
    pub(super) source_offset: u64,
}

/// Common node-data header carried by one type-1 JT element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayJtBaseNodeData {
    /// Globally unique node-data identity.
    pub(super) id: String,
    /// Owning compressed element.
    element: String,
    /// Exact 16-byte object-type identifier of the owning element.
    object_type_id: NativeBytes<[u8; 16]>,
    /// Serialized node object identifier.
    object_id: u32,
    /// Common node-data version.
    version: u16,
    /// Serialized node flags.
    flags: u32,
    /// Ordered attribute object identifiers.
    attribute_object_ids: Vec<u32>,
    /// Byte length after the common node-data header.
    family_data_byte_len: u32,
    /// SHA-256 of the bytes after the common node-data header.
    family_data_sha256: Sha256Digest,
    /// Absolute source offset of the owning compressed envelope.
    pub(super) source_offset: u64,
}

/// Complete JT 9 instance node referencing one shared logical scene node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayJtInstanceNode {
    /// Globally unique instance-node identity.
    pub(super) id: String,
    /// Owning common node-data record.
    base_node: String,
    /// Serialized instance-node object identifier.
    object_id: u32,
    /// Instance-node data version.
    version: u16,
    /// Referenced child node object identifier.
    child_object_id: u32,
    /// Absolute source offset of the owning compressed envelope.
    pub(super) source_offset: u64,
}

/// Common JT 9 group-node data carried by every group-derived scene node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DisplayJtGroupNodeData {
    /// Globally unique group-data identity.
    pub(super) id: String,
    /// Owning common node-data record.
    base_node: String,
    /// Serialized group-derived node object identifier.
    object_id: u32,
    /// Group-node data version.
    version: u16,
    /// Ordered child node object identifiers.
    child_object_ids: Vec<u32>,
    /// Byte length after the common group-node data.
    family_data_byte_len: u32,
    /// SHA-256 of the bytes after the common group-node data.
    family_data_sha256: Sha256Digest,
    /// Absolute source offset of the owning compressed envelope.
    pub(super) source_offset: u64,
}

/// One JT geometric-transform attribute attached to logical scene nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct DisplayJtGeometricTransformAttribute {
    /// Globally unique transform-attribute identity.
    pub(super) id: String,
    /// Owning compressed logical scene-graph element.
    element: String,
    /// Serialized attribute object identifier referenced by nodes.
    object_id: u32,
    /// Base-attribute state flags.
    state_flags: u8,
    /// Base-attribute field-inhibit flags.
    field_inhibit_flags: u32,
    /// Sparse-matrix stored-values mask in row-major bit order.
    stored_values_mask: u16,
    /// Complete row-major local-to-parent homogeneous matrix.
    matrix: JtTransformMatrix,
    /// Absolute source offset of the owning compressed envelope.
    pub(super) source_offset: u64,
}

/// One JT material attribute attached to logical scene nodes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "DisplayJtMaterialAttributeWire")]
pub(super) struct DisplayJtMaterialAttribute {
    /// Globally unique material-attribute identity.
    pub(super) id: String,
    /// Owning compressed logical scene-graph element.
    element: String,
    /// Serialized attribute object identifier referenced by nodes.
    object_id: u32,
    /// Base-attribute state flags.
    state_flags: u8,
    /// Base-attribute field-inhibit flags.
    field_inhibit_flags: u32,
    /// Material-record version.
    version: JtMaterialVersion,
    /// Material blending and vertex-color override flags.
    data_flags: u16,
    /// Ambient RGBA components.
    ambient: [UnitBinary32; 4],
    /// Diffuse RGBA components.
    diffuse: [UnitBinary32; 4],
    /// Specular RGBA components.
    specular: [UnitBinary32; 4],
    /// Emission RGBA components.
    emission: [UnitBinary32; 4],
    /// Specular exponent in the inclusive range 1 through 128.
    shininess: JtShininess,
    /// Absolute source offset of the owning compressed envelope.
    pub(super) source_offset: u64,
}

#[derive(Serialize)]
struct DisplayJtMaterialAttributeRef<'a> {
    id: &'a str,
    element: &'a str,
    object_id: u32,
    state_flags: u8,
    field_inhibit_flags: u32,
    version: u16,
    data_flags: u16,
    ambient: [f32; 4],
    diffuse: [f32; 4],
    specular: [f32; 4],
    emission: [f32; 4],
    shininess: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    reflectivity: Option<f32>,
    source_offset: u64,
}

impl Serialize for DisplayJtMaterialAttribute {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (version, reflectivity) = self.version.into_wire();
        DisplayJtMaterialAttributeRef {
            id: &self.id,
            element: &self.element,
            object_id: self.object_id,
            state_flags: self.state_flags,
            field_inhibit_flags: self.field_inhibit_flags,
            version,
            data_flags: self.data_flags,
            ambient: self.ambient.map(UnitBinary32::get),
            diffuse: self.diffuse.map(UnitBinary32::get),
            specular: self.specular.map(UnitBinary32::get),
            emission: self.emission.map(UnitBinary32::get),
            shininess: self.shininess.get(),
            reflectivity,
            source_offset: self.source_offset,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
struct DisplayJtMaterialAttributeWire {
    id: String,
    element: String,
    object_id: u32,
    state_flags: u8,
    field_inhibit_flags: u32,
    version: u16,
    data_flags: u16,
    ambient: [f32; 4],
    diffuse: [f32; 4],
    specular: [f32; 4],
    emission: [f32; 4],
    shininess: f32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reflectivity"
    )]
    reflectivity: Option<f32>,
    source_offset: u64,
}
impl TryFrom<DisplayJtMaterialAttributeWire> for DisplayJtMaterialAttribute {
    type Error = &'static str;
    fn try_from(wire: DisplayJtMaterialAttributeWire) -> Result<Self, Self::Error> {
        let version = JtMaterialVersion::try_from((wire.version, wire.reflectivity))?;
        Ok(Self {
            id: wire.id,
            element: wire.element,
            object_id: wire.object_id,
            state_flags: wire.state_flags,
            field_inhibit_flags: wire.field_inhibit_flags,
            version,
            data_flags: wire.data_flags,
            ambient: jt_rgba_from_wire(wire.ambient)?,
            diffuse: jt_rgba_from_wire(wire.diffuse)?,
            specular: jt_rgba_from_wire(wire.specular)?,
            emission: jt_rgba_from_wire(wire.emission)?,
            shininess: wire.shininess.try_into()?,
            source_offset: wire.source_offset,
        })
    }
}
#[cfg(test)]
impl From<DisplayJtMaterialAttribute> for DisplayJtMaterialAttributeWire {
    fn from(value: DisplayJtMaterialAttribute) -> Self {
        let (version, reflectivity) = value.version.into_wire();
        Self {
            id: value.id,
            element: value.element,
            object_id: value.object_id,
            state_flags: value.state_flags,
            field_inhibit_flags: value.field_inhibit_flags,
            version,
            data_flags: value.data_flags,
            ambient: value.ambient.map(UnitBinary32::get),
            diffuse: value.diffuse.map(UnitBinary32::get),
            specular: value.specular.map(UnitBinary32::get),
            emission: value.emission.map(UnitBinary32::get),
            shininess: value.shininess.get(),
            reflectivity,
            source_offset: value.source_offset,
        }
    }
}

/// Complete JT 9 partition node linking an LSG branch to a partition file.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "DisplayJtPartitionNodeWire")]
pub(super) struct DisplayJtPartitionNode {
    /// Globally unique partition-node identity.
    pub(super) id: String,
    /// Owning common node-data record.
    base_node: String,
    /// Serialized node object identifier.
    object_id: u32,
    /// Group-node data version.
    group_version: u16,
    /// Ordered child node object identifiers.
    child_object_ids: Vec<u32>,
    /// Decoded partition filename.
    file_name: String,
    /// Transformed axis-aligned bounds as minimum and maximum XYZ corners.
    transformed_bounds: JtPartitionBox,
    /// Total descendant surface area in normalized coordinate space.
    area: JtArea,
    /// Minimum and maximum descendant vertex counts.
    vertex_count_range: [i32; 2],
    /// Minimum and maximum descendant node counts.
    node_count_range: [i32; 2],
    /// Minimum and maximum descendant polygon counts.
    polygon_count_range: [i32; 2],
    /// Extra bounds selected by partition flag bit zero.
    bounds: JtPartitionBounds,
    /// Absolute source offset of the owning compressed envelope.
    pub(super) source_offset: u64,
}

#[derive(Serialize)]
struct DisplayJtPartitionNodeRef<'a> {
    id: &'a str,
    base_node: &'a str,
    object_id: u32,
    group_version: u16,
    child_object_ids: &'a [u32],
    partition_flags: u32,
    file_name_code_units: Utf16CodeUnits<'a>,
    file_name: &'a str,
    transformed_bounds: [[f32; 3]; 2],
    area: f32,
    vertex_count_range: [i32; 2],
    node_count_range: [i32; 2],
    polygon_count_range: [i32; 2],
    untransformed_bounds: Option<[[f32; 3]; 2]>,
    reserved_bounds: Option<[[f32; 3]; 2]>,
    source_offset: u64,
}

impl Serialize for DisplayJtPartitionNode {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (partition_flags, untransformed_bounds, reserved_bounds) = match self.bounds {
            JtPartitionBounds::Reserved(bounds) => (0, None, Some(bounds.get())),
            JtPartitionBounds::Untransformed(bounds) => (1, Some(bounds.get()), None),
        };
        DisplayJtPartitionNodeRef {
            id: &self.id,
            base_node: &self.base_node,
            object_id: self.object_id,
            group_version: self.group_version,
            child_object_ids: &self.child_object_ids,
            partition_flags,
            file_name_code_units: Utf16CodeUnits(&self.file_name),
            file_name: &self.file_name,
            transformed_bounds: self.transformed_bounds.get(),
            area: self.area.get(),
            vertex_count_range: self.vertex_count_range,
            node_count_range: self.node_count_range,
            polygon_count_range: self.polygon_count_range,
            untransformed_bounds,
            reserved_bounds,
            source_offset: self.source_offset,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
struct DisplayJtPartitionNodeWire {
    id: String,
    base_node: String,
    object_id: u32,
    group_version: u16,
    child_object_ids: Vec<u32>,
    partition_flags: u32,
    file_name_code_units: Vec<u16>,
    file_name: String,
    transformed_bounds: [[f32; 3]; 2],
    area: f32,
    vertex_count_range: [i32; 2],
    node_count_range: [i32; 2],
    polygon_count_range: [i32; 2],
    untransformed_bounds: Option<[[f32; 3]; 2]>,
    reserved_bounds: Option<[[f32; 3]; 2]>,
    source_offset: u64,
}

#[cfg(test)]
impl From<DisplayJtPartitionNode> for DisplayJtPartitionNodeWire {
    fn from(value: DisplayJtPartitionNode) -> Self {
        let (partition_flags, untransformed_bounds, reserved_bounds) = match value.bounds {
            JtPartitionBounds::Reserved(bounds) => (0, None, Some(bounds.into())),
            JtPartitionBounds::Untransformed(bounds) => (1, Some(bounds.into()), None),
        };
        Self {
            id: value.id,
            base_node: value.base_node,
            object_id: value.object_id,
            group_version: value.group_version,
            child_object_ids: value.child_object_ids,
            partition_flags,
            file_name_code_units: value.file_name.encode_utf16().collect(),
            file_name: value.file_name,
            transformed_bounds: value.transformed_bounds.into(),
            area: value.area.get(),
            vertex_count_range: value.vertex_count_range,
            node_count_range: value.node_count_range,
            polygon_count_range: value.polygon_count_range,
            untransformed_bounds,
            reserved_bounds,
            source_offset: value.source_offset,
        }
    }
}

impl TryFrom<DisplayJtPartitionNodeWire> for DisplayJtPartitionNode {
    type Error = String;

    fn try_from(wire: DisplayJtPartitionNodeWire) -> Result<Self, Self::Error> {
        if !wire
            .file_name
            .encode_utf16()
            .eq(wire.file_name_code_units.iter().copied())
        {
            return Err(
                "DisplayJtPartitionNode.file_name_code_units disagrees with file_name".into(),
            );
        }
        let bounds = match (
            wire.partition_flags,
            wire.untransformed_bounds,
            wire.reserved_bounds,
        ) {
            (0, None, Some(bounds)) => JtPartitionBounds::Reserved(bounds.try_into()?),
            (1, Some(bounds), None) => JtPartitionBounds::Untransformed(bounds.try_into()?),
            _ => {
                return Err(
                    "JT partition bounds are reserved when flag bit 0 is clear and untransformed when it is set"
                        .to_owned(),
                )
            }
        };
        Ok(Self {
            id: wire.id,
            base_node: wire.base_node,
            object_id: wire.object_id,
            group_version: wire.group_version,
            child_object_ids: wire.child_object_ids,
            file_name: wire.file_name,
            transformed_bounds: wire.transformed_bounds.try_into()?,
            area: wire.area.try_into()?,
            vertex_count_range: wire.vertex_count_range,
            node_count_range: wire.node_count_range,
            polygon_count_range: wire.polygon_count_range,
            bounds,
            source_offset: wire.source_offset,
        })
    }
}

/// Complete JT 9 range-LOD node selecting among ordered child nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct DisplayJtRangeLodNode {
    /// Globally unique range-LOD-node identity.
    pub(super) id: String,
    /// Owning common node-data record.
    base_node: String,
    /// Serialized node object identifier.
    object_id: u32,
    /// Group-node data version.
    group_version: u16,
    /// Ordered alternate-representation child identifiers.
    child_object_ids: Vec<u32>,
    /// LOD-node data version.
    lod_version: u16,
    /// Reserved finite floating-point vector.
    reserved_values: Vec<FiniteBinary32>,
    /// Reserved signed integer.
    reserved_value: i32,
    /// Range-LOD data version.
    range_version: u16,
    /// Strictly increasing nonnegative eye-distance limits.
    range_limits: JtRangeLimits,
    /// Model-coordinate centre for range selection.
    center: [FiniteBinary32; 3],
    /// Absolute source offset of the owning compressed envelope.
    pub(super) source_offset: u64,
}

pub(super) fn display_jt_indices(
    ctx: &DecodeContext<'_>,
    container: &Container,
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtIndex>, CodecError> {
    const JT_HEADER: &[u8] = b"Version ";
    let word_swapped_u64 = |bytes: &[u8]| -> Option<u64> {
        let high = View::u32_le_at(bytes, 0)?;
        let low = View::u32_le_at(bytes, 4)?;
        Some((u64::from(high) << 32) | u64::from(low))
    };
    let mut indices = Vec::new();
    for (index_ordinal, entry) in container
        .entries
        .iter()
        .filter(|entry| entry.name == "/Root/UG_PART/DisplayJT")
        .enumerate()
    {
        let index_id = format!("nx:display-jt:index#{index_ordinal}");
        let fail = |unread: &mut DisplayJtUnreadReasons, reason: &'static str| {
            unread.note(&index_id, reason);
            Ok(None)
        };
        let parsed = (|| -> Result<Option<DisplayJtIndex>, CodecError> {
            let Some((source_offset, byte_len)) = entry.file_span() else {
                return fail(unread, "index entry has no file span");
            };
            let Some(payload) = container.bounded_entry_bytes(source_offset, byte_len) else {
                return fail(unread, "index span is out of bounds");
            };
            let (Some(version), Some(declared_count)) =
                (View::u32_le_at(payload, 0), View::u32_le_at(payload, 4))
            else {
                return fail(unread, "truncated index header");
            };
            let Ok(row_count) = usize::try_from(declared_count) else {
                return fail(unread, "index row count exceeds usize");
            };
            let Some(table_end) = row_count
                .checked_mul(16)
                .and_then(|bytes| 8usize.checked_add(bytes))
            else {
                return fail(unread, "index table bounds overflow");
            };
            if table_end > payload.len() {
                return fail(unread, "index table extends past stream end");
            }
            if row_count == 0 {
                return fail(unread, "empty index");
            }

            let Some(table_bytes) = payload.get(8..table_end) else {
                return fail(unread, "index table extends past stream end");
            };

            let mut rows = Vec::new();
            let mut previous_header_offset = None;
            for (ordinal, row_bytes) in table_bytes.chunks_exact(16).enumerate() {
                let Some(row_offset) = ordinal
                    .checked_mul(16_usize)
                    .and_then(|bytes| 8_usize.checked_add(bytes))
                else {
                    return fail(unread, "index row offset overflow");
                };
                let Some(value) = row_bytes
                    .get(..8)
                    .and_then(word_swapped_u64)
                    .and_then(NonZeroU64::new)
                else {
                    return fail(unread, "invalid index row value");
                };
                let Some(header_offset) = row_bytes.get(8..16).and_then(word_swapped_u64) else {
                    return fail(unread, "truncated index row offset");
                };
                if header_offset > u64::from(u32::MAX) {
                    return fail(unread, "index header offset exceeds u32");
                }
                let Ok(header_offset_usize) = usize::try_from(header_offset) else {
                    return fail(unread, "index header offset exceeds usize");
                };
                if header_offset_usize < table_end
                    || !payload
                        .get(header_offset_usize..)
                        .is_some_and(|tail| tail.starts_with(JT_HEADER))
                    || previous_header_offset.is_some_and(|previous| header_offset <= previous)
                {
                    return fail(unread, "invalid index row header offset");
                }
                let Some(row_source_offset) =
                    source_offset.checked_add(cadmpeg_core::decode::u64_from_index(row_offset))
                else {
                    return fail(unread, "index row source offset overflow");
                };
                previous_header_offset = Some(header_offset);
                ctx.charge_entities(1, "admit DisplayJT index row")?;
                rows.push(DisplayJtIndexRow {
                    id: format!("{index_id}-row-{ordinal}"),
                    ordinal: u32::try_from(ordinal).map_err(|_| {
                        CodecError::malformed("DisplayJT index row ordinal exceeds u32")
                    })?,
                    header_offset: u32::try_from(header_offset).map_err(|_| {
                        CodecError::malformed("DisplayJT header offset exceeds u32")
                    })?,
                    value,
                    source_offset: row_source_offset,
                });
            }
            ctx.charge_entities(1, "admit DisplayJT index entity")?;
            DisplayJtIndex::new(index_id.clone(), version, rows, source_offset)
                .map(Some)
                .or_else(|_| fail(unread, "invalid DisplayJT index"))
        })()?;
        if let Some(index) = parsed {
            indices.push(index);
        }
    }
    Ok(indices)
}

fn reject_jt<T>(unread: &mut DisplayJtUnreadReasons, id: &str, reason: &'static str) -> Vec<T> {
    unread.note(id, reason);
    Vec::new()
}

pub(super) fn display_jt_documents(
    ctx: &DecodeContext<'_>,
    container: &Container,
    indices: &[DisplayJtIndex],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtDocument>, CodecError> {
    const STREAM_ID: &str = "/Root/UG_PART/DisplayJT";
    let mut entries = container
        .entries
        .iter()
        .filter(|entry| entry.name == STREAM_ID);
    let Some(entry) = entries.next() else {
        return Ok(Vec::new());
    };
    if entries.next().is_some() {
        return Ok(reject_jt(
            unread,
            STREAM_ID,
            "duplicate DisplayJT stream entry",
        ));
    }
    let Some((stream_source_offset, stream_byte_len)) = entry.file_span() else {
        return Ok(reject_jt(
            unread,
            STREAM_ID,
            "DisplayJT entry has no file span",
        ));
    };
    let Some(stream) = container.bounded_entry_bytes(stream_source_offset, stream_byte_len) else {
        return Ok(reject_jt(
            unread,
            STREAM_ID,
            "DisplayJT stream span is out of bounds",
        ));
    };
    let [index] = indices else {
        return Ok(reject_jt(
            unread,
            STREAM_ID,
            "DisplayJT index is missing or malformed",
        ));
    };
    let mut documents = Vec::new();
    let mut rows = index.rows.iter().peekable();
    'docs: while let Some(row) = rows.next() {
        let document_key = row
            .id
            .rsplit_once('#')
            .map_or(row.id.as_str(), |(_, key)| key);
        let document_id = format!("nx:display-jt:document#{document_key}");
        let Ok(document_start) = usize::try_from(row.header_offset) else {
            unread.note(&document_id, "document header offset exceeds usize");
            continue;
        };
        let document_end = rows.peek().map_or(stream.len(), |next| {
            cadmpeg_core::decode::index_from_u32(next.header_offset)
        });
        let Some(document) = stream.get(document_start..document_end) else {
            unread.note(&document_id, "document span is out of bounds");
            continue;
        };
        let Some(header) = parse_file_header(document) else {
            unread.note(&document_id, "malformed JT file header");
            continue;
        };
        if header.version.major() != 9 {
            unread.note(
                &document_id,
                format!(
                    "version {}.{}",
                    header.version.major(),
                    header.version.minor()
                ),
            );
        }
        if header.byte_order != ByteOrder::Little {
            unread.note(
                &document_id,
                format!("byte order {}", header.byte_order.as_byte()),
            );
            continue;
        }
        if header.version.major() >= 10 {
            continue;
        }
        let Ok(toc_offset) = u32::try_from(header.toc_offset) else {
            unread.note(&document_id, "TOC offset exceeds u32");
            continue;
        };
        let version = header.version;
        let lsg_segment_id = header.lsg_segment_id;
        let Ok(toc_start) = usize::try_from(toc_offset) else {
            unread.note(&document_id, "TOC offset exceeds usize");
            continue;
        };
        let Some(toc_count) = View::u32_le_at(document, toc_start) else {
            unread.note(&document_id, "truncated TOC count");
            continue;
        };
        let Ok(toc_count_usize) = usize::try_from(toc_count) else {
            unread.note(&document_id, "TOC count exceeds usize");
            continue;
        };
        if toc_count_usize == 0 {
            unread.note(&document_id, "empty TOC");
            continue;
        }
        let Some(toc_entries_start) = toc_start.checked_add(4_usize) else {
            unread.note(&document_id, "TOC bounds overflow");
            continue;
        };
        let Some(toc_end) = toc_count_usize
            .checked_mul(TOC_ENTRY_LEN_PRE_V10)
            .and_then(|bytes| toc_entries_start.checked_add(bytes))
        else {
            unread.note(&document_id, "TOC bounds overflow");
            continue;
        };
        if toc_end > document.len() {
            unread.note(&document_id, "TOC extends past document end");
            continue;
        }
        let Some(toc_bytes) = document.get(toc_entries_start..toc_end) else {
            unread.note(&document_id, "TOC extends past document end");
            continue;
        };
        let Some(document_source_offset) =
            stream_source_offset.checked_add(cadmpeg_core::decode::u64_from_index(document_start))
        else {
            unread.note(&document_id, "document source offset overflow");
            continue;
        };

        let mut toc_entries = Vec::new();
        for (ordinal, entry_bytes) in toc_bytes.chunks_exact(TOC_ENTRY_LEN_PRE_V10).enumerate() {
            let Some(offset) = ordinal
                .checked_mul(TOC_ENTRY_LEN_PRE_V10)
                .and_then(|bytes| toc_entries_start.checked_add(bytes))
            else {
                unread.note(&document_id, "TOC entry offset overflow");
                continue 'docs;
            };
            let Some(bytes) = View::over_retained(entry_bytes).array::<{ TOC_ENTRY_LEN_PRE_V10 }>()
            else {
                unread.note(&document_id, "truncated TOC entry");
                continue 'docs;
            };
            let [segment_id @ .., o0, o1, o2, o3, l0, l1, l2, l3, a0, a1, a2, a3] = bytes;
            let segment_offset = assemble_u32_le([o0, o1, o2, o3]);
            let segment_byte_len = assemble_u32_le([l0, l1, l2, l3]);
            let attributes = [a0, a1, a2, a3];
            let Some(segment_end) = usize::try_from(segment_offset).ok().and_then(|start| {
                start.checked_add(cadmpeg_core::decode::index_from_u32(segment_byte_len))
            }) else {
                unread.note(&document_id, "TOC segment range overflow");
                continue 'docs;
            };
            if segment_byte_len == 0
                || cadmpeg_core::decode::index_from_u32(segment_offset) < toc_end
                || segment_end > document.len()
            {
                unread.note(&document_id, "invalid TOC segment range");
                continue 'docs;
            }
            let Some(entry_source_offset) =
                document_source_offset.checked_add(cadmpeg_core::decode::u64_from_index(offset))
            else {
                unread.note(&document_id, "TOC entry source offset overflow");
                continue 'docs;
            };
            ctx.charge_entities(1, "admit DisplayJT toc entry")?;
            toc_entries.push(DisplayJtTocEntry {
                id: format!("nx:display-jt:toc-entry#{document_key}-{ordinal}"),
                ordinal: u32::try_from(ordinal).map_err(|_| {
                    CodecError::malformed("DisplayJT TOC entry ordinal exceeds u32")
                })?,
                segment_id: (segment_id).into(),
                segment_offset,
                segment_byte_len,
                attributes: (attributes).into(),
                source_offset: entry_source_offset,
            });
        }
        ctx.charge_entities(1, "admit DisplayJT document entity")?;
        documents.push(DisplayJtDocument {
            id: document_id,
            index_row: row.id.clone(),
            version,
            toc_offset,
            lsg_segment_id: (lsg_segment_id).into(),
            toc_entries,
            physical_byte_len: cadmpeg_core::decode::u64_from_index(document.len()),
            source_offset: document_source_offset,
        });
    }
    Ok(documents)
}

pub(super) fn display_jt_segments(
    cache: &mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    documents: &[DisplayJtDocument],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtSegment>, CodecError> {
    let mut segments = Vec::new();
    for document in documents {
        let document_key = document
            .id
            .split_once('#')
            .map_or(document.id.as_str(), |(_, key)| key);
        let Some(bytes) =
            container.bounded_entry_bytes(document.source_offset, document.physical_byte_len)
        else {
            unread.note(&document.id, "document span is out of bounds");
            continue;
        };
        for entry in &document.toc_entries {
            let (Ok(segment_start), Ok(segment_len)) = (
                usize::try_from(entry.segment_offset),
                usize::try_from(entry.segment_byte_len),
            ) else {
                unread.note(&document.id, "segment offset or length exceeds usize");
                continue;
            };
            let Some(segment_end) = segment_start.checked_add(segment_len) else {
                unread.note(&document.id, "segment range overflow");
                continue;
            };
            let Some(segment) = bytes.get(segment_start..segment_end) else {
                unread.note(&document.id, "segment range out of bounds");
                continue;
            };
            let Some(segment_id) = segment
                .get(..16)
                .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
            else {
                unread.note(&document.id, "truncated segment header");
                continue;
            };
            let Some(segment_type) = View::u32_le_at(segment, 16) else {
                unread.note(&document.id, "truncated segment type");
                continue;
            };
            let Some(header_byte_len) = View::u32_le_at(segment, 20) else {
                unread.note(&document.id, "truncated segment length");
                continue;
            };
            let Some(attribute_type) = View::u32_be_at(entry.attributes.as_ref(), 0) else {
                unread.note(&document.id, "truncated TOC segment attribute");
                continue;
            };
            if segment_id != *entry.segment_id
                || segment_type != attribute_type
                || header_byte_len != entry.segment_byte_len
            {
                unread.note(&document.id, "segment header mismatches TOC entry");
                continue;
            }
            let Some(segment_source_offset) = document
                .source_offset
                .checked_add(u64::from(entry.segment_offset))
            else {
                unread.note(&document.id, "segment source offset overflow");
                continue;
            };
            let payload = &segment[24..];
            let compression = match View::u32_le_at(payload, 0) {
                Some(flag @ (2 | 3))
                    if flag == 2
                        || JtSegmentType::from_raw(segment_type)
                            .supports_envelope_compression() =>
                {
                    let Some(compressed_data_byte_len) = View::u32_le_at(payload, 4) else {
                        unread.note(&document.id, "truncated compression length");
                        continue;
                    };
                    let Some(&algorithm) = payload.get(8) else {
                        unread.note(&document.id, "truncated compression algorithm");
                        continue;
                    };
                    let compressed = &payload[9..];
                    let Ok(compressed_byte_len) = u32::try_from(compressed.len()) else {
                        unread.note(&document.id, "compressed length exceeds u32");
                        continue;
                    };
                    if compressed_byte_len.checked_add(1) != Some(compressed_data_byte_len) {
                        unread.note(&document.id, "compressed length mismatch");
                        continue;
                    }
                    if flag == 2 && algorithm == 2 {
                        let Ok(envelope) = JtCompressionEnvelope::try_new_zlib(
                            2,
                            compressed_data_byte_len,
                            algorithm,
                            compressed_byte_len,
                        ) else {
                            unread.note(&document.id, "invalid zlib envelope");
                            continue;
                        };
                        let Some(member) = segment_source_offset
                            .checked_add(33_u64)
                            .and_then(cadmpeg_core::decode::index_from_u64)
                            .and_then(|start| {
                                start
                                    .checked_add(compressed.len())
                                    .and_then(|end| container.data.view().child(start, end))
                            })
                        else {
                            unread.note(&document.id, "zlib member out of bounds");
                            continue;
                        };
                        let Some(inflated) =
                            inflate_display_jt(cache, segment_source_offset, ctx, member)?
                        else {
                            unread.note(&document.id, "zlib inflation failed");
                            continue;
                        };
                        Some(DisplayJtCompression {
                            envelope,
                            inflated_sha256: Sha256Digest::digest(&inflated.bytes),
                        })
                    } else {
                        unread.note(&document.id, format!("compression algorithm {algorithm}"));
                        None
                    }
                }
                _ => None,
            };
            ctx.charge_entities(1, "store DisplayJT segment")?;
            segments.push(DisplayJtSegment {
                id: format!("nx:display-jt:segment#{document_key}-{}", entry.ordinal),
                document: document.id.clone(),
                toc_entry: entry.id.clone(),
                segment_id: (segment_id).into(),
                segment_type,
                segment_byte_len: header_byte_len,
                payload_sha256: Sha256Digest::digest(payload),
                compression,
                source_offset: segment_source_offset,
            });
        }
    }
    Ok(segments)
}

pub(super) fn display_jt_shape_lod_elements(
    ctx: &DecodeContext<'_>,
    container: &Container,
    segments: &[DisplayJtSegment],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtShapeLodElement>, CodecError> {
    let mut elements = Vec::new();
    'segments: for segment in segments.iter().filter(|segment| segment.segment_type == 7) {
        let Some(bytes) = container
            .bounded_entry_bytes(segment.source_offset, u64::from(segment.segment_byte_len))
        else {
            unread.note(&segment.document, "shape LOD segment span out of bounds");
            continue;
        };
        let payload = &bytes[24..];
        let Some((parsed, framed_end)) = parse_element_sequence(payload) else {
            unread.note(&segment.document, "malformed shape LOD element sequence");
            continue;
        };
        if payload.get(framed_end..) != Some(JT9_SEGMENT_TAIL.as_slice()) {
            unread.note(&segment.document, "invalid shape LOD segment tail");
            continue;
        }
        for (ordinal, element) in parsed.into_iter().enumerate() {
            if element.object_base_type != 4 {
                unread.note(&segment.document, "unexpected shape LOD base type");
                continue 'segments;
            }
            let Some(source_offset) =
                segment
                    .source_offset
                    .checked_add(24_u64)
                    .and_then(|offset| {
                        offset.checked_add(cadmpeg_core::decode::u64_from_index(element.offset))
                    })
            else {
                unread.note(&segment.document, "shape LOD element offset overflow");
                continue 'segments;
            };
            ctx.charge_entities(1, "store DisplayJT shape element")?;
            elements.push(DisplayJtShapeLodElement {
                id: format!("{}-element-{ordinal}", segment.id),
                segment: segment.id.clone(),
                ordinal: u32::try_from(ordinal)
                    .map_err(|_| CodecError::malformed("DisplayJT count exceeds u32"))?,
                object_type_id: (element.object_type_id).into(),
                object_base_type: super::ConstU8,
                object_id: element.object_id,
                body_byte_len: u32::try_from(element.body.len())
                    .map_err(|_| CodecError::malformed("DisplayJT count exceeds u32"))?,
                body_sha256: Sha256Digest::digest(&payload[element.body]),
                source_offset,
            });
        }
    }
    Ok(elements)
}

fn jt9_tri_strip_lods<'a, 'b>(
    container: &'a Container<'b>,
    elements: &'a [DisplayJtShapeLodElement],
) -> impl Iterator<Item = Option<(&'a DisplayJtShapeLodElement, Jt9TriStripLodHeader<'a>)>> + use<'a, 'b>
{
    elements
        .iter()
        .filter(|element| element.object_type_id == TRI_STRIP_LOD_TYPE)
        .map(|element| {
            let body_start = element.source_offset.checked_add(25)?;
            let body =
                container.bounded_entry_bytes(body_start, u64::from(element.body_byte_len))?;
            Some((element, parse_jt9_tri_strip_lod_header(body)?))
        })
}

pub(super) fn display_jt_tri_strip_lod_headers(
    ctx: &DecodeContext<'_>,
    container: &Container,
    elements: &[DisplayJtShapeLodElement],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtTriStripLodHeader>, CodecError> {
    let mut headers = Vec::new();
    for lod in jt9_tri_strip_lods(container, elements) {
        let Some((element, header)) = lod else {
            unread.note("nx:display-jt:lod", "malformed tri-strip LOD header");
            continue;
        };
        let (
            vertex_bindings,
            topological_mesh_version,
            vertex_records_object_id,
            compressed_lod_version,
            compressed_representation,
        ) = header;

        let Some(source_offset) = element.source_offset.checked_add(25_u64) else {
            unread.note(&element.id, "tri-strip LOD header offset overflow");
            continue;
        };

        ctx.charge_entities(1, "nx JT tri-strip headers")?;

        headers.push(DisplayJtTriStripLodHeader {
            id: format!("{}-tri-strip-header", element.id),
            element: element.id.clone(),
            base_version: 1,
            vertex_version: 1,
            vertex_bindings,
            topological_mesh_version,
            vertex_records_object_id,
            compressed_lod_version,
            compressed_representation_byte_len: u32::try_from(compressed_representation.len())
                .map_err(|_| CodecError::malformed("DisplayJT count exceeds u32"))?,
            compressed_representation_sha256: Sha256Digest::digest(compressed_representation),
            source_offset,
        });
    }
    Ok(headers)
}

pub(super) fn display_jt_initial_face_degree_symbols(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    container: &Container,
    elements: &[DisplayJtShapeLodElement],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtInitialFaceDegreeSymbols>, CodecError> {
    let mut vectors = Vec::new();
    for lod in jt9_tri_strip_lods(container, elements) {
        let Some((element, header)) = lod else {
            unread.note("nx:display-jt:lod", "malformed tri-strip LOD header");
            continue;
        };
        let (_, _, _, _, representation) = header;
        let Some((residuals, packet_byte_len)) =
            decode_int32_cdp2(ctx, work_bound, representation)?
        else {
            unread.note(&element.id, "malformed initial face-degree packet");
            continue;
        };
        let degrees = unpack_predictor(&residuals, Predictor::Null);
        let Some(packet) = representation.get(..packet_byte_len) else {
            unread.note(&element.id, "initial face-degree packet out of bounds");
            continue;
        };

        let Some(source_offset) = element.source_offset.checked_add(45_u64) else {
            unread.note(&element.id, "initial face-degree offset overflow");
            continue;
        };

        ctx.charge_entities(1, "nx JT face degree records")?;

        vectors.push(DisplayJtInitialFaceDegreeSymbols {
            id: format!("{}-initial-face-degrees", element.id),
            element: element.id.clone(),
            degrees,
            packet_byte_len: u32::try_from(packet_byte_len)
                .map_err(|_| CodecError::malformed("DisplayJT count exceeds u32"))?,
            packet_sha256: Sha256Digest::digest(packet),
            source_offset,
        });
    }
    Ok(vectors)
}

#[derive(Default)]
pub(super) struct DisplayJtTopologyArrays {
    pub(super) sequences: Vec<DisplayJtTopologyPacketSequence>,
    pub(super) vertex_headers: Vec<DisplayJtCompressedVertexRecordsHeader>,
    pub(super) coordinate_headers: Vec<DisplayJtVertexCoordinateArrayHeader>,
}

pub(super) fn display_jt_topology_packet_sequences(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    container: &Container,
    elements: &[DisplayJtShapeLodElement],
    initial_degrees: &[DisplayJtInitialFaceDegreeSymbols],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<DisplayJtTopologyArrays, CodecError> {
    let initial_degrees = first_by_key(initial_degrees, |initial| initial.element.as_str());
    let mut sequences = Vec::new();
    let mut headers = Vec::new();
    let mut coordinate_headers = Vec::new();
    'lods: for lod in jt9_tri_strip_lods(container, elements) {
        let Some((element, header)) = lod else {
            unread.note("nx:display-jt:lod", "malformed tri-strip LOD header");
            continue;
        };
        let (lod_vertex_bindings, _, _, _, representation) = header;
        let mut cursor = 0usize;
        let Some(frames) =
            jt9_topology_packet_frames(ctx, work_bound, representation, lod_vertex_bindings)?
        else {
            unread.note(&element.id, "malformed topology packet framing");
            continue;
        };
        let Some(high_degree_lane_count) = frames
            .len()
            .checked_sub(PREFIX_PACKET_COUNT)
            .and_then(|remaining| remaining.checked_sub(SPLIT_PACKET_COUNT))
        else {
            unread.note(&element.id, "malformed topology packet framing");
            continue;
        };
        let roles = TopologyContext::ALL
            .map(TopologyPacketRole::FaceDegrees)
            .into_iter()
            .chain([
                TopologyPacketRole::VertexValences,
                TopologyPacketRole::VertexGroups,
                TopologyPacketRole::VertexFlags,
            ])
            .chain(TopologyContext::ALL.map(TopologyPacketRole::FaceAttributeMasks))
            .chain([
                TopologyPacketRole::FaceAttributeMasks7Next30,
                TopologyPacketRole::FaceAttributeMasks7Upper4,
            ])
            .chain(
                (0..high_degree_lane_count).map(TopologyPacketRole::HighDegreeFaceAttributeMasks),
            )
            .chain([
                TopologyPacketRole::SplitFaceSymbols,
                TopologyPacketRole::SplitFacePositions,
            ]);
        let mut first_packet = initial_degrees.get(element.id.as_str()).map(|initial| {
            (
                initial.degrees.clone(),
                cadmpeg_core::decode::index_from_u32(initial.packet_byte_len),
            )
        });
        let mut packets = Vec::new();
        for (role, (value_count, codec, byte_len)) in roles.zip(frames) {
            let Some(remaining) = representation.get(cursor..) else {
                unread.note(&element.id, "topology packet cursor out of bounds");
                continue 'lods;
            };
            let decoded = match first_packet.take() {
                Some(decoded) => Some(decoded),
                None if codec == 0
                    && matches!(role, TopologyPacketRole::HighDegreeFaceAttributeMasks(0)) =>
                {
                    decode_raw_u32_vec(remaining)
                }
                None => decode_int32_cdp2(ctx, work_bound, remaining)?,
            };
            let Some(packet_end) = cursor.checked_add(byte_len) else {
                unread.note(&element.id, "topology packet range overflow");
                continue 'lods;
            };
            let Some(packet) = representation.get(cursor..packet_end) else {
                unread.note(&element.id, "topology packet out of bounds");
                continue 'lods;
            };
            let (Ok(byte_len), Ok(representation_offset)) =
                (u32::try_from(byte_len), u32::try_from(cursor))
            else {
                unread.note(&element.id, "topology packet length exceeds u32");
                continue 'lods;
            };
            let values = match decoded {
                Some((residuals, decoded_byte_len)) if decoded_byte_len == packet.len() => {
                    let predictor = match role {
                        TopologyPacketRole::VertexFlags | TopologyPacketRole::SplitFaceSymbols => {
                            Predictor::Lag1
                        }
                        _ => Predictor::Null,
                    };
                    Some(unpack_predictor(&residuals, predictor))
                }
                _ => None,
            };
            packets.push(DisplayJtTopologyPacket {
                role,
                value_count,
                codec,
                byte_len,
                sha256: Sha256Digest::digest(packet),
                representation_offset,
                values,
            });
            cursor = packet_end;
        }
        let Some(composite_hash) = View::u32_le_at(representation, cursor) else {
            unread.note(&element.id, "truncated topology composite hash");
            continue;
        };
        let Some(next_cursor) = cursor.checked_add(4_usize) else {
            unread.note(&element.id, "topology composite hash offset overflow");
            continue;
        };
        cursor = next_cursor;
        let Some(required_header_end) = cursor.checked_add(16) else {
            unread.note(&element.id, "vertex records header overflow");
            continue;
        };
        let Some(required_header) = representation
            .get(cursor..required_header_end)
            .and_then(|bytes| View::over_retained(bytes).array::<16>())
        else {
            unread.note(&element.id, "truncated vertex records header");
            continue;
        };
        let [bindings @ .., q0, q1, q2, q3, n0, n1, n2, n3] = required_header;
        let vertex_bindings = assemble_u64_le(bindings);
        let quantization = [q0, q1, q2, q3];
        if quantization[0] > 24
            || quantization[1] > 13
            || quantization[2] > 24
            || quantization[3] > 24
        {
            unread.note(&element.id, "invalid vertex quantization width");
            continue;
        }
        if vertex_bindings != lod_vertex_bindings {
            unread.note(&element.id, "vertex bindings mismatch LOD header");
            continue;
        }
        let topological_vertex_count = assemble_u32_le([n0, n1, n2, n3]);
        let (vertex_attribute_count, vertex_header_byte_len) = if topological_vertex_count == 0 {
            (0, 16)
        } else {
            let Some(attribute_end) = cursor.checked_add(20) else {
                unread.note(&element.id, "vertex attribute count overflow");
                continue;
            };
            let Some(attribute_bytes) = representation
                .get(required_header_end..attribute_end)
                .and_then(|bytes| View::over_retained(bytes).array::<4>())
            else {
                unread.note(&element.id, "truncated vertex attribute count");
                continue;
            };
            (assemble_u32_le(attribute_bytes), 20)
        };
        if i32::try_from(topological_vertex_count).is_err()
            || i32::try_from(vertex_attribute_count).is_err()
        {
            unread.note(&element.id, "vertex count exceeds i32");
            continue;
        }
        let Some(arrays_start) = cursor.checked_add(vertex_header_byte_len) else {
            unread.note(&element.id, "vertex records header offset overflow");
            continue;
        };
        let Some(arrays) = representation.get(arrays_start..) else {
            unread.note(&element.id, "truncated vertex arrays");
            continue;
        };
        let (Ok(topology_byte_len), Ok(compressed_arrays_byte_len)) =
            (u32::try_from(cursor), u32::try_from(arrays.len()))
        else {
            unread.note(&element.id, "topology byte length exceeds u32");
            continue;
        };
        let Some(representation_source_offset) = element.source_offset.checked_add(45_u64) else {
            unread.note(&element.id, "topology representation offset overflow");
            continue;
        };
        let Some(vertex_header_source_offset) =
            representation_source_offset.checked_add(u64::from(topology_byte_len))
        else {
            unread.note(&element.id, "vertex header offset overflow");
            continue;
        };
        if topological_vertex_count != 0 {
            let Some(coordinate_header) = View::over_retained(arrays).array::<32>() else {
                unread.note(&element.id, "truncated coordinate array header");
                continue;
            };
            let [n0, n1, n2, n3, component_count, ranges @ ..] = coordinate_header;
            let unique_vertex_count = assemble_u32_le([n0, n1, n2, n3]);
            if unique_vertex_count != topological_vertex_count || component_count != 3 {
                unread.note(&element.id, "invalid coordinate array header");
                continue;
            }
            let mut component_ranges = [QuantizedRange::ZERO; 3];
            let mut component_quantization_bits = [0; 3];
            for (component, &[m0, m1, m2, m3, x0, x1, x2, x3, bits]) in
                ranges.as_chunks::<9>().0.iter().enumerate()
            {
                let minimum = assemble_f32_le([m0, m1, m2, m3]);
                let maximum = assemble_f32_le([x0, x1, x2, x3]);
                let Some(range) = QuantizedRange::new(minimum, maximum) else {
                    unread.note(&element.id, "invalid coordinate quantization range");
                    continue 'lods;
                };
                if bits > 32 || bits != quantization[0] {
                    unread.note(&element.id, "invalid coordinate quantization width");
                    continue 'lods;
                }
                component_ranges[component] = range;
                component_quantization_bits[component] = bits;
            }
            let compressed_components = &arrays[32..];
            let Ok(compressed_components_byte_len) = u32::try_from(compressed_components.len())
            else {
                unread.note(&element.id, "coordinate payload length exceeds u32");
                continue;
            };
            let Ok(vertex_header_byte_len_u64) = u64::try_from(vertex_header_byte_len) else {
                unread.note(&element.id, "vertex header length exceeds u64");
                continue;
            };

            let Some(coordinate_source_offset) =
                vertex_header_source_offset.checked_add(vertex_header_byte_len_u64)
            else {
                unread.note(&element.id, "coordinate header offset overflow");
                continue;
            };

            ctx.charge_entities(1, "nx JT coordinate headers")?;

            coordinate_headers.push(DisplayJtVertexCoordinateArrayHeader {
                id: format!("{}-coordinate-array-header", element.id),
                element: element.id.clone(),
                unique_vertex_count,
                component_count,
                component_ranges,
                component_quantization_bits: (component_quantization_bits).into(),
                compressed_components_byte_len,
                compressed_components_sha256: Sha256Digest::digest(compressed_components),
                source_offset: coordinate_source_offset,
            });
        }

        ctx.charge_entities(1, "nx JT topology sequences")?;

        sequences.push(DisplayJtTopologyPacketSequence {
            id: format!("{}-topology-packets", element.id),
            element: element.id.clone(),
            packets,
            composite_hash,
            topology_byte_len,
            source_offset: representation_source_offset,
        });

        ctx.charge_entities(1, "nx JT vertex headers")?;

        headers.push(DisplayJtCompressedVertexRecordsHeader {
            id: format!("{}-vertex-records-header", element.id),
            element: element.id.clone(),
            vertex_bindings,
            vertex_quantization_bits: quantization[0],
            normal_quantization_factor: quantization[1],
            texture_quantization_bits: quantization[2],
            color_quantization_bits: quantization[3],
            topological_vertex_count,
            vertex_attribute_count,
            compressed_arrays_byte_len,
            compressed_arrays_sha256: Sha256Digest::digest(arrays),
            source_offset: vertex_header_source_offset,
        });
    }
    Ok(DisplayJtTopologyArrays {
        sequences,
        vertex_headers: headers,
        coordinate_headers,
    })
}

fn decode_jt_vertex_arrays<H, V, R>(
    ctx: &DecodeContext<'_>,
    unread: &mut DisplayJtUnreadReasons,
    headers: &[H],
    (charge_label, id_of): (&'static str, impl Fn(&H) -> &str),
    mut decode: impl FnMut(&H) -> Result<JtStep<(u64, DecodedVertexArray<V>)>, CodecError>,
    mut build: impl FnMut(&H, u64, DecodedVertexArray<V>, u32) -> R,
) -> Result<Vec<R>, CodecError> {
    let mut arrays = Vec::new();
    for header in headers {
        let (source_offset, decoded) = match decode(header)? {
            JtStep::Skip => continue,
            JtStep::Reject(reason) => {
                unread.note(id_of(header), reason);
                continue;
            }
            JtStep::Take(value) => value,
        };
        let Ok(byte_len) = u32::try_from(decoded.byte_len) else {
            unread.note(id_of(header), "vertex array length exceeds u32");
            continue;
        };
        ctx.charge_entities(1, charge_label)?;
        arrays.push(build(header, source_offset, decoded, byte_len));
    }
    Ok(arrays)
}

pub(super) fn display_jt_vertex_coordinates(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    container: &Container,
    headers: &[DisplayJtVertexCoordinateArrayHeader],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtVertexCoordinates>, CodecError> {
    decode_jt_vertex_arrays(
        ctx,
        unread,
        headers,
        ("nx JT vertex coordinates", |h| h.id.as_str()),
        |header| {
            let Some(start) = header.source_offset.checked_add(32) else {
                return Ok(JtStep::Reject("coordinate offset overflow"));
            };
            let Some(bytes) = container
                .bounded_entry_bytes(start, u64::from(header.compressed_components_byte_len))
            else {
                return Ok(JtStep::Reject("coordinate span out of bounds"));
            };
            let Some(decoded) = decode_vertex_coordinates(
                ctx,
                work_bound,
                bytes,
                cadmpeg_core::decode::index_from_u32(header.unique_vertex_count),
                header.component_ranges,
                *header.component_quantization_bits,
            )?
            else {
                return Ok(JtStep::Reject("malformed coordinate array"));
            };
            Ok(JtStep::Take((start, decoded)))
        },
        |header, source_offset, decoded, byte_len| DisplayJtVertexCoordinates {
            id: header
                .id
                .replacen("coordinate-array-header", "vertex-coordinates", 1),
            header: header.id.clone(),
            points_m: decoded.values,
            coordinate_hash: decoded.hash,
            byte_len,
            source_offset,
        },
    )
}

pub(super) fn display_jt_polygon_meshes(
    ctx: &DecodeContext<'_>,
    sequences: &[DisplayJtTopologyPacketSequence],
    coordinate_headers: &[DisplayJtVertexCoordinateArrayHeader],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtPolygonMesh>, CodecError> {
    let headers_by_element = first_by_key(coordinate_headers, |header| header.element.as_str());
    let mut meshes = Vec::new();
    'seqs: for sequence in sequences {
        let values = |role: TopologyPacketRole| {
            sequence
                .packets
                .iter()
                .find(|packet| packet.role == role)?
                .values
                .as_deref()
        };
        let Some(valences) = values(TopologyPacketRole::VertexValences) else {
            unread.note(&sequence.id, "missing vertex valence packet");
            continue;
        };
        if valences.is_empty() {
            continue;
        }
        let Some(coordinate_header) = headers_by_element.get(sequence.element.as_str()) else {
            unread.note(&sequence.id, "missing coordinate header for mesh");
            continue;
        };
        let mut degrees = Vec::new();
        for context in TopologyContext::ALL {
            let Some(lane) = values(TopologyPacketRole::FaceDegrees(context)) else {
                unread.note(&sequence.id, "missing face degree packet");
                continue 'seqs;
            };
            degrees.push(lane);
        }
        let mut attribute_masks = Vec::new();
        for context in TopologyContext::ALL {
            let Some(lane) = values(TopologyPacketRole::FaceAttributeMasks(context)) else {
                unread.note(&sequence.id, "missing face attribute mask packet");
                continue 'seqs;
            };
            attribute_masks.push(lane);
        }
        let Some(context_7_next_30) = values(TopologyPacketRole::FaceAttributeMasks7Next30) else {
            unread.note(&sequence.id, "missing context-7 next-30 mask packet");
            continue;
        };
        let Some(context_7_upper_4) = values(TopologyPacketRole::FaceAttributeMasks7Upper4) else {
            unread.note(&sequence.id, "missing context-7 upper-4 mask packet");
            continue;
        };
        let mut large_lanes = Vec::new();
        for packet in sequence.packets.iter().filter(|packet| {
            matches!(
                packet.role,
                TopologyPacketRole::HighDegreeFaceAttributeMasks(_)
            )
        }) {
            let Some(lane) = packet.values.as_deref() else {
                unread.note(&sequence.id, "missing high-degree mask packet");
                continue 'seqs;
            };
            large_lanes.push(lane);
        }
        let large_words = large_lanes
            .into_iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        let (Ok(degrees), Ok(attribute_masks)) = (
            <[_; 8]>::try_from(degrees),
            <[_; 8]>::try_from(attribute_masks),
        ) else {
            unread.note(&sequence.id, "invalid topology context lane count");
            continue;
        };
        let Some(polygons) = topology::decode(
            ctx,
            degrees,
            valences,
            values(TopologyPacketRole::VertexGroups).unwrap_or_default(),
            values(TopologyPacketRole::VertexFlags).unwrap_or_default(),
            SplitLanes {
                faces: values(TopologyPacketRole::SplitFaceSymbols).unwrap_or_default(),
                positions: values(TopologyPacketRole::SplitFacePositions).unwrap_or_default(),
            },
            AttributeMaskLanes {
                small: attribute_masks,
                context_7_next_30,
                context_7_upper_4,
                large_words: &large_words,
            },
        )?
        else {
            unread.note(&sequence.id, "malformed dual-mesh topology");
            continue;
        };
        if polygons.iter().any(|polygon| {
            polygon
                .corners
                .iter()
                .any(|&(index, _)| index >= coordinate_header.unique_vertex_count)
        }) {
            unread.note(&sequence.id, "polygon vertex index out of bounds");
            continue;
        }

        let mesh = DisplayJtPolygonMesh {
            id: sequence.id.replacen("topology-packets", "polygon-mesh", 1),
            topology: sequence.id.clone(),
            coordinate_header: coordinate_header.id.clone(),
            polygons,
            source_offset: sequence.source_offset,
        };
        ctx.charge_entities(1, "nx JT polygon meshes")?;
        meshes.push(mesh);
    }
    Ok(meshes)
}

fn decode_jt_vertex_attribute_arrays<V, R>(
    (ctx, unread): (&DecodeContext<'_>, &mut DisplayJtUnreadReasons),
    container: &Container,
    vertex_headers: &[DisplayJtCompressedVertexRecordsHeader],
    (binding_mask, charge_label): (u64, &'static str),
    mut start_offset: impl FnMut(&DisplayJtCompressedVertexRecordsHeader) -> Option<u64>,
    mut decode: impl FnMut(
        &[u8],
        usize,
        &DisplayJtCompressedVertexRecordsHeader,
    ) -> Result<Option<DecodedVertexArray<V>>, CodecError>,
    build: impl FnMut(&DisplayJtCompressedVertexRecordsHeader, u64, DecodedVertexArray<V>, u32) -> R,
) -> Result<Vec<R>, CodecError> {
    decode_jt_vertex_arrays(
        ctx,
        unread,
        vertex_headers,
        (charge_label, |h| h.id.as_str()),
        |vertex_header| {
            if vertex_header.vertex_attribute_count == 0
                || vertex_header.vertex_bindings & binding_mask == 0
            {
                return Ok(JtStep::Skip);
            }
            let Some(source_offset) = start_offset(vertex_header) else {
                return Ok(JtStep::Reject("missing predecessor vertex array"));
            };
            let Some(bytes) = container.bounded_entry_tail(source_offset) else {
                return Ok(JtStep::Reject("vertex attribute tail out of bounds"));
            };
            let count = cadmpeg_core::decode::index_from_u32(vertex_header.vertex_attribute_count);
            let Some(decoded) = decode(bytes, count, vertex_header)? else {
                return Ok(JtStep::Reject("malformed vertex attribute array"));
            };
            Ok(JtStep::Take((source_offset, decoded)))
        },
        build,
    )
}

pub(super) fn display_jt_vertex_normals(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    container: &Container,
    vertex_headers: &[DisplayJtCompressedVertexRecordsHeader],
    coordinate_headers: &[DisplayJtVertexCoordinateArrayHeader],
    coordinates: &[DisplayJtVertexCoordinates],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtVertexNormals>, CodecError> {
    let coordinates_by_element = element_coordinates(coordinate_headers, coordinates);
    decode_jt_vertex_attribute_arrays(
        (ctx, unread),
        container,
        vertex_headers,
        (0x8, "nx JT vertex normals"),
        |h| past_coordinates(&coordinates_by_element, h),
        |bytes, count, h| {
            decode_vertex_normals(ctx, work_bound, bytes, count, h.normal_quantization_factor)
        },
        |h, source_offset, decoded, byte_len| DisplayJtVertexNormals {
            id: format!("{}-vertex-normals", h.element),
            vertex_records_header: h.id.clone(),
            normals: decoded.values,
            normal_hash: decoded.hash,
            byte_len,
            source_offset,
        },
    )
}

pub(super) fn display_jt_vertex_colors(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    container: &Container,
    vertex_headers: &[DisplayJtCompressedVertexRecordsHeader],
    coordinate_headers: &[DisplayJtVertexCoordinateArrayHeader],
    coordinates: &[DisplayJtVertexCoordinates],
    (normals, unread): (&[DisplayJtVertexNormals], &mut DisplayJtUnreadReasons),
) -> Result<Vec<DisplayJtVertexColors>, CodecError> {
    let coordinates_by_element = element_coordinates(coordinate_headers, coordinates);
    let normals_by_header = first_by_key(normals, |normal| normal.vertex_records_header.as_str());
    decode_jt_vertex_attribute_arrays(
        (ctx, unread),
        container,
        vertex_headers,
        (0x30, "nx JT vertex colors"),
        |h| past_normals(&coordinates_by_element, &normals_by_header, h),
        |bytes, count, h| {
            decode_vertex_colors(ctx, work_bound, bytes, count, h.color_quantization_bits)
        },
        |h, source_offset, decoded, byte_len| DisplayJtVertexColors {
            id: format!("{}-vertex-colors", h.element),
            vertex_records_header: h.id.clone(),
            colors: decoded.values,
            color_hash: decoded.hash,
            byte_len,
            source_offset,
        },
    )
}

#[derive(Clone, Copy)]
pub(super) struct DisplayJtTextureCoordinateInputs<'a, 'b> {
    pub(super) container: &'a Container<'b>,
    pub(super) vertex_headers: &'a [DisplayJtCompressedVertexRecordsHeader],
    pub(super) coordinate_headers: &'a [DisplayJtVertexCoordinateArrayHeader],
    pub(super) coordinates: &'a [DisplayJtVertexCoordinates],
    pub(super) normals: &'a [DisplayJtVertexNormals],
    pub(super) colors: &'a [DisplayJtVertexColors],
}

fn texture_channel_shift(channel: u8) -> Option<u32> {
    if channel >= 8 {
        return None;
    }
    u32::from(channel).checked_mul(4_u32)?.checked_add(8_u32)
}

fn is_texture_channel_bound(vertex_bindings: u64, channel: u8) -> bool {
    texture_channel_shift(channel)
        .and_then(|shift| 0xf_u64.checked_shl(shift))
        .is_some_and(|mask| vertex_bindings & mask != 0)
}

fn texture_channel_binding(vertex_bindings: u64, channel: u8) -> Option<u64> {
    let shift = texture_channel_shift(channel)?;
    Some(vertex_bindings.checked_shr(shift)? & 0xf_u64)
}

pub(super) fn display_jt_vertex_texture_coordinates(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    inputs: DisplayJtTextureCoordinateInputs<'_, '_>,
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtVertexTextureCoordinates>, CodecError> {
    let DisplayJtTextureCoordinateInputs {
        container,
        vertex_headers,
        coordinate_headers,
        coordinates,
        normals,
        colors,
    } = inputs;
    let coordinates_by_element = element_coordinates(coordinate_headers, coordinates);
    let normals_by_header = first_by_key(normals, |normal| normal.vertex_records_header.as_str());
    let colors_by_header = first_by_key(colors, |color| color.vertex_records_header.as_str());
    let mut arrays = Vec::new();
    'headers: for vertex_header in vertex_headers {
        if !(0..8_u8)
            .any(|channel| is_texture_channel_bound(vertex_header.vertex_bindings, channel))
        {
            continue;
        }
        if vertex_header.vertex_attribute_count == 0 {
            unread.note(
                &vertex_header.id,
                "texture bindings with zero attribute count",
            );
            continue;
        }
        let Some(mut source_offset) = past_colors(
            &coordinates_by_element,
            &normals_by_header,
            &colors_by_header,
            vertex_header,
        ) else {
            unread.note(
                &vertex_header.id,
                "missing predecessor array before texture coords",
            );
            continue;
        };
        for channel in (0..8_u8)
            .filter(|&channel| is_texture_channel_bound(vertex_header.vertex_bindings, channel))
        {
            let Some(bytes) = container.bounded_entry_tail(source_offset) else {
                unread.note(&vertex_header.id, "texture coordinate tail out of bounds");
                continue 'headers;
            };
            let Some(DecodedVertexArray {
                values,
                hash: texture_coordinate_hash,
                byte_len,
            }) = decode_vertex_texture_coordinates(
                ctx,
                work_bound,
                bytes,
                cadmpeg_core::decode::index_from_u32(vertex_header.vertex_attribute_count),
                vertex_header.texture_quantization_bits,
            )?
            else {
                unread.note(&vertex_header.id, "malformed texture coordinate array");
                continue 'headers;
            };
            let Ok(byte_len) = u32::try_from(byte_len) else {
                unread.note(&vertex_header.id, "texture coordinate length exceeds u32");
                continue 'headers;
            };

            ctx.charge_entities(1, "nx JT texture coordinates")?;

            arrays.push(DisplayJtVertexTextureCoordinates {
                id: format!("{}-texture-coordinates-{channel}", vertex_header.element),
                vertex_records_header: vertex_header.id.clone(),
                channel,
                values,
                texture_coordinate_hash,
                byte_len,
                source_offset,
            });
            let Some(next) = source_offset.checked_add(u64::from(byte_len)) else {
                unread.note(&vertex_header.id, "texture coordinate offset overflow");
                continue 'headers;
            };
            source_offset = next;
        }
    }
    Ok(arrays)
}

#[derive(Clone, Copy)]
pub(super) struct DisplayJtVertexFlagInputs<'a, 'b> {
    pub(super) container: &'a Container<'b>,
    pub(super) vertex_headers: &'a [DisplayJtCompressedVertexRecordsHeader],
    pub(super) coordinate_headers: &'a [DisplayJtVertexCoordinateArrayHeader],
    pub(super) coordinates: &'a [DisplayJtVertexCoordinates],
    pub(super) normals: &'a [DisplayJtVertexNormals],
    pub(super) colors: &'a [DisplayJtVertexColors],
    pub(super) texture_coordinates: &'a [DisplayJtVertexTextureCoordinates],
}

pub(super) fn display_jt_vertex_flags(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    inputs: DisplayJtVertexFlagInputs<'_, '_>,
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtVertexFlags>, CodecError> {
    let DisplayJtVertexFlagInputs {
        container,
        vertex_headers,
        coordinate_headers,
        coordinates,
        normals,
        colors,
        texture_coordinates,
    } = inputs;
    let coordinates_by_element = element_coordinates(coordinate_headers, coordinates);
    let normals_by_header = first_by_key(normals, |array| array.vertex_records_header.as_str());
    let colors_by_header = first_by_key(colors, |array| array.vertex_records_header.as_str());
    let texture_coordinates_by_channel = first_by_key(texture_coordinates, |array| {
        (array.vertex_records_header.as_str(), array.channel)
    });
    let mut arrays = Vec::new();
    'headers: for vertex_header in vertex_headers {
        if vertex_header.vertex_attribute_count == 0 || vertex_header.vertex_bindings & 0x40 == 0 {
            continue;
        }
        let Some(mut source_offset) = past_colors(
            &coordinates_by_element,
            &normals_by_header,
            &colors_by_header,
            vertex_header,
        ) else {
            unread.note(
                &vertex_header.id,
                "missing predecessor array before vertex flags",
            );
            continue;
        };
        for channel in (0..8_u8)
            .filter(|&channel| is_texture_channel_bound(vertex_header.vertex_bindings, channel))
        {
            let Some(array) =
                texture_coordinates_by_channel.get(&(vertex_header.id.as_str(), channel))
            else {
                unread.note(
                    &vertex_header.id,
                    "missing texture array before vertex flags",
                );
                continue 'headers;
            };
            let Some(next) = source_offset.checked_add(u64::from(array.byte_len)) else {
                unread.note(&vertex_header.id, "vertex flag offset overflow");
                continue 'headers;
            };
            source_offset = next;
        }
        let Some(bytes) = container.bounded_entry_tail(source_offset) else {
            unread.note(&vertex_header.id, "vertex flag tail out of bounds");
            continue;
        };
        let Some((values, byte_len)) = decode_vertex_flags(
            ctx,
            work_bound,
            bytes,
            cadmpeg_core::decode::index_from_u32(vertex_header.vertex_attribute_count),
        )?
        else {
            unread.note(&vertex_header.id, "malformed vertex flag array");
            continue;
        };
        let Ok(byte_len) = u32::try_from(byte_len) else {
            unread.note(&vertex_header.id, "vertex flag length exceeds u32");
            continue;
        };

        ctx.charge_entities(1, "nx JT vertex flags")?;

        arrays.push(DisplayJtVertexFlags {
            id: format!("{}-vertex-flags", vertex_header.element),
            vertex_records_header: vertex_header.id.clone(),
            values,
            byte_len,
            source_offset,
        });
    }
    Ok(arrays)
}

pub(super) fn display_jt_compressed_element_sequences(
    cache: &mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    segments: &[DisplayJtSegment],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<
    (
        Vec<DisplayJtCompressedElement>,
        Vec<DisplayJtCompressedElementSequence>,
    ),
    cadmpeg_core::CodecError,
> {
    let mut elements = Vec::new();
    let mut sequences = Vec::new();
    for segment in segments
        .iter()
        .filter(|segment| segment.compression.is_some())
    {
        let Some(inflated) = inflate_display_jt_segment(cache, ctx, container, segment)? else {
            unread.note(&segment.document, "segment inflation failed");
            continue;
        };
        let Some((parsed, framed_end)) = inflated.elements() else {
            unread.note(&segment.document, "malformed inflated element sequence");
            continue;
        };
        let Some(payload_source_offset) = segment.source_offset.checked_add(24_u64) else {
            return Err(display_jt_framing_error("source_offset overflows u64"));
        };
        let mut element_ids = Vec::new();
        for (ordinal, element) in parsed.iter().enumerate() {
            let id = format!("{}-inflated-element-{ordinal}", segment.id);
            element_ids.push(id.clone());
            elements.push(DisplayJtCompressedElement {
                id,
                segment: segment.id.clone(),
                segment_type: segment.segment_type,
                ordinal: u32::try_from(ordinal)
                    .map_err(|_| display_jt_framing_error("ordinal exceeds u32"))?,
                object_type_id: (element.object_type_id).into(),
                object_id: element.object_id,
                object_base_type: element.object_base_type,
                body_byte_len: u32::try_from(element.body.len())
                    .map_err(|_| display_jt_framing_error("body_byte_len exceeds u32"))?
                    .try_into()
                    .map_err(display_jt_framing_error)?,
                body_sha256: Sha256Digest::digest(&inflated.bytes[element.body.clone()]),
                inflated_offset: u32::try_from(element.offset)
                    .map_err(|_| display_jt_framing_error("inflated_offset exceeds u32"))?,
                source_offset: payload_source_offset,
            });
        }
        let tail = &inflated.bytes[framed_end..];
        sequences.push(
            DisplayJtCompressedElementSequence::try_from(DisplayJtCompressedElementSequenceWire {
                id: format!("{}-inflated-sequence", segment.id),
                segment: segment.id.clone(),
                segment_type: segment.segment_type,
                elements: element_ids,
                framed_byte_len: u32::try_from(framed_end)
                    .map_err(|_| display_jt_framing_error("framed_byte_len exceeds u32"))?,
                tail: tail.to_vec().into(),
                tail_sha256: Sha256Digest::digest(tail),
                source_offset: payload_source_offset,
            })
            .map_err(display_jt_framing_error)?,
        );
    }
    Ok((elements, sequences))
}

fn display_jt_framing_error(message: &str) -> cadmpeg_core::CodecError {
    cadmpeg_core::CodecError::malformed(format!(
        "{}: {message}",
        crate::loss::NxLossCode::DisplayJtGraphRejected.code()
    ))
}

pub(super) fn display_jt_string_property_atoms(
    cache: &mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    segments: &[DisplayJtSegment],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtStringPropertyAtom>, CodecError> {
    let mut atoms = Vec::new();
    'segments: for segment in segments.iter().filter(|segment| segment.segment_type == 31) {
        if segment.compression.is_none() {
            continue;
        }
        let Some(inflated) = inflate_display_jt_segment(cache, ctx, container, segment)? else {
            unread.note(&segment.document, "property segment inflation failed");
            continue;
        };
        let Some((elements, _)) = inflated.elements() else {
            unread.note(&segment.document, "malformed property element sequence");
            continue;
        };
        let Some(payload_source_offset) = segment.source_offset.checked_add(24_u64) else {
            unread.note(&segment.document, "string property segment offset overflow");
            continue;
        };
        for (ordinal, element) in elements.iter().enumerate() {
            if element.object_type_id != STRING_PROPERTY_ATOM_TYPE || element.object_base_type != 5
            {
                unread.note(&segment.document, "unexpected string property atom type");
                continue 'segments;
            }
            let Some(value) =
                parse_jt9_string_property_atom_body(ctx, &inflated.bytes[element.body.clone()])?
            else {
                unread.note(&segment.document, "malformed string property atom body");
                continue 'segments;
            };

            ctx.charge_entities(1, "store DisplayJT string property atom")?;

            atoms.push(DisplayJtStringPropertyAtom {
                id: format!("{}-string-property-atom-{ordinal}", segment.id),
                element: format!("{}-inflated-element-{ordinal}", segment.id),
                object_id: element.object_id,
                value,
                source_offset: payload_source_offset,
            });
        }
    }
    Ok(atoms)
}
pub(super) fn display_jt_shape_lod_bindings(
    cache: &mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    segments: &[DisplayJtSegment],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtShapeLodBinding>, CodecError> {
    let mut targets = BTreeMap::new();
    for segment in segments.iter().filter(|s| s.segment_type == 7) {
        cadmpeg_core::decode::insert_unique(
            &mut targets,
            (segment.document.as_str(), segment.segment_id.into_inner()),
            segment,
        );
    }
    let mut bindings = Vec::new();
    'segments: for scene_segment in segments.iter().filter(|segment| segment.segment_type == 1) {
        if scene_segment.compression.is_none() {
            continue;
        }
        let Some(inflated) = inflate_display_jt_segment(cache, ctx, container, scene_segment)?
        else {
            unread.note(&scene_segment.document, "scene segment inflation failed");
            continue;
        };
        let Some((_, scene_end)) = inflated.elements() else {
            unread.note(&scene_segment.document, "malformed scene element sequence");
            continue;
        };
        let tail = &inflated.bytes[scene_end..];
        let Some((property_atoms, property_table_offset)) = parse_element_sequence(tail) else {
            unread.note(&scene_segment.document, "malformed property atom sequence");
            continue;
        };
        let mut strings = BTreeMap::new();
        let mut late_loaded = BTreeMap::new();
        for atom in property_atoms {
            let body = &tail[atom.body];
            if atom.object_type_id == STRING_PROPERTY_ATOM_TYPE && atom.object_base_type == 5 {
                let Some(value) = parse_jt9_string_property_atom_body(ctx, body)? else {
                    unread.note(&scene_segment.document, "malformed string property atom");
                    continue 'segments;
                };
                strings.insert(atom.object_id, value);
            } else if atom.object_type_id == LATE_LOADED_PROPERTY_ATOM_TYPE
                && atom.object_base_type == 8
            {
                let Some(prop) = parse_jt9_late_loaded_property_atom_body(body) else {
                    unread.note(
                        &scene_segment.document,
                        "malformed late-loaded property atom",
                    );
                    continue 'segments;
                };
                late_loaded.insert(
                    atom.object_id,
                    (
                        prop.state_flags,
                        prop.property_version,
                        prop.segment_id,
                        prop.segment_type,
                        prop.payload_object_id,
                        prop.reserved_value,
                    ),
                );
            }
        }
        let table = &tail[property_table_offset..];
        let mut table_view = View::over_retained(table);
        let Some(table_version) = table_view.u16_le() else {
            unread.note(&scene_segment.document, "truncated property table version");
            continue;
        };
        let Some(table_count) = table_view.u32_le() else {
            unread.note(&scene_segment.document, "truncated property table count");
            continue;
        };
        let Some(payload_source_offset) = scene_segment.source_offset.checked_add(24_u64) else {
            unread.note(&scene_segment.document, "scene segment offset overflow");
            continue;
        };
        for table_ordinal in 0..table_count {
            let Some(shape_node_object_id) = table_view.u32_le() else {
                unread.note(&scene_segment.document, "truncated property table node id");
                continue 'segments;
            };
            let mut pair_ordinal: Option<u32> = Some(0_u32);
            loop {
                let Some(key_object_id) = table_view.u32_le() else {
                    unread.note(&scene_segment.document, "truncated property table key id");
                    continue 'segments;
                };
                if key_object_id == 0 {
                    break;
                }
                let Some(current_pair_ordinal) = pair_ordinal else {
                    unread.note(
                        &scene_segment.document,
                        "property table pair count overflow",
                    );
                    continue 'segments;
                };
                pair_ordinal = current_pair_ordinal.checked_add(1_u32);
                let Some(value_object_id) = table_view.u32_le() else {
                    unread.note(&scene_segment.document, "truncated property table value id");
                    continue 'segments;
                };
                if strings.get(&key_object_id).map(String::as_str) == Some(SHAPE_IMPLEMENTATION_KEY)
                {
                    let Some((
                        state_flags,
                        property_version,
                        segment_id,
                        segment_type,
                        payload_object_id,
                        reserved_value,
                    )) = late_loaded.get(&value_object_id)
                    else {
                        unread.note(
                            &scene_segment.document,
                            "missing late-loaded shape property",
                        );
                        continue 'segments;
                    };
                    let Some(Some(target)) =
                        targets.get(&(scene_segment.document.as_str(), *segment_id))
                    else {
                        unread.note(
                            &scene_segment.document,
                            "unresolved shape LOD target segment",
                        );
                        continue 'segments;
                    };
                    if *segment_type != 7 {
                        unread.note(&scene_segment.document, "invalid shape LOD target type");
                        continue 'segments;
                    }
                    ctx.charge_entities(1, "store DisplayJT shape LOD binding")?;
                    bindings.push(DisplayJtShapeLodBinding {
                        id: format!(
                            "{}-shape-lod-binding-{table_ordinal}-{current_pair_ordinal}",
                            scene_segment.id
                        ),
                        scene_segment: scene_segment.id.clone(),
                        table_version,
                        shape_node_object_id,
                        key_object_id,
                        key: SHAPE_IMPLEMENTATION_KEY.to_string(),
                        value_object_id,
                        state_flags: *state_flags,
                        property_version: *property_version,
                        shape_segment: target.id.clone(),
                        payload_object_id: *payload_object_id,
                        reserved_value: *reserved_value,
                        source_offset: payload_source_offset,
                    });
                }
            }
        }
        if !table_view.is_empty() {
            unread.note(&scene_segment.document, "trailing bytes in property table");
        }
    }
    Ok(bindings)
}
enum JtStep<T> {
    Skip,
    Reject(&'static str),
    Take(T),
}

struct JtSceneElement<'a> {
    document: &'a DisplayJtDocument,
    segment: &'a DisplayJtSegment,
    source_offset: u64,
    ordinal: usize,
    element: &'a ParsedJtElement,
    body: &'a [u8],
}

fn jt9_compressed_segment(document: &DisplayJtDocument, segment: &DisplayJtSegment) -> JtStep<()> {
    if document.version.major() != 9 || segment.compression.is_none() {
        JtStep::Skip
    } else {
        JtStep::Take(())
    }
}

fn pre_jt10_segment(document: &DisplayJtDocument, segment: &DisplayJtSegment) -> JtStep<()> {
    if document.version.major() >= 10 || segment.compression.is_none() {
        JtStep::Skip
    } else {
        JtStep::Take(())
    }
}

fn decode_jt_scene_elements<T>(
    cache: &mut DisplayJtInflations,
    (ctx, unread): (&DecodeContext<'_>, &mut DisplayJtUnreadReasons),
    (container, segments, documents): (&Container, &[DisplayJtSegment], &[DisplayJtDocument]),
    admit: impl Fn(&DisplayJtDocument, &DisplayJtSegment) -> JtStep<()>,
    mut decode: impl FnMut(JtSceneElement<'_>) -> Result<JtStep<T>, CodecError>,
) -> Result<Vec<T>, CodecError> {
    let mut records = Vec::new();
    'segments: for segment in segments.iter().filter(|segment| segment.segment_type == 1) {
        let Some(document) = documents
            .iter()
            .find(|document| document.id == segment.document)
        else {
            unread.note(
                &segment.document,
                "missing owning document for scene segment",
            );
            continue;
        };
        match admit(document, segment) {
            JtStep::Skip => continue,
            JtStep::Reject(reason) => {
                unread.note(&segment.document, reason);
                continue;
            }
            JtStep::Take(()) => {}
        }
        let Some(inflated) = inflate_display_jt_segment(cache, ctx, container, segment)? else {
            unread.note(&segment.document, "scene segment inflation failed");
            continue;
        };
        let Some((elements, _)) = inflated.elements() else {
            unread.note(&segment.document, "malformed scene element sequence");
            continue;
        };
        let Some(source_offset) = segment.source_offset.checked_add(24_u64) else {
            unread.note(&segment.document, "scene segment offset overflow");
            continue;
        };
        for (ordinal, element) in elements.iter().enumerate() {
            let scene = JtSceneElement {
                document,
                segment,
                source_offset,
                ordinal,
                element,
                body: &inflated.bytes[element.body.clone()],
            };
            match decode(scene)? {
                JtStep::Skip => {}
                JtStep::Reject(reason) => {
                    unread.note(&segment.document, reason);
                    continue 'segments;
                }
                JtStep::Take(record) => records.push(record),
            }
        }
    }
    Ok(records)
}

fn family_data_digest(family_data: &[u8]) -> Result<(u32, Sha256Digest), CodecError> {
    Ok((
        u32::try_from(family_data.len())
            .map_err(|_| CodecError::malformed("DisplayJT count exceeds u32"))?,
        Sha256Digest::digest(family_data),
    ))
}

fn decode_typed_scene_elements<P, R>(
    cache: &mut DisplayJtInflations,
    (ctx, unread): (&DecodeContext<'_>, &mut DisplayJtUnreadReasons),
    scene: (&Container, &[DisplayJtSegment], &[DisplayJtDocument]),
    admit: impl Fn(&DisplayJtDocument, &DisplayJtSegment) -> JtStep<()>,
    (type_guid, expected_base_type, charge_label): ([u8; 16], Option<u8>, &'static str),
    mut parse: impl FnMut(&[u8]) -> Result<Option<P>, CodecError>,
    mut build: impl FnMut(&DisplayJtSegment, u64, usize, &ParsedJtElement, P) -> R,
) -> Result<Vec<R>, CodecError> {
    decode_jt_scene_elements(
        cache,
        (ctx, unread),
        scene,
        admit,
        |JtSceneElement {
             segment,
             source_offset,
             ordinal,
             element,
             body,
             ..
         }| {
            if element.object_type_id != type_guid {
                return Ok(JtStep::Skip);
            }
            if expected_base_type.is_some_and(|expected| element.object_base_type != expected) {
                return Ok(JtStep::Reject("unexpected scene element base type"));
            }
            let Some(parsed) = parse(body)? else {
                return Ok(JtStep::Reject("malformed scene element body"));
            };
            ctx.charge_entities(1, charge_label)?;
            Ok(JtStep::Take(build(
                segment,
                source_offset,
                ordinal,
                element,
                parsed,
            )))
        },
    )
}

pub(super) fn display_jt_base_node_data(
    cache: &mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    segments: &[DisplayJtSegment],
    documents: &[DisplayJtDocument],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtBaseNodeData>, CodecError> {
    decode_jt_scene_elements(
        cache,
        (ctx, unread),
        (container, segments, documents),
        |_, segment| {
            if segment.compression.is_none() {
                JtStep::Skip
            } else {
                JtStep::Take(())
            }
        },
        |JtSceneElement {
             document,
             segment,
             source_offset,
             ordinal,
             element,
             body,
         }| {
            if element.object_base_type > 2 {
                return Ok(JtStep::Skip);
            }
            let Some((version, flags, attribute_object_ids, family_data)) =
                parse_base_node_body(body, document.version.major())
            else {
                return Ok(JtStep::Reject("malformed base node body"));
            };
            let attribute_object_ids = read_object_ids(attribute_object_ids);
            let (family_data_byte_len, family_data_sha256) = family_data_digest(family_data)?;

            ctx.charge_entities(1, "store DisplayJT base node")?;

            Ok(JtStep::Take(DisplayJtBaseNodeData {
                id: format!("{}-base-node-{ordinal}", segment.id),
                element: format!("{}-inflated-element-{ordinal}", segment.id),
                object_type_id: (element.object_type_id).into(),
                object_id: element.object_id,
                version,
                flags,
                attribute_object_ids,
                family_data_byte_len,
                family_data_sha256,
                source_offset,
            }))
        },
    )
}
pub(super) fn display_jt_group_node_data(
    cache: &mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    segments: &[DisplayJtSegment],
    documents: &[DisplayJtDocument],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtGroupNodeData>, CodecError> {
    decode_jt_scene_elements(
        cache,
        (ctx, unread),
        (container, segments, documents),
        jt9_compressed_segment,
        |JtSceneElement {
             segment,
             source_offset,
             ordinal,
             element,
             body,
             ..
         }| {
            if element.object_base_type != 1 {
                return Ok(JtStep::Skip);
            }
            let Some((version, child_object_ids, family_data)) = parse_jt9_group_node_body(body)
            else {
                return Ok(JtStep::Reject("malformed group node body"));
            };
            let child_object_ids = read_object_ids(child_object_ids);
            if version != 1 {
                return Ok(JtStep::Reject("unsupported group node version"));
            }
            let (family_data_byte_len, family_data_sha256) = family_data_digest(family_data)?;

            ctx.charge_entities(1, "store DisplayJT group node")?;

            Ok(JtStep::Take(DisplayJtGroupNodeData {
                id: format!("{}-group-node-data-{ordinal}", segment.id),
                base_node: format!("{}-base-node-{ordinal}", segment.id),
                object_id: element.object_id,
                version,
                child_object_ids,
                family_data_byte_len,
                family_data_sha256,
                source_offset,
            }))
        },
    )
}
pub(super) fn display_jt_instance_nodes(
    cache: &mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    segments: &[DisplayJtSegment],
    documents: &[DisplayJtDocument],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtInstanceNode>, CodecError> {
    decode_typed_scene_elements(
        cache,
        (ctx, unread),
        (container, segments, documents),
        jt9_compressed_segment,
        (INSTANCE_NODE_TYPE, Some(0), "store DisplayJT instance node"),
        |body| Ok(parse_jt9_instance_node_body(body)),
        |segment, source_offset, ordinal, element, (version, child_object_id)| {
            DisplayJtInstanceNode {
                id: format!("{}-instance-node-{ordinal}", segment.id),
                base_node: format!("{}-base-node-{ordinal}", segment.id),
                object_id: element.object_id,
                version,
                child_object_id,
                source_offset,
            }
        },
    )
}
pub(super) fn display_jt_geometric_transform_attributes(
    cache: &mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    segments: &[DisplayJtSegment],
    documents: &[DisplayJtDocument],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtGeometricTransformAttribute>, CodecError> {
    decode_typed_scene_elements(
        cache,
        (ctx, unread),
        (container, segments, documents),
        jt9_compressed_segment,
        (
            GEOMETRIC_TRANSFORM_TYPE,
            Some(3),
            "store DisplayJT geometric transform",
        ),
        |body| Ok(parse_jt9_geometric_transform_body(body)),
        |segment,
         source_offset,
         ordinal,
         element,
         (state_flags, field_inhibit_flags, stored_values_mask, matrix)| {
            DisplayJtGeometricTransformAttribute {
                id: format!("{}-geometric-transform-{ordinal}", segment.id),
                element: format!("{}-inflated-element-{ordinal}", segment.id),
                object_id: element.object_id,
                state_flags,
                field_inhibit_flags,
                stored_values_mask,
                matrix,
                source_offset,
            }
        },
    )
}
pub(super) fn display_jt_material_attributes(
    cache: &mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    segments: &[DisplayJtSegment],
    documents: &[DisplayJtDocument],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtMaterialAttribute>, CodecError> {
    decode_typed_scene_elements(
        cache,
        (ctx, unread),
        (container, segments, documents),
        jt9_compressed_segment,
        (
            MATERIAL_ATTRIBUTE_TYPE,
            Some(3),
            "store DisplayJT material attribute",
        ),
        |body| Ok(parse_jt9_material_body(body)),
        |segment,
         source_offset,
         ordinal,
         element,
         (state_flags, field_inhibit_flags, version, data_flags, colors, shininess)| {
            DisplayJtMaterialAttribute {
                id: format!("{}-material-attribute-{ordinal}", segment.id),
                element: format!("{}-inflated-element-{ordinal}", segment.id),
                object_id: element.object_id,
                state_flags,
                field_inhibit_flags,
                version,
                data_flags,
                ambient: colors[0],
                diffuse: colors[1],
                specular: colors[2],
                emission: colors[3],
                shininess,
                source_offset,
            }
        },
    )
}
pub(super) fn display_jt_partition_nodes(
    cache: &mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    segments: &[DisplayJtSegment],
    documents: &[DisplayJtDocument],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtPartitionNode>, CodecError> {
    decode_typed_scene_elements(
        cache,
        (ctx, unread),
        (container, segments, documents),
        pre_jt10_segment,
        (PARTITION_NODE_TYPE, None, "store DisplayJT partition node"),
        |body| parse_jt9_partition_node_body(ctx, body),
        |segment, source_offset, ordinal, element, node| DisplayJtPartitionNode {
            id: format!("{}-partition-node-{ordinal}", segment.id),
            base_node: format!("{}-base-node-{ordinal}", segment.id),
            object_id: element.object_id,
            group_version: node.group_version,
            child_object_ids: node.child_object_ids,
            file_name: node.file_name,
            transformed_bounds: node.transformed_bounds,
            area: node.area,
            vertex_count_range: node.vertex_count_range,
            node_count_range: node.node_count_range,
            polygon_count_range: node.polygon_count_range,
            bounds: node.bounds,
            source_offset,
        },
    )
}
pub(super) fn display_jt_range_lod_nodes(
    cache: &mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    segments: &[DisplayJtSegment],
    documents: &[DisplayJtDocument],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtRangeLodNode>, CodecError> {
    decode_typed_scene_elements(
        cache,
        (ctx, unread),
        (container, segments, documents),
        pre_jt10_segment,
        (RANGE_LOD_NODE_TYPE, None, "store DisplayJT range LOD node"),
        |body| Ok(parse_jt9_range_lod_node_body(body)),
        |segment, source_offset, ordinal, element, node| DisplayJtRangeLodNode {
            id: format!("{}-range-lod-node-{ordinal}", segment.id),
            base_node: format!("{}-base-node-{ordinal}", segment.id),
            object_id: element.object_id,
            group_version: node.group_version,
            child_object_ids: node.child_object_ids,
            lod_version: node.lod_version,
            reserved_values: node.reserved_values,
            reserved_value: node.reserved_value,
            range_version: node.range_version,
            range_limits: node.range_limits,
            center: node.center,
            source_offset,
        },
    )
}
pub(super) fn display_jt_tri_strip_shape_nodes(
    cache: &mut DisplayJtInflations,
    ctx: &DecodeContext<'_>,
    container: &Container,
    segments: &[DisplayJtSegment],
    documents: &[DisplayJtDocument],
    unread: &mut DisplayJtUnreadReasons,
) -> Result<Vec<DisplayJtTriStripShapeNode>, CodecError> {
    decode_typed_scene_elements(
        cache,
        (ctx, unread),
        (container, segments, documents),
        jt9_compressed_segment,
        (
            TRI_STRIP_SHAPE_NODE_TYPE,
            Some(2),
            "store DisplayJT tri strip shape node",
        ),
        |body| Ok(parse_jt9_tri_strip_shape_node_body(body)),
        |segment, source_offset, ordinal, element, node| DisplayJtTriStripShapeNode {
            id: format!("{}-tri-strip-shape-node-{ordinal}", segment.id),
            base_node: format!("{}-base-node-{ordinal}", segment.id),
            object_id: element.object_id,
            reserved_bounds: node.reserved_bounds,
            untransformed_bounds: node.untransformed_bounds,
            area: node.area,
            vertex_count_range: node.vertex_count_range,
            node_count_range: node.node_count_range,
            polygon_count_range: node.polygon_count_range,
            memory_byte_len: node.memory_byte_len,
            compression_level: node.compression_level,
            vertex_version: node.vertex_version,
            vertex_bindings: node.vertex_bindings,
            vertex_quantization_bits: node.vertex_quantization_bits,
            normal_quantization_factor: node.normal_quantization_factor,
            texture_quantization_bits: node.texture_quantization_bits,
            color_quantization_bits: node.color_quantization_bits,
            source_offset,
        },
    )
}

fn jt_channel_kind(name: &str) -> Option<cadmpeg_ir::design::names::CodecName> {
    cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("nx"), name)
}

struct DisplayJtPath {
    placement: Transform,
    final_transform: bool,
    ambient: [Option<UnitBinary32>; 4],
    diffuse: [Option<UnitBinary32>; 4],
    specular: [Option<UnitBinary32>; 4],
    emission: [Option<UnitBinary32>; 4],
    shininess: Option<JtShininess>,
    override_vertex_colors: Option<bool>,
    final_material: bool,
    node_path: Vec<u32>,
    instance_path: Vec<String>,
}

#[derive(Clone, Copy)]
pub(super) struct DisplayJtTessellationInputs<'a> {
    pub(super) meshes: &'a [DisplayJtPolygonMesh],
    pub(super) coordinates: &'a [DisplayJtVertexCoordinates],
    pub(super) normals: &'a [DisplayJtVertexNormals],
    pub(super) colors: &'a [DisplayJtVertexColors],
    pub(super) texture_coordinates: &'a [DisplayJtVertexTextureCoordinates],
    pub(super) vertex_flags: &'a [DisplayJtVertexFlags],
    pub(super) vertex_headers: &'a [DisplayJtCompressedVertexRecordsHeader],
    pub(super) coordinate_headers: &'a [DisplayJtVertexCoordinateArrayHeader],
    pub(super) shape_elements: &'a [DisplayJtShapeLodElement],
    pub(super) bindings: &'a [DisplayJtShapeLodBinding],
    pub(super) shape_nodes: &'a [DisplayJtTriStripShapeNode],
    pub(super) base_nodes: &'a [DisplayJtBaseNodeData],
    pub(super) group_nodes: &'a [DisplayJtGroupNodeData],
    pub(super) instance_nodes: &'a [DisplayJtInstanceNode],
    pub(super) transforms: &'a [DisplayJtGeometricTransformAttribute],
    pub(super) materials: &'a [DisplayJtMaterialAttribute],
    pub(super) compressed_elements: &'a [DisplayJtCompressedElement],
}

fn accumulate_display_jt_material(
    path: &mut DisplayJtPath,
    attribute: &DisplayJtMaterialAttribute,
) {
    const AMBIENT: u32 = 1 << 0;
    const LEGACY_DIFFUSE: u32 = 1 << 1;
    const SPECULAR: u32 = 1 << 2;
    const EMISSION: u32 = 1 << 3;
    const SHININESS: u32 = 1 << 4;
    const OVERRIDE_VERTEX_COLORS: u32 = 1 << 5;
    const DIFFUSE_RGB: u32 = 1 << 7;
    const DIFFUSE_ALPHA: u32 = 1 << 8;
    if attribute.state_flags & 0x04 != 0 || path.final_material && attribute.state_flags & 0x02 == 0
    {
        return;
    }
    let rgb_inhibited = match attribute.version {
        JtMaterialVersion::One => attribute.field_inhibit_flags & LEGACY_DIFFUSE != 0,
        JtMaterialVersion::Two(_) => attribute.field_inhibit_flags & DIFFUSE_RGB != 0,
    };
    let alpha_inhibited = match attribute.version {
        JtMaterialVersion::One => attribute.field_inhibit_flags & LEGACY_DIFFUSE != 0,
        JtMaterialVersion::Two(_) => attribute.field_inhibit_flags & DIFFUSE_ALPHA != 0,
    };
    for (flag, target, source) in [
        (AMBIENT, &mut path.ambient, attribute.ambient),
        (SPECULAR, &mut path.specular, attribute.specular),
        (EMISSION, &mut path.emission, attribute.emission),
    ] {
        if attribute.field_inhibit_flags & flag == 0 {
            for (slot, component) in target.iter_mut().zip(source) {
                *slot = Some(component);
            }
        }
    }
    if attribute.field_inhibit_flags & SHININESS == 0 {
        path.shininess = Some(attribute.shininess);
    }
    if !rgb_inhibited {
        for (target, component) in path.diffuse[..3].iter_mut().zip(attribute.diffuse) {
            *target = Some(component);
        }
    }
    if !alpha_inhibited {
        path.diffuse[3] = Some(attribute.diffuse[3]);
    }
    if attribute.field_inhibit_flags & OVERRIDE_VERTEX_COLORS == 0 {
        path.override_vertex_colors = Some(attribute.data_flags & 0x20 != 0);
    }
    path.final_material |= attribute.state_flags & 0x01 != 0;
}

fn display_jt_path_properties(
    path: &DisplayJtPath,
) -> std::collections::BTreeMap<cadmpeg_core::text::NonBlankString, FiniteReal> {
    let mut properties = std::collections::BTreeMap::new();
    for (channel, rgba) in [
        ("ambient", path.ambient),
        ("specular", path.specular),
        ("emission", path.emission),
    ] {
        for (component, value) in ["r", "g", "b", "a"].into_iter().zip(rgba) {
            if let (Some(key), Some(real)) = (
                cadmpeg_core::text::NonBlankString::new(format!("{channel}.{component}")),
                value.and_then(|v| FiniteReal::new(f64::from(v.get()))),
            ) {
                properties.insert(key, real);
            }
        }
    }
    if let (Some(key), Some(real)) = (
        cadmpeg_core::text::NonBlankString::new("shininess"),
        path.shininess
            .and_then(|v| FiniteReal::new(f64::from(v.get()))),
    ) {
        properties.insert(key, real);
    }
    properties
}

fn display_jt_path_color(path: &DisplayJtPath) -> Option<Color> {
    Some(Color::from_unit_binary32([
        path.diffuse[0]?,
        path.diffuse[1]?,
        path.diffuse[2]?,
        path.diffuse[3]?,
    ]))
}

struct JtSceneGraph<'b> {
    by_object: BTreeMap<u32, &'b DisplayJtBaseNodeData>,
    parents: BTreeMap<u32, Vec<u32>>,
    instance_ids: BTreeMap<u32, String>,
    transforms: HashMap<u32, Option<&'b DisplayJtGeometricTransformAttribute>>,
    materials: HashMap<u32, Option<&'b DisplayJtMaterialAttribute>>,
}

impl<'b> JtSceneGraph<'b> {
    fn new(
        scene_segment: &str,
        inputs: &DisplayJtTessellationInputs<'b>,
        elements: &HashMap<&str, &DisplayJtCompressedElement>,
    ) -> Option<Self> {
        let in_scene = |element_id: &str| {
            elements
                .get(element_id)
                .is_some_and(|element| element.segment == scene_segment)
        };
        let mut by_object = BTreeMap::new();
        for base in inputs
            .base_nodes
            .iter()
            .filter(|base| in_scene(&base.element))
        {
            if by_object.insert(base.object_id, base).is_some() {
                return None;
            }
        }
        let transforms = unique_by_key(
            inputs
                .transforms
                .iter()
                .filter(|attribute| in_scene(&attribute.element)),
            |attribute| attribute.object_id,
        );
        let materials = unique_by_key(
            inputs
                .materials
                .iter()
                .filter(|attribute| in_scene(&attribute.element)),
            |attribute| attribute.object_id,
        );
        let base_ids = by_object
            .values()
            .map(|base| base.id.as_str())
            .collect::<HashSet<_>>();
        let mut instance_ids = BTreeMap::new();
        for node in inputs.instance_nodes {
            if !base_ids.contains(node.base_node.as_str()) {
                continue;
            }
            if instance_ids
                .insert(node.object_id, node.id.clone())
                .is_some()
            {
                return None;
            }
        }
        let group_children = unique_index(
            inputs
                .group_nodes
                .iter()
                .map(|node| (node.base_node.as_str(), node.child_object_ids.as_slice())),
        );
        let instance_children = unique_index(inputs.instance_nodes.iter().map(|node| {
            (
                node.base_node.as_str(),
                std::slice::from_ref(&node.child_object_id),
            )
        }));
        let mut parents = BTreeMap::<u32, Vec<u32>>::new();
        for (object_id, base) in &by_object {
            let children = match (
                group_children.get(base.id.as_str()),
                instance_children.get(base.id.as_str()),
            ) {
                (None, None) => &[][..],
                (Some(held), None) | (None, Some(held)) => (*held)?,
                (Some(_), Some(_)) => return None,
            };
            for &child in children {
                if !by_object.contains_key(&child) {
                    return None;
                }
                let entry = parents.entry(child).or_default();
                if !entry.contains(object_id) {
                    entry.push(*object_id);
                }
            }
        }
        Some(Self {
            by_object,
            parents,
            instance_ids,
            transforms,
            materials,
        })
    }

    fn node_paths(
        &self,
        ctx: &DecodeContext<'_>,
        shape_object_id: u32,
        visits: &WorkBudget,
    ) -> Result<Option<Vec<DisplayJtPath>>, CodecError> {
        if !self.by_object.contains_key(&shape_object_id) {
            return Ok(None);
        }
        resolve_display_jt_node_paths(ctx, shape_object_id, self, &mut BTreeSet::new(), visits)
    }
}

fn first_by_key<'a, T, K: Eq + Hash>(
    records: &'a [T],
    key: impl Fn(&'a T) -> K,
) -> HashMap<K, &'a T> {
    let mut map = HashMap::new();
    for record in records {
        map.entry(key(record)).or_insert(record);
    }
    map
}

// Vertex arrays follow each other: coordinates, normals (binding 0x8), colors (0x30).
// Each function gives the offset after one of them, or `None` when an array is absent.
fn past_coordinates(
    coordinates_by_element: &HashMap<&str, &DisplayJtVertexCoordinates>,
    header: &DisplayJtCompressedVertexRecordsHeader,
) -> Option<u64> {
    let coordinates = coordinates_by_element.get(header.element.as_str())?;
    coordinates
        .source_offset
        .checked_add(u64::from(coordinates.byte_len))
}

fn advance_if_bound<T>(
    offset: u64,
    header: &DisplayJtCompressedVertexRecordsHeader,
    mask: u64,
    by_header: &HashMap<&str, &T>,
    byte_len: impl Fn(&T) -> u32,
) -> Option<u64> {
    if header.vertex_bindings & mask == 0 {
        return Some(offset);
    }
    offset.checked_add(u64::from(byte_len(by_header.get(header.id.as_str())?)))
}

fn past_normals(
    coordinates_by_element: &HashMap<&str, &DisplayJtVertexCoordinates>,
    normals_by_header: &HashMap<&str, &DisplayJtVertexNormals>,
    header: &DisplayJtCompressedVertexRecordsHeader,
) -> Option<u64> {
    let offset = past_coordinates(coordinates_by_element, header)?;
    advance_if_bound(offset, header, 0x8, normals_by_header, |normal| {
        normal.byte_len
    })
}

fn past_colors(
    coordinates_by_element: &HashMap<&str, &DisplayJtVertexCoordinates>,
    normals_by_header: &HashMap<&str, &DisplayJtVertexNormals>,
    colors_by_header: &HashMap<&str, &DisplayJtVertexColors>,
    header: &DisplayJtCompressedVertexRecordsHeader,
) -> Option<u64> {
    let offset = past_normals(coordinates_by_element, normals_by_header, header)?;
    advance_if_bound(offset, header, 0x30, colors_by_header, |color| {
        color.byte_len
    })
}

fn element_coordinates<'a>(
    coordinate_headers: &'a [DisplayJtVertexCoordinateArrayHeader],
    coordinates: &'a [DisplayJtVertexCoordinates],
) -> HashMap<&'a str, &'a DisplayJtVertexCoordinates> {
    let coordinates_by_header =
        first_by_key(coordinates, |coordinates| coordinates.header.as_str());
    first_by_key(coordinate_headers, |header| header.element.as_str())
        .into_iter()
        .filter_map(|(element, header)| {
            Some((element, *coordinates_by_header.get(header.id.as_str())?))
        })
        .collect()
}

pub(super) fn unique_by_key<T: Copy, K: Eq + Hash>(
    records: impl IntoIterator<Item = T>,
    key: impl Fn(T) -> K,
) -> HashMap<K, Option<T>> {
    unique_index(records.into_iter().map(|record| (key(record), record)))
}

// resource-cap: MAX_JT_NODE_PATH_VISITS = 4
const MAX_JT_NODE_PATH_VISITS: usize = 1 << 16;

fn resolve_display_jt_node_paths(
    ctx: &DecodeContext<'_>,
    object_id: u32,
    lookup: &JtSceneGraph<'_>,
    visiting: &mut BTreeSet<u32>,
    visits: &WorkBudget,
) -> Result<Option<Vec<DisplayJtPath>>, CodecError> {
    let _depth = ctx.enter_nested("resolve JT node path")?;
    if !visits.charge() {
        return Ok(None);
    }
    let Some(base) = lookup.by_object.get(&object_id) else {
        return Ok(None);
    };
    if base.flags & 1 != 0 {
        return Ok(Some(Vec::new()));
    }
    if visiting.contains(&object_id) {
        return Ok(None);
    }
    visiting.insert(object_id);
    let mut parent_states = Vec::new();
    if let Some(ids) = lookup.parents.get(&object_id) {
        for id in ids {
            let Some(paths) = resolve_display_jt_node_paths(ctx, *id, lookup, visiting, visits)?
            else {
                return Ok(None);
            };
            parent_states.extend(paths);
        }
    } else {
        parent_states.push(DisplayJtPath {
            placement: Transform::identity(),
            final_transform: false,
            ambient: [None; 4],
            diffuse: [None; 4],
            specular: [None; 4],
            emission: [None; 4],
            shininess: None,
            override_vertex_colors: None,
            final_material: false,
            node_path: Vec::new(),
            instance_path: Vec::new(),
        });
    }
    visiting.remove(&object_id);
    let mut results = Vec::new();
    for mut path in parent_states {
        for attribute_id in &base.attribute_object_ids {
            let (transform, material) = match (
                lookup.transforms.get(attribute_id),
                lookup.materials.get(attribute_id),
            ) {
                (None, None) => (None, None),
                (Some(&Some(transform)), None) => (Some(transform), None),
                (None, Some(&Some(material))) => (None, Some(material)),
                _ => return Ok(None),
            };
            if let Some(attribute) = transform {
                if attribute.state_flags & 0x04 == 0
                    && (!path.final_transform || attribute.state_flags & 0x02 != 0)
                {
                    let Some(placement) = attribute
                        .matrix
                        .placement()
                        .and_then(|local| path.placement.compose(local).ok())
                    else {
                        return Ok(None);
                    };
                    path.placement = placement;
                    path.final_transform |= attribute.state_flags & 0x01 != 0;
                }
            }
            if let Some(attribute) = material {
                accumulate_display_jt_material(&mut path, attribute);
            }
        }
        if let Some(instance_id) = lookup.instance_ids.get(&object_id) {
            path.instance_path.push(instance_id.clone());
        }
        path.node_path.push(object_id);

        results.push(path);
    }
    Ok(Some(results))
}

const MM_PER_METRE: f64 = 1000.0;

fn jt_point([x, y, z]: [FiniteBinary32; 3]) -> Option<FinitePoint3> {
    let millimetres = |metres: FiniteBinary32| f64::from(metres.get()) * MM_PER_METRE;
    FinitePoint3::new(Point3::new(millimetres(x), millimetres(y), millimetres(z)))
}

pub(super) type DisplayJtAppearance = (
    Color,
    std::collections::BTreeMap<cadmpeg_core::text::NonBlankString, FiniteReal>,
);

pub(super) fn display_jt_tessellations(
    ctx: &DecodeContext<'_>,
    inputs: &DisplayJtTessellationInputs<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<(Tessellation, u64, Option<DisplayJtAppearance>)>, CodecError> {
    let DisplayJtTessellationInputs {
        meshes,
        coordinates,
        normals,
        colors,
        texture_coordinates,
        vertex_flags,
        vertex_headers,
        coordinate_headers,
        shape_elements,
        bindings,
        shape_nodes,
        base_nodes,
        compressed_elements,
        ..
    } = *inputs;
    let coordinate_headers = first_by_key(coordinate_headers, |header| header.id.as_str());
    let coordinates = first_by_key(coordinates, |coordinates| coordinates.header.as_str());
    let shape_elements = first_by_key(shape_elements, |element| element.id.as_str());
    let bindings = unique_by_key(bindings, |binding| {
        (binding.shape_segment.as_str(), binding.payload_object_id)
    });
    let elements = first_by_key(compressed_elements, |element| element.id.as_str());
    let base_nodes = first_by_key(base_nodes, |base| base.id.as_str());
    let shape_nodes = unique_by_key(
        shape_nodes.iter().filter_map(|node| {
            let base = base_nodes.get(node.base_node.as_str())?;
            let element = elements.get(base.element.as_str())?;
            Some((node, element.segment.as_str()))
        }),
        |(node, segment)| (node.object_id, segment),
    );
    let vertex_headers = first_by_key(vertex_headers, |header| header.element.as_str());
    let normals = first_by_key(normals, |normals| normals.vertex_records_header.as_str());
    let colors = first_by_key(colors, |colors| colors.vertex_records_header.as_str());
    let texture_coordinates = first_by_key(texture_coordinates, |coordinates| {
        (
            coordinates.vertex_records_header.as_str(),
            coordinates.channel,
        )
    });
    let vertex_flags = first_by_key(vertex_flags, |flags| flags.vertex_records_header.as_str());
    let mut scene_graphs = HashMap::<&str, Option<JtSceneGraph<'_>>>::new();
    let mut bounded_shape_nodes = HashSet::<(u32, &str)>::new();
    let mut tessellations = Vec::new();
    'meshes: for mesh in meshes {
        macro_rules! required {
            ($value:expr) => {
                match $value {
                    Some(value) => value,
                    None => {
                        dropped_display_jt_mesh(losses, mesh);
                        continue 'meshes;
                    }
                }
            };
        }
        let coordinate_header = required!(coordinate_headers
            .get(mesh.coordinate_header.as_str())
            .copied());
        let coordinates = required!(coordinates.get(coordinate_header.id.as_str()).copied());
        let shape_element = required!(shape_elements
            .get(coordinate_header.element.as_str())
            .copied());
        let binding = required!(required!(bindings
            .get(&(shape_element.segment.as_str(), shape_element.object_id))
            .copied()));
        let (shape_node, _) = required!(required!(shape_nodes
            .get(&(binding.shape_node_object_id, binding.scene_segment.as_str()))
            .copied()));
        let shape_node_key = (shape_node.object_id, binding.scene_segment.as_str());
        if bounded_shape_nodes.contains(&shape_node_key) {
            continue;
        }
        let scene_graph = scene_graphs
            .entry(binding.scene_segment.as_str())
            .or_insert_with(|| JtSceneGraph::new(&binding.scene_segment, inputs, &elements));
        let visits = WorkBudget::new(MAX_JT_NODE_PATH_VISITS);
        let paths = match scene_graph.as_ref() {
            Some(scene_graph) => scene_graph.node_paths(ctx, shape_node.object_id, &visits)?,
            None => None,
        };
        let Some(paths) = paths else {
            if !visits.exhausted() {
                dropped_display_jt_mesh(losses, mesh);
                continue;
            }
            bounded_shape_nodes.insert(shape_node_key);
            losses.push(NxLossCode::SourceScanBounded.note(format!(
                "The instance-path scan of Display-JT shape node {} reached its visit bound of {}; \
                 the meshes bound to that shape node were skipped.",
                shape_node.object_id,
                MAX_JT_NODE_PATH_VISITS,
            )));
            continue;
        };
        let mut mesh_tessellations = Vec::new();
        let mut rendered = Vec::new();
        for polygon in &mesh.polygons {
            if polygon.group < 0 {
                continue;
            }
            let corners: &[(u32, Option<u32>); 3] =
                required!(polygon.corners.as_slice().try_into().ok());
            let triangle = corners.map(|(vertex, _)| vertex);
            let attributes = corners.map(|(_, attribute)| attribute);
            rendered.push((triangle, attributes));
        }
        if rendered.is_empty() {
            dropped_display_jt_mesh(losses, mesh);
            continue;
        }
        let vertex_header = required!(vertex_headers.get(shape_element.id.as_str()).copied());
        let normal_array = (vertex_header.vertex_bindings & 0x8 != 0)
            .then(|| normals.get(vertex_header.id.as_str()).copied())
            .flatten();
        if vertex_header.vertex_bindings & 0x8 != 0 && normal_array.is_none() {
            dropped_display_jt_mesh(losses, mesh);
            continue;
        }
        let color_array = (vertex_header.vertex_bindings & 0x30 != 0)
            .then(|| colors.get(vertex_header.id.as_str()).copied())
            .flatten();
        if vertex_header.vertex_bindings & 0x30 != 0 && color_array.is_none() {
            dropped_display_jt_mesh(losses, mesh);
            continue;
        }
        let mut texture_arrays = Vec::new();
        for channel in (0..8_u8)
            .filter(|&channel| is_texture_channel_bound(vertex_header.vertex_bindings, channel))
        {
            let array = required!(texture_coordinates
                .get(&(vertex_header.id.as_str(), channel))
                .copied());
            texture_arrays.push(array);
        }
        let vertex_flag_array = (vertex_header.vertex_bindings & 0x40 != 0)
            .then(|| vertex_flags.get(vertex_header.id.as_str()).copied())
            .flatten();
        if vertex_header.vertex_bindings & 0x40 != 0 && vertex_flag_array.is_none() {
            dropped_display_jt_mesh(losses, mesh);
            continue;
        }
        for path in paths {
            let placement = required!(PositiveReal::new(MM_PER_METRE)
                .and_then(|scale| path.placement.scaled_translation(scale)));
            let color = if color_array.is_none() || path.override_vertex_colors == Some(true) {
                display_jt_path_color(&path).map(|color| (color, display_jt_path_properties(&path)))
            } else {
                None
            };
            let instance_path = path.instance_path;
            let node_path = path
                .node_path
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join("-");
            let convert_point =
                |index: u32| jt_point(*coordinates.points_m.get(usize::try_from(index).ok()?)?);
            let has_vertex_attributes = normal_array.is_some()
                || color_array.is_some()
                || !texture_arrays.is_empty()
                || vertex_flag_array.is_some();
            let (vertices, triangles, normal_vectors, channels) = if has_vertex_attributes {
                let mut vertices = Vec::new();
                let mut triangles = Vec::new();
                let mut normal_vectors = normal_array.is_some().then(Vec::new);
                let mut color_data = Vec::new();
                let mut texture_component_counts = Vec::new();
                for array in &texture_arrays {
                    let count = required!(array.values.first()).len();
                    if !(1..=4).contains(&count)
                        || !array.values.iter().all(|value| value.len() == count)
                    {
                        dropped_display_jt_mesh(losses, mesh);
                        continue 'meshes;
                    }
                    texture_component_counts.push(count);
                }
                let mut texture_data = texture_component_counts
                    .iter()
                    .map(|_| Vec::new())
                    .collect::<Vec<Vec<u8>>>();
                let mut vertex_flag_data = Vec::new();
                for (triangle, attributes) in rendered.iter().copied() {
                    let base = required!(u32::try_from(vertices.len()).ok());
                    for (coordinate, attribute) in triangle.into_iter().zip(attributes) {
                        vertices.push(required!(convert_point(coordinate)));
                        let attribute = required!(usize::try_from(required!(attribute)).ok());
                        if let (Some(normal_array), Some(normal_vectors)) =
                            (normal_array, normal_vectors.as_mut())
                        {
                            let normal = required!(normal_array.normals.get(attribute));
                            let [x, y, z] = normal.map(FiniteReal::from);
                            normal_vectors.push(FiniteVector3::from_components(x, y, z));
                        }
                        if let Some(color_array) = color_array {
                            for component in required!(color_array.colors.get(attribute)) {
                                color_data.extend_from_slice(&component.get().to_le_bytes());
                            }
                        }
                        for (array, data) in texture_arrays.iter().zip(&mut texture_data) {
                            for component in required!(array.values.get(attribute)) {
                                data.extend_from_slice(&component.get().to_le_bytes());
                            }
                        }
                        if let Some(array) = vertex_flag_array {
                            vertex_flag_data.extend_from_slice(
                                &required!(array.values.get(attribute)).to_le_bytes(),
                            );
                        }
                    }
                    triangles.push([
                        base,
                        required!(base.checked_add(1)),
                        required!(base.checked_add(2)),
                    ]);
                }
                let mut channels = Vec::new();
                if color_array.is_some() {
                    channels.push(required!(TessellationChannel::new(
                        cadmpeg_ir::tessellation::ChannelAddressing::Vertex {},
                        16,
                        required!(jt_channel_kind(&format!(
                            "jt-color-binding-{}",
                            (vertex_header.vertex_bindings >> 4) & 0x3
                        ))),
                        None,
                        color_data,
                    )
                    .ok()));
                }
                for (((array, component_count), data), ordinal) in texture_arrays
                    .iter()
                    .zip(texture_component_counts)
                    .zip(texture_data)
                    .zip(0_u32..)
                {
                    let channel_binding = required!(texture_channel_binding(
                        vertex_header.vertex_bindings,
                        array.channel,
                    ));
                    channels.push(required!(TessellationChannel::new(
                        cadmpeg_ir::tessellation::ChannelAddressing::Vertex {},
                        required!(u32::try_from(required!(component_count.checked_mul(4))).ok()),
                        required!(jt_channel_kind(&format!(
                            "jt-texture-{ordinal}-channel-{}-binding-{channel_binding}",
                            array.channel,
                        ))),
                        None,
                        data,
                    )
                    .ok()));
                }
                if vertex_flag_array.is_some() {
                    channels.push(required!(TessellationChannel::new(
                        cadmpeg_ir::tessellation::ChannelAddressing::Vertex {},
                        4,
                        cadmpeg_ir::codec_name!("nx:jt-vertex-flags"),
                        None,
                        vertex_flag_data,
                    )
                    .ok()));
                }
                (vertices, triangles, normal_vectors, channels)
            } else {
                let mut vertices = Vec::new();
                for index in 0..coordinates.points_m.len() {
                    vertices.push(required!(convert_point(required!(
                        u32::try_from(index).ok()
                    ))));
                }
                let triangles = rendered.iter().map(|(triangle, _)| *triangle).collect();
                (vertices, triangles, None, Vec::new())
            };
            let tessellation_id = jt_tessellation_id(
                shape_element.source_offset,
                shape_element.object_id,
                (path.node_path.len() != 1).then_some(node_path.as_str()),
            )?;
            let u64_len = cadmpeg_core::decode::u64_from_index;
            let vertex_bytes =
                u64_len(vertices.len()).checked_mul(u64_len(std::mem::size_of::<FinitePoint3>()));
            let triangle_bytes =
                u64_len(triangles.len()).checked_mul(u64_len(std::mem::size_of::<[u32; 3]>()));
            let normal_bytes = match normal_vectors.as_ref() {
                Some(normals) => u64_len(normals.len())
                    .checked_mul(u64_len(std::mem::size_of::<FiniteVector3>())),
                None => Some(0_u64),
            };
            let channel_bytes = channels.iter().try_fold(0_u64, |total, channel| {
                total.checked_add(u64_len(channel.data().len()))
            });
            let lane_bytes = vertex_bytes
                .and_then(|total| total.checked_add(triangle_bytes?))
                .and_then(|total| total.checked_add(normal_bytes?))
                .and_then(|total| total.checked_add(channel_bytes?))
                .ok_or_else(|| {
                    CodecError::malformed("display-jt tessellation: retained byte count overflow")
                })?;
            ctx.retain_bytes(lane_bytes, "retain NX JT tessellation")?;
            let mesh = match cadmpeg_ir::tessellation::TessellationMesh::from_list_lanes(
                vertices,
                triangles,
                normal_vectors,
            ) {
                Ok(mesh) => mesh,
                Err(error) => {
                    return Err(CodecError::malformed(format_args!(
                        "display-jt tessellation: {error}"
                    )));
                }
            };
            let tessellation = (Tessellation::from_parts(tessellation_id, mesh, channels)
                .map_err(|error| {
                    CodecError::malformed(format_args!("display-jt tessellation: {error}"))
                }))?;
            let tessellation = required!(tessellation.placed(placement).ok());
            ctx.charge_entities(1, "nx JT tessellations")?;
            mesh_tessellations.push((
                tessellation.with_source_object(Some(SourceObjectAssociation {
                    instance_path,
                    ..SourceObjectAssociation::new(
                        cadmpeg_ir::codec_id!("nx"),
                        required!(cadmpeg_core::text::NonBlankString::new(
                            shape_node.id.clone(),
                        )),
                    )
                })),
                shape_node.source_offset,
                color,
            ));
        }
        tessellations.append(&mut mesh_tessellations);
    }
    Ok(tessellations)
}

fn dropped_display_jt_mesh(losses: &mut Vec<LossNote>, mesh: &DisplayJtPolygonMesh) {
    losses.push(NxLossCode::DisplayJtTessellationsDropped.note(format!(
        "Display-JT polygon mesh {} did not resolve to a tessellation; \
         the mesh was skipped.",
        mesh.id
    )));
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod texture_channel_tests {
    use super::{is_texture_channel_bound, texture_channel_binding};

    #[test]
    fn texture_channel_binding_rejects_out_of_range_channels() {
        let bindings = (0xa_u64 << 36) | (0x3_u64 << 8);
        assert_eq!(texture_channel_binding(bindings, 0), Some(0x3));
        assert_eq!(texture_channel_binding(bindings, 1), Some(0x0));
        assert_eq!(texture_channel_binding(bindings, 7), Some(0xa));
        assert!(is_texture_channel_bound(bindings, 0));
        assert!(!is_texture_channel_bound(bindings, 1));
        assert!(is_texture_channel_bound(bindings, 7));

        for invalid_channel in [8_u8, 14_u8, 61_u8, 62_u8, 64_u8, u8::MAX] {
            assert_eq!(texture_channel_binding(u64::MAX, invalid_channel), None);
            assert!(!is_texture_channel_bound(u64::MAX, invalid_channel));
        }
    }
}

cadmpeg_core::named_optional_field!(deserialize_reflectivity, f32, "reflectivity");
