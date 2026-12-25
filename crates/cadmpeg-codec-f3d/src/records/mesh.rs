// SPDX-License-Identifier: Apache-2.0
//! Mesh records: texture tables, scene state and nodes, mesh bodies, collections and mesh features.

use cadmpeg_core::decode::u64_from_index;

use super::identity::Located;
use super::references::DesignClassTag;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::AssetId;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use serde::{Deserialize, Serialize};

pub(crate) const MESH_GUID_TYPE_GUID: &str = "A8338A26-5436-433C-8BAC-C3CF024AD595";
pub(crate) const MESH_GUID_BASE_TYPE_GUID: &str = "98542EB9-A4F2-4137-A808-DBB5B3CD6159";
pub(crate) const MESH_GUID_TYPE_VERSION: u32 = 1;

cadmpeg_core::named_optional_field!(
    deserialize_container_mesh_uuid,
    DesignMeshUuid,
    "container_mesh_uuid"
);
cadmpeg_core::named_optional_field!(
    deserialize_scene_node_bounds,
    DesignMeshSceneBoundsWire,
    "scene_node_bounds"
);
cadmpeg_core::named_optional_field!(
    deserialize_scene_node_transform,
    MeshAffineTransform,
    "scene_node_transform"
);
cadmpeg_core::named_optional_field!(
    deserialize_scene_node_transform_offset,
    u64,
    "scene_node_transform_offset"
);
cadmpeg_core::named_optional_field!(
    deserialize_scene_state_bounds,
    DesignMeshSceneBoundsWire,
    "scene_state_bounds"
);
cadmpeg_core::named_optional_field!(deserialize_tessellation_id, String, "tessellation_id");
cadmpeg_core::named_optional_field!(deserialize_archive_entry_name, String, "archive_entry_name");
/// A hyphenated hexadecimal GUID with its original letter case.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct DesignGuidText(String);

impl DesignGuidText {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for DesignGuidText {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if !cadmpeg_core::text::is_guid_hyphenated(&value) {
            return Err("GUID must be 36 hyphenated hexadecimal characters".into());
        }
        Ok(Self(value))
    }
}

impl From<DesignGuidText> for String {
    fn from(value: DesignGuidText) -> Self {
        value.0
    }
}

/// The identity of a placed component occurrence: a relaxed GUID, or the
/// positive decimal key or library component key that the attributed
/// occurrence frame can store.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct DesignOccurrenceKey(cadmpeg_ir::ids::IdentityKey);

/// Longest occurrence key that the reader admits, in UTF-16 code units.
pub(crate) const OCCURRENCE_KEY_UNIT_LIMIT: usize = 256;

/// Longest decimal occurrence key.
const DECIMAL_OCCURRENCE_KEY_DIGITS: usize = 9;

impl Serialize for DesignOccurrenceKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl DesignOccurrenceKey {
    /// The original key text.
    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// The key with ASCII letters converted to lowercase.
    pub(crate) fn identity_key(&self) -> cadmpeg_ir::ids::IdentityKey {
        self.0.to_ascii_lowercase()
    }

    /// Whether `value` is a decimal occurrence key rather than a GUID.
    pub(crate) fn is_decimal_key(value: &str) -> bool {
        (1..=DECIMAL_OCCURRENCE_KEY_DIGITS).contains(&value.len())
            && value.bytes().all(|byte| byte.is_ascii_digit())
            && !value.starts_with('0')
    }

    /// Whether `value` is the key of a library component on a board: five
    /// fields separated by `|`, with a footprint name third and an element
    /// designator at the end of the last. The second and fourth can be empty.
    pub(crate) fn is_library_key(value: &str) -> bool {
        let mut fields = value.split('|');
        let (Some(first), Some(_), Some(footprint), Some(_), Some(element), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return false;
        };
        value.len() <= OCCURRENCE_KEY_UNIT_LIMIT
            && value.bytes().all(|byte| byte.is_ascii_graphic())
            && ![first, footprint, element].contains(&"")
    }
}

impl TryFrom<String> for DesignOccurrenceKey {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if !Self::is_decimal_key(&value)
            && !Self::is_library_key(&value)
            && !crate::bytes::is_guid_relaxed(&value)
        {
            return Err(
                "occurrence key must be a relaxed GUID, a positive decimal key or a library component key"
                    .into(),
            );
        }
        cadmpeg_ir::ids::IdentityKey::try_new(value)
            .map(Self)
            .map_err(|error| error.to_string())
    }
}

impl From<DesignRelaxedGuidText> for DesignOccurrenceKey {
    fn from(value: DesignRelaxedGuidText) -> Self {
        Self(value.0)
    }
}

/// Text that identifies a placed component occurrence.
pub(crate) trait OccurrenceIdentity {
    /// The original text.
    fn identity_text(&self) -> &str;
    /// The identity with ASCII letters converted to lowercase.
    fn occurrence_identity_key(&self) -> cadmpeg_ir::ids::IdentityKey;
}

impl OccurrenceIdentity for DesignOccurrenceKey {
    fn identity_text(&self) -> &str {
        self.as_str()
    }
    fn occurrence_identity_key(&self) -> cadmpeg_ir::ids::IdentityKey {
        self.identity_key()
    }
}

impl OccurrenceIdentity for DesignRelaxedGuidText {
    fn identity_text(&self) -> &str {
        self.as_str()
    }
    fn occurrence_identity_key(&self) -> cadmpeg_ir::ids::IdentityKey {
        self.identity_key()
    }
}

/// A relaxed GUID with its original text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct DesignRelaxedGuidText(cadmpeg_ir::ids::IdentityKey);

impl Serialize for DesignRelaxedGuidText {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl DesignRelaxedGuidText {
    /// The original GUID text.
    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// The admitted GUID with ASCII letters converted to lowercase.
    pub(crate) fn identity_key(&self) -> cadmpeg_ir::ids::IdentityKey {
        self.0.to_ascii_lowercase()
    }
}

impl TryFrom<String> for DesignRelaxedGuidText {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if !crate::bytes::is_guid_relaxed(&value) {
            return Err(
                "GUID must be 36 through 38 alphanumeric, hyphen, or underscore characters".into(),
            );
        }
        cadmpeg_ir::ids::IdentityKey::try_new(value)
            .map(Self)
            .map_err(|error| error.to_string())
    }
}

impl From<DesignRelaxedGuidText> for String {
    fn from(value: DesignRelaxedGuidText) -> Self {
        value.0.into_string()
    }
}

/// One texture resource owned by a Design mesh feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignMeshTextureResource {
    /// Zero-based position in the serialized flags map.
    pub(crate) ordinal: u32,
    /// Stable resource GUID used as the key in both texture maps.
    pub(crate) resource_guid: DesignGuidText,
    /// Opaque resource flags retained without reinterpretation.
    pub(crate) flags: u32,
    /// Zero-based position of the same GUID in the serialized filename map.
    pub(crate) filename_ordinal: u32,
    /// Filename record joined to its archive entry.
    pub(crate) file: DesignMeshTextureFile,
    /// Neutral asset of the texture file.
    pub(crate) asset: AssetId,
}

/// A filename record and the archive entry with its exact basename, or the
/// file name of the stored path where the archive has no such entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignMeshTextureFile {
    record: DesignMeshRecordIdentity,
    filename: String,
    /// The one image entry that holds the file, where the archive has it.
    archive_entry_name: Option<String>,
}

impl DesignMeshTextureFile {
    pub(crate) fn new(
        record: DesignMeshRecordIdentity,
        filename: String,
        archive_entry_name: Option<String>,
    ) -> Result<Self, String> {
        let Some(entry) = &archive_entry_name else {
            if filename.trim().is_empty() || filename.contains(['/', '\\']) {
                return Err("filename without an archive entry must be one path component".into());
            }
            return Ok(Self {
                record,
                filename,
                archive_entry_name,
            });
        };
        if filename.is_empty() || entry.rsplit('/').next() != Some(filename.as_str()) {
            return Err("archive_entry_name basename must match nonempty filename".into());
        }
        let byte_length = u64::try_from(filename.encode_utf16().count())
            .ok()
            .and_then(|units| units.checked_mul(2))
            .and_then(|bytes| {
                bytes.checked_add(u64_from_index(
                    crate::layout::paramesh_texture_filename_prefix::LEN,
                ))
            });
        if byte_length != Some(record.frame_length()) {
            return Err("filename_record.frame_length must contain exactly filename".into());
        }
        Ok(Self {
            record,
            filename,
            archive_entry_name,
        })
    }
    pub(crate) fn record(&self) -> &DesignMeshRecordIdentity {
        &self.record
    }
    pub(crate) fn filename(&self) -> &str {
        &self.filename
    }
    pub(crate) fn archive_entry_name(&self) -> Option<&str> {
        self.archive_entry_name.as_deref()
    }
    fn filename_offset(&self) -> u64 {
        self.record.byte_offset()
            + u64_from_index(crate::layout::paramesh_texture_filename_prefix::LEN)
    }
}

/// One texture resource owned by a Design mesh feature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DesignMeshTextureResourceWire {
    /// Zero-based position in the serialized flags map.
    ordinal: u32,
    /// Stable resource GUID used as the key in both texture maps.
    resource_guid: DesignGuidText,
    /// Byte offset of the flags-map GUID payload.
    flags_guid_offset: u64,
    /// Opaque resource flags retained without reinterpretation.
    flags: u32,
    /// Byte offset of `flags`.
    flags_offset: u64,
    /// Zero-based position of the same GUID in the serialized filename map.
    filename_ordinal: u32,
    /// Byte offset of the filename-map GUID payload.
    filename_guid_offset: u64,
    /// Record storing the archive-entry basename.
    filename_record: DesignMeshRecordIdentity,
    /// Byte offset of the filename-record reference.
    filename_record_reference_offset: u64,
    /// Archive-entry basename stored by `filename_record`, or the file name of
    /// the stored path where the archive has no such entry.
    filename: String,
    /// Byte offset of the UTF-16LE filename code units.
    filename_offset: u64,
    /// Complete matching archive-entry name, where the archive has the file.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_archive_entry_name"
    )]
    archive_entry_name: Option<String>,
    /// Neutral asset of the texture file.
    asset: AssetId,
}

const MESH_TEXTURE_FLAGS_ENTRY_BYTES: u64 = 4 + 36 + 4;

const MESH_TEXTURE_FILENAME_ENTRY_BYTES: u64 = 4 + 36 + 11;

/// Texture resources with complete flags and filename ordinal permutations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignMeshTextureTable {
    record: DesignMeshRecordIdentity,
    resources: Vec<DesignMeshTextureResource>,
}

impl DesignMeshTextureTable {
    pub(crate) fn new(
        record: DesignMeshRecordIdentity,
        resources: Vec<DesignMeshTextureResource>,
    ) -> Result<Self, CodecError> {
        Self::new_inner(record, resources).map_err(CodecError::Malformed)
    }

