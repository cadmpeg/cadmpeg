// SPDX-License-Identifier: Apache-2.0
//! Decode `.paramesh` mesh-geometry containers
//! ([spec §1.1.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#112-mesh-geometry-containers)).
//!
//! One container holds one mesh body's geometry: a protobuf registry followed
//! by chunks. Registry fields 21 and 22 name the streams holding f32 vertex
//! triples and delta-coded triangle corners. Vertex coordinates are container
//! coordinates; the mesh-body Design record stores the affine map that places
//! them in model space.
//!
//! The registry declares attribute channels with value and index streams. Vertex
//! channels store one value per vertex. Indexed channels store one default value
//! per vertex followed by corner overrides selected by a delta-coded position
//! stream.

use cadmpeg_core::decode::{DecodeContext, ExpandSpec, ExpandWriter, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;
use std::collections::HashSet;

use crate::records::mesh::DesignMeshUuid;
use cadmpeg_core::decode::{index_from_u32, u64_from_index};

/// Container magic.
pub(crate) const MAGIC: [u8; 12] = [
    0x89, 0x55, 0x44, 0x50, 0x4D, 0x45, 0x53, 0x48, 0x0D, 0x0A, 0x1A, 0x0A,
];
/// Container version accepted by this decoder.
const VERSION: u32 = 2;
/// Byte offset of the u64 protobuf byte count.
const PROTOBUF_COUNT_AT: usize = 0x30;
/// Byte offset of the protobuf message.
const PROTOBUF_AT: usize = 0x3C;
/// Chunk kind holding the `MessagePack` stream-name table.
const CHUNK_NAME_TABLE: u32 = 3;
/// Chunk kind holding one compressed stream.
const CHUNK_STREAM: u32 = 4;
/// LZMA1 properties byte: `lc` 3, `lp` 0, `pb` 2.
const LZMA_PROPERTIES: u8 = 0x5D;
/// Second byte of the LZMA1 stream encoding.
const LZMA_ENCODING_TAG: u8 = 0x14;
/// Second byte of the second LZMA1 stream encoding.
const LZMA_ENCODING_TAG_SIXTEEN: u8 = 0x10;
/// Smallest LZMA1 history window the decoder allocates.
const LZMA_DICTIONARY_BYTES: u32 = 1 << 22;
/// Raw-stream selector following the common properties byte.
const RAW_STREAM_MODE: u8 = 0xfe;
/// Largest stream this decoder inflates.
// resource-cap: MAX_STREAM_BYTES = 2
const MAX_STREAM_BYTES: u32 = 64 * 1024 * 1024;
/// Registry field that declares one vertex-domain attribute channel.
const REGISTRY_VERTEX_CHANNEL: u64 = 4;
/// Registry field that declares one triangle-domain attribute channel.
const REGISTRY_TRIANGLE_CHANNEL: u64 = 5;
/// Registry field that names the stream of classified feature-edge endpoints.
const REGISTRY_FEATURE_EDGES: u64 = 7;
/// Registry field holding one key/value property entry.
const REGISTRY_PROPERTY: u64 = 8;
/// Registry field storing the number of face-group records.
const REGISTRY_FACE_GROUP_COUNT: u64 = 9;
/// Registry field storing the container-local mesh UUID.
const REGISTRY_MESH_UUID: u64 = 12;
/// Registry field naming the vertex-position stream.
const REGISTRY_VERTICES: u64 = 21;
/// Registry field naming the triangle-corner stream.
const REGISTRY_TRIANGLES: u64 = 22;
/// Nested feature-edge field holding the stream name.
const FEATURE_EDGE_STREAM: u64 = 4;
/// Property-entry field holding the property key.
const PROPERTY_KEY: u64 = 1;
/// Property-entry field holding a text value.
const PROPERTY_TEXT: u64 = 3;
/// Property-entry field holding a stream name.
const PROPERTY_STREAM: u64 = 4;
/// Channel field holding the role the attribute plays.
const CHANNEL_ROLE: u64 = 2;
/// Channel field holding the attribute resource GUID.
const CHANNEL_RESOURCE: u64 = 3;
/// Channel field holding the stream names and the element code.
const CHANNEL_STREAMS: u64 = 5;
/// Channel field mapping one face-group key to its GUID.
const CHANNEL_GROUP: u64 = 6;
/// Face-group entry field holding the numeric group key.
const GROUP_KEY: u64 = 1;
/// Face-group entry field holding the group GUID.
const GROUP_GUID: u64 = 2;
/// Stream-entry field holding the element code.
const STREAM_ELEMENT_CODE: u64 = 1;
/// Stream-entry field holding the value-stream name.
const STREAM_VALUES: u64 = 2;
/// Stream-entry field holding the index-stream name.
const STREAM_INDEX: u64 = 3;
/// Element code of a two-component `f32` element.
const ELEMENT_PAIR: u64 = 2;
const ELEMENT_PAIR_CODE: u32 = 2;
/// Element code of a four-component `f32` element.
const ELEMENT_QUAD: u64 = 4;
const ELEMENT_QUAD_CODE: u32 = 4;
/// Element code of a three-component direction packed into two `f32` values.
const ELEMENT_PACKED_DIRECTION: u64 = 5;
const ELEMENT_PACKED_DIRECTION_CODE: u32 = 5;
/// Element code of one delta-coded value per triangle.
const ELEMENT_TRIANGLE_DELTA: u64 = 7;
const ELEMENT_TRIANGLE_DELTA_CODE: u32 = 7;
/// Role of the triangle channel that joins triangles into quads.
const ROLE_QUADS: u32 = 3;
/// Bytes of one [`ELEMENT_PACKED_DIRECTION`] element.
const PACKED_DIRECTION_BYTES: u32 = 8;

/// One mesh body's decoded geometry.
pub(crate) struct MeshContainer {
    pub(crate) split_streams: Vec<crate::records::mesh::DesignMeshSplitStream>,
    pub(crate) face_group_metadata: Option<crate::records::mesh::DesignMeshFaceGroups>,
    /// The ASCII GUID the protobuf message carries as `fusion_uuid`, which the
    /// container's Design-segment GUID record repeats.
    pub(crate) fusion_uuid: String,
    /// Container-local version-4 UUID stored in registry field 12.
    pub(crate) mesh_uuid: DesignMeshUuid,
    /// One coordinate triple per vertex, in container coordinates.
    pub(crate) vertices: Vec<FinitePoint3>,
    /// Triangle corner indices into `vertices`.
    pub(crate) triangles: Vec<[u32; 3]>,
    /// Source-classified feature edges as ascending vertex-index pairs.
    pub(crate) feature_edges: Vec<[u32; 2]>,
    /// One decoded unit normal per flattened triangle corner.
    pub(crate) corner_normals: Option<Vec<UnitVector3>>,
    /// Source face groups as an ordered partition of triangle ordinals.
    pub(crate) triangle_groups: Vec<MeshTriangleGroup>,
    /// One texture-table selector per triangle, when the `tid` channel exists.
    pub(crate) texture_ids: Option<Vec<u32>>,
    /// The attribute channels the registry declares, in registry order.
    pub(crate) attributes: Vec<MeshAttribute>,
}

/// The domain over which an attribute channel's values are addressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum MeshAttributeDomain {
    /// One value per vertex. The registry declares no index stream, and the
    /// value count equals the vertex count.
    Vertex,
    /// One value per triangle corner, deduplicated per vertex. The index
    /// stream selects a value for each corner.
    Corner,
    /// One value per triangle.
    Triangle,
}

/// One attribute channel a container's registry declares.
pub(crate) struct MeshAttribute {
    /// The role the registry records for the attribute.
    pub(crate) role: u32,
    /// Registry field-3 resource GUID, when the channel has one.
    pub(crate) resource_guid: Option<String>,
    /// Authored attribute name resolved through `attname.amt.autodesk`.
    pub(crate) authored_name: Option<String>,
    /// Face-group key/GUID records carried by repeated field 6 entries.
    pub(crate) groups: UniqueFaceGroups,
    /// The channel's encoded elements.
    pub(crate) elements: MeshElements,
    /// Which entities the values address, with the corner positions the
    /// addressing carries.
    pub(crate) addressing: MeshAttributeAddressing,
}

/// How an attribute channel's values are addressed, with the data that form
/// carries.
pub(crate) enum MeshAttributeAddressing {
    /// One value per vertex.
    Vertex,
    /// One value per triangle corner, selected by the decoded corner positions
    /// of the channel's index stream.
    Corner(Vec<u32>),
    /// A corner channel whose unsettled element width leaves its index stream
    /// undecoded.
    UndecodedCorner,
    /// One value per triangle.
    Triangle,
}

impl MeshAttributeAddressing {
    /// The domain the addressing belongs to.
    pub(crate) fn domain(&self) -> MeshAttributeDomain {
        match self {
            Self::Vertex => MeshAttributeDomain::Vertex,
            Self::Corner(_) | Self::UndecodedCorner => MeshAttributeDomain::Corner,
            Self::Triangle => MeshAttributeDomain::Triangle,
        }
    }
}

/// The width of a floating-point element.
#[derive(Clone, Copy)]
pub(crate) enum FloatWidth {
    /// Two components.
    Pair,
    /// Four components.
    Quad,
}

/// A terminal-delta byte stream and its decoded values.
pub(crate) struct TriangleDeltaStream {
    values: Vec<u8>,
    decoded: Vec<u32>,
}

impl TriangleDeltaStream {
    fn new(values: Vec<u8>) -> Result<Self, CodecError> {
        let decoded = decode_terminal_delta_values(&values)?;
        Ok(Self { values, decoded })
    }

    fn values(&self) -> &[u8] {
        &self.values
    }

    fn decoded(&self) -> &[u32] {
        &self.decoded
    }
}

/// Encoded elements and their code-specific decoded data.
pub(crate) enum MeshElements {
    /// Floating-point elements.
    Float { width: FloatWidth, values: Vec<u8> },
    /// Packed directions.
    PackedDirection { values: Vec<u8> },
    /// Delta-coded triangle values.
    TriangleDelta(TriangleDeltaStream),
    /// Delta-coded quad numbers. `-1` marks a triangle outside every quad.
    QuadNumbers { values: Vec<u8> },
    /// Elements with an unresolved layout.
    Opaque { code: u32, values: Vec<u8> },
}

impl MeshElements {
    fn item_size(&self) -> Option<u32> {
        match self {
            Self::Float {
                width: FloatWidth::Pair,
                ..
            } => Some(8),
            Self::Float {
                width: FloatWidth::Quad,
                ..
            } => Some(16),
            Self::PackedDirection { .. } => Some(PACKED_DIRECTION_BYTES),
            Self::TriangleDelta(_) | Self::QuadNumbers { .. } => Some(4),
            Self::Opaque { .. } => None,
        }
    }

    fn code(&self) -> u32 {
        match self {
            Self::Float {
                width: FloatWidth::Pair,
                ..
            } => ELEMENT_PAIR_CODE,
            Self::Float {
                width: FloatWidth::Quad,
                ..
            } => ELEMENT_QUAD_CODE,
            Self::PackedDirection { .. } => ELEMENT_PACKED_DIRECTION_CODE,
            Self::TriangleDelta(_) | Self::QuadNumbers { .. } => ELEMENT_TRIANGLE_DELTA_CODE,
            Self::Opaque { code, .. } => *code,
        }
    }

    fn values(&self) -> &[u8] {
        match self {
            Self::Float { values, .. }
            | Self::PackedDirection { values }
            | Self::QuadNumbers { values }
            | Self::Opaque { values, .. } => values,
            Self::TriangleDelta(stream) => stream.values(),
        }
    }
}

/// One source face group and its triangle membership.
pub(crate) struct MeshTriangleGroup {
    /// Container-local group GUID.
    pub(crate) source_id: String,
    /// Strictly increasing triangle ordinals in the group.
    pub(crate) triangles: Vec<u32>,
}

impl MeshAttribute {
    /// The encoded element width in bytes.
    pub(crate) fn item_size(&self) -> Option<u32> {
        self.elements.item_size()
    }

    /// The registry element code.
    pub(crate) fn element_code(&self) -> u32 {
        self.elements.code()
    }

    /// The encoded value stream.
    pub(crate) fn values(&self) -> &[u8] {
        self.elements.values()
    }

    /// The element count, when the element width is settled.
    pub(crate) fn count(&self) -> Option<u32> {
        let item_size = usize::try_from(self.item_size()?).ok()?;
        self.values()
            .len()
            .checked_div(item_size)
            .filter(|_| self.values().len().is_multiple_of(item_size))
            .and_then(|count| u32::try_from(count).ok())
    }

    /// Expand a vertex- or corner-domain value table to one table selector per
    /// flattened triangle corner.
    pub(crate) fn corner_selectors(
        &self,
        vertices: usize,
        triangles: &[[u32; 3]],
    ) -> Option<Vec<u32>> {
        let (vertex_count, positions) = (|| {
            let count = self.count()?;
            let vertex_count = u32::try_from(vertices).ok()?;
            let positions = match &self.addressing {
                MeshAttributeAddressing::Vertex => (count == vertex_count).then_some(&[][..])?,
                MeshAttributeAddressing::Corner(positions) => {
                    let overrides = count.checked_sub(vertex_count)?;
                    (usize::try_from(overrides).ok()? == positions.len())
                        .then_some(&positions[..])?
                }
                MeshAttributeAddressing::UndecodedCorner | MeshAttributeAddressing::Triangle => {
                    return None;
                }
            };
            let selector_count = triangles.len().checked_mul(3)?;
            for triangle in triangles {
                for vertex in triangle {
                    if usize::try_from(*vertex)
                        .ok()
                        .is_none_or(|index| index >= vertices)
                        || *vertex >= count
                    {
                        return None;
                    }
                }
            }
            for (ordinal, position) in positions.iter().enumerate() {
                vertex_count.checked_add(u32::try_from(ordinal).ok()?)?;
                if usize::try_from(*position)
                    .ok()
                    .is_none_or(|index| index >= selector_count)
                {
                    return None;
                }
            }
            Some((vertex_count, positions))
        })()?;
        let mut selectors = Vec::new();
        for triangle in triangles {
            selectors.extend_from_slice(triangle);
        }
        for (ordinal, position) in positions.iter().enumerate() {
            let selector = u32::try_from(ordinal)
                .ok()
                .and_then(|index| vertex_count.checked_add(index))?;
            let Ok(index) = usize::try_from(*position) else {
                return None;
            };
            let slot = selectors.get_mut(index)?;
            *slot = selector;
        }
        Some(selectors)
    }
}

/// Read one bounded protobuf varint.
fn take_varint(message: &[u8], at: &mut usize) -> Result<u64, CodecError> {
    let mut value = 0u64;
    for ordinal in 0..10u32 {
        let byte = *message
            .get(*at)
            .ok_or_else(|| CodecError::malformed("paramesh protobuf varint is truncated"))?;
        *at += 1;
        if ordinal == 9 && byte > 1 {
            return Err(CodecError::malformed(
                "paramesh protobuf varint exceeds u64",
            ));
        }
        value |= u64::from(byte & 0x7f) << (ordinal * 7);
        if byte < 0x80 {
            return Ok(value);
        }
    }
    Err(CodecError::malformed(
        "paramesh protobuf varint exceeds ten bytes",
    ))
}

/// One protobuf field value; fixed32 and fixed64 wire values are skipped.
enum ProtobufValue<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Skipped,
}

/// Read every protobuf field in stored order.
fn protobuf_fields(message: &[u8]) -> Result<Vec<(u64, ProtobufValue<'_>)>, CodecError> {
    let mut fields = Vec::new();
    let mut at = 0usize;
    while at < message.len() {
        let key = take_varint(message, &mut at)?;
        if key >> 3 == 0 {
            return Err(CodecError::malformed(
                "paramesh protobuf field number is zero",
            ));
        }
        match key & 0x07 {
            0 => {
                let value = take_varint(message, &mut at)?;
                fields.push((key >> 3, ProtobufValue::Varint(value)));
            }
            1 => {
                at = at
                    .checked_add(8)
                    .filter(|end| *end <= message.len())
                    .ok_or_else(|| {
                        CodecError::malformed("paramesh protobuf fixed64 field is truncated")
                    })?;
                fields.push((key >> 3, ProtobufValue::Skipped));
            }
            2 => {
                let count = usize::try_from(take_varint(message, &mut at)?).map_err(|_| {
                    CodecError::malformed("paramesh protobuf byte count is out of range")
                })?;
                let bytes = at
                    .checked_add(count)
                    .and_then(|end| message.get(at..end))
                    .ok_or_else(|| {
                        CodecError::malformed("paramesh protobuf byte field is truncated")
                    })?;
                at += count;
                fields.push((key >> 3, ProtobufValue::Bytes(bytes)));
            }
            5 => {
                at = at
                    .checked_add(4)
                    .filter(|end| *end <= message.len())
                    .ok_or_else(|| {
                        CodecError::malformed("paramesh protobuf fixed32 field is truncated")
                    })?;
                fields.push((key >> 3, ProtobufValue::Skipped));
            }
            _ => {
                return Err(CodecError::malformed(
                    "paramesh protobuf message uses an unsupported group wire type",
                ));
            }
        }
    }
    Ok(fields)
}

/// One channel's declared element code and stream names.
struct ChannelStreams<'a> {
    element_code: u64,
    values: &'a str,
    index: Option<&'a str>,
}

/// Complete registry declaration of one attribute channel.
struct RegisteredChannel<'a> {
    streams: ChannelStreams<'a>,
    role: u32,
    domain: MeshAttributeDomain,
    resource_guid: Option<String>,
    groups: UniqueFaceGroups,
}

/// Face-group keys and case-insensitive GUIDs admitted as distinct pairs.
#[derive(Default)]
pub(crate) struct UniqueFaceGroups(Vec<(u32, String)>);

impl UniqueFaceGroups {
    fn new(groups: Vec<(u32, String)>) -> Result<Self, CodecError> {
        let mut keys = HashSet::new();
        let mut guids = HashSet::new();
        for (key, guid) in &groups {
            if !cadmpeg_core::text::is_guid_hyphenated(guid) {
                return Err(CodecError::malformed(
                    "paramesh face-group identity is not a GUID",
                ));
            }
            let mut canonical = [0; 36];
            for (target, source) in canonical.iter_mut().zip(guid.bytes()) {
                *target = source.to_ascii_lowercase();
            }
            if !keys.insert(*key) || !guids.insert(canonical) {
                return Err(CodecError::malformed(
                    "paramesh channel repeats a face-group key or GUID",
                ));
            }
        }
        Ok(Self(groups))
    }
}

impl std::ops::Deref for UniqueFaceGroups {
    type Target = [(u32, String)];
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Stream names and IDs admitted as distinct pairs.
#[derive(Debug)]
struct UniqueStreamNames {
    entries: Vec<(String, u64)>,
}

impl UniqueStreamNames {
    fn new(entries: Vec<(String, u64)>) -> Result<Self, CodecError> {
        let names = entries
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<HashSet<_>>();
        let mut ids = HashSet::new();
        for (name, id) in &entries {
            if name.is_empty() {
                return Err(CodecError::malformed(
                    "paramesh name table has an empty stream name",
                ));
            }

            if !ids.insert(*id) {
                return Err(CodecError::malformed(
                    "paramesh name table repeats a stream name or id",
                ));
            }
        }
        if names.len() != entries.len() {
            return Err(CodecError::malformed(
                "paramesh name table repeats a stream name or id",
            ));
        }
        drop(names);
        Ok(Self { entries })
    }
}

/// One registry property value.
enum RegistryProperty {
    Text(String),
    Stream(String),
}

#[derive(Clone, Copy)]
enum AttributeNameKind {
    Color,
    Group,
    TextureCoordinate,
}

struct RegisteredAttributeName {
    kind: AttributeNameKind,
    authored_name: String,
}

/// Singleton metadata and properties carried by the top-level registry.
struct MeshRegistry {
    fusion_uuid: String,
    mesh_uuid: DesignMeshUuid,
    face_group_count: u32,
    vertex_stream: String,
    triangle_stream: String,
    attribute_name_stream: Option<String>,
}

fn guid(bytes: &[u8], context: &str) -> Result<String, CodecError> {
    let value = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed(format_args!("paramesh {context} is not ASCII")))?;
    if !cadmpeg_core::text::is_guid_hyphenated(value) {
        return Err(CodecError::malformed(format_args!(
            "paramesh {context} is not a GUID"
        )));
    }
    Ok(value.to_owned())
}

fn utf8(bytes: &[u8], context: &str) -> Result<String, CodecError> {
    let value = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed(format_args!("paramesh {context} is not UTF-8")))?;
    if value.is_empty() {
        return Err(CodecError::malformed(format_args!(
            "paramesh {context} is empty"
        )));
    }
    Ok(value.to_owned())
}

/// Read the stream entry of one channel.
fn channel_streams(entry: &[u8]) -> Result<ChannelStreams<'_>, CodecError> {
    let mut element_code = None;
    let mut values = None;
    let mut index = None;
    for (field, value) in protobuf_fields(entry)? {
        match (field, value) {
            (STREAM_ELEMENT_CODE, ProtobufValue::Varint(code)) => {
                if element_code.replace(code).is_some() {
                    return Err(CodecError::malformed(
                        "paramesh channel repeats its element code",
                    ));
                }
            }
            (STREAM_VALUES, ProtobufValue::Bytes(name)) => {
                let name = std::str::from_utf8(name).map_err(|_| {
                    CodecError::malformed("paramesh channel value-stream name is not UTF-8")
                })?;
                if values.replace(name).is_some() {
                    return Err(CodecError::malformed(
                        "paramesh channel repeats its value-stream name",
                    ));
                }
            }
            (STREAM_INDEX, ProtobufValue::Bytes(name)) => {
                let name = std::str::from_utf8(name).map_err(|_| {
                    CodecError::malformed("paramesh channel index-stream name is not UTF-8")
                })?;
                if index.replace(name).is_some() {
                    return Err(CodecError::malformed(
                        "paramesh channel repeats its index-stream name",
                    ));
                }
            }
            (STREAM_ELEMENT_CODE | STREAM_VALUES | STREAM_INDEX, _) => {
                return Err(CodecError::malformed(
                    "paramesh channel stream field has the wrong wire type",
                ));
            }
            _ => {
                return Err(CodecError::malformed(
                    "paramesh channel stream has an undefined field",
                ))
            }
        }
    }
    Ok(ChannelStreams {
        element_code: element_code
            .ok_or_else(|| CodecError::malformed("paramesh channel has no element code"))?,
        values: values
            .ok_or_else(|| CodecError::malformed("paramesh channel has no value-stream name"))?,
        index,
    })
}

/// Read one face-group key/GUID map entry.
fn channel_group(entry: &[u8]) -> Result<(u32, String), CodecError> {
    let mut key = None;
    let mut group_guid = None;
    for (field, value) in protobuf_fields(entry)? {
        match (field, value) {
            (GROUP_KEY, ProtobufValue::Varint(value)) => {
                let value = u32::try_from(value).map_err(|_| {
                    CodecError::malformed("paramesh face-group key is out of range")
                })?;
                if key.replace(value).is_some() {
                    return Err(CodecError::malformed(
                        "paramesh face-group entry repeats its key",
                    ));
                }
            }
            (GROUP_GUID, ProtobufValue::Bytes(value)) => {
                let value = guid(value, "face-group identity")?;
                if group_guid.replace(value).is_some() {
                    return Err(CodecError::malformed(
                        "paramesh face-group entry repeats its GUID",
                    ));
                }
            }
            (GROUP_KEY | GROUP_GUID, _) => {
                return Err(CodecError::malformed(
                    "paramesh face-group field has the wrong wire type",
                ));
            }
            _ => {
                return Err(CodecError::malformed(
                    "paramesh face-group entry has an undefined field",
                ))
            }
        }
    }
    Ok((
        key.ok_or_else(|| CodecError::malformed("paramesh face-group entry has no key"))?,
        group_guid.ok_or_else(|| CodecError::malformed("paramesh face-group entry has no GUID"))?,
    ))
}

/// Read one channel entry of the registry.
fn registry_channel(
    entry: &[u8],
    domain: MeshAttributeDomain,
) -> Result<RegisteredChannel<'_>, CodecError> {
    let mut role = 0u32;
    let mut has_role = false;
    let mut resource_guid = None;
    let mut streams = None;
    let mut groups: Vec<(u32, String)> = Vec::new();
    for (field, value) in protobuf_fields(entry)? {
        match (field, value) {
            (CHANNEL_ROLE, ProtobufValue::Varint(value)) => {
                if has_role {
                    return Err(CodecError::malformed("paramesh channel repeats its role"));
                }
                has_role = true;
                role = u32::try_from(value)
                    .map_err(|_| CodecError::malformed("paramesh channel role is out of range"))?;
            }
            (CHANNEL_RESOURCE, ProtobufValue::Bytes(value)) => {
                let value = guid(value, "channel resource identity")?;
                if resource_guid.replace(value).is_some() {
                    return Err(CodecError::malformed(
                        "paramesh channel repeats its resource GUID",
                    ));
                }
            }
            (CHANNEL_STREAMS, ProtobufValue::Bytes(nested)) => {
                if streams.replace(channel_streams(nested)?).is_some() {
                    return Err(CodecError::malformed(
                        "paramesh channel repeats its stream entry",
                    ));
                }
            }
            (CHANNEL_GROUP, ProtobufValue::Bytes(nested)) => {
                let group = channel_group(nested)?;
                groups.push(group);
            }
            (CHANNEL_ROLE | CHANNEL_RESOURCE | CHANNEL_STREAMS | CHANNEL_GROUP, _) => {
                return Err(CodecError::malformed(
                    "paramesh channel field has the wrong wire type",
                ));
            }
            _ => {
                return Err(CodecError::malformed(
                    "paramesh channel has an undefined field",
                ))
            }
        }
    }
    let streams =
        streams.ok_or_else(|| CodecError::malformed("paramesh channel has no stream entry"))?;
    // A vertex-domain channel that carries an index stream addresses triangle
    // corners; without one it stores exactly one value per vertex.
    let domain = match (domain, streams.index) {
        (MeshAttributeDomain::Vertex, Some(_)) => MeshAttributeDomain::Corner,
        (domain, _) => domain,
    };
    Ok(RegisteredChannel {
        streams,
        role,
        domain,
        resource_guid,
        groups: UniqueFaceGroups::new(groups)?,
    })
}

fn registry_property(entry: &[u8]) -> Result<(String, RegistryProperty), CodecError> {
    let mut key = None;
    let mut value = None;
    for (field, field_value) in protobuf_fields(entry)? {
        match (field, field_value) {
            (PROPERTY_KEY, ProtobufValue::Bytes(bytes)) => {
                let bytes = utf8(bytes, "property key")?;
                if key.replace(bytes).is_some() {
                    return Err(CodecError::malformed("paramesh property repeats its key"));
                }
            }
            (PROPERTY_TEXT, ProtobufValue::Bytes(bytes)) => {
                let bytes = utf8(bytes, "property text")?;
                if value.replace(RegistryProperty::Text(bytes)).is_some() {
                    return Err(CodecError::malformed("paramesh property repeats its value"));
                }
            }
            (PROPERTY_STREAM, ProtobufValue::Bytes(bytes)) => {
                let bytes = utf8(bytes, "property stream name")?;
                if value.replace(RegistryProperty::Stream(bytes)).is_some() {
                    return Err(CodecError::malformed("paramesh property repeats its value"));
                }
            }
            (PROPERTY_KEY | PROPERTY_TEXT | PROPERTY_STREAM, _) => {
                return Err(CodecError::malformed(
                    "paramesh property field has the wrong wire type",
                ));
            }
            _ => {
                return Err(CodecError::malformed(
                    "paramesh property has an undefined field",
                ))
            }
        }
    }
    Ok((
        key.ok_or_else(|| CodecError::malformed("paramesh property has no key"))?,
        value.ok_or_else(|| CodecError::malformed("paramesh property has no value"))?,
    ))
}

/// Decode every singleton and property in the version-2 top-level registry.
fn mesh_registry(message: &[u8]) -> Result<MeshRegistry, CodecError> {
    let mut properties = std::collections::BTreeMap::new();
    let mut face_group_count = None;
    let mut mesh_uuid = None;
    let mut vertex_stream = None;
    let mut triangle_stream = None;
    for (field, value) in protobuf_fields(message)? {
        match (field, value) {
            (REGISTRY_VERTEX_CHANNEL | REGISTRY_TRIANGLE_CHANNEL | REGISTRY_FEATURE_EDGES, _) => {}
            (REGISTRY_PROPERTY, ProtobufValue::Bytes(entry)) => {
                let (key, value) = registry_property(entry)?;
                if properties.contains_key(&key) {
                    return Err(CodecError::malformed(
                        "paramesh registry repeats a property key",
                    ));
                }
                properties.insert(key, value);
            }
            (REGISTRY_FACE_GROUP_COUNT, ProtobufValue::Varint(value)) => {
                let value = u32::try_from(value).map_err(|_| {
                    CodecError::malformed("paramesh face-group count is out of range")
                })?;
                if face_group_count.replace(value).is_some() {
                    return Err(CodecError::malformed(
                        "paramesh registry repeats its face-group count",
                    ));
                }
            }
            (REGISTRY_MESH_UUID, ProtobufValue::Bytes(value)) => {
                let value = guid(value, "mesh UUID")?;
                let value = DesignMeshUuid::try_from(value).map_err(|_| {
                    CodecError::malformed("paramesh mesh UUID is not a lowercase version-4 UUID")
                })?;
                if mesh_uuid.replace(value).is_some() {
                    return Err(CodecError::malformed(
                        "paramesh registry repeats its mesh UUID",
                    ));
                }
            }
            (REGISTRY_VERTICES, ProtobufValue::Bytes(value)) => {
                let value = utf8(value, "vertex-stream name")?;
                if vertex_stream.replace(value).is_some() {
                    return Err(CodecError::malformed(
                        "paramesh registry repeats its vertex-stream name",
                    ));
                }
            }
            (REGISTRY_TRIANGLES, ProtobufValue::Bytes(value)) => {
                let value = utf8(value, "triangle-stream name")?;
                if triangle_stream.replace(value).is_some() {
                    return Err(CodecError::malformed(
                        "paramesh registry repeats its triangle-stream name",
                    ));
                }
            }
            (
                REGISTRY_PROPERTY
                | REGISTRY_FACE_GROUP_COUNT
                | REGISTRY_MESH_UUID
                | REGISTRY_VERTICES
                | REGISTRY_TRIANGLES,
                _,
            ) => {
                return Err(CodecError::malformed(
                    "paramesh registry field has the wrong wire type",
                ))
            }
            _ => {
                return Err(CodecError::malformed(
                    "paramesh registry has an undefined field",
                ))
            }
        }
    }

    let fusion_uuid = match properties.remove("fusion_uuid") {
        Some(RegistryProperty::Text(value)) => guid(value.as_bytes(), "fusion_uuid")?,
        Some(RegistryProperty::Stream(_)) => {
            return Err(CodecError::malformed(
                "paramesh fusion_uuid property is not text",
            ));
        }
        None => {
            return Err(CodecError::malformed(
                "paramesh registry has no fusion_uuid property",
            ))
        }
    };
    let attribute_name_stream = match properties.remove("attname.amt.autodesk") {
        Some(RegistryProperty::Stream(value)) => Some(value),
        Some(RegistryProperty::Text(_)) => {
            return Err(CodecError::malformed(
                "paramesh attribute-name property does not name a stream",
            ));
        }
        None => None,
    };
    Ok(MeshRegistry {
        fusion_uuid,
        mesh_uuid: mesh_uuid
            .ok_or_else(|| CodecError::malformed("paramesh registry has no mesh UUID"))?,
        face_group_count: face_group_count
            .ok_or_else(|| CodecError::malformed("paramesh registry has no face-group count"))?,
        vertex_stream: vertex_stream
            .ok_or_else(|| CodecError::malformed("paramesh registry has no vertex-stream name"))?,
        triangle_stream: triangle_stream.ok_or_else(|| {
            CodecError::malformed("paramesh registry has no triangle-stream name")
        })?,
        attribute_name_stream,
    })
}

/// Read one `MessagePack` value from a stream-name table. The table uses string
/// keys and integer values.
fn message_pack_name_table(bytes: &[u8]) -> Result<UniqueStreamNames, CodecError> {
    fn take_integer(bytes: &[u8], at: &mut usize) -> Result<u64, CodecError> {
        let tag = *bytes
            .get(*at)
            .ok_or_else(|| CodecError::malformed("paramesh name table is truncated"))?;
        *at += 1;
        let (width, value) = match tag {
            0x00..=0x7f => return Ok(u64::from(tag)),
            0xcc => (1, 0),
            0xcd => (2, 0),
            0xce => (4, 0),
            0xcf => (8, 0),
            _ => {
                return Err(CodecError::malformed(
                    "paramesh name table holds a non-integer stream id",
                ))
            }
        };
        let raw = bytes
            .get(*at..*at + width)
            .ok_or_else(|| CodecError::malformed("paramesh name table is truncated"))?;
        *at += width;
        // MessagePack integers are big-endian.
        Ok(raw
            .iter()
            .fold(value, |total, byte| (total << 8) | u64::from(*byte)))
    }

    fn take_string(bytes: &[u8], at: &mut usize) -> Result<String, CodecError> {
        let tag = *bytes
            .get(*at)
            .ok_or_else(|| CodecError::malformed("paramesh name table is truncated"))?;
        *at += 1;
        let count = match tag {
            0xa0..=0xbf => usize::from(tag & 0x1f),
            0xd9 => {
                let count =
                    usize::from(*bytes.get(*at).ok_or_else(|| {
                        CodecError::malformed("paramesh name table is truncated")
                    })?);
                *at += 1;
                count
            }
            _ => {
                return Err(CodecError::malformed(
                    "paramesh name table holds a non-string key",
                ))
            }
        };
        let raw = bytes
            .get(*at..*at + count)
            .ok_or_else(|| CodecError::malformed("paramesh name table is truncated"))?;
        *at += count;
        let value = std::str::from_utf8(raw)
            .map_err(|_| CodecError::malformed("paramesh stream name is not UTF-8"))?;
        Ok(value.to_owned())
    }

    let mut at = 0usize;
    let tag = *bytes
        .get(at)
        .ok_or_else(|| CodecError::malformed("paramesh name table is empty"))?;
    at += 1;
    let count = match tag {
        0x80..=0x8f => usize::from(tag & 0x0f),
        0xde => {
            let count = usize::from(
                View::u16_be_at(bytes, at)
                    .ok_or_else(|| CodecError::malformed("paramesh name table is truncated"))?,
            );
            at += 2;
            count
        }
        _ => {
            return Err(CodecError::malformed(
                "paramesh name table is not a MessagePack map",
            ))
        }
    };
    let mut entries = Vec::new();
    for _ in 0..count {
        let name = take_string(bytes, &mut at)?;
        if name.is_empty() {
            return Err(CodecError::malformed(
                "paramesh name table has an empty stream name",
            ));
        }
        let id = take_integer(bytes, &mut at)?;
        entries.push((name, id));
    }
    if at != bytes.len() {
        return Err(CodecError::malformed(
            "paramesh name table has trailing bytes",
        ));
    }
    UniqueStreamNames::new(entries)
}