    fn new_inner(
        record: DesignMeshRecordIdentity,
        resources: Vec<DesignMeshTextureResource>,
    ) -> Result<Self, String> {
        let count =
            u32::try_from(resources.len()).map_err(|_| "textures exceeds the u32 map count")?;
        let expected = u64_from_index(crate::layout::paramesh_texture_table_prefix::LEN)
            + 4
            + u64::from(count)
                * (MESH_TEXTURE_FLAGS_ENTRY_BYTES + MESH_TEXTURE_FILENAME_ENTRY_BYTES);
        if record.frame_length() != expected {
            return Err(
                "texture_table_record.frame_length must contain exactly both texture maps".into(),
            );
        }
        let mut flags = std::collections::HashSet::new();
        let mut filenames = std::collections::HashSet::new();
        let mut guids = std::collections::HashSet::new();
        for resource in &resources {
            if resource.ordinal >= count || flags.contains(&resource.ordinal) {
                return Err("textures.ordinal must be a complete map permutation".into());
            }
            if resource.filename_ordinal >= count || filenames.contains(&resource.filename_ordinal)
            {
                return Err("textures.filename_ordinal must be a complete map permutation".into());
            }
            let guid = resource.resource_guid.as_str().to_ascii_uppercase();
            if guids.contains(&guid) {
                return Err("textures.resource_guid must be unique ignoring letter case".into());
            }

            flags.insert(resource.ordinal);
            filenames.insert(resource.filename_ordinal);
            guids.insert(guid);
        }
        Ok(Self { record, resources })
    }
    pub(crate) fn record(&self) -> &DesignMeshRecordIdentity {
        &self.record
    }
    pub(crate) fn resources(&self) -> &[DesignMeshTextureResource] {
        &self.resources
    }
    /// Borrow resources in the serialized flags-map order.
    pub(crate) fn resources_in_flags_order(&self) -> Vec<&DesignMeshTextureResource> {
        let mut resources = Vec::new();
        resources.extend(&self.resources);
        resources.sort_by_key(|a| a.ordinal);
        resources
    }
    fn flags_count_offset(&self) -> u64 {
        self.record.byte_offset()
            + u64_from_index(crate::layout::paramesh_texture_table_prefix::FLAGS_MAP_COUNT)
    }
    fn filename_count_offset(&self) -> u64 {
        self.record.byte_offset()
            + u64_from_index(crate::layout::paramesh_texture_table_prefix::LEN)
            + MESH_TEXTURE_FLAGS_ENTRY_BYTES * u64_from_index(self.resources.len())
    }
    // Output cardinalities are bounded by already-materialized input vectors.
    fn from_wire(
        record: DesignMeshRecordIdentity,
        flags_count_offset: u64,
        filename_count_offset: u64,
        rows: Vec<DesignMeshTextureResourceWire>,
    ) -> Result<Self, String> {
        let count = u32::try_from(rows.len()).map_err(|_| "textures exceeds the u32 map count")?;
        let flags_start = record.byte_offset().checked_add(u64_from_index(
            crate::layout::paramesh_texture_table_prefix::LEN,
        ));
        let filenames_start = flags_start.and_then(|start| {
            start.checked_add(MESH_TEXTURE_FLAGS_ENTRY_BYTES * u64::from(count) + 4)
        });
        let mut resources = {
            let mut storage = Vec::new();
            storage.try_reserve_exact(rows.len()).map(|()| storage)
        }
        .map_err(|error| error.to_string())?;
        for row in rows {
            let flags_guid = flags_start.and_then(|start| {
                start.checked_add(MESH_TEXTURE_FLAGS_ENTRY_BYTES * u64::from(row.ordinal) + 4)
            });
            let filename_guid = filenames_start.and_then(|start| {
                start.checked_add(
                    MESH_TEXTURE_FILENAME_ENTRY_BYTES * u64::from(row.filename_ordinal) + 4,
                )
            });
            if flags_guid != Some(row.flags_guid_offset)
                || flags_guid.and_then(|offset| offset.checked_add(36)) != Some(row.flags_offset)
            {
                return Err(
                    "flags_guid_offset/flags_offset must match the texture map ordinal".into(),
                );
            }
            if filename_guid != Some(row.filename_guid_offset)
                || filename_guid.and_then(|offset| offset.checked_add(36))
                    != Some(row.filename_record_reference_offset)
            {
                return Err("filename_guid_offset/filename_record_reference_offset must match the texture map ordinal".into());
            }
            let file = DesignMeshTextureFile::new(
                row.filename_record,
                row.filename,
                row.archive_entry_name,
            )?;
            if file.filename_offset() != row.filename_offset {
                return Err("filename_offset must follow filename_record header".into());
            }
            resources.push(DesignMeshTextureResource {
                ordinal: row.ordinal,
                resource_guid: row.resource_guid,
                flags: row.flags,
                filename_ordinal: row.filename_ordinal,
                file,
                asset: row.asset,
            });
        }
        let table = Self::new_inner(record, resources)?;
        if table.flags_count_offset() != flags_count_offset
            || table.filename_count_offset() != filename_count_offset
        {
            return Err("texture_flags_count_offset/texture_filename_count_offset must match the texture maps".into());
        }
        Ok(table)
    }
    #[cfg(test)]
    fn into_wire(
        self,
    ) -> (
        DesignMeshRecordIdentity,
        u64,
        u64,
        Vec<DesignMeshTextureResourceWire>,
    ) {
        let flags_count_offset = self.flags_count_offset();
        let filename_count_offset = self.filename_count_offset();
        let flags_start = self.record.byte_offset()
            + u64_from_index(crate::layout::paramesh_texture_table_prefix::LEN);
        let filenames_start = filename_count_offset + 4;
        let rows = self
            .resources
            .into_iter()
            .map(|value| {
                let flags_guid_offset =
                    flags_start + MESH_TEXTURE_FLAGS_ENTRY_BYTES * u64::from(value.ordinal) + 4;
                let filename_guid_offset = filenames_start
                    + MESH_TEXTURE_FILENAME_ENTRY_BYTES * u64::from(value.filename_ordinal)
                    + 4;
                DesignMeshTextureResourceWire {
                    ordinal: value.ordinal,
                    resource_guid: value.resource_guid,
                    flags_guid_offset,
                    flags: value.flags,
                    flags_offset: flags_guid_offset + 36,
                    filename_ordinal: value.filename_ordinal,
                    filename_guid_offset,
                    filename_record_reference_offset: filename_guid_offset + 36,
                    filename: value.file.filename().to_owned(),
                    filename_offset: value.file.filename_offset(),
                    filename_record: value.file.record,
                    archive_entry_name: value.file.archive_entry_name,
                    asset: value.asset,
                }
            })
            .collect();
        (self.record, flags_count_offset, filename_count_offset, rows)
    }
}

/// One finite axis-aligned bound stored by a mesh Scene record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DesignMeshSceneBounds {
    maximum: [f64; 3],
    minimum: [f64; 3],
}

impl DesignMeshSceneBounds {
    pub(crate) fn new(maximum: [f64; 3], minimum: [f64; 3]) -> Result<Self, String> {
        let maximum = FinitePoint3::new(maximum.into())
            .ok_or("scene bounds maximum and minimum must be finite")?;
        let minimum = FinitePoint3::new(minimum.into())
            .ok_or("scene bounds maximum and minimum must be finite")?;
        Self::from_parts(maximum, minimum)
    }

    pub(crate) fn from_parts(maximum: FinitePoint3, minimum: FinitePoint3) -> Result<Self, String> {
        let maximum = [maximum.x, maximum.y, maximum.z];
        let minimum = [minimum.x, minimum.y, minimum.z];
        if minimum
            .iter()
            .zip(maximum)
            .any(|(minimum, maximum)| *minimum > maximum)
        {
            return Err("scene bounds minimum exceeds maximum".into());
        }
        Ok(Self { maximum, minimum })
    }
    pub(crate) fn maximum(&self) -> [f64; 3] {
        self.maximum
    }
    pub(crate) fn minimum(&self) -> [f64; 3] {
        self.minimum
    }
    fn from_wire(wire: &DesignMeshSceneBoundsWire, offsets: [u64; 2]) -> Result<Self, String> {
        if wire.offsets != offsets {
            return Err("scene bounds offsets must match their owning record".into());
        }
        Self::new(wire.maximum, wire.minimum)
    }
    fn into_wire(self, offsets: [u64; 2]) -> DesignMeshSceneBoundsWire {
        DesignMeshSceneBoundsWire {
            maximum: self.maximum(),
            minimum: self.minimum(),
            offsets,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DesignMeshSceneBoundsWire {
    /// Component-wise upper corner, serialized first.
    maximum: [f64; 3],
    /// Component-wise lower corner, serialized second.
    minimum: [f64; 3],
    /// Byte offsets of the serialized upper and lower corners.
    pub(super) offsets: [u64; 2],
}

/// A fixed Scene-state record and its optional finite bounds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesignMeshSceneState {
    record: DesignMeshFixedRecord<95>,
    bounds: Option<DesignMeshSceneBounds>,
}

impl DesignMeshSceneState {
    pub(crate) fn new(
        record: DesignMeshFixedRecord<95>,
        bounds: Option<DesignMeshSceneBounds>,
    ) -> Self {
        Self { record, bounds }
    }
    pub(crate) fn record(&self) -> &DesignMeshFixedRecord<95> {
        &self.record
    }
    fn bounds_offsets(&self) -> [u64; 2] {
        let start = self.record.byte_offset()
            + u64_from_index(crate::layout::paramesh_scene_state::FOOTER_MASK);
        [start, start + 24]
    }
    fn from_wire(
        record: DesignMeshRecordIdentity,
        bounds: Option<DesignMeshSceneBoundsWire>,
    ) -> Result<Self, String> {
        let record = DesignMeshFixedRecord::try_from(record)?;
        let mut state = Self::new(record, None);
        state.bounds = bounds
            .map(|bounds| DesignMeshSceneBounds::from_wire(&bounds, state.bounds_offsets()))
            .transpose()?;
        Ok(state)
    }
    fn into_wire(self) -> (DesignMeshRecordIdentity, Option<DesignMeshSceneBoundsWire>) {
        let bounds = self
            .bounds
            .map(|bounds| bounds.into_wire(self.bounds_offsets()));
        (self.record.into(), bounds)
    }
}

/// A compact or placed Scene-node record with bounds at the form's fixed location.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesignMeshSceneNode {
    form: DesignMeshSceneNodeForm,
    bounds: Option<DesignMeshSceneBounds>,
}

#[derive(Debug, Clone, PartialEq)]
enum DesignMeshSceneNodeForm {
    Compact(DesignMeshFixedRecord<133>),
    Placed {
        record: DesignMeshFixedRecord<261>,
        transform: MeshAffineTransform,
    },
}

impl DesignMeshSceneNode {
    pub(crate) fn new(
        record: DesignMeshRecordIdentity,
        bounds: Option<DesignMeshSceneBounds>,
        transform: Option<MeshAffineTransform>,
    ) -> Result<Self, String> {
        let form = match transform {
            None => DesignMeshSceneNodeForm::Compact(record.try_into()?),
            Some(transform) => DesignMeshSceneNodeForm::Placed {
                record: record.try_into()?,
                transform,
            },
        };
        Ok(Self { form, bounds })
    }
    pub(crate) fn record_index(&self) -> u32 {
        match &self.form {
            DesignMeshSceneNodeForm::Compact(record) => record.record_index(),
            DesignMeshSceneNodeForm::Placed { record, .. } => record.record_index(),
        }
    }
    fn byte_offset(&self) -> u64 {
        match &self.form {
            DesignMeshSceneNodeForm::Compact(record) => record.byte_offset(),
            DesignMeshSceneNodeForm::Placed { record, .. } => record.byte_offset(),
        }
    }
    pub(crate) fn bounds(&self) -> Option<&DesignMeshSceneBounds> {
        self.bounds.as_ref()
    }
    pub(crate) fn bounds_offsets(&self) -> [u64; 2] {
        let relative = match &self.form {
            DesignMeshSceneNodeForm::Compact(_) => crate::layout::paramesh_scene_node::FOOTER_MASK,
            DesignMeshSceneNodeForm::Placed { .. } => {
                crate::layout::paramesh_scene_node_placed::FOOTER_MASK
            }
        };
        let start = self.byte_offset() + u64_from_index(relative);
        [start, start + 24]
    }
    pub(crate) fn transform(&self) -> Option<Located<MeshAffineTransform>> {
        match &self.form {
            DesignMeshSceneNodeForm::Compact(_) => None,
            DesignMeshSceneNodeForm::Placed { record, transform } => Some(Located {
                value: *transform,
                offset: record.byte_offset()
                    + u64_from_index(crate::layout::paramesh_scene_node_placed::TRANSFORM),
            }),
        }
    }
    fn state_reference_offset(&self) -> u64 {
        self.byte_offset()
            + u64_from_index(crate::layout::paramesh_scene_node::SCENE_STATE_REFERENCE)
    }
    fn auxiliary_reference_offset(&self) -> u64 {
        self.byte_offset()
            + u64_from_index(crate::layout::paramesh_scene_node::AUXILIARY_RECORD_REFERENCE)
    }
    fn from_wire(
        record: DesignMeshRecordIdentity,
        bounds: Option<DesignMeshSceneBoundsWire>,
        transform: Option<Located<MeshAffineTransform>>,
    ) -> Result<Self, String> {
        let mut node = Self::new(record, None, transform.map(|located| located.value))?;
        if node.transform().map(|located| located.offset) != transform.map(|located| located.offset)
        {
            return Err("scene_node_transform_offset must match the placed record layout".into());
        }
        node.bounds = bounds
            .map(|bounds| DesignMeshSceneBounds::from_wire(&bounds, node.bounds_offsets()))
            .transpose()?;
        Ok(node)
    }
    fn into_wire(
        self,
    ) -> (
        DesignMeshRecordIdentity,
        Option<DesignMeshSceneBoundsWire>,
        Option<Located<MeshAffineTransform>>,
    ) {
        let transform = self.transform();
        let bounds = self
            .bounds()
            .copied()
            .map(|bounds| bounds.into_wire(self.bounds_offsets()));
        let record = match self.form {
            DesignMeshSceneNodeForm::Compact(record) => record.into(),
            DesignMeshSceneNodeForm::Placed { record, .. } => record.into(),
        };
        (record, bounds, transform)
    }
}

/// The Scene node of a mesh body and the auxiliary cache that it names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesignMeshSceneLink {
    /// Compact or placed Scene node with its optional bounds.
    pub(crate) node: DesignMeshSceneNode,
    /// Separately typed Scene auxiliary cache reached through the Scene node.
    pub(crate) auxiliary_record: DesignMeshRecordIdentity,
}

/// A lowercase RFC 4122 version-4 UUID from the mesh registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct DesignMeshUuid(DesignGuidText);

impl DesignMeshUuid {
    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl TryFrom<String> for DesignMeshUuid {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        let value = Self(DesignGuidText::try_from(value)?);
        let bytes = value.as_str().as_bytes();
        if bytes.iter().any(u8::is_ascii_uppercase)
            || bytes[14] != b'4'
            || !matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
        {
            return Err("mesh UUID must be a lowercase version-4 UUID".into());
        }
        Ok(value)
    }
}

impl From<DesignMeshUuid> for String {
    fn from(value: DesignMeshUuid) -> Self {
        value.0.into()
    }
}

/// A container GUID in a record with the complete fixed join prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignMeshGuid {
    record: DesignMeshRecordIdentity,
    value: DesignGuidText,
    opaque_run: Option<[u8; 11]>,
}

impl DesignMeshGuid {
    pub(crate) fn new(
        record: DesignMeshRecordIdentity,
        value: DesignGuidText,
        opaque_run: Option<[u8; 11]>,
    ) -> Result<Self, String> {
        if record.frame_length() < u64_from_index(crate::layout::paramesh_guid_join_prefix::LEN) {
            return Err(
                "guid_record.frame_length must contain the complete GUID join prefix".into(),
            );
        }
        if opaque_run == Some([0; 11]) {
            return Err("guid_opaque_bytes must be absent when all eleven bytes are zero".into());
        }
        Ok(Self {
            record,
            value,
            opaque_run,
        })
    }
    pub(crate) fn record(&self) -> &DesignMeshRecordIdentity {
        &self.record
    }
    pub(crate) fn value(&self) -> &str {
        self.value.as_str()
    }
    pub(crate) fn opaque_run(&self) -> Option<&[u8; 11]> {
        self.opaque_run.as_ref()
    }
    fn value_offset(&self) -> u64 {
        self.record.byte_offset()
            + u64_from_index(crate::layout::paramesh_guid_join_prefix::FUSION_UUID)
            + 4
    }
    fn entry_reference_offset(&self) -> u64 {
        self.record.byte_offset()
            + u64_from_index(crate::layout::paramesh_guid_join_prefix::ENTRY_NAME_BACKLINK)
    }
}

/// An entry-name record whose UTF-16 name ends at the record boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignMeshEntryName {
    record: DesignMeshRecordIdentity,
    name: String,
}