/// Descriptor and decompressed bytes of one named stream.
struct MeshStream {
    descriptor: Vec<(String, StreamDescriptorValue)>,
    /// The stored descriptor map of a split stream or of a stream that stores
    /// the `Z: true` flag.
    split_descriptor: Option<Vec<u8>>,
    /// Whether the stream or a nested split component stores the `Z: true`
    /// flag.
    component_flag: bool,
    bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StreamDescriptorValue {
    Integer(u64),
    Boolean(bool),
    Array2([u64; 2]),
    Array3([u64; 3]),
    Array4([u64; 4]),
}

/// Read the scalar-valued `MessagePack` descriptor map of one kind-4 chunk.
fn stream_descriptor(bytes: &[u8]) -> Result<Vec<(String, StreamDescriptorValue)>, CodecError> {
    fn value(
        bytes: &[u8],
        at: &mut usize,
        allow_array: bool,
    ) -> Result<StreamDescriptorValue, CodecError> {
        let tag = *bytes
            .get(*at)
            .ok_or_else(|| CodecError::malformed("paramesh stream descriptor is truncated"))?;
        *at += 1;
        let width = match tag {
            0x00..=0x7f => return Ok(StreamDescriptorValue::Integer(u64::from(tag))),
            0xc2 => return Ok(StreamDescriptorValue::Boolean(false)),
            0xc3 => return Ok(StreamDescriptorValue::Boolean(true)),
            0x92..=0x94 if allow_array => {
                let mut values = [0; 4];
                let count = usize::from(tag - 0x90);
                for slot in &mut values[..count] {
                    let StreamDescriptorValue::Integer(number) = value(bytes, at, false)? else {
                        return Err(CodecError::malformed(
                            "paramesh split stream size is not an integer",
                        ));
                    };
                    *slot = number;
                }
                return Ok(match count {
                    2 => StreamDescriptorValue::Array2([values[0], values[1]]),
                    3 => StreamDescriptorValue::Array3([values[0], values[1], values[2]]),
                    _ => StreamDescriptorValue::Array4(values),
                });
            }
            0xcc => 1,
            0xcd => 2,
            0xce => 4,
            0xcf => 8,
            _ => {
                return Err(CodecError::malformed(
                    "paramesh stream descriptor value is not a supported scalar",
                ))
            }
        };
        let raw = bytes
            .get(*at..*at + width)
            .ok_or_else(|| CodecError::malformed("paramesh stream descriptor is truncated"))?;
        *at += width;
        Ok(StreamDescriptorValue::Integer(
            raw.iter()
                .fold(0, |value, byte| (value << 8) | u64::from(*byte)),
        ))
    }

    let mut at = 0usize;
    let tag = *bytes
        .get(at)
        .ok_or_else(|| CodecError::malformed("paramesh stream descriptor is empty"))?;
    at += 1;
    let count = match tag {
        0x80..=0x8f => usize::from(tag & 0x0f),
        _ => {
            return Err(CodecError::malformed(
                "paramesh stream descriptor is not a MessagePack map",
            ))
        }
    };
    let mut entries = Vec::new();
    for _ in 0..count {
        let tag = *bytes
            .get(at)
            .ok_or_else(|| CodecError::malformed("paramesh stream descriptor is truncated"))?;
        at += 1;
        let key_count = match tag {
            0xa0..=0xbf => usize::from(tag & 0x1f),
            _ => {
                return Err(CodecError::malformed(
                    "paramesh stream descriptor key is not a string",
                ))
            }
        };
        let raw = bytes
            .get(at..at + key_count)
            .ok_or_else(|| CodecError::malformed("paramesh stream descriptor is truncated"))?;
        at += key_count;
        let key = std::str::from_utf8(raw)
            .map_err(|_| CodecError::malformed("paramesh stream descriptor key is not UTF-8"))?
            .to_owned();
        if entries.iter().any(|(existing, _)| existing == &key) {
            return Err(CodecError::malformed(
                "paramesh stream descriptor repeats a key",
            ));
        }
        let descriptor_value = value(bytes, &mut at, true)?;
        entries.push((key, descriptor_value));
    }
    if at != bytes.len() {
        return Err(CodecError::malformed(
            "paramesh stream descriptor has trailing bytes",
        ));
    }
    Ok(entries)
}

/// Inflate one kind-4 chunk body: the descriptor map, the uncompressed byte
/// count, the two LZMA1 property bytes, and the raw LZMA1 stream.
fn inflate_stream(ctx: &DecodeContext<'_>, body: &[u8]) -> Result<MeshStream, CodecError> {
    let mut stream = inflate_stream_inner(ctx, body, true)?;
    if stream.split_descriptor.is_none() {
        if let Some(unflagged) = unflagged_packed_descriptor(&stream.descriptor) {
            let raw = View::u16_le_at(body, 0)
                .and_then(|count| body.get(2..2 + usize::from(count)))
                .ok_or_else(|| CodecError::malformed("paramesh stream descriptor is truncated"))?;
            stream.descriptor = unflagged;
            stream.split_descriptor = Some(raw.to_vec());
            stream.component_flag = true;
        }
    }
    Ok(stream)
}

/// The packed-direction descriptor of an unsplit stream without its
/// `Z: true` entry, or `None` for any other descriptor.
fn unflagged_packed_descriptor(
    descriptor: &[(String, StreamDescriptorValue)],
) -> Option<Vec<(String, StreamDescriptorValue)>> {
    let unflagged = descriptor
        .iter()
        .filter(|(name, value)| name != "Z" || *value != StreamDescriptorValue::Boolean(true))
        .cloned()
        .collect::<Vec<_>>();
    (unflagged.len() < descriptor.len()
        && descriptor_has_layout(&unflagged, StreamLayout::PackedDirection))
    .then_some(unflagged)
}

fn inflate_stream_inner(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    allow_split: bool,
) -> Result<MeshStream, CodecError> {
    // LZMA1 uses 8 literal contexts, four 64-entry position trees, a
    // 16-entry alignment tree and two length decoders of 512 probabilities.
    // The dictionary reservation also covers its old buffer during growth.

    let descriptor_count = usize::from(
        View::u16_le_at(body, 0)
            .ok_or_else(|| CodecError::malformed("paramesh stream chunk is truncated"))?,
    );
    let at = descriptor_count
        .checked_add(2)
        .ok_or_else(|| CodecError::malformed("paramesh stream chunk is out of range"))?;
    let descriptor = stream_descriptor(
        body.get(2..at)
            .ok_or_else(|| CodecError::malformed("paramesh stream descriptor is truncated"))?,
    )?;
    let split_sizes = descriptor
        .iter()
        .find_map(|(name, value)| match (name.as_str(), value) {
            ("S", StreamDescriptorValue::Array2(sizes)) => Some(sizes.as_slice()),
            ("S", StreamDescriptorValue::Array3(sizes)) => Some(sizes.as_slice()),
            ("S", StreamDescriptorValue::Array4(sizes)) => Some(sizes.as_slice()),
            _ => None,
        });
    if let Some(sizes) = split_sizes {
        let packed = descriptor
            .iter()
            .any(|(name, value)| name == "U" && *value == StreamDescriptorValue::Boolean(true));
        let dimension = if packed {
            3
        } else {
            u64_from_index(sizes.len())
        };
        let expected = [
            ("D", StreamDescriptorValue::Integer(dimension)),
            ("I", StreamDescriptorValue::Boolean(true)),
            ("T", StreamDescriptorValue::Integer(3)),
        ];
        if !allow_split
            || descriptor.len() != if packed { 5 } else { 4 }
            || (packed && sizes.len() != 2)
            || expected.iter().any(|(name, value)| {
                !descriptor
                    .iter()
                    .any(|(key, found)| key == name && found == value)
            })
        {
            return Err(CodecError::malformed(
                "paramesh split stream descriptor is invalid",
            ));
        }
        let mut components = Vec::new();
        let mut component_flag = false;
        let mut position = at;
        for (ordinal, size) in sizes.iter().enumerate() {
            let length = usize::try_from(*size).map_err(|_| {
                CodecError::malformed("paramesh split stream size exceeds address space")
            })?;
            let end = position
                .checked_add(length)
                .filter(|end| *end <= body.len())
                .ok_or_else(|| CodecError::malformed("paramesh split stream is truncated"))?;
            let component = inflate_stream_inner(ctx, &body[position..end], false).map_err(
                |error| match error {
                    CodecError::ResourceLimit(_) => error,
                    other => CodecError::malformed(format_args!(
                        "paramesh split component {ordinal}: {other}"
                    )),
                },
            )?;
            if !split_component_descriptor(&component.descriptor, packed)
                || component.bytes.len() % 4 != 0
            {
                return Err(CodecError::malformed(
                    "paramesh split component has an invalid descriptor or length",
                ));
            }
            component_flag |= component.descriptor.len() == 2;
            components.push(component.bytes);
            position = end;
        }
        if position != body.len()
            || components
                .iter()
                .any(|component| component.len() != components[0].len())
        {
            return Err(CodecError::malformed(
                "paramesh split components have incompatible lengths",
            ));
        }
        let length = components[0]
            .len()
            .checked_mul(sizes.len())
            .ok_or_else(|| CodecError::malformed("paramesh split stream length overflows"))?;
        let mut bytes = ctx.alloc_filled(length, 0u8, "interleave paramesh components")?;
        for (ordinal, component) in components.iter().enumerate() {
            for (index, value) in component.chunks_exact(4).enumerate() {
                let start = index * sizes.len() * 4 + ordinal * 4;
                bytes[start..start + 4].copy_from_slice(value);
            }
        }
        let mut descriptor = vec![
            ("D".into(), StreamDescriptorValue::Integer(dimension)),
            ("T".into(), StreamDescriptorValue::Integer(3)),
        ];
        if packed {
            descriptor.push(("U".into(), StreamDescriptorValue::Boolean(true)));
        }
        return Ok(MeshStream {
            descriptor,
            split_descriptor: Some(body[2..at].to_vec()),
            component_flag,
            bytes,
        });
    }
    let declared = View::u32_le_at(body, at)
        .ok_or_else(|| CodecError::malformed("paramesh stream chunk is truncated"))?;
    if declared > MAX_STREAM_BYTES {
        return Err(CodecError::NotImplemented(format!(
            "paramesh stream declares {declared} bytes; streams above {MAX_STREAM_BYTES} bytes are not decoded"
        )));
    }
    let properties = body
        .get(at + 4..at + 6)
        .ok_or_else(|| CodecError::malformed("paramesh stream chunk is truncated"))?;
    let payload = body
        .get(at + 6..)
        .ok_or_else(|| CodecError::malformed("paramesh stream chunk is truncated"))?;
    let declared_len = usize::try_from(declared).map_err(|_| {
        CodecError::malformed("paramesh stream byte count exceeds the address space")
    })?;
    if properties == [LZMA_PROPERTIES, RAW_STREAM_MODE] {
        if payload.len() != declared_len {
            return Err(CodecError::malformed(
                "raw paramesh stream length differs from its declared byte count",
            ));
        }
        return Ok(MeshStream {
            descriptor,
            split_descriptor: None,
            component_flag: false,
            bytes: payload.to_vec(),
        });
    }
    if properties[0] != LZMA_PROPERTIES
        || !matches!(properties[1], LZMA_ENCODING_TAG | LZMA_ENCODING_TAG_SIXTEEN)
    {
        return Err(CodecError::malformed(
            "paramesh stream carries an undefined encoding",
        ));
    }
    // Each symbol emits a byte or ends the stream. At most 256 range-bit,
    // lookahead and dictionary steps are admitted per output byte, including
    // a final 273-byte match that crosses the declared output boundary.

    // `lzma-rs` reads the properties byte and the four-byte dictionary size
    // from the stream. The container stores the properties byte and an
    // encoding tag in their place.
    let mut framed = Vec::new();
    framed.push(LZMA_PROPERTIES);
    let window = LZMA_DICTIONARY_BYTES.max(declared);
    framed.extend_from_slice(&window.to_le_bytes());
    framed.extend_from_slice(payload);

    let mut writer = LzmaOutput {
        expansion: ctx.begin_expand(ExpandSpec::Exact(u64::from(declared)))?,
        failure: None,
    };
    lzma_rs::lzma_decompress_with_options(
        &mut std::io::Cursor::new(framed.as_slice()),
        &mut writer,
        &lzma_rs::decompress::Options {
            unpacked_size: lzma_rs::decompress::UnpackedSize::UseProvided(Some(u64::from(
                declared,
            ))),
            memlimit: Some(usize::try_from(window).map_err(|_| {
                CodecError::malformed("paramesh history size exceeds address space")
            })?),
            allow_incomplete: false,
        },
    )
    .map_err(|error| {
        writer.failure.take().unwrap_or_else(|| {
            CodecError::malformed(format_args!("paramesh stream does not decompress: {error}"))
        })
    })?;
    Ok(MeshStream {
        descriptor,
        split_descriptor: None,
        component_flag: false,
        bytes: writer.expansion.finalize_owned()?,
    })
}

/// A split component stores f32 values under `{T: 3}`. A component of a
/// packed-direction split stream can also store `{T: 3, Z: true}` with the
/// same payload layout.
fn split_component_descriptor(
    descriptor: &[(String, StreamDescriptorValue)],
    packed: bool,
) -> bool {
    match descriptor {
        [(name, StreamDescriptorValue::Integer(3))] => name == "T",
        [first, second] if packed => {
            let mut keys = [first, second];
            keys.sort_by(|left, right| left.0.cmp(&right.0));
            keys[0].0 == "T"
                && keys[0].1 == StreamDescriptorValue::Integer(3)
                && keys[1].0 == "Z"
                && keys[1].1 == StreamDescriptorValue::Boolean(true)
        }
        _ => false,
    }
}

/// Keeps the typed expansion error across the LZMA library's I/O boundary.
struct LzmaOutput<'ctx, 'arena> {
    expansion: ExpandWriter<'ctx, 'arena>,
    failure: Option<CodecError>,
}

impl std::io::Write for LzmaOutput<'_, '_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if let Err(error) = self.expansion.write(bytes) {
            self.failure = Some(error);
            return Err(std::io::Error::other("paramesh expansion refused"));
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A stream layout whose byte semantics this decoder implements.
#[derive(Clone, Copy)]
enum StreamLayout {
    /// One byte per element.
    Byte,
    /// A fixed number of unpacked f32 components per element.
    Float2,
    Float3,
    Float4,
    /// One octahedrally packed three-component direction per two f32 values.
    PackedDirection,
    /// One u32 value, with every nonterminal word interpreted as an i32 delta.
    TerminalDelta,
}

/// Whether `descriptor` is the exact descriptor of `layout`, in any entry
/// order.
fn descriptor_has_layout(
    descriptor: &[(String, StreamDescriptorValue)],
    layout: StreamLayout,
) -> bool {
    let expected: &[(&str, StreamDescriptorValue)] = match layout {
        StreamLayout::Byte => &[("T", StreamDescriptorValue::Integer(0))],
        StreamLayout::Float2 => &[
            ("D", StreamDescriptorValue::Integer(2)),
            ("T", StreamDescriptorValue::Integer(3)),
        ],
        StreamLayout::Float3 => &[
            ("D", StreamDescriptorValue::Integer(3)),
            ("T", StreamDescriptorValue::Integer(3)),
        ],
        StreamLayout::Float4 => &[
            ("D", StreamDescriptorValue::Integer(4)),
            ("T", StreamDescriptorValue::Integer(3)),
        ],
        StreamLayout::PackedDirection => &[
            ("D", StreamDescriptorValue::Integer(3)),
            ("T", StreamDescriptorValue::Integer(3)),
            ("U", StreamDescriptorValue::Boolean(true)),
        ],
        StreamLayout::TerminalDelta => &[
            ("T", StreamDescriptorValue::Integer(1)),
            ("d", StreamDescriptorValue::Integer(1)),
        ],
    };
    descriptor.len() == expected.len()
        && expected.iter().all(|(expected_name, expected_value)| {
            descriptor
                .iter()
                .any(|(name, value)| name == expected_name && value == expected_value)
        })
}

/// Require an exact descriptor before interpreting stream bytes.
fn require_layout(stream: &MeshStream, layout: StreamLayout) -> Result<(), CodecError> {
    if !descriptor_has_layout(&stream.descriptor, layout) {
        return Err(CodecError::malformed(
            "paramesh stream descriptor does not match its implemented layout",
        ));
    }
    Ok(())
}

/// The decoder reads six exact version-2 stream descriptors. Another
/// descriptor is a form it has no reading for.
fn require_version_2_descriptor(stream: &MeshStream) -> Result<(), CodecError> {
    for layout in [
        StreamLayout::Byte,
        StreamLayout::Float2,
        StreamLayout::Float3,
        StreamLayout::Float4,
        StreamLayout::PackedDirection,
        StreamLayout::TerminalDelta,
    ] {
        if require_layout(stream, layout).is_ok() {
            return Ok(());
        }
    }
    Err(CodecError::NotImplemented(
        "paramesh stream descriptor is outside the version-2 grammar".into(),
    ))
}

/// Decode the concatenated `<Attrib>` XML fragments named by the registry.
fn attribute_names(
    ctx: &DecodeContext<'_>,
    stream: Option<&MeshStream>,
) -> Result<std::collections::BTreeMap<String, RegisteredAttributeName>, CodecError> {
    let Some(stream) = stream else {
        return Ok(std::collections::BTreeMap::new());
    };
    require_layout(stream, StreamLayout::Byte)?;

    let xml = std::str::from_utf8(&stream.bytes)
        .map_err(|_| CodecError::malformed("paramesh attribute-name stream is not UTF-8"))?;
    let body = xml.strip_prefix("<?xml version=\"1.0\"?>").ok_or_else(|| {
        CodecError::malformed("paramesh attribute-name stream has no XML declaration")
    })?;
    let wrapped = format!("<Root>{body}</Root>");
    let document =
        ctx.parse_xml(&wrapped, "parse paramesh XML tree")
            .map_err(|error| match error {
                CodecError::ResourceLimit(_) => error,
                _ => CodecError::malformed("paramesh attribute-name stream is not XML"),
            })?;
    let root = document.root_element();
    if root.tag_name().name() != "Root"
        || root.attributes().next().is_some()
        || root.children().any(|node| {
            !node.is_element()
                && (!node.is_text() || node.text().is_some_and(|text| !text.trim().is_empty()))
        })
    {
        return Err(CodecError::malformed(
            "paramesh attribute-name stream has an invalid fragment envelope",
        ));
    }

    let mut names = std::collections::BTreeMap::new();
    for attribute in root.children().filter(roxmltree::Node::is_element) {
        if attribute.tag_name().name() != "Attrib"
            || attribute.attributes().next().is_some()
            || attribute.children().any(|node| {
                !node.is_element()
                    && (!node.is_text() || node.text().is_some_and(|text| !text.trim().is_empty()))
            })
        {
            return Err(CodecError::malformed(
                "paramesh attribute-name stream has an undefined element",
            ));
        }
        let mut children = attribute.children().filter(roxmltree::Node::is_element);
        let (Some(triangle_name), Some(authored_name), None) =
            (children.next(), children.next(), children.next())
        else {
            return Err(CodecError::malformed(
                "paramesh attribute-name record does not have two members",
            ));
        };
        if triangle_name.tag_name().name() != "TriName"
            || authored_name.tag_name().name() != "AmtName"
            || triangle_name.attributes().next().is_some()
            || authored_name.attributes().next().is_some()
        {
            return Err(CodecError::malformed(
                "paramesh attribute-name record has an undefined member",
            ));
        }
        if triangle_name.children().any(|node| !node.is_text())
            || authored_name.children().any(|node| !node.is_text())
        {
            return Err(CodecError::malformed(
                "paramesh attribute-name record member is not text",
            ));
        }
        let triangle_name = triangle_name
            .text()
            .ok_or_else(|| CodecError::malformed("paramesh TriName is empty"))?;
        let authored_name = authored_name
            .text()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| CodecError::malformed("paramesh AmtName is empty"))?;
        if !triangle_name.is_ascii() {
            return Err(CodecError::malformed("paramesh TriName is not ASCII"));
        }
        let guid_at = triangle_name
            .len()
            .checked_sub(36)
            .ok_or_else(|| CodecError::malformed("paramesh TriName has no channel GUID"))?;
        let (prefix, resource_guid) = triangle_name.split_at(guid_at);
        let kind = match prefix {
            "color_tt" => AttributeNameKind::Color,
            "grp_tt" => AttributeNameKind::Group,
            "tco_tt" => AttributeNameKind::TextureCoordinate,
            _ => {
                return Err(CodecError::malformed(
                    "paramesh TriName has an undefined form",
                ))
            }
        };
        if !cadmpeg_core::text::is_guid_hyphenated(resource_guid) {
            return Err(CodecError::malformed(
                "paramesh TriName has an undefined form",
            ));
        }
        let mut key = resource_guid.to_owned();
        key.make_ascii_uppercase();
        if names.contains_key(&key) {
            return Err(CodecError::malformed(
                "paramesh attribute-name stream repeats a channel GUID",
            ));
        }
        let authored_name = authored_name.to_owned();
        names.insert(
            key,
            RegisteredAttributeName {
                kind,
                authored_name,
            },
        );
    }
    if names.is_empty() {
        return Err(CodecError::malformed(
            "paramesh attribute-name stream has no attribute records",
        ));
    }
    Ok(names)
}

/// One f32 coordinate triple per vertex.
fn decode_vertices(stream: &[u8]) -> Result<Vec<FinitePoint3>, CodecError> {
    let mut view = View::over_retained(stream);
    let mut vertices = Vec::new();
    while !view.is_empty() {
        let mut point = [FiniteReal::ZERO; 3];
        for value in &mut point {
            let component = view.f32_le().ok_or_else(|| {
                CodecError::malformed(
                    "paramesh vertex stream is not a whole number of coordinate triples",
                )
            })?;
            *value = FiniteReal::new(f64::from(component))
                .ok_or_else(|| CodecError::malformed("paramesh vertex coordinate is not finite"))?;
        }
        vertices.push(FinitePoint3::from_coordinates(point[0], point[1], point[2]));
    }
    Ok(vertices)
}

/// Resolve the delta-coded corner indices into triangles. The first corner is
/// implicit and is the unique starting index that keeps the complete corner
/// sequence inside the vertex domain. Every value before the last is the
/// two's-complement difference to the next corner. The final stored value does
/// not continue the sequence.
fn decode_triangles(stream: &[u8], vertices: usize) -> Result<Vec<[u32; 3]>, CodecError> {
    let mut view = View::over_retained(stream);
    let mut words = Vec::new();
    while !view.is_empty() {
        words.push(i64::from(view.i32_le().ok_or_else(|| {
            CodecError::malformed("paramesh corner stream is not a whole number of values")
        })?));
    }
    let Some((_, deltas)) = words.split_last() else {
        return Err(CodecError::malformed(
            "paramesh corner stream is not a whole number of values",
        ));
    };
    let values = words.len();
    if !values.is_multiple_of(3) {
        return Err(CodecError::malformed(
            "paramesh corner count is not a whole number of triangles",
        ));
    }
    let mut relative = 0i64;
    let mut minimum = 0i64;
    let mut maximum = 0i64;
    for delta in deltas {
        relative = relative
            .checked_add(*delta)
            .ok_or_else(|| CodecError::malformed("paramesh corner delta accumulation overflows"))?;
        minimum = minimum.min(relative);
        maximum = maximum.max(relative);
    }
    let last_vertex = i64::try_from(vertices)
        .ok()
        .and_then(|count| count.checked_sub(1))
        .ok_or_else(|| CodecError::malformed("paramesh corner stream has no vertex domain"))?;
    let lowest_start = minimum
        .checked_neg()
        .ok_or_else(|| CodecError::malformed("paramesh corner start is out of range"))?;
    let highest_start = last_vertex
        .checked_sub(maximum)
        .ok_or_else(|| CodecError::malformed("paramesh corner start is out of range"))?;
    if lowest_start != highest_start || lowest_start < 0 {
        return Err(CodecError::malformed(
            "paramesh corner deltas do not determine one implicit starting index",
        ));
    }

    let mut current = lowest_start;
    let mut corners = Vec::new();
    corners.push(
        u32::try_from(current)
            .map_err(|_| CodecError::malformed("paramesh corner index is out of range"))?,
    );
    for delta in deltas {
        current += *delta;
        let index = u32::try_from(current)
            .map_err(|_| CodecError::malformed("paramesh corner index is out of range"))?;
        if index_from_u32(index) >= vertices {
            return Err(CodecError::malformed(
                "paramesh corner index names no vertex",
            ));
        }
        corners.push(index);
    }
    let mut triangles = Vec::new();
    for corner in corners.chunks_exact(3) {
        triangles.push([corner[0], corner[1], corner[2]]);
    }
    Ok(triangles)
}

/// Decode terminal-delta framing into its complete value sequence.
///
/// Every word except the last is an i32 difference to the next value. The
/// final word is the absolute u32 value of the final element. The first value
/// is therefore the terminal minus the sum of the differences.
fn decode_terminal_delta_values(stream: &[u8]) -> Result<Vec<u32>, CodecError> {
    let mut view = View::over_retained(stream);
    let mut words = Vec::new();
    while !view.is_empty() {
        words.push(view.u32_le().ok_or_else(|| {
            CodecError::malformed("paramesh terminal-delta stream is not a whole number of values")
        })?);
    }
    let Some((terminal, deltas)) = words.split_last_mut() else {
        return Ok(Vec::new());
    };
    let mut delta_total = 0i64;
    for word in deltas.iter() {
        // Delta words use the same bits as signed two's-complement values.
        let delta = i64::from(word.cast_signed());
        delta_total = delta_total.checked_add(delta).ok_or_else(|| {
            CodecError::malformed("paramesh terminal-delta accumulation overflows")
        })?;
    }
    let mut current = i64::from(*terminal)
        .checked_sub(delta_total)
        .ok_or_else(|| CodecError::malformed("paramesh terminal-delta start overflows"))?;
    for word in deltas {
        let delta = i64::from(word.cast_signed());
        *word = u32::try_from(current)
            .map_err(|_| CodecError::malformed("paramesh terminal-delta value is out of range"))?;
        current = current
            .checked_add(delta)
            .ok_or_else(|| CodecError::malformed("paramesh terminal-delta value overflows"))?;
    }
    *terminal = u32::try_from(current)
        .map_err(|_| CodecError::malformed("paramesh terminal-delta value is out of range"))?;
    Ok(words)
}

/// Resolve an indexed channel's delta-coded corner positions.
///
/// The value stream starts with one default value for every vertex. The
/// remaining values are corner overrides in the order selected by this stream.
/// The first position is implicit. Each value before the final one is a
/// two's-complement difference from the previous position. The final value is
/// the absolute terminal position and does not continue the difference run.
fn decode_index_positions(
    stream: &[u8],
    value_count: u32,
    vertices: usize,
    corners: usize,
) -> Result<Vec<u32>, CodecError> {
    if !stream.len().is_multiple_of(4) {
        return Err(CodecError::malformed(
            "paramesh channel index stream is not a whole number of values",
        ));
    }
    let vertex_count = u32::try_from(vertices)
        .map_err(|_| CodecError::malformed("paramesh channel vertex count is out of range"))?;
    let override_count = value_count.checked_sub(vertex_count).ok_or_else(|| {
        CodecError::malformed("paramesh indexed channel has fewer values than vertices")
    })?;
    let override_count_usize = usize::try_from(override_count)
        .map_err(|_| CodecError::malformed("paramesh channel override count is out of range"))?;
    let expected_bytes = override_count_usize
        .checked_mul(4)
        .ok_or_else(|| CodecError::malformed("paramesh channel index stream is too large"))?;
    if stream.len() != expected_bytes {
        return Err(CodecError::malformed(
            "paramesh channel index count does not match its value count",
        ));
    }
    if override_count_usize == 0 {
        return Ok(Vec::new());
    }

    let decoded = decode_terminal_delta_values(stream)?;
    let mut positions = Vec::new();
    let mut previous = None;
    for position in decoded {
        if usize::try_from(position)
            .ok()
            .is_none_or(|position| position >= corners)
        {
            return Err(CodecError::malformed(
                "paramesh channel index position names no triangle corner",
            ));
        }
        if previous.is_some_and(|previous| position <= previous) {
            return Err(CodecError::malformed(
                "paramesh channel index positions are not strictly increasing",
            ));
        }
        positions.push(position);
        previous = Some(position);
    }
    Ok(positions)
}

/// Decode one octahedrally packed unit direction.
fn decode_packed_direction(packed: [f32; 2]) -> Result<UnitVector3, CodecError> {
    let [encoded_x, encoded_y] = packed.map(f64::from);
    if !encoded_x.is_finite()
        || !encoded_y.is_finite()
        || !(-1.0..=1.0).contains(&encoded_x)
        || !(-1.0..=1.0).contains(&encoded_y)
    {
        return Err(CodecError::malformed(
            "paramesh packed direction is outside the octahedral domain",
        ));
    }

    let mut normal_x = encoded_x;
    let mut normal_y = encoded_y;
    let normal_z = 1.0 - normal_x.abs() - normal_y.abs();
    if normal_z < 0.0 {
        let unfolded_x = normal_x;
        normal_x = (1.0 - normal_y.abs()) * if unfolded_x >= 0.0 { 1.0 } else { -1.0 };
        normal_y = (1.0 - unfolded_x.abs()) * if normal_y >= 0.0 { 1.0 } else { -1.0 };
    }
    let length = (normal_x * normal_x + normal_y * normal_y + normal_z * normal_z).sqrt();
    if !length.is_finite() || length <= f64::EPSILON {
        return Err(CodecError::malformed(
            "paramesh packed direction is degenerate",
        ));
    }
    UnitVector3::normalized(Vector3::new(normal_x, normal_y, normal_z))
        .ok_or_else(|| CodecError::malformed("paramesh packed direction is degenerate"))
}

/// Expand the role-0 packed-direction channel to one normal per triangle
/// corner. Indexed channels use their per-vertex defaults and corner overrides.
///
/// The registry states an unshaded mesh by carrying no role-0
/// packed-direction channel at all, so absence is `None` here. A channel that
/// is present states one normal per corner and is never empty in place of
/// absent.
fn decode_corner_normals(
    attributes: &[MeshAttribute],
    vertices: usize,
    triangles: &[[u32; 3]],
) -> Result<Option<Vec<UnitVector3>>, CodecError> {
    let mut channels = attributes
        .iter()
        .filter_map(|attribute| match &attribute.elements {
            MeshElements::PackedDirection { values } if attribute.role == 0 => {
                Some((attribute, values))
            }
            _ => None,
        });
    let Some((attribute, values)) = channels.next() else {
        return Ok(None);
    };
    if channels.next().is_some() {
        return Err(CodecError::malformed(
            "paramesh registry declares more than one corner-normal channel",
        ));
    }
    let mut view = View::over_retained(values);
    let mut table = Vec::new();
    while !view.is_empty() {
        let pair = view.f32_le().zip(view.f32_le()).ok_or_else(|| {
            CodecError::malformed(
                "paramesh corner-normal channel has no complete packed-direction table",
            )
        })?;
        table.push(decode_packed_direction([pair.0, pair.1])?);
    }

    if attribute.addressing.domain() == MeshAttributeDomain::Triangle {
        return Err(CodecError::malformed(
            "paramesh role-0 packed directions do not address triangles",
        ));
    }
    let selectors = attribute
        .corner_selectors(vertices, triangles)
        .ok_or_else(|| {
            CodecError::malformed("paramesh corner-normal addressing is inconsistent")
        })?;
    let mut normals = Vec::new();
    for selector in selectors {
        let normal = table
            .get(usize::try_from(selector).map_err(|_| {
                CodecError::malformed("paramesh corner-normal selector is out of range")
            })?)
            .copied()
            .ok_or_else(|| {
                CodecError::malformed("paramesh corner-normal selector is out of range")
            })?;
        normals.push(normal);
    }
    Ok(Some(normals))
}

/// Decode registry field 7 as source-classified mesh edges.
fn registry_feature_edges(
    message: &[u8],
    name_table: &[(String, u64)],
    streams: &[MeshStream],
    triangles: &[[u32; 3]],
    vertices: usize,
) -> Result<Vec<[u32; 2]>, CodecError> {
    let mut declaration = None;
    for (field, value) in protobuf_fields(message)? {
        if field != REGISTRY_FEATURE_EDGES {
            continue;
        }
        let ProtobufValue::Bytes(entry) = value else {
            return Err(CodecError::malformed(
                "paramesh feature-edge declaration is not a message",
            ));
        };
        if declaration.replace(entry).is_some() {
            return Err(CodecError::malformed(
                "paramesh registry repeats its feature-edge declaration",
            ));
        }
    }
    let Some(entry) = declaration else {
        return Ok(Vec::new());
    };

    let mut stream_name = None;
    for (field, value) in protobuf_fields(entry)? {
        let (FEATURE_EDGE_STREAM, ProtobufValue::Bytes(name)) = (field, value) else {
            return Err(CodecError::malformed(
                "paramesh feature-edge declaration has an undefined field",
            ));
        };
        let name = std::str::from_utf8(name)
            .map_err(|_| CodecError::malformed("paramesh feature-edge stream name is not UTF-8"))?;
        if stream_name.replace(name).is_some() {
            return Err(CodecError::malformed(
                "paramesh feature-edge declaration repeats its stream name",
            ));
        }
    }
    let stream_name = stream_name.ok_or_else(|| {
        CodecError::malformed("paramesh feature-edge declaration has no stream name")
    })?;
    let stream = name_table
        .iter()
        .position(|(name, _)| name == stream_name)
        .and_then(|position| streams.get(position))
        .ok_or_else(|| {
            CodecError::malformed("paramesh feature-edge declaration names no stream")
        })?;
    require_layout(stream, StreamLayout::TerminalDelta)?;
    let endpoints = decode_terminal_delta_values(&stream.bytes)?;
    if !endpoints.len().is_multiple_of(2) {
        return Err(CodecError::malformed(
            "paramesh feature-edge stream has an unmatched endpoint",
        ));
    }

    let mut topology_edges = std::collections::BTreeSet::new();
    for [a, b, c] in triangles {
        for [left, right] in [[*a, *b], [*b, *c], [*c, *a]] {
            if left != right {
                let edge = [left.min(right), left.max(right)];
                if !topology_edges.contains(&edge) {
                    topology_edges.insert(edge);
                }
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut feature_edges = Vec::new();
    for pair in endpoints.chunks_exact(2) {
        let edge = [pair[0], pair[1]];
        let high_in_domain = index_from_u32(edge[1]) < vertices;
        if edge[0] >= edge[1] || !high_in_domain {
            return Err(CodecError::malformed(
                "paramesh feature-edge endpoints are not an ascending vertex pair",
            ));
        }
        if !topology_edges.contains(&edge) {
            return Err(CodecError::malformed(
                "paramesh feature-edge pair is not an edge of any triangle",
            ));
        }
        if seen.contains(&edge) {
            return Err(CodecError::malformed(
                "paramesh feature-edge stream repeats an edge",
            ));
        }
        seen.insert(edge);
        feature_edges.push(edge);
    }
    feature_edges.sort_unstable_by(Ord::cmp);
    Ok(feature_edges)
}

/// A version-2 header with its complete registry extent inside the entry.
struct ParamMeshHeader {
    protobuf: std::ops::Range<usize>,
}

impl ParamMeshHeader {
    fn parse(bytes: &[u8]) -> Result<Self, CodecError> {
        if bytes.get(..MAGIC.len()) != Some(&MAGIC[..]) {
            return Err(CodecError::malformed("paramesh container has no magic"));
        }
        let version = View::u32_le_at(bytes, MAGIC.len())
            .ok_or_else(|| CodecError::malformed("paramesh container is truncated"))?;
        if version != VERSION {
            return Err(CodecError::NotImplemented(
                "paramesh container declares an unknown version".into(),
            ));
        }
        let reserved = bytes
            .get(MAGIC.len() + 4..PROTOBUF_COUNT_AT)
            .ok_or_else(|| CodecError::malformed("paramesh container is truncated"))?;
        if reserved.iter().any(|byte| *byte != 0) {
            return Err(CodecError::malformed(
                "paramesh reserved header bytes are not zero",
            ));
        }
        if View::u32_le_at(bytes, PROTOBUF_AT - 4) != Some(1) {
            return Err(CodecError::malformed(
                "paramesh fixed header word is not one",
            ));
        }
        let count = usize::try_from(
            View::u64_le_at(bytes, PROTOBUF_COUNT_AT)
                .ok_or_else(|| CodecError::malformed("paramesh container is truncated"))?,
        )
        .map_err(|_| CodecError::malformed("paramesh protobuf message is out of range"))?;
        let end = PROTOBUF_AT
            .checked_add(count)
            .ok_or_else(|| CodecError::malformed("paramesh protobuf message is out of range"))?;
        if end > bytes.len() {
            return Err(CodecError::malformed(
                "paramesh protobuf message is truncated",
            ));
        }
        Ok(Self {
            protobuf: PROTOBUF_AT..end,
        })
    }
}

enum MeshChunkState {
    AwaitNameTable,
    Streams(UniqueStreamNames),
}

/// Decode one `.paramesh` container entry.
pub(crate) fn decode_mesh_container(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<MeshContainer, CodecError> {
    let header = ParamMeshHeader::parse(bytes)?;
    let message = &bytes[header.protobuf.clone()];
    let registry = mesh_registry(message)?;
    let mut at = header.protobuf.end;
    let mut state = MeshChunkState::AwaitNameTable;
    let mut streams = Vec::new();
    while at < bytes.len() {
        let body_count = usize::try_from(
            View::u64_le_at(bytes, at)
                .ok_or_else(|| CodecError::malformed("paramesh chunk header is truncated"))?,
        )
        .map_err(|_| CodecError::malformed("paramesh chunk is out of range"))?;
        let kind = View::u32_le_at(bytes, at + 8)
            .ok_or_else(|| CodecError::malformed("paramesh chunk header is truncated"))?;
        let body_at = at
            .checked_add(12)
            .ok_or_else(|| CodecError::malformed("paramesh chunk is out of range"))?;
        let body_end = body_at
            .checked_add(body_count)
            .ok_or_else(|| CodecError::malformed("paramesh chunk is out of range"))?;
        let body = bytes
            .get(body_at..body_end)
            .ok_or_else(|| CodecError::malformed("paramesh chunk body is truncated"))?;
        at = body_end;
        match kind {
            CHUNK_NAME_TABLE => {
                if matches!(state, MeshChunkState::Streams(_)) {
                    return Err(CodecError::malformed(
                        "paramesh container repeats its name table",
                    ));
                }
                state = MeshChunkState::Streams(message_pack_name_table(body)?);
            }
            CHUNK_STREAM => {
                let MeshChunkState::Streams(names) = &state else {
                    return Err(CodecError::malformed(
                        "paramesh stream precedes its name table",
                    ));
                };
                if streams.len() >= names.entries.len() {
                    return Err(CodecError::malformed(
                        "paramesh has more streams than admitted names",
                    ));
                }
                let stream = inflate_stream(ctx, body)?;
                streams.push(stream);
            }
            _ => {
                return Err(CodecError::malformed(
                    "paramesh container holds an undefined chunk kind",
                ))
            }
        }
    }
    let MeshChunkState::Streams(name_table) = state else {
        return Err(CodecError::malformed(
            "paramesh container has no name table",
        ));
    };
    let mut name_table = name_table.entries;
    if name_table.len() != streams.len() {
        return Err(CodecError::malformed(
            "paramesh name table and stream chunk counts differ",
        ));
    }
    for stream in &streams {
        require_version_2_descriptor(stream)?;
    }
    // The kind-4 chunks follow the name table in ascending stream-id order.
    name_table.sort_by_key(|(_, left)| *left);
    let named = |name: &str| {
        name_table
            .iter()
            .position(|(entry, _)| entry == name)
            .and_then(|position| streams.get(position))
    };
    let vertex_stream = named(&registry.vertex_stream)
        .ok_or_else(|| CodecError::malformed("paramesh registry names no vertex stream"))?;
    require_layout(vertex_stream, StreamLayout::Float3)?;
    let vertices = decode_vertices(&vertex_stream.bytes)?;
    let corner_stream = named(&registry.triangle_stream)
        .ok_or_else(|| CodecError::malformed("paramesh registry names no triangle stream"))?;
    require_layout(corner_stream, StreamLayout::TerminalDelta)?;
    let triangles = decode_triangles(&corner_stream.bytes, vertices.len())?;
    let corner_count = triangles
        .len()
        .checked_mul(3)
        .ok_or_else(|| CodecError::malformed("paramesh triangle corner count is out of range"))?;
    let attribute_name_stream = registry
        .attribute_name_stream
        .as_deref()
        .map(|name| {
            named(name).ok_or_else(|| {
                CodecError::malformed("paramesh attribute-name property names no stream")
            })
        })
        .transpose()?;
    let attribute_names = attribute_names(ctx, attribute_name_stream)?;
    let attributes = registry_attributes(
        message,
        &name_table,
        &streams,
        &attribute_names,
        vertices.len(),
        corner_count,
    )?;
    let feature_edges =
        registry_feature_edges(message, &name_table, &streams, &triangles, vertices.len())?;
    let corner_normals = decode_corner_normals(&attributes, vertices.len(), &triangles)?;
    let mut triangle_groups = registry_triangle_groups(&attributes, registry.face_group_count)?;
    let face_group_metadata = attributes
        .iter()
        .find(|attribute| {
            attribute.role == 0
                && attribute.addressing.domain() == MeshAttributeDomain::Triangle
                && matches!(attribute.elements, MeshElements::TriangleDelta(_))
        })
        .and_then(|attribute| {
            let actual = attribute.groups.len();
            let unused = triangle_groups
                .iter()
                .any(|group| group.triangles.is_empty());
            if usize::try_from(registry.face_group_count).ok() == Some(actual) && !unused {
                return None;
            }
            Some(crate::records::mesh::DesignMeshFaceGroups {
                declared_count: registry.face_group_count,
                entries: attribute
                    .groups
                    .iter()
                    .zip(&triangle_groups)
                    .map(
                        |((key, guid), group)| crate::records::mesh::DesignMeshFaceGroup {
                            key: *key,
                            guid: guid.to_owned(),
                            unused: group.triangles.is_empty(),
                        },
                    )
                    .collect(),
            })
        });
    triangle_groups.retain(|group| !group.triangles.is_empty());
    let texture_ids = registry_texture_ids(&attributes)?;
    let split_streams = name_table
        .iter()
        .zip(&streams)
        .filter_map(|((name, _), stream)| {
            stream.split_descriptor.as_ref().map(|descriptor| {
                crate::records::mesh::DesignMeshSplitStream {
                    name: name.clone(),
                    descriptor: cadmpeg_ir::native::bytes::NativeBytes::new(descriptor.clone()),
                    component_flag: stream.component_flag,
                }
            })
        })
        .collect();
    Ok(MeshContainer {
        split_streams,
        face_group_metadata,
        fusion_uuid: registry.fusion_uuid,
        mesh_uuid: registry.mesh_uuid,
        vertices,
        triangles,
        feature_edges,
        corner_normals,
        triangle_groups,
        texture_ids,
        attributes,
    })
}

/// Collect registry-declared attribute channels in registry order.
///
/// The registry declares the channel; its named value and index streams supply
/// the data. Every declared stream must exist.
fn registry_attributes(
    message: &[u8],
    name_table: &[(String, u64)],
    streams: &[MeshStream],
    attribute_names: &std::collections::BTreeMap<String, RegisteredAttributeName>,
    vertices: usize,
    corners: usize,
) -> Result<Vec<MeshAttribute>, CodecError> {
    let named = |name: &str| {
        name_table
            .iter()
            .position(|(entry, _)| entry == name)
            .and_then(|position| streams.get(position))
    };
    let mut attributes = Vec::new();
    for (field, value) in protobuf_fields(message)? {
        let declared_domain = match field {
            REGISTRY_VERTEX_CHANNEL => MeshAttributeDomain::Vertex,
            REGISTRY_TRIANGLE_CHANNEL => MeshAttributeDomain::Triangle,
            _ => continue,
        };
        let ProtobufValue::Bytes(entry) = value else {
            return Err(CodecError::malformed(
                "paramesh registry channel declaration is not a message",
            ));
        };
        let registration = registry_channel(entry, declared_domain)?;
        if declared_domain == MeshAttributeDomain::Triangle && registration.streams.index.is_some()
        {
            return Err(CodecError::malformed(
                "paramesh triangle channel declares a corner index stream",
            ));
        }
        let stream = named(registration.streams.values).ok_or_else(|| {
            CodecError::malformed("paramesh channel declares an absent value stream")
        })?;
        match registration.streams.element_code {
            ELEMENT_PAIR => require_layout(stream, StreamLayout::Float2)?,
            ELEMENT_QUAD => require_layout(stream, StreamLayout::Float4)?,
            ELEMENT_PACKED_DIRECTION => {
                require_layout(stream, StreamLayout::PackedDirection)?;
            }
            ELEMENT_TRIANGLE_DELTA => {
                if declared_domain != MeshAttributeDomain::Triangle {
                    return Err(CodecError::malformed(
                        "paramesh delta-coded triangle elements use a non-triangle channel",
                    ));
                }
                require_layout(stream, StreamLayout::TerminalDelta)?;
            }
            _ => {}
        }
        let index_stream = registration
            .streams
            .index
            .map(|name| {
                named(name).ok_or_else(|| {
                    CodecError::malformed("paramesh channel declares an absent index stream")
                })
            })
            .transpose()?;
        if let Some(index_stream) = index_stream {
            require_layout(index_stream, StreamLayout::TerminalDelta)?;
        }
        let registered_name = registration
            .resource_guid
            .as_ref()
            .and_then(|resource_guid| {
                attribute_names
                    .iter()
                    .find(|(guid, _)| guid.eq_ignore_ascii_case(resource_guid))
                    .map(|(_, name)| name)
            });
        if registered_name.is_some_and(|name| !match name.kind {
            AttributeNameKind::Color => {
                registration.role == 4 && registration.streams.element_code == ELEMENT_QUAD
            }
            AttributeNameKind::Group => {
                registration.domain == MeshAttributeDomain::Triangle
                    && registration.role == 1
                    && registration.streams.element_code == ELEMENT_TRIANGLE_DELTA
            }
            AttributeNameKind::TextureCoordinate => {
                registration.role == 3 && registration.streams.element_code == ELEMENT_PAIR
            }
        }) {
            return Err(CodecError::malformed(
                "paramesh attribute-name prefix contradicts its channel declaration",
            ));
        }
        let authored_name = registered_name.map(|name| name.authored_name.clone());
        let mut attribute = MeshAttribute {
            role: registration.role,
            resource_guid: registration.resource_guid,
            authored_name,
            groups: registration.groups,
            elements: match registration.streams.element_code {
                ELEMENT_PAIR => MeshElements::Float {
                    width: FloatWidth::Pair,
                    values: stream.bytes.clone(),
                },
                ELEMENT_QUAD => MeshElements::Float {
                    width: FloatWidth::Quad,
                    values: stream.bytes.clone(),
                },
                ELEMENT_PACKED_DIRECTION => MeshElements::PackedDirection {
                    values: stream.bytes.clone(),
                },
                ELEMENT_TRIANGLE_DELTA if registration.role == ROLE_QUADS => {
                    MeshElements::QuadNumbers {
                        values: stream.bytes.clone(),
                    }
                }
                ELEMENT_TRIANGLE_DELTA => {
                    MeshElements::TriangleDelta(TriangleDeltaStream::new(stream.bytes.clone())?)
                }
                code => MeshElements::Opaque {
                    code: u32::try_from(code).map_err(|_| {
                        CodecError::malformed(
                            "paramesh channel declares an out-of-range element code",
                        )
                    })?,
                    values: stream.bytes.clone(),
                },
            },
            addressing: match registration.domain {
                MeshAttributeDomain::Vertex => MeshAttributeAddressing::Vertex,
                MeshAttributeDomain::Corner => MeshAttributeAddressing::UndecodedCorner,
                MeshAttributeDomain::Triangle => MeshAttributeAddressing::Triangle,
            },
        };
        if attribute.item_size().is_some() && attribute.count().is_none() {
            return Err(CodecError::malformed(
                "paramesh channel value stream ends inside an element",
            ));
        }
        if let (Some(index_stream), Some(count)) = (index_stream, attribute.count()) {
            attribute.addressing = MeshAttributeAddressing::Corner(decode_index_positions(
                &index_stream.bytes,
                count,
                vertices,
                corners,
            )?);
        }
        if attribute.item_size().is_some()
            && attribute.addressing.domain() == MeshAttributeDomain::Vertex
            && attribute
                .count()
                .is_none_or(|count| usize::try_from(count) != Ok(vertices))
        {
            return Err(CodecError::malformed(
                "paramesh vertex-channel element count differs from the vertex count",
            ));
        }
        if attribute.item_size().is_some()
            && attribute.addressing.domain() == MeshAttributeDomain::Triangle
            && attribute
                .count()
                .is_none_or(|count| usize::try_from(count).ok() != corners.checked_div(3))
        {
            return Err(CodecError::malformed(
                "paramesh triangle-channel element count differs from the triangle count",
            ));
        }
        attributes.push(attribute);
    }
    let mut resources = std::collections::BTreeSet::new();
    for attribute in &attributes {
        if let Some(resource_guid) = &attribute.resource_guid {
            let mut key = resource_guid.to_owned();
            key.make_ascii_uppercase();
            if resources.contains(&key) {
                return Err(CodecError::malformed(
                    "paramesh registry repeats a channel resource GUID",
                ));
            }
            resources.insert(key);
        }
    }
    if attribute_names
        .keys()
        .any(|resource_guid| !resources.contains(resource_guid))
    {
        return Err(CodecError::malformed(
            "paramesh attribute-name stream names no registry channel",
        ));
    }
    Ok(attributes)
}

/// Project a role-0 code-7 channel as a triangle-group partition.
fn registry_triangle_groups(
    attributes: &[MeshAttribute],
    declared_count: u32,
) -> Result<Vec<MeshTriangleGroup>, CodecError> {
    let mut channels = attributes
        .iter()
        .filter_map(|attribute| match &attribute.elements {
            MeshElements::TriangleDelta(stream)
                if attribute.addressing.domain() == MeshAttributeDomain::Triangle
                    && attribute.role == 0 =>
            {
                Some((attribute, stream.decoded()))
            }
            _ => None,
        });
    let channel = channels.next();
    if channels.next().is_some() {
        return Err(CodecError::malformed(
            "paramesh registry declares more than one face-group channel",
        ));
    }
    let declared_count = usize::try_from(declared_count)
        .map_err(|_| CodecError::malformed("paramesh face-group count is out of range"))?;
    let Some((channel, values)) = channel else {
        if declared_count == 0 {
            return Ok(Vec::new());
        }
        return Err(CodecError::malformed(
            "paramesh registry has face groups but no face-group channel",
        ));
    };
    if channel.resource_guid.is_some()
        || channel.authored_name.is_some()
        || channel.groups.is_empty()
    {
        return Err(CodecError::malformed(
            "paramesh face-group channel contradicts its registry declaration",
        ));
    }
    let mut memberships = Vec::new();
    let mut group_indices = std::collections::BTreeMap::new();
    for (index, (key, group_guid)) in channel.groups.iter().enumerate() {
        let source_id = group_guid.to_owned();
        memberships.push(MeshTriangleGroup {
            source_id,
            triangles: Vec::new(),
        });
        group_indices.insert(*key, index);
    }
    for (triangle, key) in values.iter().enumerate() {
        let group_index = group_indices.get(key).ok_or_else(|| {
            CodecError::malformed("paramesh triangle selects no face-group record")
        })?;
        let ordinal = u32::try_from(triangle)
            .map_err(|_| CodecError::malformed("paramesh triangle ordinal is out of range"))?;
        memberships[*group_index].triangles.push(ordinal);
    }
    Ok(memberships)
}

/// Decode the authored `tid` channel without resolving its Design texture table.
fn registry_texture_ids(attributes: &[MeshAttribute]) -> Result<Option<Vec<u32>>, CodecError> {
    let mut named = attributes
        .iter()
        .filter(|attribute| attribute.authored_name.as_deref() == Some("tid"));
    let Some(channel) = named.next() else {
        return Ok(None);
    };
    if named.next().is_some() {
        return Err(CodecError::malformed(
            "paramesh registry declares more than one tid channel",
        ));
    }
    if channel.addressing.domain() != MeshAttributeDomain::Triangle
        || channel.role != 1
        || channel.resource_guid.is_none()
        || !channel.groups.is_empty()
    {
        return Err(CodecError::malformed(
            "paramesh tid channel has an invalid registry declaration",
        ));
    }
    match &channel.elements {
        MeshElements::TriangleDelta(stream) => {
            let mut values = Vec::new();
            values.extend_from_slice(stream.decoded());
            Ok(Some(values))
        }
        _ => Err(CodecError::malformed(
            "paramesh tid channel has an invalid registry declaration",
        )),
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::convert::f32_from_f64;
    use cadmpeg_core::decode::u64_from_index;
    use cadmpeg_test_support::bytes::uleb;

    use super::{
        decode_index_positions, decode_packed_direction, decode_triangles, protobuf_fields,
        require_version_2_descriptor, stream_descriptor, MeshAttributeAddressing,
        MeshAttributeDomain, MeshContainer, MeshElements, MeshStream, StreamDescriptorValue,
        CHANNEL_GROUP, CHANNEL_RESOURCE, CHANNEL_ROLE, CHANNEL_STREAMS, CHUNK_NAME_TABLE,
        CHUNK_STREAM, ELEMENT_PACKED_DIRECTION, ELEMENT_PAIR, ELEMENT_QUAD, ELEMENT_TRIANGLE_DELTA,
        FEATURE_EDGE_STREAM, GROUP_GUID, GROUP_KEY, LZMA_ENCODING_TAG, LZMA_ENCODING_TAG_SIXTEEN,
        LZMA_PROPERTIES, MAGIC, PROPERTY_KEY, PROPERTY_STREAM, PROPERTY_TEXT, RAW_STREAM_MODE,
        REGISTRY_FACE_GROUP_COUNT, REGISTRY_FEATURE_EDGES, REGISTRY_MESH_UUID, REGISTRY_PROPERTY,
        REGISTRY_TRIANGLES, REGISTRY_TRIANGLE_CHANNEL, REGISTRY_VERTEX_CHANNEL, REGISTRY_VERTICES,
        STREAM_ELEMENT_CODE, STREAM_INDEX, STREAM_VALUES, VERSION,
    };
    use cadmpeg_core::CodecError;
    fn decode_mesh_container(bytes: &[u8]) -> Result<MeshContainer, CodecError> {
        crate::test_support::with_decode_context(|ctx| super::decode_mesh_container(ctx, bytes))
    }
    fn message_pack_name_table(bytes: &[u8]) -> Result<Vec<(String, u64)>, CodecError> {
        super::message_pack_name_table(bytes).map(|table| table.entries)
    }
    fn inflate_stream(bytes: &[u8]) -> Result<MeshStream, CodecError> {
        crate::test_support::with_decode_context(|ctx| super::inflate_stream(ctx, bytes))
    }

    #[test]
    fn paramesh_lzma_refuses_expansion_limits_before_materialization() {
        use cadmpeg_core::decode::{DecodePolicy, ResourceDimension};
        let chunk = stream_chunk(&[0x80], &[7; 1024]);
        for total in [false, true] {
            let mut policy = DecodePolicy::service();
            if total {
                policy.limits.max_decompressed_bytes_total = 1023;
            } else {
                policy.limits.max_decompressed_bytes_per_expand = 1023;
            }
            crate::test_support::with_decode_policy(&policy, |ctx| {
                let error = super::inflate_stream(ctx, &chunk[12..])
                    .err()
                    .expect("expansion limit");
                let CodecError::ResourceLimit(limit) = error else {
                    panic!("expansion must refuse");
                };
                assert_eq!(limit.dimension, ResourceDimension::DecompressedBytes);
                assert_eq!(limit.operation, "begin_expand");
                assert_eq!(ctx.resource_refusal(), Some(limit));
            });
        }
        assert_eq!(inflate_stream(&chunk[12..]).unwrap().bytes, [7; 1024]);
    }

    #[test]
    fn paramesh_stream_ceiling_is_not_implemented() {
        let body = raw_stream_body(&[0x80], super::MAX_STREAM_BYTES + 1, &[]);
        crate::test_support::with_decode_context(|ctx| {
            let error = super::inflate_stream(ctx, &body)
                .err()
                .expect("stream ceiling");
            assert!(matches!(error, CodecError::NotImplemented(_)), "{error:?}");
            assert_eq!(ctx.resource_refusal(), None);
        });
    }

    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::units::UnitVector3;

    /// The implicit starting index is the one that keeps the whole corner
    /// sequence inside the vertex domain, and a domain too small for the
    /// sequence determines no starting index at all. The per-corner domain
    /// test that follows reads the index widened exactly, and this pins the
    /// values it reads.
    #[test]
    fn corner_deltas_resolve_against_the_vertex_domain() {
        fn stream(deltas: &[i32]) -> Vec<u8> {
            deltas.iter().flat_map(|d| d.to_le_bytes()).collect()
        }

        // Three corners plus the unused terminal word. The deltas keep the
        // sequence in `0..=2`, so the implicit start is 0.
        let triangles = decode_triangles(&stream(&[1, 1, 0]), 3).expect("a corner triple");
        assert_eq!(triangles, vec![[0, 1, 2]]);

        // The same sequence needs three vertices; two leave the last corner
        // outside the domain, so the stream states no starting index at all.
        let error = decode_triangles(&stream(&[1, 1, 0]), 2).expect_err("a refusal");
        assert!(error.to_string().contains("paramesh corner"), "{error}");
    }

    /// One kind-4 chunk: the descriptor map, the uncompressed byte count, the
    /// two LZMA1 property bytes, and the raw LZMA1 stream.
    fn stream_chunk(descriptor: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut compressed = Vec::new();
        lzma_rs::lzma_compress(&mut std::io::Cursor::new(payload), &mut compressed)
            .expect("compress stream");
        let mut body = Vec::new();
        body.extend_from_slice(
            &(u16::try_from(descriptor.len()).expect("fixture value fits u16")).to_le_bytes(),
        );
        body.extend_from_slice(descriptor);
        body.extend_from_slice(
            &(u32::try_from(payload.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        body.push(LZMA_PROPERTIES);
        body.push(LZMA_ENCODING_TAG);
        // `lzma_compress` writes the properties byte, the four-byte dictionary
        // size, and the eight-byte unpacked size ahead of the stream; the
        // container stores none of those three.
        body.extend_from_slice(&compressed[13..]);
        let mut chunk = (u64_from_index(body.len())).to_le_bytes().to_vec();
        chunk.extend_from_slice(&CHUNK_STREAM.to_le_bytes());
        chunk.extend_from_slice(&body);
        chunk
    }

    fn raw_stream_body(descriptor: &[u8], declared: u32, payload: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(
            &(u16::try_from(descriptor.len()).expect("fixture value fits u16")).to_le_bytes(),
        );
        body.extend_from_slice(descriptor);
        body.extend_from_slice(&declared.to_le_bytes());
        body.extend_from_slice(&[LZMA_PROPERTIES, RAW_STREAM_MODE]);
        body.extend_from_slice(payload);
        body
    }

    /// One container holding `v` and `t` in that stream-id order.
    fn container(guid: &str, vertices: &[f32], corners: &[i32]) -> Vec<u8> {
        let protobuf = registry_header(guid, 0);

        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&[0; 32]);
        bytes.extend_from_slice(&(u64_from_index(protobuf.len())).to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&protobuf);

        // The name table: a two-entry MessagePack map.
        let mut table = vec![0x82, 0xa1, b'v', 2, 0xa1, b't', 3];
        let mut name_chunk = (u64_from_index(table.len())).to_le_bytes().to_vec();
        name_chunk.extend_from_slice(&CHUNK_NAME_TABLE.to_le_bytes());
        name_chunk.append(&mut table);
        bytes.extend_from_slice(&name_chunk);

        let vertex_stream = vertices
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<_>>();
        let corner_stream = corners
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<_>>();
        bytes.extend_from_slice(&stream_chunk(
            &[0x82, 0xa1, b'D', 3, 0xa1, b'T', 3],
            &vertex_stream,
        ));
        bytes.extend_from_slice(&stream_chunk(
            &[0x82, 0xa1, b'T', 1, 0xa1, b'd', 1],
            &corner_stream,
        ));
        bytes
    }

    const GUID: &str = "8a52d9b8-99b1-4a19-8409-c7c734298305";
    const MESH_GUID: &str = "f14c5fd0-4831-41dc-802d-145a4a5fb6bd";

    fn bytes_field(field: u64, payload: &[u8]) -> Vec<u8> {
        let mut bytes = uleb(field << 3 | 2);
        bytes.extend(uleb(u64_from_index(payload.len())));
        bytes.extend_from_slice(payload);
        bytes
    }

    fn varint_field(field: u64, value: u64) -> Vec<u8> {
        let mut bytes = uleb(field << 3);
        bytes.extend(uleb(value));
        bytes
    }

    fn registry_header(fusion_uuid: &str, face_group_count: u32) -> Vec<u8> {
        let mut property = bytes_field(PROPERTY_KEY, b"fusion_uuid");
        property.extend(bytes_field(PROPERTY_TEXT, fusion_uuid.as_bytes()));
        let mut registry = bytes_field(REGISTRY_PROPERTY, &property);
        registry.extend(varint_field(
            REGISTRY_FACE_GROUP_COUNT,
            u64::from(face_group_count),
        ));
        registry.extend(bytes_field(REGISTRY_MESH_UUID, MESH_GUID.as_bytes()));
        registry.extend(bytes_field(REGISTRY_VERTICES, b"v"));
        registry.extend(bytes_field(REGISTRY_TRIANGLES, b"t"));
        registry
    }

    /// One registry channel entry: its role, element code, value-stream name,
    /// and index-stream name.
    fn channel_entry(
        field: u64,
        role: Option<u64>,
        element_code: u64,
        values: &str,
        index: Option<&str>,
    ) -> Vec<u8> {
        let mut streams = varint_field(STREAM_ELEMENT_CODE, element_code);
        streams.extend(bytes_field(STREAM_VALUES, values.as_bytes()));
        if let Some(index) = index {
            streams.extend(bytes_field(STREAM_INDEX, index.as_bytes()));
        }
        let mut entry = Vec::new();
        if let Some(role) = role {
            entry.extend(varint_field(CHANNEL_ROLE, role));
        }
        entry.extend(bytes_field(CHANNEL_STREAMS, &streams));
        bytes_field(field, &entry)
    }

    fn resource_channel_entry(
        field: u64,
        role: u64,
        resource_guid: &str,
        element_code: u64,
        values: &str,
    ) -> Vec<u8> {
        let mut streams = varint_field(STREAM_ELEMENT_CODE, element_code);
        streams.extend(bytes_field(STREAM_VALUES, values.as_bytes()));
        let mut entry = varint_field(CHANNEL_ROLE, role);
        entry.extend(bytes_field(CHANNEL_RESOURCE, resource_guid.as_bytes()));
        entry.extend(bytes_field(CHANNEL_STREAMS, &streams));
        bytes_field(field, &entry)
    }

    fn stream_property(key: &str, stream: &str) -> Vec<u8> {
        let mut property = bytes_field(PROPERTY_KEY, key.as_bytes());
        property.extend(bytes_field(PROPERTY_STREAM, stream.as_bytes()));
        bytes_field(REGISTRY_PROPERTY, &property)
    }

    fn face_group_channel_entry(values: &str, groups: &[(u32, &str)]) -> Vec<u8> {
        let mut streams = varint_field(STREAM_ELEMENT_CODE, ELEMENT_TRIANGLE_DELTA);
        streams.extend(bytes_field(STREAM_VALUES, values.as_bytes()));
        let mut entry = bytes_field(CHANNEL_STREAMS, &streams);
        for (key, group_guid) in groups {
            let mut group = varint_field(GROUP_KEY, u64::from(*key));
            group.extend(bytes_field(GROUP_GUID, group_guid.as_bytes()));
            entry.extend(bytes_field(CHANNEL_GROUP, &group));
        }
        bytes_field(REGISTRY_TRIANGLE_CHANNEL, &entry)
    }

    /// A descriptor map for a `count`-component `f32` element stream.
    fn float_descriptor(count: u8) -> Vec<u8> {
        vec![0x82, 0xa1, b'D', count, 0xa1, b'T', 3]
    }

    fn byte_descriptor() -> Vec<u8> {
        vec![0x81, 0xa1, b'T', 0]
    }

    /// A descriptor map for a delta-coded `i32` stream.
    fn delta_descriptor() -> Vec<u8> {
        vec![0x82, 0xa1, b'T', 1, 0xa1, b'd', 1]
    }

    /// A descriptor map for one octahedrally packed direction.
    fn packed_direction_descriptor() -> Vec<u8> {
        vec![0x83, 0xa1, b'D', 3, 0xa1, b'T', 3, 0xa1, b'U', 0xc3]
    }

    fn feature_edge_entry(stream: &str) -> Vec<u8> {
        bytes_field(
            REGISTRY_FEATURE_EDGES,
            &bytes_field(FEATURE_EDGE_STREAM, stream.as_bytes()),
        )
    }

    /// Encode a complete value sequence with terminal-delta framing.
    fn terminal_delta_values(values: &[i32]) -> Vec<u8> {
        if values.is_empty() {
            return Vec::new();
        }
        let mut encoded = Vec::with_capacity(values.len() * 4);
        for pair in values.windows(2) {
            encoded.extend_from_slice(&(pair[1] - pair[0]).to_le_bytes());
        }
        encoded.extend_from_slice(
            &u32::try_from(*values.last().expect("terminal value"))
                .expect("nonnegative terminal value")
                .to_le_bytes(),
        );
        encoded
    }

    fn packed_directions(values: &[[f32; 2]]) -> Vec<u8> {
        values
            .iter()
            .flatten()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    fn assert_malformed(result: Result<MeshContainer, CodecError>) {
        match result {
            Err(CodecError::Malformed(_)) => {}
            Err(error) => panic!("expected malformed error, got {error:?}"),
            Ok(_) => panic!("expected malformed error, got a mesh"),
        }
    }

    fn replace_unique(bytes: &mut [u8], from: &[u8], to: &[u8]) {
        assert_eq!(from.len(), to.len());
        let offsets = bytes
            .windows(from.len())
            .enumerate()
            .filter_map(|(offset, window)| (window == from).then_some(offset))
            .collect::<Vec<_>>();
        let [offset] = offsets.as_slice() else {
            panic!("expected one replacement site, got {}", offsets.len());
        };
        bytes[*offset..*offset + to.len()].copy_from_slice(to);
    }

    /// One container holding `v`, `t`, and every extra named stream in
    /// stream-id order, with `registry` appended to the protobuf message.
    fn container_with_registry(
        vertices: &[f32],
        corners: &[i32],
        registry: &[u8],
        extra: &[(&str, Vec<u8>, Vec<u8>)],
    ) -> Vec<u8> {
        container_with_registry_and_groups(vertices, corners, registry, extra, 0)
    }

    /// [`container_with_registry`] of the one-triangle mesh, decoded.
    fn decode_triangle(
        registry: &[u8],
        extra: &[(&str, Vec<u8>, Vec<u8>)],
    ) -> Result<MeshContainer, CodecError> {
        decode_mesh_container(&container_with_registry(
            &TRIANGLE_VERTICES,
            &TRIANGLE_CORNERS,
            registry,
            extra,
        ))
    }

    fn container_with_registry_and_groups(
        vertices: &[f32],
        corners: &[i32],
        registry: &[u8],
        extra: &[(&str, Vec<u8>, Vec<u8>)],
        face_group_count: u32,
    ) -> Vec<u8> {
        let mut protobuf = registry_header(GUID, face_group_count);
        protobuf.extend_from_slice(registry);

        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&[0; 32]);
        bytes.extend_from_slice(&(u64_from_index(protobuf.len())).to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&protobuf);

        // The name table maps every stream name to its id; `v` and `t` take
        // ids 2 and 3, and each extra stream follows in declaration order.
        let mut table = vec![0x80 | u8::try_from(2 + extra.len()).expect("stream count")];
        for (index, name) in [("v", 2u8), ("t", 3)]
            .iter()
            .map(|(name, id)| (*name, *id))
            .chain(
                extra
                    .iter()
                    .enumerate()
                    .map(|(index, (name, _, _))| (*name, u8::try_from(4 + index).expect("id"))),
            )
            .map(|(name, id)| (id, name))
        {
            table.push(0xa0 | u8::try_from(name.len()).expect("short name"));
            table.extend_from_slice(name.as_bytes());
            table.push(index);
        }
        let mut name_chunk = (u64_from_index(table.len())).to_le_bytes().to_vec();
        name_chunk.extend_from_slice(&CHUNK_NAME_TABLE.to_le_bytes());
        name_chunk.append(&mut table);
        bytes.extend_from_slice(&name_chunk);

        bytes.extend_from_slice(&stream_chunk(
            &float_descriptor(3),
            &vertices
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<_>>(),
        ));
        bytes.extend_from_slice(&stream_chunk(
            &delta_descriptor(),
            &corners
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<_>>(),
        ));
        for (_, descriptor, payload) in extra {
            bytes.extend_from_slice(&stream_chunk(descriptor, payload));
        }
        bytes
    }

    /// Three vertices and one triangle, the smallest mesh a channel can
    /// address.
    const TRIANGLE_VERTICES: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0];
    const TRIANGLE_CORNERS: [i32; 3] = [1, 1, 7];
    const TWO_TRIANGLE_VERTICES: [f32; 12] =
        [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0];
    const TWO_TRIANGLE_CORNERS: [i32; 6] = [1, 1, 1, -2, 1, 7];

    /// A channel with no index stream stores one value per vertex, so its
    /// element width and count are settled and it transfers.
    #[test]
    fn vertex_domain_channel_carries_one_element_per_vertex() {
        let uv = (0..3)
            .flat_map(|index| {
                [
                    f32_from_f64(f64::from(index)).expect("fixture index fits f32"),
                    0.5,
                ]
            })
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>();
        let registry = channel_entry(REGISTRY_VERTEX_CHANNEL, Some(3), ELEMENT_PAIR, "r0", None);
        let mesh = decode_triangle(&registry, &[("r0", float_descriptor(2), uv.clone())])
            .expect("mesh container");
        let attribute = &mesh.attributes[0];
        assert_eq!(attribute.addressing.domain(), MeshAttributeDomain::Vertex);
        assert_eq!(attribute.role, 3);
        assert_eq!(attribute.item_size(), Some(8));
        assert_eq!(attribute.count(), Some(3));
        assert_eq!(attribute.values(), uv);
    }

    /// A channel that declares an index stream addresses triangle corners, so
    /// its value count is independent of the vertex count.
    #[test]
    fn index_stream_makes_a_channel_corner_domain() {
        let colors = (0..5)
            .flat_map(|index| {
                [
                    f32_from_f64(f64::from(index)).expect("fixture index fits f32"),
                    0.0,
                    0.0,
                    1.0,
                ]
            })
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>();
        let registry = channel_entry(
            REGISTRY_VERTEX_CHANNEL,
            Some(4),
            ELEMENT_QUAD,
            "r0",
            Some("r0i"),
        );
        let mesh = decode_triangle(
            &registry,
            &[
                ("r0", float_descriptor(4), colors),
                (
                    "r0i",
                    delta_descriptor(),
                    [1i32, 1].into_iter().flat_map(i32::to_le_bytes).collect(),
                ),
            ],
        )
        .expect("mesh container");
        let attribute = &mesh.attributes[0];
        assert_eq!(attribute.item_size(), Some(16));
        assert_eq!(attribute.count(), Some(5));
        assert!(matches!(
            &attribute.addressing,
            MeshAttributeAddressing::Corner(positions) if positions == &[0, 1]
        ));
    }

    #[test]
    fn indexed_positions_use_the_absolute_terminal_to_resolve_the_start() {
        let bytes = [1i32, 1, 2, 1, 9]
            .into_iter()
            .flat_map(i32::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(
            decode_index_positions(&bytes, 8, 3, 10).expect("indexed positions"),
            [4, 5, 6, 8, 9]
        );
    }

    #[test]
    fn indexed_positions_reject_duplicate_or_out_of_range_corners() {
        let duplicate = [0i32, 0]
            .into_iter()
            .flat_map(i32::to_le_bytes)
            .collect::<Vec<_>>();
        assert!(decode_index_positions(&duplicate, 5, 3, 3).is_err());

        let out_of_range = [4i32]
            .into_iter()
            .flat_map(i32::to_le_bytes)
            .collect::<Vec<_>>();
        assert!(decode_index_positions(&out_of_range, 4, 3, 3).is_err());
    }

    #[test]
    fn octahedral_directions_cover_axes_and_the_negative_hemisphere() {
        let cases = [
            ([0.0, 0.0], [0.0, 0.0, 1.0]),
            ([1.0, 0.0], [1.0, 0.0, 0.0]),
            ([0.0, -1.0], [0.0, -1.0, 0.0]),
            ([1.0, 1.0], [0.0, 0.0, -1.0]),
            (
                [-0.75, 0.75],
                [
                    -0.408_248_290_463_863_1,
                    0.408_248_290_463_863_1,
                    -0.816_496_580_927_726_1,
                ],
            ),
        ];
        for (packed, expected) in cases {
            let actual = decode_packed_direction(packed).expect("packed direction");
            for (actual, expected) in [actual.as_raw().x, actual.as_raw().y, actual.as_raw().z]
                .into_iter()
                .zip(expected)
            {
                assert!((actual - expected).abs() < 1.0e-12);
            }
        }
    }

    #[test]
    fn indexed_packed_directions_expand_vertex_defaults_and_corner_overrides() {
        let registry = channel_entry(
            REGISTRY_VERTEX_CHANNEL,
            Some(0),
            ELEMENT_PACKED_DIRECTION,
            "r0",
            Some("r0i"),
        );
        let mesh = decode_triangle(
            &registry,
            &[
                (
                    "r0",
                    packed_direction_descriptor(),
                    packed_directions(&[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]),
                ),
                ("r0i", delta_descriptor(), terminal_delta_values(&[1])),
            ],
        )
        .expect("mesh container");
        assert_eq!(
            mesh.corner_normals,
            Some(vec![
                UnitVector3::Z_AXIS,
                UnitVector3::Z_AXIS.reversed(),
                UnitVector3::Y_AXIS,
            ])
        );
        assert!(matches!(
            &mesh.attributes[0].addressing,
            MeshAttributeAddressing::Corner(positions) if positions == &[1]
        ));
    }

    #[test]
    fn packed_directions_require_the_octahedral_descriptor_and_domain() {
        let registry = channel_entry(
            REGISTRY_VERTEX_CHANNEL,
            Some(0),
            ELEMENT_PACKED_DIRECTION,
            "r0",
            None,
        );
        let valid = packed_directions(&[[0.0, 0.0]; 3]);
        assert_malformed(decode_triangle(
            &registry,
            &[("r0", float_descriptor(3), valid)],
        ));

        for invalid in [[f32::NAN, 0.0], [1.000_001, 0.0]] {
            let mut values = [[0.0, 0.0]; 3];
            values[0] = invalid;
            assert_malformed(decode_triangle(
                &registry,
                &[(
                    "r0",
                    packed_direction_descriptor(),
                    packed_directions(&values),
                )],
            ));
        }

        let registry = channel_entry(
            REGISTRY_TRIANGLE_CHANNEL,
            Some(0),
            ELEMENT_PACKED_DIRECTION,
            "r0",
            None,
        );
        assert_malformed(decode_triangle(
            &registry,
            &[(
                "r0",
                packed_direction_descriptor(),
                packed_directions(&[[0.0, 0.0]]),
            )],
        ));
    }

    #[test]
    fn feature_edges_use_terminal_deltas_and_canonical_ir_order() {
        let registry = feature_edge_entry("edges");
        let mesh = decode_triangle(
            &registry,
            &[(
                "edges",
                delta_descriptor(),
                terminal_delta_values(&[1, 2, 0, 1]),
            )],
        )
        .expect("mesh container");
        assert_eq!(mesh.feature_edges, [[0, 1], [1, 2]]);
    }

    #[test]
    fn an_empty_feature_edge_stream_is_an_empty_classification() {
        let registry = feature_edge_entry("edges");
        let mesh = decode_triangle(&registry, &[("edges", delta_descriptor(), Vec::new())])
            .expect("mesh container");
        assert!(mesh.feature_edges.is_empty());
    }

    #[test]
    fn feature_edges_must_be_complete_unique_topology_edges() {
        let registry = feature_edge_entry("edges");
        for endpoints in [
            vec![0, 1, 2],
            vec![1, 0],
            vec![1, 1],
            vec![0, 3],
            vec![0, 1, 0, 1],
        ] {
            assert_malformed(decode_triangle(
                &registry,
                &[(
                    "edges",
                    delta_descriptor(),
                    terminal_delta_values(&endpoints),
                )],
            ));
        }

        let four_vertices = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 2.0, 2.0, 0.0];
        assert_malformed(decode_mesh_container(&container_with_registry(
            &four_vertices,
            &TRIANGLE_CORNERS,
            &registry,
            &[("edges", delta_descriptor(), terminal_delta_values(&[0, 3]))],
        )));
    }

    #[test]
    fn feature_edge_declarations_require_one_existing_delta_stream() {
        let registry = feature_edge_entry("absent");
        assert_malformed(decode_triangle(&registry, &[]));

        let registry = [feature_edge_entry("edges"), feature_edge_entry("edges")].concat();
        assert_malformed(decode_triangle(
            &registry,
            &[("edges", delta_descriptor(), Vec::new())],
        ));

        let registry = feature_edge_entry("edges");
        assert_malformed(decode_triangle(
            &registry,
            &[("edges", float_descriptor(2), Vec::new())],
        ));
    }

    /// The role-0 code-7 channel maps each triangle to one face-group record.
    #[test]
    fn triangle_domain_code7_channel_decodes_face_groups() {
        const GROUP: &str = "d46db2ae-2a8b-4624-b83c-bcb6cbce247f";
        let registry = face_group_channel_entry("r0", &[(0, GROUP)]);
        let mesh = decode_mesh_container(&container_with_registry_and_groups(
            &TRIANGLE_VERTICES,
            &TRIANGLE_CORNERS,
            &registry,
            &[("r0", delta_descriptor(), vec![0; 4])],
            1,
        ))
        .expect("mesh container");
        let attribute = &mesh.attributes[0];
        assert_eq!(attribute.addressing.domain(), MeshAttributeDomain::Triangle);
        assert_eq!(attribute.element_code(), 7);
        assert_eq!(attribute.item_size(), Some(4));
        assert_eq!(attribute.count(), Some(1));
        assert!(
            matches!(&attribute.elements, MeshElements::TriangleDelta(stream) if stream.decoded() == [0])
        );
        assert_eq!(mesh.triangle_groups.len(), 1);
        assert_eq!(mesh.triangle_groups[0].source_id, GROUP);
        assert_eq!(mesh.triangle_groups[0].triangles, [0]);
    }

    #[test]
    fn face_group_count_and_keys_bound_the_triangle_partition() {
        const GROUP_A: &str = "d46db2ae-2a8b-4624-b83c-bcb6cbce247f";
        const GROUP_B: &str = "7619477f-0f38-4b32-860e-81c9feb3d0f4";
        let registry = face_group_channel_entry("r0", &[(0, GROUP_A), (1, GROUP_B)]);
        let valid = container_with_registry_and_groups(
            &TWO_TRIANGLE_VERTICES,
            &TWO_TRIANGLE_CORNERS,
            &registry,
            &[("r0", delta_descriptor(), terminal_delta_values(&[0, 1]))],
            2,
        );
        let mesh = decode_mesh_container(&valid).expect("two face groups");
        assert_eq!(mesh.mesh_uuid.as_str(), MESH_GUID);
        assert_eq!(mesh.triangle_groups.len(), 2);
        assert_eq!(mesh.triangle_groups[0].triangles, [0]);
        assert_eq!(mesh.triangle_groups[1].triangles, [1]);

        let mismatch = decode_mesh_container(&container_with_registry_and_groups(
            &TWO_TRIANGLE_VERTICES,
            &TWO_TRIANGLE_CORNERS,
            &registry,
            &[("r0", delta_descriptor(), terminal_delta_values(&[0, 1]))],
            1,
        ))
        .expect("face group entries define the partition");
        assert_eq!(mismatch.triangle_groups.len(), 2);
        let metadata = mismatch.face_group_metadata.unwrap();
        assert_eq!(metadata.declared_count, 1);
        assert_eq!(
            metadata
                .entries
                .iter()
                .map(|entry| (entry.key, entry.unused))
                .collect::<Vec<_>>(),
            [(0, false), (1, false)]
        );
        assert_malformed(decode_mesh_container(&container_with_registry_and_groups(
            &TWO_TRIANGLE_VERTICES,
            &TWO_TRIANGLE_CORNERS,
            &registry,
            &[("r0", delta_descriptor(), terminal_delta_values(&[0, 2]))],
            2,
        )));
    }

    /// The first two triangles make quad 1 and the third is in no quad.
    #[test]
    fn a_quad_channel_with_a_triangle_outside_every_quad_keeps_the_mesh() {
        const RESOURCE: &str = "2060d08b-7434-4786-9506-b0ee951bb9dc";
        let registry = resource_channel_entry(
            REGISTRY_TRIANGLE_CHANNEL,
            3,
            RESOURCE,
            ELEMENT_TRIANGLE_DELTA,
            "r0",
        );
        // Quad numbers 1, 1, -1.
        let numbers = [0i32, -2, -1]
            .into_iter()
            .flat_map(i32::to_le_bytes)
            .collect::<Vec<_>>();
        let vertices = [
            0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.5, 2.0, 0.0,
        ];
        // Corners 0 1 2, 0 2 3, 3 2 4.
        let corners = [1, 1, -2, 2, 1, 0, -1, 2, 4];
        let mesh = decode_mesh_container(&container_with_registry(
            &vertices,
            &corners,
            &registry,
            &[("r0", delta_descriptor(), numbers.clone())],
        ))
        .expect("quad mesh");
        assert_eq!(mesh.triangles, [[0, 1, 2], [0, 2, 3], [3, 2, 4]]);
        let [attribute] = mesh.attributes.as_slice() else {
            panic!("one attribute channel");
        };
        assert!(matches!(
            attribute.elements,
            MeshElements::QuadNumbers { .. }
        ));
        assert_eq!(attribute.addressing.domain(), MeshAttributeDomain::Triangle);
        assert_eq!((attribute.role, attribute.element_code()), (3, 7));
        assert_eq!(attribute.values(), numbers);
        assert!(mesh.triangle_groups.is_empty());

        assert_malformed(decode_mesh_container(&container_with_registry(
            &vertices,
            &corners,
            &registry,
            &[("r0", delta_descriptor(), numbers[4..].to_vec())],
        )));
    }

    #[test]
    fn authored_tid_channel_decodes_triangle_texture_ids() {
        const RESOURCE: &str = "2060d08b-7434-4786-9506-b0ee951bb9dc";
        let mut registry = resource_channel_entry(
            REGISTRY_TRIANGLE_CHANNEL,
            1,
            RESOURCE,
            ELEMENT_TRIANGLE_DELTA,
            "r0",
        );
        registry.extend(stream_property("attname.amt.autodesk", "names"));
        let xml = format!(
            "<?xml version=\"1.0\"?>\n<Attrib>\n<TriName>grp_tt{RESOURCE}</TriName>\n\
             <AmtName>tid</AmtName>\n</Attrib>\n"
        );
        let mesh = decode_mesh_container(&container_with_registry(
            &TWO_TRIANGLE_VERTICES,
            &TWO_TRIANGLE_CORNERS,
            &registry,
            &[
                ("r0", delta_descriptor(), terminal_delta_values(&[0, 2])),
                ("names", byte_descriptor(), xml.into_bytes()),
            ],
        ))
        .expect("texture ids");
        assert_eq!(mesh.texture_ids, Some(vec![0, 2]));
        assert_eq!(mesh.attributes[0].resource_guid.as_deref(), Some(RESOURCE));
        assert_eq!(mesh.attributes[0].authored_name.as_deref(), Some("tid"));

        let invalid_xml = format!(
            "<?xml version=\"1.0\"?>\n<Attrib>\n<TriName>color_tt{RESOURCE}</TriName>\n\
             <AmtName>tid</AmtName>\n</Attrib>\n"
        );
        assert_malformed(decode_mesh_container(&container_with_registry(
            &TWO_TRIANGLE_VERTICES,
            &TWO_TRIANGLE_CORNERS,
            &registry,
            &[
                ("r0", delta_descriptor(), terminal_delta_values(&[0, 2])),
                ("names", byte_descriptor(), invalid_xml.into_bytes()),
            ],
        )));

        for invalid_xml in [
            format!(
                "<?xml version=\"1.0\"?><Attrib><TriName>é{RESOURCE}</TriName>\
                 <AmtName>tid</AmtName></Attrib>"
            ),
            format!(
                "<?xml version=\"1.0\"?><Attrib><TriName>grp_tt{RESOURCE}<Extra/></TriName>\
                 <AmtName>tid</AmtName></Attrib>"
            ),
        ] {
            assert_malformed(decode_mesh_container(&container_with_registry(
                &TWO_TRIANGLE_VERTICES,
                &TWO_TRIANGLE_CORNERS,
                &registry,
                &[
                    ("r0", delta_descriptor(), terminal_delta_values(&[0, 2])),
                    ("names", byte_descriptor(), invalid_xml.into_bytes()),
                ],
            )));
        }
    }

    /// A known vertex-domain channel must carry exactly one value per vertex.
    #[test]
    fn vertex_domain_channel_rejects_a_contradicted_count() {
        let registry = channel_entry(REGISTRY_VERTEX_CHANNEL, Some(3), ELEMENT_PAIR, "r0", None);
        assert_malformed(decode_triangle(
            &registry,
            &[("r0", float_descriptor(2), vec![0; 8 * 4])],
        ));
    }

    /// The registry declares the channel; its value stream supplies the data.
    /// A missing declared value stream makes the container malformed.
    #[test]
    fn a_channel_naming_an_absent_stream_is_rejected() {
        let registry = channel_entry(
            REGISTRY_VERTEX_CHANNEL,
            Some(3),
            ELEMENT_PAIR,
            "absent",
            None,
        );
        assert_malformed(decode_triangle(&registry, &[]));

        let registry = channel_entry(
            REGISTRY_VERTEX_CHANNEL,
            Some(4),
            ELEMENT_QUAD,
            "r0",
            Some("absent"),
        );
        assert_malformed(decode_triangle(
            &registry,
            &[("r0", float_descriptor(4), vec![0; 3 * 16])],
        ));
    }

    #[test]
    fn malformed_protobuf_cannot_silently_end_the_registry_walk() {
        assert!(matches!(
            protobuf_fields(&[0x80]),
            Err(CodecError::Malformed(_))
        ));
        assert!(matches!(
            protobuf_fields(&[0x0b]),
            Err(CodecError::Malformed(_))
        ));

        let registry = varint_field(REGISTRY_VERTEX_CHANNEL, 0);
        assert_malformed(decode_triangle(&registry, &[]));

        let undefined = varint_field(10, 1);
        assert_malformed(decode_triangle(&undefined, &[]));
    }

    #[test]
    fn name_table_requires_unique_complete_stream_bindings() {
        for table in [
            vec![0x82, 0xa1, b'v', 2, 0xa1, b'v', 3],
            vec![0x82, 0xa1, b'v', 2, 0xa1, b't', 2],
            vec![0x81, 0xa1, b'v', 2, 0],
            vec![0x81, 0xa0, 2],
        ] {
            assert!(matches!(
                message_pack_name_table(&table),
                Err(CodecError::Malformed(_))
            ));
        }
    }

    /// Two triangles over four vertices. The delta range uniquely determines
    /// implicit starting corner zero, and the terminal value is not a corner.
    #[test]
    fn container_decodes_its_vertices_and_delta_coded_corners() {
        let container = container(
            GUID,
            &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0],
            &[1, 1, 1, -2, 1, 7],
        );
        let mesh = decode_mesh_container(&container).expect("mesh container");
        assert_eq!(mesh.fusion_uuid, GUID);
        assert_eq!(mesh.vertices.len(), 4);
        assert_eq!(mesh.vertices[2].get(), Point3::new(1.0, 1.0, 0.0));
        assert_eq!(mesh.triangles, [[0, 1, 2], [3, 1, 2]]);
    }

    #[test]
    fn paramesh_header_rejects_nonzero_reserved_bytes() {
        let mut bytes = container(GUID, &TRIANGLE_VERTICES, &TRIANGLE_CORNERS);
        bytes[0x10] = 1;
        assert_malformed(decode_mesh_container(&bytes));
    }

    #[test]
    fn paramesh_header_rejects_changed_fixed_word() {
        let mut bytes = container(GUID, &TRIANGLE_VERTICES, &TRIANGLE_CORNERS);
        bytes[0x38] = 2;
        assert_malformed(decode_mesh_container(&bytes));
    }

    #[test]
    fn paramesh_stream_before_name_table_refuses_before_expansion() {
        let mut bytes = container(GUID, &TRIANGLE_VERTICES, &TRIANGLE_CORNERS);
        let count = usize::try_from(
            cadmpeg_core::decode::View::u64_le_at(&bytes, super::PROTOBUF_COUNT_AT).unwrap(),
        )
        .unwrap();
        let table_start = super::PROTOBUF_AT + count;
        let table_count =
            usize::try_from(cadmpeg_core::decode::View::u64_le_at(&bytes, table_start).unwrap())
                .unwrap();
        let table_end = table_start + 12 + table_count;
        let table = bytes[table_start..table_end].to_vec();
        bytes.drain(table_start..table_end);
        bytes.extend_from_slice(&table);
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_decompressed_bytes_total = 0;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            assert_malformed(super::decode_mesh_container(ctx, &bytes));
            assert!(ctx.resource_refusal().is_none());
        });
    }

    #[test]
    fn registry_names_the_core_geometry_streams() {
        let mut bytes = container(GUID, &TRIANGLE_VERTICES, &TRIANGLE_CORNERS);
        replace_unique(
            &mut bytes,
            &bytes_field(REGISTRY_VERTICES, b"v"),
            &bytes_field(REGISTRY_VERTICES, b"p"),
        );
        replace_unique(
            &mut bytes,
            &bytes_field(REGISTRY_TRIANGLES, b"t"),
            &bytes_field(REGISTRY_TRIANGLES, b"i"),
        );
        replace_unique(&mut bytes, &[0xa1, b'v', 2], &[0xa1, b'p', 2]);
        replace_unique(&mut bytes, &[0xa1, b't', 3], &[0xa1, b'i', 3]);

        let mesh = decode_mesh_container(&bytes).expect("renamed core streams");
        assert_eq!(mesh.fusion_uuid, GUID);
        assert_eq!(mesh.mesh_uuid.as_str(), MESH_GUID);
        assert_eq!(mesh.triangles, [[0, 1, 2]]);
    }

    #[test]
    fn mesh_uuid_is_lowercase_version_4_with_an_rfc_4122_variant() {
        for invalid in [
            MESH_GUID.to_ascii_uppercase(),
            "f14c5fd0-4831-31dc-802d-145a4a5fb6bd".into(),
            "f14c5fd0-4831-41dc-702d-145a4a5fb6bd".into(),
        ] {
            let mut bytes = container(GUID, &TRIANGLE_VERTICES, &TRIANGLE_CORNERS);
            replace_unique(&mut bytes, MESH_GUID.as_bytes(), invalid.as_bytes());
            assert_malformed(decode_mesh_container(&bytes));
        }
    }

    #[test]
    fn corner_delta_bounds_determine_nonzero_implicit_start() {
        let triangles = decode_triangles(
            &[
                -4i32, 1, 3, -3, 1, 2, -2, 1, 1, -1, -3, 5, -4, -1, 5, -3, -1, 4, -2, -1, 3, -5, 3,
                3,
            ]
            .into_iter()
            .flat_map(i32::to_le_bytes)
            .collect::<Vec<_>>(),
            6,
        )
        .expect("bounded corner deltas");
        assert_eq!(
            triangles,
            [
                [4, 0, 1],
                [4, 1, 2],
                [4, 2, 3],
                [4, 3, 0],
                [5, 1, 0],
                [5, 2, 1],
                [5, 3, 2],
                [5, 0, 3],
            ]
        );
    }

    #[test]
    fn odd_fan_delta_bounds_determine_zero_implicit_start() {
        let triangles = decode_triangles(
            &[1i32, 1, -2, 2, 1, -3, 3, 1, -4, 4, 1, -5, 5, -4, 1]
                .into_iter()
                .flat_map(i32::to_le_bytes)
                .collect::<Vec<_>>(),
            6,
        )
        .expect("odd fan deltas");
        assert_eq!(
            triangles,
            [[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 5], [0, 5, 1]]
        );
    }

    /// The decoder rejects a corner run that ends before a complete triangle.
    #[test]
    fn container_refuses_a_partial_triangle() {
        let container = container(
            GUID,
            &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0],
            &[1, 1, 1, 7],
        );
        assert!(decode_mesh_container(&container).is_err());
    }

    /// The decoder rejects a corner index outside the vertex stream.
    #[test]
    fn container_refuses_a_corner_index_beyond_the_vertex_stream() {
        let container = container(
            GUID,
            &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0],
            &[1, 9, 1, 7],
        );
        assert!(decode_mesh_container(&container).is_err());
    }

    /// The decoder rejects a vertex descriptor with an unsupported component
    /// type.
    #[test]
    fn container_refuses_a_vertex_descriptor_with_the_wrong_component_type() {
        let mut container = container(GUID, &[0.0, 0.0, 0.0], &[0, 0]);
        let descriptor = [0x82, 0xa1, b'D', 3, 0xa1, b'T', 3];
        let at = container
            .windows(descriptor.len())
            .position(|window| window == descriptor)
            .expect("vertex descriptor");
        container[at + 6] = 1;
        assert!(decode_mesh_container(&container).is_err());
    }

    /// Corner bytes are not treated as deltas unless their descriptor says
    /// that they are delta-coded.
    #[test]
    fn container_refuses_a_corner_descriptor_without_delta_coding() {
        let mut container = container(GUID, &[0.0, 0.0, 0.0], &[0, 0]);
        let descriptor = [0x82, 0xa1, b'T', 1, 0xa1, b'd', 1];
        let at = container
            .windows(descriptor.len())
            .position(|window| window == descriptor)
            .expect("corner descriptor");
        container[at + 6] = 0;
        assert!(decode_mesh_container(&container).is_err());
    }

    /// A stream whose LZMA1 properties are not the container's own is refused.
    #[test]
    fn container_refuses_undefined_stream_properties() {
        let mut container = container(GUID, &[0.0, 0.0, 0.0], &[0, 0]);
        let at = container
            .windows(2)
            .position(|window| window == [LZMA_PROPERTIES, LZMA_ENCODING_TAG])
            .expect("properties");
        container[at] = 0x00;
        assert!(decode_mesh_container(&container).is_err());
    }

    #[test]
    fn stream_encoding_tag_sixteen_inflates_the_same_lzma_stream() {
        let reference = container(GUID, &TRIANGLE_VERTICES, &TRIANGLE_CORNERS);
        let expected = decode_mesh_container(&reference).expect("tag 0x14 container");
        for (tag, admitted) in [(LZMA_ENCODING_TAG_SIXTEEN, true), (0x12, false)] {
            let mut retagged = reference.clone();
            let mut streams = 0;
            for at in 0..retagged.len() - 1 {
                if retagged[at..at + 2] == [LZMA_PROPERTIES, LZMA_ENCODING_TAG] {
                    retagged[at + 1] = tag;
                    streams += 1;
                }
            }
            assert_eq!(streams, 2);
            let decoded = decode_mesh_container(&retagged);
            if admitted {
                let decoded = decoded.expect("tag 0x10 container");
                assert_eq!(decoded.vertices, expected.vertices);
                assert_eq!(decoded.triangles, expected.triangles);
            } else {
                assert!(decoded.is_err());
            }
        }
    }

    #[test]
    fn raw_stream_requires_its_exact_declared_byte_count() {
        let descriptor = [0x82, 0xa1, b'T', 1, 0xa1, b'd', 1];
        let payload = [1, 2, 3, 4];
        let stream =
            inflate_stream(&raw_stream_body(&descriptor, 4, &payload)).expect("exact raw stream");
        assert_eq!(stream.bytes, payload);
        assert!(inflate_stream(&raw_stream_body(&descriptor, 3, &payload)).is_err());
        assert!(inflate_stream(&raw_stream_body(&descriptor, 5, &payload)).is_err());
    }

    #[test]
    fn split_stream_interleaves_three_component_segments() {
        let parts = [[1.0, 4.0], [2.0, 5.0], [3.0, 6.0]].map(|pair| split_part(&floats(pair)));
        let descriptor = [
            0x84, 0xa1, b'D', 3, 0xa1, b'I', 0xc3, 0xa1, b'S', 0x93, 20, 20, 20, 0xa1, b'T', 3,
        ];
        let stream = inflate_stream(&split_body(&descriptor, &parts, &[])).unwrap();
        let expected = [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(stream.bytes, expected);
        assert_eq!(stream.split_descriptor, Some(descriptor.to_vec()));
    }

    #[test]
    fn split_stream_supports_two_and_four_float_components() {
        for dimension in [2u8, 4] {
            let mut descriptor = vec![
                0x84,
                0xa1,
                b'D',
                dimension,
                0xa1,
                b'I',
                0xc3,
                0xa1,
                b'S',
                0x90 + dimension,
            ];
            descriptor.extend(std::iter::repeat_n(16, usize::from(dimension)));
            descriptor.extend_from_slice(&[0xa1, b'T', 3]);
            let mut body = Vec::new();
            body.extend_from_slice(&u16::try_from(descriptor.len()).unwrap().to_le_bytes());
            body.extend_from_slice(&descriptor);
            for value in 1..=dimension {
                body.extend_from_slice(&raw_stream_body(
                    &[0x81, 0xa1, b'T', 3],
                    4,
                    &f32::from(value).to_le_bytes(),
                ));
            }
            let stream = inflate_stream(&body).unwrap();
            let expected = (1..=dimension)
                .flat_map(|value| f32::from(value).to_le_bytes())
                .collect::<Vec<_>>();
            assert_eq!(stream.bytes, expected);
            assert_eq!(stream.split_descriptor, Some(descriptor));
            assert!(require_version_2_descriptor(&stream).is_ok());
        }
    }

    #[test]
    fn split_direction_stream_interleaves_two_component_segments() {
        let parts = [[1.0, 3.0], [2.0, 4.0]].map(|pair| split_part(&floats(pair)));
        let descriptor = [
            0x85, 0xa1, b'D', 3, 0xa1, b'I', 0xc3, 0xa1, b'S', 0x92, 20, 20, 0xa1, b'T', 3, 0xa1,
            b'U', 0xc3,
        ];
        let stream = inflate_stream(&split_body(&descriptor, &parts, &[])).unwrap();
        let expected = [1.0f32, 2.0, 3.0, 4.0]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(stream.bytes, expected);
        assert_eq!(stream.split_descriptor, Some(descriptor.to_vec()));
        assert!(require_version_2_descriptor(&stream).is_ok());
    }

    #[test]
    fn split_direction_components_admit_the_z_flag() {
        let component_descriptor = [0x82, 0xa1, b'T', 3, 0xa1, b'Z', 0xc3];
        let parts = [[1.0, 3.0], [2.0, 4.0]]
            .map(|pair| raw_stream_body(&component_descriptor, 8, &floats(pair)));
        let body = |descriptor: &[u8]| split_body(descriptor, &parts, &[]);
        let packed = [
            0x85, 0xa1, b'D', 3, 0xa1, b'I', 0xc3, 0xa1, b'S', 0x92, 23, 23, 0xa1, b'T', 3, 0xa1,
            b'U', 0xc3,
        ];
        let stream = inflate_stream(&body(&packed)).unwrap();
        assert!(stream.component_flag);
        let expected = [1.0f32, 2.0, 3.0, 4.0]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(stream.bytes, expected);
        assert!(require_version_2_descriptor(&stream).is_ok());

        let unpacked = [
            0x84, 0xa1, b'D', 2, 0xa1, b'I', 0xc3, 0xa1, b'S', 0x92, 23, 23, 0xa1, b'T', 3,
        ];
        assert!(inflate_stream(&body(&unpacked)).is_err());
    }

    #[test]
    fn unsplit_direction_stream_admits_the_z_flag() {
        let flagged = [
            0x84, 0xa1, b'D', 3, 0xa1, b'T', 3, 0xa1, b'U', 0xc3, 0xa1, b'Z', 0xc3,
        ];
        let payload = floats([0.25, -0.5]);
        let stream = inflate_stream(&raw_stream_body(&flagged, 8, &payload)).unwrap();
        assert_eq!(stream.bytes, payload);
        assert!(stream.component_flag);
        assert_eq!(stream.split_descriptor, Some(flagged.to_vec()));
        assert!(require_version_2_descriptor(&stream).is_ok());

        let plain = packed_direction_descriptor();
        let stream = inflate_stream(&raw_stream_body(&plain, 8, &payload)).unwrap();
        assert!(!stream.component_flag);
        assert_eq!(stream.split_descriptor, None);

        // The flag has a reading on a packed direction only, and only as true.
        let vectors = [0x83, 0xa1, b'D', 3, 0xa1, b'T', 3, 0xa1, b'Z', 0xc3];
        let mut cleared = flagged;
        cleared[12] = 0xc2;
        for descriptor in [&vectors[..], &cleared[..]] {
            let stream = inflate_stream(&raw_stream_body(descriptor, 8, &payload)).unwrap();
            assert!(matches!(
                require_version_2_descriptor(&stream),
                Err(CodecError::NotImplemented(_))
            ));
        }
    }

    /// The flag does not change the corner normals of the mesh, and the
    /// container keeps the stored descriptor.
    #[test]
    fn a_flagged_direction_channel_gives_the_normals_of_the_plain_one() {
        let registry = channel_entry(
            REGISTRY_VERTEX_CHANNEL,
            Some(0),
            ELEMENT_PACKED_DIRECTION,
            "n",
            None,
        );
        let values = packed_directions(&[[0.0, 0.0], [1.0, 0.0], [0.0, -1.0]]);
        let flagged = vec![
            0x84, 0xa1, b'D', 3, 0xa1, b'T', 3, 0xa1, b'U', 0xc3, 0xa1, b'Z', 0xc3,
        ];
        let decode = |descriptor: &[u8]| {
            decode_triangle(&registry, &[("n", descriptor.to_vec(), values.clone())])
                .expect("one-triangle mesh")
        };
        let mesh = decode(&flagged);
        let normals = mesh.corner_normals.expect("corner normals");
        assert_eq!(
            normals,
            [
                UnitVector3::Z_AXIS,
                UnitVector3::X_AXIS,
                UnitVector3::Y_AXIS.reversed(),
            ]
        );
        assert_eq!(
            decode(&packed_direction_descriptor()).corner_normals,
            Some(normals)
        );
        let [stream] = mesh.split_streams.as_slice() else {
            panic!("one flagged stream")
        };
        assert_eq!(stream.name, "n");
        assert!(stream.component_flag);
    }

    #[test]
    fn lzma_matches_reach_beyond_one_mebibyte() {
        const PAYLOAD: &str = "0053a48ba682b207b0fc90f390f421bbe0454d93fbdef3696a4b6d4d92722dce9b3e68c474434892c98c07c5beb98dca44aeaba9ab2223f2882aee8b03d2f91f0db2d992bc4bd6264eb20170048e0fbb4664c8d8d61d6518c42f1d81863421753d7e9f702f114b4d2d35d5979c83aa50622bdb69839a374be1eb877da227ab52d1b16c861b74f87be1e3b043fceff052a73d3f97ecb51a94141b4e995df947fa4ee752e2920656199e449ee2d2e446f654f088752c30dbc2505491229706035fc9703b14c0323798a51501a5e8a3092aecaaff5a26ac720c1692a7be398f24e1709ea7235fec28cb85d195988a7e2a91f22775f719c006984d98fdd8afd5900fc42553f8f591363105a5b0ee6fc1704d470cd19111aaad5ffb0606e2778f2008a66bfffecd0a40";
        let head = (0..64u32)
            .map(|index| u8::try_from((index * 73 + 41) * 151 % 251).unwrap())
            .collect::<Vec<_>>();
        let mut expected = head.clone();
        expected.resize(head.len() + (1 << 20) + 4096, 0);
        expected.extend_from_slice(&head);
        let payload = (0..PAYLOAD.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&PAYLOAD[at..at + 2], 16).unwrap())
            .collect::<Vec<_>>();
        let descriptor = [0x81, 0xa1, b'T', 0];
        let mut body = Vec::new();
        body.extend_from_slice(&u16::try_from(descriptor.len()).unwrap().to_le_bytes());
        body.extend_from_slice(&descriptor);
        body.extend_from_slice(&1_052_800u32.to_le_bytes());
        body.extend_from_slice(&[LZMA_PROPERTIES, LZMA_ENCODING_TAG]);
        body.extend_from_slice(&payload);
        let stream = inflate_stream(&body).expect("history beyond one mebibyte");
        assert_eq!(stream.bytes.len(), 1_052_800);
        assert_eq!(stream.bytes, expected);
    }

    fn floats(values: [f32; 2]) -> Vec<u8> {
        values.into_iter().flat_map(f32::to_le_bytes).collect()
    }

    fn split_part(payload: &[u8]) -> Vec<u8> {
        raw_stream_body(
            &[0x81, 0xa1, b'T', 3],
            u32::try_from(payload.len()).unwrap(),
            payload,
        )
    }

    fn split_body(descriptor: &[u8], parts: &[Vec<u8>], trailing: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&u16::try_from(descriptor.len()).unwrap().to_le_bytes());
        body.extend_from_slice(descriptor);
        for part in parts {
            body.extend_from_slice(part);
        }
        body.extend_from_slice(trailing);
        body
    }

    fn three_way_split(dimension: u8, sizes: [u8; 3]) -> Vec<u8> {
        vec![
            0x84, 0xa1, b'D', dimension, 0xa1, b'I', 0xc3, 0xa1, b'S', 0x93, sizes[0], sizes[1],
            sizes[2], 0xa1, b'T', 3,
        ]
    }

    fn one_value_parts() -> [Vec<u8>; 3] {
        let part = split_part(&1.0f32.to_le_bytes());
        assert_eq!(part.len(), 16);
        [part.clone(), part.clone(), part]
    }

    #[test]
    fn split_stream_with_one_value_per_component_decodes() {
        let stream = inflate_stream(&split_body(
            &three_way_split(3, [16; 3]),
            &one_value_parts(),
            &[],
        ))
        .unwrap();
        assert_eq!(stream.bytes, [1.0f32; 3].map(f32::to_le_bytes).concat());
    }

    #[test]
    fn split_stream_refuses_a_dimension_that_differs_from_its_segment_count() {
        assert!(inflate_stream(&split_body(
            &three_way_split(2, [16; 3]),
            &one_value_parts(),
            &[],
        ))
        .is_err());
    }

    #[test]
    fn packed_split_stream_refuses_three_segments() {
        let packed = [
            0x85, 0xa1, b'D', 3, 0xa1, b'I', 0xc3, 0xa1, b'S', 0x93, 16, 16, 16, 0xa1, b'T', 3,
            0xa1, b'U', 0xc3,
        ];
        assert!(inflate_stream(&split_body(&packed, &one_value_parts(), &[])).is_err());
    }

    #[test]
    fn split_stream_refuses_a_nested_split_component() {
        let [first, second, third] = one_value_parts();
        let nested = split_body(
            &three_way_split(3, [16; 3]),
            &[first, second.clone(), third.clone()],
            &[],
        );
        let nested_size = u8::try_from(nested.len()).unwrap();
        let error = inflate_stream(&split_body(
            &three_way_split(3, [nested_size, 16, 16]),
            &[nested, second, third],
            &[],
        ))
        .err()
        .expect("a nested split stream is refused");
        assert_eq!(
            error.to_string(),
            CodecError::malformed(
                "paramesh split component 0: malformed container: paramesh split stream descriptor is invalid"
            )
            .to_string()
        );
    }

    #[test]
    fn split_stream_refuses_components_of_unequal_length() {
        let one = split_part(&1.0f32.to_le_bytes());
        let two = split_part(&[1.0f32, 2.0].map(f32::to_le_bytes).concat());
        assert!(inflate_stream(&split_body(
            &three_way_split(3, [16, 20, 16]),
            &[one.clone(), two, one],
            &[],
        ))
        .is_err());
    }

    #[test]
    fn split_stream_refuses_a_component_that_is_not_whole_f32_values() {
        let odd = split_part(&[1, 2, 3]);
        assert!(inflate_stream(&split_body(
            &three_way_split(3, [15; 3]),
            &[odd.clone(), odd.clone(), odd],
            &[],
        ))
        .is_err());
    }

    #[test]
    fn split_stream_refuses_bytes_after_its_last_component() {
        assert!(inflate_stream(&split_body(
            &three_way_split(3, [16; 3]),
            &one_value_parts(),
            &[0],
        ))
        .is_err());
    }

    #[test]
    fn a_face_group_without_triangles_stays_in_the_metadata_only() {
        const GROUP_A: &str = "d46db2ae-2a8b-4624-b83c-bcb6cbce247f";
        const GROUP_B: &str = "7619477f-0f38-4b32-860e-81c9feb3d0f4";
        let registry = face_group_channel_entry("r0", &[(0, GROUP_A), (1, GROUP_B)]);
        let mesh = decode_mesh_container(&container_with_registry_and_groups(
            &TWO_TRIANGLE_VERTICES,
            &TWO_TRIANGLE_CORNERS,
            &registry,
            &[("r0", delta_descriptor(), terminal_delta_values(&[0, 0]))],
            2,
        ))
        .expect("one face group holds both triangles");
        assert_eq!(mesh.triangle_groups.len(), 1);
        assert_eq!(mesh.triangle_groups[0].source_id, GROUP_A);
        assert_eq!(mesh.triangle_groups[0].triangles, [0, 1]);
        let metadata = mesh.face_group_metadata.expect("retained face groups");
        assert_eq!(metadata.declared_count, 2);
        assert_eq!(
            metadata
                .entries
                .iter()
                .map(|entry| (entry.key, entry.guid.as_str(), entry.unused))
                .collect::<Vec<_>>(),
            [(0, GROUP_A, false), (1, GROUP_B, true)]
        );
    }

    #[test]
    fn stream_descriptor_retains_boolean_values() {
        assert_eq!(
            stream_descriptor(&[0x83, 0xa1, b'D', 3, 0xa1, b'T', 3, 0xa1, b'U', 0xc3])
                .expect("descriptor"),
            vec![
                ("D".into(), StreamDescriptorValue::Integer(3)),
                ("T".into(), StreamDescriptorValue::Integer(3)),
                ("U".into(), StreamDescriptorValue::Boolean(true)),
            ]
        );
    }

    #[test]
    fn version_2_descriptor_component_types_form_a_closed_enum() {
        for descriptor in [
            byte_descriptor(),
            delta_descriptor(),
            float_descriptor(2),
            float_descriptor(3),
            float_descriptor(4),
            packed_direction_descriptor(),
        ] {
            let stream = MeshStream {
                descriptor: stream_descriptor(&descriptor).expect("version-2 descriptor"),
                split_descriptor: None,
                component_flag: false,
                bytes: Vec::new(),
            };
            assert!(require_version_2_descriptor(&stream).is_ok());
        }
        for descriptor in [
            vec![0x81, 0xa1, b'T', 2],
            vec![0x81, 0xa1, b'T', 4],
            vec![0x81, 0xa1, b'T', 0xcc, u8::MAX],
        ] {
            let stream = MeshStream {
                descriptor: stream_descriptor(&descriptor).expect("scalar descriptor"),
                split_descriptor: None,
                component_flag: false,
                bytes: Vec::new(),
            };
            assert!(matches!(
                require_version_2_descriptor(&stream),
                Err(CodecError::NotImplemented(_))
            ));
        }
    }
}