impl DesignMeshEntryName {
    pub(crate) fn new(record: DesignMeshRecordIdentity, name: String) -> Result<Self, String> {
        let expected = u64::try_from(name.encode_utf16().count())
            .ok()
            .and_then(|units| units.checked_mul(2))
            .and_then(|bytes| {
                bytes
                    .checked_add(u64_from_index(crate::layout::paramesh_entry_name_prefix::LEN) + 4)
            });
        if name.is_empty() || expected != Some(record.frame_length()) {
            return Err(
                "entry_name_record.frame_length must contain exactly its nonempty entry_name"
                    .into(),
            );
        }
        Ok(Self { record, name })
    }
    pub(crate) fn record(&self) -> &DesignMeshRecordIdentity {
        &self.record
    }
    pub(crate) fn name(&self) -> &str {
        &self.name
    }
    fn name_offset(&self) -> u64 {
        self.record.byte_offset()
            + u64_from_index(crate::layout::paramesh_entry_name_prefix::LEN)
            + 4
    }
    fn guid_reference_offset(&self) -> u64 {
        self.record.byte_offset()
            + u64_from_index(crate::layout::paramesh_entry_name_prefix::GUID_RECORD_REFERENCE)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MeshBodyLayout {
    pub(crate) len: usize,
    pub(crate) first_transform: usize,
    pub(crate) second_transform: usize,
    pub(crate) feature_scope_reference: usize,
    pub(crate) wrapper_reference: usize,
    pub(crate) body_owner_reference: usize,
    pub(crate) container_guid_reference: usize,
    pub(crate) scene_node_reference: usize,
}

impl MeshBodyLayout {
    pub(crate) const fn of(flagged: bool) -> Self {
        if flagged {
            use crate::layout::paramesh_flagged_mesh_body_join_prefix as body;
            Self {
                len: body::LEN,
                first_transform: body::FIRST_TRANSFORM,
                second_transform: body::SECOND_TRANSFORM,
                feature_scope_reference: body::FEATURE_SCOPE_REFERENCE,
                wrapper_reference: body::WRAPPER_REFERENCE,
                body_owner_reference: body::BODY_OWNER_REFERENCE,
                container_guid_reference: body::CONTAINER_GUID_REFERENCE,
                scene_node_reference: body::SCENE_NODE_REFERENCE,
            }
        } else {
            use crate::layout::paramesh_mesh_body_join_prefix as body;
            Self {
                len: body::LEN,
                first_transform: body::FIRST_TRANSFORM,
                second_transform: body::SECOND_TRANSFORM,
                feature_scope_reference: body::FEATURE_SCOPE_REFERENCE,
                wrapper_reference: body::WRAPPER_REFERENCE,
                body_owner_reference: body::BODY_OWNER_REFERENCE,
                container_guid_reference: body::CONTAINER_GUID_REFERENCE,
                scene_node_reference: body::SCENE_NODE_REFERENCE,
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct VariableMeshBodyLayout {
    pub(crate) presence_offsets: [u64; 2],
    pub(crate) reference_offsets: [u64; 5],
}

/// Mesh-body placement and the complete prefix plus terminal collection reference.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesignMeshPlacement {
    record: DesignMeshRecordIdentity,
    transform: MeshAffineTransform,
    flagged: bool,
    body_name: Option<String>,
    native_frame: Option<NativeBytes>,
    variable_layout: Option<VariableMeshBodyLayout>,
}

impl DesignMeshPlacement {
    pub(crate) fn new(
        record: DesignMeshRecordIdentity,
        transform: MeshAffineTransform,
        flagged: bool,
    ) -> Result<Self, String> {
        if record.frame_length() < u64_from_index(MeshBodyLayout::of(flagged).len) + 11 {
            return Err("body_record.frame_length must contain the join prefix and final collection reference".into());
        }
        Ok(Self {
            record,
            transform,
            flagged,
            body_name: None,
            native_frame: None,
            variable_layout: None,
        })
    }
    pub(crate) fn with_native_frame(
        mut self,
        body_name: String,
        native_frame: NativeBytes,
    ) -> Result<Self, String> {
        if self.flagged
            || u64::try_from(native_frame.len()).ok() != Some(self.record.frame_length())
        {
            return Err("native mesh-body frame must match its record extent".into());
        }
        let (stored_name, end) = crate::bytes::lp_utf16_bounded(
            native_frame.as_ref(),
            MeshBodyLayout::of(false).len,
            0..=native_frame.len(),
        )
        .ok_or("native mesh-body frame must contain a body name")?;
        if stored_name != body_name || end > native_frame.len() - 11 {
            return Err("body_name must match the native mesh-body frame".into());
        }
        self.body_name = Some(body_name);
        self.native_frame = Some(native_frame);
        Ok(self)
    }
    pub(crate) fn new_variable(
        record: DesignMeshRecordIdentity,
        transform: MeshAffineTransform,
        flagged: bool,
        body_name: String,
        native_frame: NativeBytes,
        layout: VariableMeshBodyLayout,
    ) -> Result<Self, String> {
        if u64::try_from(native_frame.len()).ok() != Some(record.frame_length()) {
            return Err("native mesh-body frame must match its record extent".into());
        }
        let first_presence = usize::try_from(layout.presence_offsets[0])
            .map_err(|_| "first matrix presence offset exceeds usize")?;
        let valid_prefix = if flagged {
            first_presence == crate::layout::paramesh_flagged_mesh_body_join_prefix::FIRST_PRESENCE
        } else {
            first_presence == crate::layout::paramesh_mesh_body_join_prefix::FIRST_PRESENCE
                || first_presence == crate::layout::paramesh_compact_v6_body_prefix::FIRST_PRESENCE
        };
        if !valid_prefix {
            return Err("first matrix presence offset does not match its prefix".into());
        }
        let mut next = first_presence;
        for offset in layout.presence_offsets {
            if usize::try_from(offset).ok() != Some(next) {
                return Err("matrix presence bytes must be contiguous with their payloads".into());
            }
            let mut view = cadmpeg_core::decode::View::over_retained(native_frame.as_ref());
            view.seek(next)
                .ok_or("matrix presence offset is outside the frame")?;
            match view.u8() {
                Some(0) => {
                    let mut cells = [0.0; 16];
                    for (index, cell) in cells.iter_mut().enumerate() {
                        *cell = cadmpeg_core::decode::View::f64_le_at(
                            native_frame.as_ref(),
                            next + 1 + index * 8,
                        )
                        .ok_or("matrix payload is truncated")?;
                    }
                    if MeshAffineTransform::new(cells)? != transform {
                        return Err("stored matrices must match the transform".into());
                    }
                    next += 1 + 16 * 8;
                }
                Some(1) => {
                    if MeshAffineTransform::identity() != transform {
                        return Err("compact matrix must use the identity reading".into());
                    }
                    next += 1;
                }
                _ => return Err("matrix presence byte is invalid".into()),
            }
        }
        let mut previous_end = None;
        for (index, offset) in layout.reference_offsets.iter().enumerate() {
            let at = usize::try_from(*offset).map_err(|_| "body reference offset exceeds usize")?;
            if let Some(previous_end) = previous_end {
                let gap = offset
                    .checked_sub(previous_end)
                    .ok_or("body references overlap")?;
                if gap != u64::from(index == 4) {
                    return Err("body reference gaps are invalid".into());
                }
            }
            let mut slot = cadmpeg_core::decode::View::over_retained(native_frame.as_ref());
            if index == 0 && slot.seek(at).and_then(|()| slot.u8()) == Some(0) {
                previous_end = Some(
                    offset
                        .checked_add(1)
                        .ok_or("body reference offset overflows")?,
                );
                continue;
            }
            previous_end = Some(
                offset
                    .checked_add(11)
                    .ok_or("body reference offset overflows")?,
            );
            let mut cursor = at;
            let target = crate::bytes::take_reference(native_frame.as_ref(), &mut cursor)
                .and_then(|value| value.local().map(|target| target.0))
                .ok_or("body reference must be local")?;
            if target == 0 || at.checked_add(11) != Some(cursor) {
                return Err("body reference must be complete".into());
            }
        }
        let name_at = usize::try_from(layout.reference_offsets[4])
            .ok()
            .and_then(|offset| offset.checked_add(11))
            .ok_or("body name offset is invalid")?;
        let (stored_name, end) =
            crate::bytes::lp_utf16_bounded(native_frame.as_ref(), name_at, 0..=native_frame.len())
                .ok_or("native mesh-body frame must contain a body name")?;
        if stored_name != body_name
            || end
                > native_frame
                    .len()
                    .checked_sub(11)
                    .ok_or("body frame is truncated")?
        {
            return Err("body_name must match the native mesh-body frame".into());
        }
        Ok(Self {
            record,
            transform,
            flagged,
            body_name: Some(body_name),
            native_frame: Some(native_frame),
            variable_layout: Some(layout),
        })
    }
    pub(crate) fn native_frame(&self) -> Option<&NativeBytes> {
        self.native_frame.as_ref()
    }
    pub(crate) fn record(&self) -> &DesignMeshRecordIdentity {
        &self.record
    }
    pub(crate) fn transform(&self) -> MeshAffineTransform {
        self.transform
    }
    fn offset(&self, field: impl Fn(MeshBodyLayout) -> usize) -> u64 {
        self.record.byte_offset() + u64_from_index(field(MeshBodyLayout::of(self.flagged)))
    }
    fn transform_offsets(&self) -> Option<[u64; 2]> {
        if let (Some(layout), Some(frame)) = (&self.variable_layout, &self.native_frame) {
            let offsets = layout.presence_offsets;
            if offsets.iter().any(|offset| {
                usize::try_from(*offset).ok().and_then(|at| frame.get(at)) != Some(&0)
            }) {
                return None;
            }
            return Some(offsets.map(|offset| self.record.byte_offset() + offset + 1));
        }
        Some([
            self.offset(|layout| layout.first_transform),
            self.offset(|layout| layout.second_transform),
        ])
    }
    fn reference_offset(&self, index: usize, field: impl Fn(MeshBodyLayout) -> usize) -> u64 {
        self.variable_layout.as_ref().map_or_else(
            || self.offset(field),
            |layout| self.record.byte_offset() + layout.reference_offsets[index],
        )
    }
    fn scope_reference_offset(&self) -> u64 {
        self.reference_offset(0, |layout| layout.feature_scope_reference)
    }
    fn wrapper_reference_offset(&self) -> u64 {
        self.reference_offset(1, |layout| layout.wrapper_reference)
    }
    fn owner_reference_offset(&self) -> u64 {
        self.reference_offset(2, |layout| layout.body_owner_reference)
    }
    fn guid_reference_offset(&self) -> u64 {
        self.reference_offset(3, |layout| layout.container_guid_reference)
    }
    fn scene_node_reference_offset(&self) -> u64 {
        self.reference_offset(4, |layout| layout.scene_node_reference)
    }
    fn collection_reference_offset(&self) -> u64 {
        self.record.byte_offset() + self.record.frame_length() - 11
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "form", rename_all = "snake_case")]
pub(crate) enum DesignMeshBodyWords {
    Plain {
        body_word: u32,
    },
    Flagged {
        flagged_word: u32,
        body_word: u32,
    },
    /// The one-based position of the body in the order in which its
    /// collection received its bodies.
    Received {
        ordinal: std::num::NonZeroU32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignMeshFaceGroup {
    pub(crate) key: u32,
    pub(crate) guid: String,
    /// Whether no triangle selects the group.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) unused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignMeshFaceGroups {
    pub(crate) declared_count: u32,
    pub(crate) entries: Vec<DesignMeshFaceGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignMeshSplitStream {
    pub(crate) name: String,
    pub(crate) descriptor: NativeBytes<Vec<u8>>,
    /// Whether the nested components store the `Z: true` descriptor flag.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) component_flag: bool,
}

/// One mesh body and its complete Design identity graph.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "DesignMeshBodyWire")]
pub(crate) struct DesignMeshBody {
    /// Owning feature scope; absent when the body record stores a zero byte
    /// in its feature-scope slot.
    pub(crate) scope_record_index: Option<u32>,
    pub(crate) scope_body_ordinal: Option<u32>,
    /// The operation scope that changed the body to its current geometry. A
    /// body that is newer than the scope took that geometry as it is.
    pub(crate) geometry_scope_record_index: Option<u32>,
    /// A scope that names the current geometry state of the body and whose
    /// effect on that state is not settled.
    pub(crate) unsettled_scope_record_index: Option<u32>,
    pub(crate) words: DesignMeshBodyWords,
    pub(crate) split_streams: Vec<DesignMeshSplitStream>,
    pub(crate) face_group_metadata: Option<DesignMeshFaceGroups>,
    /// Mesh-body record carrying placement and graph references.
    pub(crate) placement: DesignMeshPlacement,
    /// Entry-name record joining the body to one `.paramesh` archive entry.
    pub(crate) entry: DesignMeshEntryName,
    /// GUID record joining the body to the container's `fusion_uuid`.
    pub(crate) guid: DesignMeshGuid,
    /// One-to-one `ParaMesh` wrapper around the mesh-body record.
    pub(crate) wrapper_record: DesignMeshRecordIdentity,
    pub(crate) wrapper_opaque_tail: Option<NativeBytes>,
    /// Fixed Scene-state record and optional bounds.
    pub(crate) scene_state: DesignMeshSceneState,
    /// Scene node between the body and its state; absent when the body names
    /// its state directly.
    pub(crate) scene_link: Option<DesignMeshSceneLink>,
    /// Typed Design body-owner record referenced by the mesh-body record.
    /// Multiple mesh bodies can reference the same owner.
    pub(crate) owner_record: DesignMeshRecordIdentity,
    /// Container-local version-4 mesh UUID from protobuf registry field 12,
    /// when the geometry container joined this Design body.
    pub(crate) container_mesh_uuid: Option<DesignMeshUuid>,
    /// Neutral tessellation projected from the joined container, when present.
    pub(crate) tessellation_id: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct DesignMeshBodyWire {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scope_record_index"
    )]
    scope_record_index: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scope_body_ordinal"
    )]
    scope_body_ordinal: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_geometry_scope_record_index"
    )]
    geometry_scope_record_index: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unsettled_scope_record_index"
    )]
    unsettled_scope_record_index: Option<u32>,
    body_words: DesignMeshBodyWords,
    body_words_offset: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    split_streams: Vec<DesignMeshSplitStream>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_face_group_metadata"
    )]
    face_group_metadata: Option<DesignMeshFaceGroups>,
    /// Mesh-body record carrying placement and graph references.
    body_record: DesignMeshRecordIdentity,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_body_name"
    )]
    body_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_body_native_frame"
    )]
    body_native_frame: Option<NativeBytes>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_body_variable_layout"
    )]
    body_variable_layout: Option<VariableMeshBodyLayout>,
    /// Entry-name record joining the body to one `.paramesh` archive entry.
    entry_name_record: DesignMeshRecordIdentity,
    /// GUID record joining the body to the container's `fusion_uuid`.
    guid_record: DesignMeshRecordIdentity,
    /// One-to-one `ParaMesh` wrapper around `body_record`.
    wrapper_record: DesignMeshRecordIdentity,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_wrapper_opaque_tail"
    )]
    wrapper_opaque_tail: Option<NativeBytes>,
    /// Fixed Scene-state record owned by this mesh body.
    scene_state_record: DesignMeshRecordIdentity,
    /// Finite bound carried by the Scene-state footer; absent for its unset sentinel.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scene_state_bounds"
    )]
    scene_state_bounds: Option<DesignMeshSceneBoundsWire>,
    /// Scene node connecting `body_record` to its state and auxiliary cache.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scene_node_record"
    )]
    scene_node_record: Option<DesignMeshRecordIdentity>,
    /// Finite bound carried by the Scene-node footer; absent for its unset sentinel.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scene_node_bounds"
    )]
    scene_node_bounds: Option<DesignMeshSceneBoundsWire>,
    /// Optional row-major affine transform carried by the placed Scene-node form.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scene_node_transform"
    )]
    scene_node_transform: Option<MeshAffineTransform>,
    /// Byte offset of `scene_node_transform` when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scene_node_transform_offset"
    )]
    scene_node_transform_offset: Option<u64>,
    /// Separately typed Scene auxiliary cache reached through the Scene node.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scene_auxiliary_record"
    )]
    scene_auxiliary_record: Option<DesignMeshRecordIdentity>,
    /// Typed Design body-owner record referenced by `body_record`.
    /// Multiple mesh bodies can reference the same owner.
    owner_record: DesignMeshRecordIdentity,
    /// Stored `.paramesh` archive-entry basename.
    entry_name: String,
    /// Byte offset of the UTF-16LE entry-name code units.
    entry_name_offset: u64,
    /// Container identity stored by both Design and `.paramesh` payloads.
    fusion_uuid: DesignGuidText,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_guid_opaque_bytes"
    )]
    guid_opaque_bytes: Option<NativeBytes<[u8; 11]>>,
    /// Container-local version-4 mesh UUID from protobuf registry field 12,
    /// when the geometry container joined this Design body.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_container_mesh_uuid"
    )]
    container_mesh_uuid: Option<DesignMeshUuid>,
    /// Byte offset of the ASCII `fusion_uuid` payload.
    fusion_uuid_offset: u64,
    /// Equal row-major container-to-model-centimetre affine transform.
    transform: MeshAffineTransform,
    /// Byte offsets of the two equal serialized transform blocks.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform_offsets"
    )]
    transform_offsets: Option<[u64; 2]>,
    /// Byte offset of the body-to-feature-scope reference.
    scope_reference_offset: u64,
    /// Byte offset of the body-to-wrapper reference.
    wrapper_reference_offset: u64,
    /// Byte offset of the body-to-owner reference.
    owner_reference_offset: u64,
    /// Byte offset of the body-to-GUID reference.
    guid_reference_offset: u64,
    /// Byte offset of the body-to-Scene-node reference.
    scene_node_reference_offset: u64,
    /// Byte offset of the body's final collection backlink.
    collection_reference_offset: u64,
    /// Byte offset of the wrapper's reciprocal body reference.
    wrapper_body_reference_offset: u64,
    /// Byte offset of the entry-name record's GUID reference.
    entry_guid_reference_offset: u64,
    /// Byte offset of the GUID record's entry-name backlink.
    guid_entry_reference_offset: u64,
    /// Byte offset of the Scene node's state-record reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scene_state_reference_offset"
    )]
    scene_state_reference_offset: Option<u64>,
    /// Byte offset of the Scene node's auxiliary-record reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scene_auxiliary_reference_offset"
    )]
    scene_auxiliary_reference_offset: Option<u64>,
    /// Neutral tessellation projected from the joined container, when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tessellation_id"
    )]
    tessellation_id: Option<String>,
}

cadmpeg_core::named_optional_field!(deserialize_scope_body_ordinal, u32, "scope_body_ordinal");
cadmpeg_core::named_optional_field!(
    deserialize_geometry_scope_record_index,
    u32,
    "geometry_scope_record_index"
);
cadmpeg_core::named_optional_field!(
    deserialize_unsettled_scope_record_index,
    u32,
    "unsettled_scope_record_index"
);
cadmpeg_core::named_optional_field!(deserialize_scope_record_index, u32, "scope_record_index");
cadmpeg_core::named_optional_field!(
    deserialize_face_group_metadata,
    DesignMeshFaceGroups,
    "face_group_metadata"
);
cadmpeg_core::named_optional_field!(deserialize_body_name, String, "body_name");
cadmpeg_core::named_optional_field!(
    deserialize_body_native_frame,
    NativeBytes,
    "body_native_frame"
);
cadmpeg_core::named_optional_field!(
    deserialize_body_variable_layout,
    VariableMeshBodyLayout,
    "body_variable_layout"
);
cadmpeg_core::named_optional_field!(
    deserialize_wrapper_opaque_tail,
    NativeBytes,
    "wrapper_opaque_tail"
);
cadmpeg_core::named_optional_field!(
    deserialize_guid_opaque_bytes,
    NativeBytes<[u8; 11]>,
    "guid_opaque_bytes"
);
cadmpeg_core::named_optional_field!(deserialize_transform_offsets, [u64; 2], "transform_offsets");
cadmpeg_core::named_optional_field!(
    deserialize_scene_node_record,
    DesignMeshRecordIdentity,
    "scene_node_record"
);
cadmpeg_core::named_optional_field!(
    deserialize_scene_auxiliary_record,
    DesignMeshRecordIdentity,
    "scene_auxiliary_record"
);
cadmpeg_core::named_optional_field!(
    deserialize_scene_state_reference_offset,
    u64,
    "scene_state_reference_offset"
);
cadmpeg_core::named_optional_field!(
    deserialize_scene_auxiliary_reference_offset,
    u64,
    "scene_auxiliary_reference_offset"
);

impl From<DesignMeshBody> for DesignMeshBodyWire {
    fn from(value: DesignMeshBody) -> Self {
        let wrapper_body_reference_offset = value.wrapper_body_reference_offset();
        let fusion_uuid_offset = value.guid.value_offset();
        let guid_entry_reference_offset = value.guid.entry_reference_offset();
        let entry_name_offset = value.entry.name_offset();
        let entry_guid_reference_offset = value.entry.guid_reference_offset();
        let transform_offsets = value.placement.transform_offsets();
        let scope_reference_offset = value.placement.scope_reference_offset();
        let wrapper_reference_offset = value.placement.wrapper_reference_offset();
        let owner_reference_offset = value.placement.owner_reference_offset();
        let guid_reference_offset = value.placement.guid_reference_offset();
        let scene_node_reference_offset = value.placement.scene_node_reference_offset();
        let collection_reference_offset = value.placement.collection_reference_offset();
        let (scene_state_record, scene_state_bounds) = value.scene_state.into_wire();
        let mut scene_node_record = None;
        let mut scene_node_bounds = None;
        let mut scene_node_transform = None;
        let mut scene_auxiliary_record = None;
        let mut scene_state_reference_offset = None;
        let mut scene_auxiliary_reference_offset = None;
        if let Some(link) = value.scene_link {
            scene_state_reference_offset = Some(link.node.state_reference_offset());
            scene_auxiliary_reference_offset = Some(link.node.auxiliary_reference_offset());
            let (record, bounds, transform) = link.node.into_wire();
            scene_node_record = Some(record);
            scene_node_bounds = bounds;
            scene_node_transform = transform;
            scene_auxiliary_record = Some(link.auxiliary_record);
        }
        Self {
            scope_record_index: value.scope_record_index,
            scope_body_ordinal: value.scope_body_ordinal,
            geometry_scope_record_index: value.geometry_scope_record_index,
            unsettled_scope_record_index: value.unsettled_scope_record_index,
            body_words_offset: value.placement.record().byte_offset()
                + u64_from_index(crate::layout::paramesh_mesh_body_join_prefix::BODY_WORD),
            body_words: value.words,
            split_streams: value.split_streams,
            face_group_metadata: value.face_group_metadata,
            body_record: value.placement.record,
            body_name: value.placement.body_name,
            body_native_frame: value.placement.native_frame,
            body_variable_layout: value.placement.variable_layout,
            entry_name_record: value.entry.record,
            guid_record: value.guid.record,
            wrapper_record: value.wrapper_record,
            wrapper_opaque_tail: value.wrapper_opaque_tail,
            scene_state_record,
            scene_state_bounds,
            scene_node_record,
            scene_node_bounds,
            scene_node_transform: scene_node_transform.map(|located| located.value),
            scene_node_transform_offset: scene_node_transform.map(|located| located.offset),
            scene_auxiliary_record,
            owner_record: value.owner_record,
            entry_name: value.entry.name,
            entry_name_offset,
            fusion_uuid: value.guid.value,
            guid_opaque_bytes: value.guid.opaque_run.map(NativeBytes::new),
            container_mesh_uuid: value.container_mesh_uuid,
            fusion_uuid_offset,
            transform: value.placement.transform,
            transform_offsets,
            scope_reference_offset,
            wrapper_reference_offset,
            owner_reference_offset,
            guid_reference_offset,
            scene_node_reference_offset,
            collection_reference_offset,
            wrapper_body_reference_offset,
            entry_guid_reference_offset,
            guid_entry_reference_offset,
            scene_state_reference_offset,
            scene_auxiliary_reference_offset,
            tessellation_id: value.tessellation_id,
        }
    }
}

impl TryFrom<DesignMeshBodyWire> for DesignMeshBody {
    type Error = String;
    fn try_from(value: DesignMeshBodyWire) -> Result<Self, String> {
        Self::from_wire(value)
    }
}

impl DesignMeshBody {
    fn wrapper_body_reference_offset(&self) -> u64 {
        self.wrapper_record.byte_offset()
            + u64_from_index(crate::layout::paramesh_body_wrapper::BODY_REFERENCE)
    }
    fn from_wire(value: DesignMeshBodyWire) -> Result<Self, String> {
        let wrapper_record = value.wrapper_record;
        let tail_length = wrapper_record
            .frame_length()
            .checked_sub(u64_from_index(crate::layout::paramesh_body_wrapper::LEN))
            .ok_or("wrapper_record must contain its prefix")?;
        let tail_matches = match &value.wrapper_opaque_tail {
            Some(tail) => tail_length > 0 && u64::try_from(tail.len()).ok() == Some(tail_length),
            None => tail_length == 0,
        };
        if !tail_matches {
            return Err("wrapper_opaque_tail must match the wrapper record extent".into());
        }
        if wrapper_record.byte_offset()
            + u64_from_index(crate::layout::paramesh_body_wrapper::BODY_REFERENCE)
            != value.wrapper_body_reference_offset
        {
            return Err("wrapper_body_reference_offset must match wrapper_record layout".into());
        }
        let scene_state =
            DesignMeshSceneState::from_wire(value.scene_state_record, value.scene_state_bounds)?;
        let scene_node_transform = Located::from_wire(
            value.scene_node_transform,
            value.scene_node_transform_offset,
            "scene_node_transform",
        )?;
        let scene_link = match (value.scene_node_record, value.scene_auxiliary_record) {
            (Some(record), Some(auxiliary_record)) => {
                let node = DesignMeshSceneNode::from_wire(
                    record,
                    value.scene_node_bounds,
                    scene_node_transform,
                )?;
                if Some(node.state_reference_offset()) != value.scene_state_reference_offset
                    || Some(node.auxiliary_reference_offset())
                        != value.scene_auxiliary_reference_offset
                {
                    return Err("scene_state_reference_offset/scene_auxiliary_reference_offset must match scene_node_record layout".into());
                }
                Some(DesignMeshSceneLink {
                    node,
                    auxiliary_record,
                })
            }
            (None, None)
                if value.scene_node_bounds.is_none()
                    && scene_node_transform.is_none()
                    && value.scene_state_reference_offset.is_none()
                    && value.scene_auxiliary_reference_offset.is_none() =>
            {
                None
            }
            _ => {
                return Err(
                    "the Scene-node fields of a mesh body are all present or all absent".into(),
                )
            }
        };
        let guid = DesignMeshGuid::new(
            value.guid_record,
            value.fusion_uuid,
            value.guid_opaque_bytes.map(NativeBytes::into_inner),
        )?;
        if value.fusion_uuid_offset != guid.value_offset()
            || value.guid_entry_reference_offset != guid.entry_reference_offset()
        {
            return Err(
                "fusion_uuid_offset/guid_entry_reference_offset must match guid_record layout"
                    .into(),
            );
        }
        let entry = DesignMeshEntryName::new(value.entry_name_record, value.entry_name)?;
        if entry.name_offset() != value.entry_name_offset
            || entry.guid_reference_offset() != value.entry_guid_reference_offset
        {
            return Err(
                "entry_name_offset/entry_guid_reference_offset must match entry_name_record layout"
                    .into(),
            );
        }
        let flagged = value.body_variable_layout.as_ref().map_or_else(
            || {
                value.transform_offsets.is_some_and(|offsets| {
                    offsets[0]
                        == value.body_record.byte_offset()
                            + u64_from_index(MeshBodyLayout::of(true).first_transform)
                })
            },
            |layout| {
                layout.presence_offsets[0]
                    == u64_from_index(
                        crate::layout::paramesh_flagged_mesh_body_join_prefix::FIRST_PRESENCE,
                    )
            },
        );
        let flag_byte_set = match &value.body_native_frame {
            Some(frame) => {
                frame.get(crate::layout::paramesh_flagged_mesh_body_join_prefix::FLAG)
                    == Some(&crate::layout::paramesh_flagged_mesh_body_join_prefix::FLAG_VALUE)
            }
            None => flagged,
        };
        if value.body_words_offset
            != value.body_record.byte_offset()
                + u64_from_index(crate::layout::paramesh_mesh_body_join_prefix::BODY_WORD)
            || !matches!(
                (&value.body_words, flag_byte_set),
                (
                    DesignMeshBodyWords::Plain { .. } | DesignMeshBodyWords::Received { .. },
                    false
                ) | (DesignMeshBodyWords::Flagged { .. }, true)
            )
        {
            return Err("body_words must match the body layout".into());
        }
        let placement = match (
            value.body_name,
            value.body_native_frame,
            value.body_variable_layout,
        ) {
            (Some(name), Some(frame), Some(layout)) => DesignMeshPlacement::new_variable(
                value.body_record,
                value.transform,
                flagged,
                name,
                frame,
                layout,
            )?,
            (Some(name), Some(frame), None) => {
                DesignMeshPlacement::new(value.body_record, value.transform, flagged)?
                    .with_native_frame(name, frame)?
            }
            (None, None, None) => {
                DesignMeshPlacement::new(value.body_record, value.transform, flagged)?
            }
            _ => {
                return Err("body name, native frame, and variable layout are inconsistent".into())
            }
        };
        if placement.transform_offsets() != value.transform_offsets {
            return Err("transform_offsets must match body_record layout".into());
        }
        if placement.scope_reference_offset() != value.scope_reference_offset {
            return Err("scope_reference_offset must match body_record layout".into());
        }
        if placement.wrapper_reference_offset() != value.wrapper_reference_offset {
            return Err("wrapper_reference_offset must match body_record layout".into());
        }
        if placement.owner_reference_offset() != value.owner_reference_offset {
            return Err("owner_reference_offset must match body_record layout".into());
        }
        if placement.guid_reference_offset() != value.guid_reference_offset {
            return Err("guid_reference_offset must match body_record layout".into());
        }
        if placement.scene_node_reference_offset() != value.scene_node_reference_offset {
            return Err("scene_node_reference_offset must match body_record layout".into());
        }
        if placement.collection_reference_offset() != value.collection_reference_offset {
            return Err("collection_reference_offset must match body_record layout".into());
        }
        Ok(Self {
            scope_record_index: value.scope_record_index,
            scope_body_ordinal: value.scope_body_ordinal,
            geometry_scope_record_index: value.geometry_scope_record_index,
            unsettled_scope_record_index: value.unsettled_scope_record_index,
            words: value.body_words,
            split_streams: value.split_streams,
            face_group_metadata: value.face_group_metadata,
            placement,
            entry,
            guid,
            wrapper_record,
            wrapper_opaque_tail: value.wrapper_opaque_tail,
            scene_state,
            scene_link,
            owner_record: value.owner_record,
            container_mesh_uuid: value.container_mesh_uuid,
            tessellation_id: value.tessellation_id,
        })
    }
}

/// A finite, nonsingular row-major affine map. The IR transform holds the
/// three affine rows; the stored bottom row keeps the source spelling of the
/// constant row, including the sign of each zero.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[[f64; 4]; 4]", into = "[[f64; 4]; 4]")]
pub(crate) struct MeshAffineTransform {
    affine: Transform,
    bottom: [f64; 4],
}

impl MeshAffineTransform {
    pub(crate) fn identity() -> Self {
        Self {
            affine: Transform::identity(),
            bottom: [0.0, 0.0, 0.0, 1.0],
        }
    }

    /// Check finite coefficients, an affine last row, and an invertible linear part.
    pub(crate) fn new(cells: [f64; 16]) -> Result<Self, String> {
        let rows: [[f64; 4]; 4] = std::array::from_fn(|row| {
            [
                cells[4 * row],
                cells[4 * row + 1],
                cells[4 * row + 2],
                cells[4 * row + 3],
            ]
        });
        let affine = Transform::from_matrix(rows).ok_or("transform must be finite and affine")?;
        if affine.orientation().is_none() {
            return Err("transform must be invertible".into());
        }
        Ok(Self {
            affine,
            bottom: rows[3],
        })
    }

    /// The affine map. Admission checked every coefficient, so no second
    /// admission is needed.
    pub(crate) fn transform(self) -> Transform {
        self.affine
    }

    /// Four row-major rows.
    fn rows(self) -> [[f64; 4]; 4] {
        let [first, second, third] = self.affine.affine_rows();
        [first, second, third, self.bottom]
    }
}

impl TryFrom<[[f64; 4]; 4]> for MeshAffineTransform {
    type Error = String;
    fn try_from(rows: [[f64; 4]; 4]) -> Result<Self, Self::Error> {
        Self::new(std::array::from_fn(|i| rows[i / 4][i % 4]))
    }
}

impl From<MeshAffineTransform> for [[f64; 4]; 4] {
    fn from(value: MeshAffineTransform) -> Self {
        value.rows()
    }
}

pub(crate) const MESH_COLLECTION_ENTRY_NAME: &str = "netfabb.mesh_body";

/// Collection-owner record with a fixed-prefix or terminal backlink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignMeshCollectionOwner {
    record: DesignMeshRecordIdentity,
    backlink: DesignMeshCollectionBacklink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DesignMeshCollectionBacklink {
    Fixed241,
    Fixed262,
    Terminal,
    AfterName { count: u32 },
    NamedEntry { relative: u64, frame: NativeBytes },
}

impl DesignMeshCollectionOwner {
    pub(crate) fn new(
        record: DesignMeshRecordIdentity,
        backlink_offset: u64,
        name_count: Option<u32>,
    ) -> Result<Self, String> {
        let relative = backlink_offset
            .checked_sub(record.byte_offset())
            .ok_or("collection_owner_backlink_offset precedes its record")?;
        let backlink = if let Some(count) = name_count {
            if relative != Self::after_name_backlink(count) || record.frame_length() < relative + 11
            {
                return Err("collection_owner_backlink_offset must follow the collection_owner_name_count name".into());
            }
            DesignMeshCollectionBacklink::AfterName { count }
        } else if relative
            == u64_from_index(crate::layout::paramesh_collection_owner_v17::COLLECTION_BACKLINK)
            && record.frame_length()
                >= u64_from_index(crate::layout::paramesh_collection_owner_v17::LEN)
        {
            DesignMeshCollectionBacklink::Fixed241
        } else if relative
            == u64_from_index(
                crate::layout::paramesh_collection_owner_backlink_prefix::COLLECTION_BACKLINK,
            )
            && record.frame_length()
                >= u64_from_index(crate::layout::paramesh_collection_owner_backlink_prefix::LEN)
        {
            DesignMeshCollectionBacklink::Fixed262
        } else if relative == record.frame_length() - 11 {
            DesignMeshCollectionBacklink::Terminal
        } else {
            return Err("collection_owner_backlink_offset must identify a complete fixed-prefix or terminal reference".into());
        };
        Ok(Self { record, backlink })
    }
    pub(crate) fn new_named(
        record: DesignMeshRecordIdentity,
        backlink_offset: u64,
        frame: NativeBytes,
    ) -> Result<Self, String> {
        let relative = backlink_offset
            .checked_sub(record.byte_offset())
            .ok_or("collection owner reference precedes its frame")?;
        let reference =
            usize::try_from(relative).map_err(|_| "owner reference offset exceeds usize")?;
        if u64::try_from(frame.len()).ok() != Some(record.frame_length()) {
            return Err("collection owner frame length must match its record".into());
        }
        let name_bytes = MESH_COLLECTION_ENTRY_NAME.encode_utf16().count() * 2 + 4;
        let name_at = reference
            .checked_sub(name_bytes)
            .ok_or("collection entry name is truncated")?;
        let (name, end) = crate::bytes::lp_utf16_bounded(frame.as_ref(), name_at, 17..=17)
            .ok_or("collection entry name is invalid")?;
        if name != MESH_COLLECTION_ENTRY_NAME || end != reference {
            return Err("collection owner reference must follow the collection entry name".into());
        }
        let mut cursor = reference;
        let target = crate::bytes::take_reference(frame.as_ref(), &mut cursor)
            .and_then(|value| value.local().map(|target| target.0))
            .ok_or("collection owner reference must be local")?;
        if target == 0 || cursor != reference + 11 {
            return Err("collection owner reference must be a complete local reference".into());
        }
        Ok(Self {
            record,
            backlink: DesignMeshCollectionBacklink::NamedEntry { relative, frame },
        })
    }
    pub(crate) fn native_frame(&self) -> Option<&NativeBytes> {
        match &self.backlink {
            DesignMeshCollectionBacklink::NamedEntry { frame, .. } => Some(frame),
            _ => None,
        }
    }
    pub(crate) fn record(&self) -> &DesignMeshRecordIdentity {
        &self.record
    }
    pub(crate) fn backlink_offset(&self) -> u64 {
        let relative = match &self.backlink {
            DesignMeshCollectionBacklink::Fixed241 => {
                u64_from_index(crate::layout::paramesh_collection_owner_v17::COLLECTION_BACKLINK)
            }
            DesignMeshCollectionBacklink::Fixed262 => u64_from_index(
                crate::layout::paramesh_collection_owner_backlink_prefix::COLLECTION_BACKLINK,
            ),
            DesignMeshCollectionBacklink::Terminal => self.record.frame_length() - 11,
            DesignMeshCollectionBacklink::AfterName { count } => Self::after_name_backlink(*count),
            DesignMeshCollectionBacklink::NamedEntry { relative, .. } => *relative,
        };
        self.record.byte_offset() + relative
    }
    pub(crate) fn name_count(&self) -> Option<u32> {
        match &self.backlink {
            DesignMeshCollectionBacklink::AfterName { count } => Some(*count),
            _ => None,
        }
    }
    fn after_name_backlink(count: u32) -> u64 {
        u64_from_index(
            crate::layout::paramesh_collection_owner_backlink_prefix::COLLECTION_BACKLINK
                + crate::layout::paramesh_collection_owner_v21::LEN
                - crate::layout::paramesh_collection_owner_v21::NAME_COUNT,
        ) + 2 * u64::from(count)
    }
}

/// Feature-scope record with its same-index closing base and owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignMeshScope {
    record: DesignMeshRecordIdentity,
    base_class_tag: DesignClassTag,
    owner_record_index: std::num::NonZeroU32,
    flagged_word: Option<u32>,
    /// The mesh-body records that the scope lists and that are no joined body
    /// of the collection, in list order.
    pub(crate) absent_body_records: Vec<u32>,
}

impl DesignMeshScope {
    pub(crate) fn new(
        record: DesignMeshRecordIdentity,
        base_record: DesignMeshRecordIdentity,
        owner_record_index: u32,
        flagged_word: Option<u32>,
    ) -> Result<Self, String> {
        let base_length = u64_from_index(crate::layout::paramesh_feature_scope_base::LEN);
        let prefix_len = if flagged_word.is_some() {
            crate::layout::paramesh_flagged_feature_scope_prefix::LEN
        } else {
            crate::layout::paramesh_feature_scope_prefix::LEN
        };
        if record.frame_length() < u64_from_index(prefix_len) + base_length {
            return Err(
                "scope_record.frame_length() must contain the prefix and closing base".into(),
            );
        }
        if base_record.record_index() != record.record_index()
            || base_record.frame_length() != base_length
            || base_record.byte_offset()
                != record.byte_offset() + record.frame_length() - base_length
        {
            return Err(
                "scope_base_record must be the same-index closing base of scope_record".into(),
            );
        }
        let owner_record_index = std::num::NonZeroU32::new(owner_record_index)
            .ok_or("scope_owner_record_index must be nonzero")?;
        Ok(Self {
            record,
            base_class_tag: base_record.class_tag,
            owner_record_index,
            flagged_word,
            absent_body_records: Vec::new(),
        })
    }
    pub(crate) fn flagged_word(&self) -> Option<u32> {
        self.flagged_word
    }
    pub(crate) fn body_count_offset(&self) -> u64 {
        self.record.byte_offset()
            + u64_from_index(if self.flagged_word.is_some() {
                crate::layout::paramesh_flagged_feature_scope_prefix::BODY_COUNT
            } else {
                crate::layout::paramesh_feature_scope_prefix::BODY_COUNT
            })
    }
    fn prefix_len(&self) -> u64 {
        u64_from_index(if self.flagged_word.is_some() {
            crate::layout::paramesh_flagged_feature_scope_prefix::LEN
        } else {
            crate::layout::paramesh_feature_scope_prefix::LEN
        })
    }
    pub(crate) fn record(&self) -> &DesignMeshRecordIdentity {
        &self.record
    }
    pub(crate) fn base_record(&self) -> DesignMeshRecordIdentity {
        let frame_length = u64_from_index(crate::layout::paramesh_feature_scope_base::LEN);
        DesignMeshRecordIdentity {
            class_tag: self.base_class_tag.clone(),
            record_index: self.record.record_index,
            byte_offset: self.record.byte_offset() + self.record.frame_length() - frame_length,
            frame_length,
        }
    }
    fn owner_record_index(&self) -> u32 {
        self.owner_record_index.get()
    }
    fn owner_reference_offset(&self) -> u64 {
        self.record.byte_offset() + self.record.frame_length()
            - u64_from_index(crate::layout::paramesh_feature_scope_base::LEN)
            + u64_from_index(crate::layout::paramesh_feature_scope_base::SCOPE_OWNER_REFERENCE)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignMeshFlaggedEntry {
    pub(crate) body_record_index: u32,
    pub(crate) reference_offset: u64,
    pub(crate) value: u32,
    pub(crate) value_offset: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignMeshFlaggedCollection {
    pub(crate) word: u32,
    pub(crate) word_offset: u64,
    pub(crate) entries: Vec<DesignMeshFlaggedEntry>,
}

/// Mesh collection with its same-index nested base and complete body-reference run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignMeshCollection {
    record: DesignMeshRecordIdentity,
    base_class_tag: DesignClassTag,
    body_count: u32,
    /// Bodies the collection has received, when more than it lists.
    received_count: Option<u32>,
    flagged: bool,
    pub(crate) flagged_data: Option<DesignMeshFlaggedCollection>,
}

impl DesignMeshCollection {
    pub(crate) fn new(
        record: DesignMeshRecordIdentity,
        base_record: DesignMeshRecordIdentity,
        body_count: u32,
        flagged_data: Option<DesignMeshFlaggedCollection>,
    ) -> Result<Self, String> {
        let plain_prefix = u64_from_index(crate::layout::paramesh_mesh_collection_prefix::LEN);
        let flagged_prefix =
            u64_from_index(crate::layout::paramesh_flagged_mesh_collection_prefix::LEN);
        let prefix = base_record
            .byte_offset()
            .checked_sub(record.byte_offset())
            .ok_or("collection base precedes collection")?;
        let flagged = prefix == flagged_prefix;
        if prefix != plain_prefix && !flagged {
            return Err("collection base offset must match its layout".into());
        }
        if flagged != flagged_data.is_some() {
            return Err("flagged collection data must match the collection layout".into());
        }
        if let Some(data) = &flagged_data {
            let word_offset = record.byte_offset()
                + u64_from_index(
                    crate::layout::paramesh_flagged_mesh_collection_prefix::FLAGGED_WORD,
                );
            let entry_start = record.byte_offset()
                + prefix
                + u64_from_index(crate::layout::paramesh_mesh_collection_base_prefix::LEN)
                + u64::from(body_count) * 11
                + 4;
            if data.word_offset != word_offset
                || (!data.entries.is_empty()
                    && data.entries.len()
                        != usize::try_from(body_count).map_err(|_| "body count exceeds usize")?)
                || data.entries.iter().enumerate().any(|(ordinal, entry)| {
                    entry.reference_offset != entry_start + u64_from_index(ordinal) * 15
                        || entry.value_offset != entry.reference_offset + 11
                        || entry.value != 1
                })
            {
                return Err("flagged collection fields must match the collection layout".into());
            }
        }
        let fixed_length =
            prefix + u64_from_index(crate::layout::paramesh_mesh_collection_base_prefix::LEN) + 11;
        let body_bytes = u64::from(body_count) * 11;
        let length = fixed_length + body_bytes;
        let valid_length = if flagged && body_count != 0 {
            if flagged_data
                .as_ref()
                .is_some_and(|data| data.entries.is_empty())
            {
                record.frame_length() == length || record.frame_length() == length + 4
            } else {
                record.frame_length() == length + 4 + u64::from(body_count) * 15
            }
        } else {
            record.frame_length() == length
                || (body_count != 0 && record.frame_length() == length + 4)
        };
        if !valid_length {
            return Err("bodies count must match collection record length and entries".into());
        }
        if base_record.record_index() != record.record_index()
            || base_record.frame_length() != record.frame_length() - prefix
        {
            return Err(
                "collection_base_record must be the same-index nested base of collection_record"
                    .into(),
            );
        }
        Ok(Self {
            record,
            base_class_tag: base_record.class_tag,
            body_count,
            received_count: None,
            flagged,
            flagged_data,
        })
    }
    /// Record the collection-prefix count of the bodies the collection has
    /// received. A count equal to the listed bodies records nothing.
    pub(crate) fn with_received_count(mut self, count: u32) -> Result<Self, String> {
        if self.flagged || count < self.body_count {
            return Err(
                "a received count is at least the listed bodies of a plain collection".into(),
            );
        }
        self.received_count = (count > self.body_count).then_some(count);
        Ok(self)
    }
    pub(crate) fn received_count(&self) -> Option<u32> {
        self.received_count
    }
    fn prefix_len(&self) -> u64 {
        if self.flagged {
            u64_from_index(crate::layout::paramesh_flagged_mesh_collection_prefix::LEN)
        } else {
            u64_from_index(crate::layout::paramesh_mesh_collection_prefix::LEN)
        }
    }
    pub(crate) fn record(&self) -> &DesignMeshRecordIdentity {
        &self.record
    }
    #[cfg(test)]
    fn base_record(&self) -> DesignMeshRecordIdentity {
        let prefix = self.prefix_len();
        DesignMeshRecordIdentity {
            class_tag: self.base_class_tag.clone(),
            record_index: self.record.record_index,
            byte_offset: self.record.byte_offset() + prefix,
            frame_length: self.record.frame_length() - prefix,
        }
    }
    fn body_count(&self) -> u64 {
        u64::from(self.body_count)
    }
    fn texture_table_reference_offset(&self) -> u64 {
        self.record.byte_offset() + self.prefix_len() - 11
    }
    fn owner_reference_offset(&self) -> u64 {
        self.record.byte_offset() + self.record.frame_length() - 11
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignMeshSourceRecord {
    pub(crate) record: DesignMeshRecordIdentity,
    pub(crate) type_guid: DesignGuidText,
    pub(crate) bytes: NativeBytes<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignMeshOperationInput {
    pub(crate) scope_reference_offset: u64,
    pub(crate) guid: DesignMeshSourceRecord,
    pub(crate) entry: DesignMeshSourceRecord,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignMeshOperationBody {
    pub(crate) scope: DesignMeshSourceRecord,
    pub(crate) group: DesignMeshSourceRecord,
    pub(crate) member: DesignMeshSourceRecord,
    pub(crate) scope_group_reference_offset: u64,
    pub(crate) group_member_reference_offset: u64,
    pub(crate) member_body_reference_offset: u64,
    pub(crate) inputs: Vec<DesignMeshOperationInput>,
    pub(crate) body: DesignMeshBody,
}

/// A body that a mesh collection lists and whose records do not join.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignMeshUnjoinedBody {
    /// Position in the body list of the collection.
    pub(crate) collection_ordinal: u32,
    /// Record index of the mesh body.
    pub(crate) record_index: u32,
}

/// One complete `Base Mesh Feature` Design graph.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "DesignMeshFeatureWire")]
pub(crate) struct DesignMeshFeature {
    #[cfg(test)]
    clone_probe: MeshFeatureCloneProbe,
    /// Globally unique deterministic identity keyed by the feature-scope record.
    pub(crate) id: String,
    scopes: Vec<DesignMeshScope>,
    /// Mesh collection and its nested base.
    collection: DesignMeshCollection,
    /// Typed `ParaMesh` texture-table record owned by the collection.
    pub(crate) texture_table: DesignMeshTextureTable,
    /// Typed Design owner of the mesh-body collection.
    pub(crate) collection_owner: DesignMeshCollectionOwner,
    /// Joined mesh bodies in the source collection order.
    bodies: Vec<DesignMeshBody>,
    /// Bodies that the collection lists and whose records do not join.
    unjoined_bodies: Vec<DesignMeshUnjoinedBody>,
    pub(crate) operation_bodies: Vec<DesignMeshOperationBody>,
}

#[cfg(test)]
thread_local! {
    static MESH_FEATURE_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
struct MeshFeatureCloneProbe;

#[cfg(test)]
impl Clone for MeshFeatureCloneProbe {
    fn clone(&self) -> Self {
        MESH_FEATURE_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self
    }
}

impl DesignMeshFeature {
    pub(crate) fn new(
        id: String,
        scopes: Vec<DesignMeshScope>,
        collection: DesignMeshCollection,
        texture_table: DesignMeshTextureTable,
        collection_owner: DesignMeshCollectionOwner,
        bodies: Vec<DesignMeshBody>,
        unjoined_bodies: Vec<DesignMeshUnjoinedBody>,
    ) -> Result<Self, String> {
        let body_count = u32::try_from(bodies.len() + unjoined_bodies.len())
            .map_err(|_| "bodies count must fit u32")?;
        if collection.body_count() != u64::from(body_count) {
            return Err("bodies count must match collection_record.frame_length".into());
        }
        if unjoined_bodies
            .windows(2)
            .any(|pair| pair[0].collection_ordinal >= pair[1].collection_ordinal)
            || unjoined_bodies
                .last()
                .is_some_and(|body| body.collection_ordinal >= body_count)
        {
            return Err("unjoined bodies must follow the collection order".into());
        }
        if bodies
            .iter()
            .any(|body| body.scope_record_index.is_none() && body.scope_body_ordinal.is_some())
        {
            return Err("a body without a scope carries no scope ordinal".into());
        }
        let joined = bodies
            .iter()
            .map(|body| body.placement.record().record_index())
            .collect::<std::collections::HashSet<_>>();
        let mut scope_ids = std::collections::HashSet::new();
        for owner in &scopes {
            if owner
                .absent_body_records
                .iter()
                .any(|index| joined.contains(index))
            {
                return Err("an absent scope body must be no joined body".into());
            }
            let index = owner.record().record_index();
            if !scope_ids.insert(index) {
                return Err("scope records must be unique".into());
            }
            let mut ordinals = bodies
                .iter()
                .filter(|body| body.scope_record_index == Some(index))
                .map(|body| {
                    body.scope_body_ordinal
                        .ok_or("collection body must carry a scope ordinal")
                })
                .collect::<Result<Vec<_>, _>>()?;
            ordinals.sort_unstable();
            if ordinals.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err("scope body ordinals must be unique".into());
            }
            let body_bytes = ordinals
                .last()
                .map_or(0, |last| (u64::from(*last) + 1) * 11);
            let scope_prefix = owner.prefix_len();
            let scope_base_length = u64_from_index(crate::layout::paramesh_feature_scope_base::LEN);
            if body_bytes > owner.record().frame_length() - scope_prefix - scope_base_length {
                return Err("bodies reference run must end before scope_base_record".into());
            }
        }
        if let Some(data) = &collection.flagged_data {
            let mut ids = bodies
                .iter()
                .map(|body| body.placement.record().record_index())
                .chain(unjoined_bodies.iter().map(|body| body.record_index))
                .collect::<std::collections::HashSet<_>>();
            if !data.entries.is_empty()
                && data
                    .entries
                    .iter()
                    .any(|entry| !ids.remove(&entry.body_record_index))
            {
                return Err("flagged entries must reference distinct collection bodies".into());
            }
        }
        if bodies.iter().any(|body| {
            body.scope_body_ordinal.is_some()
                && body
                    .scope_record_index
                    .is_some_and(|index| !scope_ids.contains(&index))
        }) {
            return Err("a body with a scope ordinal must name a collection scope".into());
        }
        Ok(Self {
            #[cfg(test)]
            clone_probe: MeshFeatureCloneProbe,
            id,
            scopes,
            collection,
            texture_table,
            collection_owner,
            bodies,
            unjoined_bodies,
            operation_bodies: Vec::new(),
        })
    }
    pub(crate) fn scopes(&self) -> impl Iterator<Item = &DesignMeshScope> {
        self.scopes.iter()
    }
    pub(crate) fn collection(&self) -> &DesignMeshCollection {
        &self.collection
    }
    pub(crate) fn bodies(&self) -> &[DesignMeshBody] {
        &self.bodies
    }
    pub(crate) fn unjoined_bodies(&self) -> &[DesignMeshUnjoinedBody] {
        &self.unjoined_bodies
    }
    pub(crate) fn all_bodies(&self) -> impl Iterator<Item = &DesignMeshBody> {
        self.bodies.iter().chain(
            self.operation_bodies
                .iter()
                .map(|operation| &operation.body),
        )
    }
    pub(crate) fn body_at(&self, ordinal: usize) -> Option<&DesignMeshBody> {
        self.bodies.get(ordinal).or_else(|| {
            self.operation_bodies
                .get(ordinal.checked_sub(self.bodies.len())?)
                .map(|operation| &operation.body)
        })
    }
    pub(crate) fn body_at_mut(&mut self, ordinal: usize) -> Option<&mut DesignMeshBody> {
        if ordinal < self.bodies.len() {
            self.bodies.get_mut(ordinal)
        } else {
            self.operation_bodies
                .get_mut(ordinal - self.bodies.len())
                .map(|operation| &mut operation.body)
        }
    }
    fn body_count_offsets(&self) -> [u64; 2] {
        [
            self.collection.record().byte_offset()
                + u64_from_index(crate::layout::paramesh_mesh_collection_prefix::BODY_COUNT),
            self.collection.record().byte_offset()
                + self.collection.prefix_len()
                + u64_from_index(crate::layout::paramesh_mesh_collection_base_prefix::BODY_COUNT),
        ]
    }
    fn scope_body_reference_offsets(&self) -> impl Iterator<Item = u64> + '_ {
        self.bodies.iter().filter_map(|body| {
            let owner = self
                .scopes()
                .find(|scope| Some(scope.record().record_index()) == body.scope_record_index)?;
            Some(
                owner.record().byte_offset()
                    + owner.prefix_len()
                    + 11 * u64::from(body.scope_body_ordinal?),
            )
        })
    }
    fn collection_body_reference_offsets(&self) -> impl Iterator<Item = u64> + '_ {
        let start = self.collection.record().byte_offset()
            + self.collection.prefix_len()
            + u64_from_index(crate::layout::paramesh_mesh_collection_base_prefix::LEN);
        (0..self.collection.body_count()).map(move |ordinal| start + 11 * ordinal)
    }
}

#[derive(Serialize, Deserialize)]
struct MeshScopeWire {
    #[serde(rename = "scope_record")]
    record: DesignMeshRecordIdentity,
    #[serde(rename = "scope_base_record")]
    base_record: DesignMeshRecordIdentity,
    #[serde(rename = "scope_owner_record_index")]
    owner_record_index: u32,
    #[serde(rename = "scope_owner_reference_offset")]
    owner_reference_offset: u64,
    #[serde(rename = "scope_body_count_offset")]
    body_count_offset: u64,
    #[serde(
        rename = "scope_flagged_word",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scope_flagged_word"
    )]
    flagged_word: Option<u32>,
    #[serde(
        rename = "scope_absent_body_records",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    absent_body_records: Vec<u32>,
}

cadmpeg_core::named_optional_field!(deserialize_scope_flagged_word, u32, "scope_flagged_word");

impl TryFrom<MeshScopeWire> for DesignMeshScope {
    type Error = String;
    fn try_from(wire: MeshScopeWire) -> Result<Self, String> {
        let mut scope = Self::new(
            wire.record,
            wire.base_record,
            wire.owner_record_index,
            wire.flagged_word,
        )?;
        if scope.body_count_offset() != wire.body_count_offset {
            return Err("body_count_offset must locate the scope body count".into());
        }
        if scope.owner_reference_offset() != wire.owner_reference_offset {
            return Err(
                "owner_reference_offset must locate the closing base owner reference".into(),
            );
        }
        scope.absent_body_records = wire.absent_body_records;
        Ok(scope)
    }
}

impl From<DesignMeshScope> for MeshScopeWire {
    fn from(scope: DesignMeshScope) -> Self {
        Self {
            record: scope.record().clone(),
            base_record: scope.base_record(),
            owner_record_index: scope.owner_record_index(),
            owner_reference_offset: scope.owner_reference_offset(),
            body_count_offset: scope.body_count_offset(),
            flagged_word: scope.flagged_word(),
            absent_body_records: scope.absent_body_records,
        }
    }
}

/// One complete `Base Mesh Feature` Design graph.
#[derive(Serialize, Deserialize)]
struct DesignMeshFeatureWire {
    /// Globally unique deterministic identity keyed by the feature-scope record.
    id: String,
    scopes: Vec<MeshScopeWire>,
    /// Typed `ParaMesh` body-collection record.
    collection_record: DesignMeshRecordIdentity,
    /// Paired same-index base record inside the collection.
    collection_base_record: DesignMeshRecordIdentity,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_collection_flagged_data"
    )]
    collection_flagged_data: Option<DesignMeshFlaggedCollection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_collection_received_count"
    )]
    collection_received_count: Option<u32>,
    /// Typed `ParaMesh` texture-table record owned by the collection.
    texture_table_record: DesignMeshRecordIdentity,
    body_count_offsets: [u64; 2],
    /// Ordered mesh-body record identities owned by the feature.
    body_record_indices: Vec<u32>,
    /// Scope body-reference offsets of the bodies with a scope ordinal, in body
    /// order.
    scope_body_reference_offsets: Vec<u64>,
    /// Offsets of every body reference of the collection.
    collection_body_reference_offsets: Vec<u64>,
    /// Byte offset of the collection's texture-table reference.
    texture_table_reference_offset: u64,
    /// Typed Design owner of the mesh-body collection.
    collection_owner_record: DesignMeshRecordIdentity,
    /// Byte offset of the collection's owner reference.
    collection_owner_reference_offset: u64,
    /// Byte offset of the owner's reciprocal collection reference.
    collection_owner_backlink_offset: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_collection_owner_name_count"
    )]
    collection_owner_name_count: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_collection_owner_native_frame"
    )]
    collection_owner_native_frame: Option<NativeBytes>,
    /// Byte offset of the texture flags-map count.
    texture_flags_count_offset: u64,
    /// Byte offset of the texture filename-map count.
    texture_filename_count_offset: u64,
    /// Mesh bodies in the source collection order.
    bodies: Vec<DesignMeshBodyWire>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unjoined_bodies: Vec<DesignMeshUnjoinedBody>,
    /// Texture resources in flags-map order.
    textures: Vec<DesignMeshTextureResourceWire>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    operation_bodies: Vec<DesignMeshOperationBody>,
}

cadmpeg_core::named_optional_field!(
    deserialize_collection_received_count,
    u32,
    "collection_received_count"
);
cadmpeg_core::named_optional_field!(
    deserialize_collection_flagged_data,
    DesignMeshFlaggedCollection,
    "collection_flagged_data"
);
cadmpeg_core::named_optional_field!(
    deserialize_collection_owner_name_count,
    u32,
    "collection_owner_name_count"
);
cadmpeg_core::named_optional_field!(
    deserialize_collection_owner_native_frame,
    NativeBytes,
    "collection_owner_native_frame"
);

impl TryFrom<DesignMeshFeatureWire> for DesignMeshFeature {
    type Error = String;
    fn try_from(wire: DesignMeshFeatureWire) -> Result<Self, Self::Error> {
        if wire.scope_body_reference_offsets.len()
            != wire
                .bodies
                .iter()
                .filter(|body| body.scope_body_ordinal.is_some())
                .count()
        {
            return Err("scope_body_reference_offsets must match the scoped bodies".into());
        }
        if wire.collection_body_reference_offsets.len()
            != wire.bodies.len() + wire.unjoined_bodies.len()
        {
            return Err("collection_body_reference_offsets must match bodies".into());
        }
        if !wire.body_record_indices.iter().copied().eq(wire
            .bodies
            .iter()
            .map(|body| body.body_record.record_index()))
        {
            return Err(
                "body_record_indices must repeat bodies.body_record.record_index in order".into(),
            );
        }
        let mut bodies = {
            let mut storage = Vec::new();
            storage
                .try_reserve_exact(wire.bodies.len())
                .map(|()| storage)
        }
        .map_err(|error| error.to_string())?;
        for body in wire.bodies {
            bodies.push(DesignMeshBody::from_wire(body)?);
        }
        let collection = DesignMeshCollection::new(
            wire.collection_record,
            wire.collection_base_record,
            u32::try_from(bodies.len() + wire.unjoined_bodies.len())
                .map_err(|_| "bodies count must fit u32")?,
            wire.collection_flagged_data,
        )?;
        let collection = match wire.collection_received_count {
            Some(count) => collection.with_received_count(count)?,
            None => collection,
        };
        if collection.texture_table_reference_offset() != wire.texture_table_reference_offset {
            return Err(
                "texture_table_reference_offset must locate the collection texture-table reference"
                    .into(),
            );
        }
        if collection.owner_reference_offset() != wire.collection_owner_reference_offset {
            return Err("collection_owner_reference_offset must locate the terminal collection owner reference".into());
        }
        let mut feature = Self::new(
            wire.id,
            wire.scopes
                .into_iter()
                .map(DesignMeshScope::try_from)
                .collect::<Result<Vec<_>, _>>()?,
            collection,
            DesignMeshTextureTable::from_wire(
                wire.texture_table_record,
                wire.texture_flags_count_offset,
                wire.texture_filename_count_offset,
                wire.textures,
            )?,
            match wire.collection_owner_native_frame {
                Some(frame) if wire.collection_owner_name_count.is_none() => {
                    DesignMeshCollectionOwner::new_named(
                        wire.collection_owner_record,
                        wire.collection_owner_backlink_offset,
                        frame,
                    )?
                }
                None => DesignMeshCollectionOwner::new(
                    wire.collection_owner_record,
                    wire.collection_owner_backlink_offset,
                    wire.collection_owner_name_count,
                )?,
                Some(_) => return Err("collection owner frame and name count conflict".into()),
            },
            bodies,
            wire.unjoined_bodies,
        )?;
        feature.operation_bodies = wire.operation_bodies;
        if feature.operation_bodies.iter().any(|operation| {
            operation.body.scope_record_index != Some(operation.scope.record.record_index())
                || operation.body.scope_body_ordinal.is_some()
        }) {
            return Err("operation bodies must name their operation scope without a collection-scope ordinal".into());
        }
        if wire.body_count_offsets != feature.body_count_offsets() {
            return Err("body_count_offsets must locate the collection counts".into());
        }
        if !wire
            .scope_body_reference_offsets
            .into_iter()
            .eq(feature.scope_body_reference_offsets())
        {
            return Err(
                "scope_body_reference_offsets must locate the ordered scope body references".into(),
            );
        }
        if !wire
            .collection_body_reference_offsets
            .into_iter()
            .eq(feature.collection_body_reference_offsets())
        {
            return Err("collection_body_reference_offsets must locate the ordered collection body references".into());
        }
        Ok(feature)
    }
}

#[cfg(test)]
impl From<DesignMeshFeature> for DesignMeshFeatureWire {
    // Output cardinalities are bounded by already-materialized input vectors.
    #[allow(clippy::disallowed_methods)]
    fn from(value: DesignMeshFeature) -> Self {
        let mut body_record_indices = Vec::with_capacity(value.bodies.len());
        let body_count_offsets = value.body_count_offsets();
        let scope_body_reference_offsets = value.scope_body_reference_offsets().collect();
        let collection_body_reference_offsets = value.collection_body_reference_offsets().collect();
        let mut bodies = Vec::with_capacity(value.bodies.len());
        for body in value.bodies {
            body_record_indices.push(body.placement.record().record_index());
            bodies.push(body.into());
        }
        let collection_owner_backlink_offset = value.collection_owner.backlink_offset();
        let collection_owner_name_count = value.collection_owner.name_count();
        let collection_owner_native_frame = value.collection_owner.native_frame().cloned();
        let (
            texture_table_record,
            texture_flags_count_offset,
            texture_filename_count_offset,
            textures,
        ) = value.texture_table.into_wire();
        Self {
            operation_bodies: value.operation_bodies,
            unjoined_bodies: value.unjoined_bodies,
            body_record_indices,
            scope_body_reference_offsets,
            collection_body_reference_offsets,
            bodies,
            id: value.id,
            scopes: value.scopes.into_iter().map(MeshScopeWire::from).collect(),
            collection_record: value.collection.record().clone(),
            collection_base_record: value.collection.base_record(),
            collection_flagged_data: value.collection.flagged_data.clone(),
            collection_received_count: value.collection.received_count(),
            texture_table_record,
            body_count_offsets,
            texture_table_reference_offset: value.collection.texture_table_reference_offset(),
            collection_owner_record: value.collection_owner.record,
            collection_owner_reference_offset: value.collection.owner_reference_offset(),
            collection_owner_backlink_offset,
            collection_owner_name_count,
            collection_owner_native_frame,
            texture_flags_count_offset,
            texture_filename_count_offset,
            textures,
        }
    }
}

/// Exact identity and source extent of one indexed Design mesh record.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(not(test), derive(Clone))]
#[serde(try_from = "DesignMeshRecordIdentityWire")]
pub(crate) struct DesignMeshRecordIdentity {
    class_tag: DesignClassTag,
    record_index: std::num::NonZeroU32,
    byte_offset: u64,
    frame_length: u64,
}

#[cfg(test)]
thread_local! {
    static MESH_RECORD_IDENTITY_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
impl Clone for DesignMeshRecordIdentity {
    fn clone(&self) -> Self {
        MESH_RECORD_IDENTITY_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self {
            class_tag: self.class_tag.clone(),
            record_index: self.record_index,
            byte_offset: self.byte_offset,
            frame_length: self.frame_length,
        }
    }
}

impl DesignMeshRecordIdentity {
    pub(crate) fn new(
        class_tag: DesignClassTag,
        record_index: u32,
        byte_offset: u64,
        frame_length: u64,
    ) -> Result<Self, String> {
        let record_index =
            std::num::NonZeroU32::new(record_index).ok_or("mesh record_index must be nonzero")?;
        if frame_length < 11 {
            return Err("mesh frame_length must contain the indexed header".into());
        }
        byte_offset
            .checked_add(frame_length)
            .ok_or("mesh frame_length overflows byte_offset")?;
        Ok(Self {
            class_tag,
            record_index,
            byte_offset,
            frame_length,
        })
    }
    pub(crate) fn class_tag(&self) -> &DesignClassTag {
        &self.class_tag
    }
    pub(crate) fn record_index(&self) -> u32 {
        self.record_index.get()
    }
    pub(crate) fn byte_offset(&self) -> u64 {
        self.byte_offset
    }
    pub(crate) fn frame_length(&self) -> u64 {
        self.frame_length
    }
}

/// Exact identity and source extent of one indexed Design mesh record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DesignMeshRecordIdentityWire {
    /// Source per-file dynamic three-digit ASCII class tag.
    class_tag: String,
    /// Stream-local indexed-record identity.
    record_index: u32,
    /// Byte offset of the indexed header in the Design `BulkStream`.
    byte_offset: u64,
    /// Complete primary or nested record length in bytes.
    frame_length: u64,
}

impl Serialize for DesignMeshRecordIdentity {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct WireRef<'a> {
            class_tag: &'a str,
            record_index: u32,
            byte_offset: u64,
            frame_length: u64,
        }
        WireRef {
            class_tag: self.class_tag.as_str(),
            record_index: self.record_index.get(),
            byte_offset: self.byte_offset,
            frame_length: self.frame_length,
        }
        .serialize(serializer)
    }
}

impl TryFrom<DesignMeshRecordIdentityWire> for DesignMeshRecordIdentity {
    type Error = String;
    fn try_from(wire: DesignMeshRecordIdentityWire) -> Result<Self, Self::Error> {
        Self::new(
            DesignClassTag::try_from(wire.class_tag)?,
            wire.record_index,
            wire.byte_offset,
            wire.frame_length,
        )
    }
}

#[cfg(test)]
impl From<DesignMeshRecordIdentity> for DesignMeshRecordIdentityWire {
    fn from(record: DesignMeshRecordIdentity) -> Self {
        Self {
            class_tag: record.class_tag.into(),
            record_index: record.record_index.get(),
            byte_offset: record.byte_offset,
            frame_length: record.frame_length,
        }
    }
}

/// An indexed mesh record with a fixed byte length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesignMeshFixedRecord<const LENGTH: u64> {
    class_tag: DesignClassTag,
    record_index: std::num::NonZeroU32,
    byte_offset: u64,
}

impl<const LENGTH: u64> DesignMeshFixedRecord<LENGTH> {
    pub(crate) fn record_index(&self) -> u32 {
        self.record_index.get()
    }
    fn byte_offset(&self) -> u64 {
        self.byte_offset
    }
}

impl<const LENGTH: u64> TryFrom<DesignMeshRecordIdentity> for DesignMeshFixedRecord<LENGTH> {
    type Error = String;
    fn try_from(record: DesignMeshRecordIdentity) -> Result<Self, Self::Error> {
        if record.frame_length() != LENGTH {
            return Err(format!("record.frame_length must be {LENGTH}"));
        }
        Ok(Self {
            class_tag: record.class_tag,
            record_index: record.record_index,
            byte_offset: record.byte_offset,
        })
    }
}

impl<const LENGTH: u64> From<DesignMeshFixedRecord<LENGTH>> for DesignMeshRecordIdentity {
    fn from(record: DesignMeshFixedRecord<LENGTH>) -> Self {
        Self {
            class_tag: record.class_tag,
            record_index: record.record_index,
            byte_offset: record.byte_offset,
            frame_length: LENGTH,
        }
    }
}

#[cfg(test)]
mod tests;

mod serialize;
