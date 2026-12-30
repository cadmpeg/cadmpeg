// SPDX-License-Identifier: Apache-2.0
//! Rhino appearance, grouping, and lighting presentation records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::lower_hex;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::native::NativeToken;

use crate::loss::Diagnostics;
use std::collections::{HashMap, HashSet};
use std::fmt::Display;
use std::ops::Range;

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteBinary32, FiniteReal};
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::SourceProvenance;
use serde::Serialize;

use crate::chunks::{
    checksum_note, chunk_at, kept, long_chunk_at, open_long_chunk, open_versioned_anonymous,
    require_long, warn_checksum, ArchiveVersion, BoundedReader, Chunk, FramingError,
};
use crate::class_wrapper::{
    parse_class_wrapper, parse_class_wrapper_with_userdata, userdata_records,
    AttributeUserdataDescriptor, ClassDescriptor, ClassUserdata, UserdataDescriptor,
    UserdataSource,
};
use crate::container::{give_up_part, NativeInstall, Scan, TABLE_RECORD_PART};
use crate::loss::RhinoLossCode;
use crate::objects::{
    apply_attribute_userdata, parse_attribute_userdata, parse_attributes, parse_user_string_list,
    ObjectAttributes, USER_STRING_LIST,
};
use crate::records::{OpaqueRecord, Record};
use crate::settings::{
    self, read_scaled_length, scaled_framing_coordinate, MillimeterScale, StandardUnit, UnitBinding,
};
use crate::wire::{read_finite, read_finite_array, uuid, Uuid};

const ANONYMOUS: u32 = 0x4000_8000;
const MODEL_ATTRIBUTES: u32 = 0x4000_8002;
const UTF8_STRING_CHUNK: u32 = 0x4000_8001;
const MATERIAL_TABLE: u32 = 0x1000_0010;
const LIGHT_TABLE: u32 = 0x1000_0012;
const LIGHT_RECORD_ATTRIBUTES: u32 = 0x0200_8061;
const LIGHT_RECORD_ATTRIBUTES_USERDATA: u32 = 0x0200_0062;
const LIGHT_RECORD_END: u32 = 0x8200_006f;
const BITMAP_TABLE: u32 = 0x1000_0016;
const GROUP_TABLE: u32 = 0x1000_0018;
const FONT_TABLE: u32 = 0x1000_0019;
const DIMSTYLE_TABLE: u32 = 0x1000_0020;
const HATCH_PATTERN_TABLE: u32 = 0x1000_0022;
const LINETYPE_TABLE: u32 = 0x1000_0023;
const TEXTURE_MAPPING_TABLE: u32 = 0x1000_0025;
pub(crate) const MATERIAL: Uuid = Uuid::from_canonical([
    0x60, 0xb5, 0xdb, 0xbc, 0xe6, 0x60, 0x11, 0xd3, 0xbf, 0xe4, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const PHYSICALLY_BASED_MATERIAL_USERDATA: Uuid = Uuid::from_canonical([
    0x56, 0x94, 0xe1, 0xac, 0x40, 0xe6, 0x44, 0xf4, 0x9c, 0xa9, 0x3b, 0x6d, 0x0e, 0x8c, 0x44, 0x40,
]);
pub(crate) const OPENNURBS6_APPLICATION: Uuid = Uuid::from_canonical([
    0x7b, 0x0b, 0x58, 0x5d, 0x7a, 0x31, 0x45, 0xd0, 0x92, 0x5e, 0xbd, 0xd7, 0xdd, 0xf3, 0xe4, 0xe3,
]);
const RDK_CLASS: Uuid = Uuid::from_canonical([
    0xaf, 0xa8, 0x27, 0x72, 0x15, 0x25, 0x43, 0xdd, 0xa6, 0x3c, 0xc8, 0x4a, 0xc5, 0x80, 0x69, 0x11,
]);
const RDK_USERDATA: Uuid = Uuid::from_canonical([
    0xb6, 0x3e, 0xd0, 0x79, 0xcf, 0x67, 0x41, 0x6c, 0x80, 0x0d, 0x22, 0x02, 0x3a, 0xe1, 0xbe, 0x21,
]);
const RDK_APPLICATION: Uuid = Uuid::from_canonical([
    0x16, 0x59, 0x2d, 0x58, 0x4a, 0x2f, 0x40, 0x1d, 0xbf, 0x5e, 0x3b, 0x87, 0x74, 0x1c, 0x1b, 0x1b,
]);
const UNIVERSAL_RENDER_ENGINE: Uuid = Uuid::from_canonical([
    0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99,
]);
const LIGHT: Uuid = Uuid::from_canonical([
    0x85, 0xa0, 0x85, 0x13, 0xf3, 0x83, 0x11, 0xd3, 0xbf, 0xe7, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const GROUP: Uuid = Uuid::from_canonical([
    0x72, 0x1d, 0x9f, 0x97, 0x36, 0x45, 0x44, 0xc4, 0x8b, 0xe6, 0xb2, 0xcf, 0x69, 0x7d, 0x25, 0xce,
]);
const HATCH_PATTERN: Uuid = Uuid::from_canonical([
    0x06, 0x4e, 0x7c, 0x91, 0x35, 0xf6, 0x47, 0x34, 0xa4, 0x46, 0x79, 0xff, 0x7c, 0xd6, 0x59, 0xe1,
]);
const LINETYPE: Uuid = Uuid::from_canonical([
    0x26, 0xf1, 0x0a, 0x24, 0x7d, 0x13, 0x4f, 0x05, 0x8f, 0xda, 0x8e, 0x36, 0x4d, 0xaf, 0x8e, 0xa6,
]);
pub(crate) const DIMSTYLE: Uuid = Uuid::from_canonical([
    0x67, 0xaa, 0x51, 0xa5, 0x79, 0x1d, 0x4b, 0xec, 0x8a, 0xed, 0xd2, 0x3b, 0x46, 0x2b, 0x6f, 0x87,
]);
const V5_DIMSTYLE: Uuid = Uuid::from_canonical([
    0x81, 0xbd, 0x83, 0xd5, 0x71, 0x20, 0x41, 0xc4, 0x9a, 0x57, 0xc4, 0x49, 0x33, 0x6f, 0xf1, 0x2c,
]);
const DIMSTYLE_EXTRA: Uuid = Uuid::from_canonical([
    0x51, 0x3f, 0xde, 0x53, 0x72, 0x84, 0x40, 0x65, 0x86, 0x01, 0x06, 0xce, 0xa8, 0xb2, 0x8d, 0x6f,
]);
const EMBEDDED_BITMAP: Uuid = Uuid::from_canonical([
    0x77, 0x2e, 0x6f, 0xc1, 0xb1, 0x7b, 0x4f, 0xc4, 0x8f, 0x54, 0x5f, 0xda, 0x51, 0x1d, 0x76, 0xd2,
]);
const WINDOWS_BITMAP: Uuid = Uuid::from_canonical([
    0x39, 0x04, 0x65, 0xeb, 0x37, 0x21, 0x11, 0xd4, 0x80, 0x0b, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const WINDOWS_BITMAP_EX: Uuid = Uuid::from_canonical([
    0x20, 0x3a, 0xfc, 0x17, 0xbc, 0xc9, 0x44, 0xfb, 0xa0, 0x7b, 0x7f, 0x5c, 0x31, 0xbd, 0x5e, 0xd9,
]);
pub(crate) const TEXTURE_MAPPING: Uuid = Uuid::from_canonical([
    0x32, 0xec, 0x99, 0x7a, 0xc3, 0xbf, 0x4a, 0xe5, 0xab, 0x19, 0xfd, 0x57, 0x2b, 0x8a, 0xd5, 0x54,
]);
pub(crate) const MAPPING_CRC_CACHE: Uuid = Uuid::from_canonical([
    0x5a, 0x49, 0x71, 0xf3, 0xaa, 0x73, 0x49, 0x3c, 0xa3, 0x85, 0x2f, 0x7e, 0xb4, 0x28, 0x89, 0x89,
]);
const TEXT_STYLE: Uuid = Uuid::from_canonical([
    0x4f, 0x0f, 0x51, 0xfb, 0x35, 0xd0, 0x48, 0x65, 0x99, 0x98, 0x6d, 0x2c, 0x6a, 0x99, 0x72, 0x1d,
]);
const TEXTURE: Uuid = Uuid::from_canonical([
    0xd6, 0xff, 0x10, 0x6d, 0x32, 0x9b, 0x4f, 0x29, 0x97, 0xe2, 0xfd, 0x28, 0x2a, 0x61, 0x80, 0x20,
]);
// resource-cap: MAX_DIMSTYLE_EXTRA_FIELDS = 2
const MAX_DIMSTYLE_EXTRA_FIELDS: usize = 1 << 16;

fn push_presentation_loss(
    losses: &mut Vec<LossNote>,
    code: RhinoLossCode,
    message: std::fmt::Arguments<'_>,
) {
    losses.push(code.note(message));
}

fn push_opaque_record(
    opaque_records: &mut Vec<OpaqueRecord>,
    table_typecode: u32,
    record: &Record,
) {
    opaque_records.push(OpaqueRecord {
        table_typecode,
        record: record.clone(),
    });
}

#[derive(Debug)]
struct Component {
    index: Option<i32>,
    id: Uuid,
    name: String,
}

#[derive(Debug, Serialize)]
struct GroupRecord {
    id: String,
    source_offset: u64,
    archive_index: i32,
    source_uuid: Option<String>,
    name: String,
    links: Vec<String>,
}

#[derive(Debug, Serialize)]
struct MaterialRecord {
    id: String,
    source_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    archive_index: Option<i32>,
    source_uuid: Option<String>,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_name: Option<String>,
    plugin_uuid: String,
    ambient: NativeBytes<[u8; 4]>,
    diffuse: NativeBytes<[u8; 4]>,
    emission: NativeBytes<[u8; 4]>,
    specular: NativeBytes<[u8; 4]>,
    reflection: NativeBytes<[u8; 4]>,
    transparent: NativeBytes<[u8; 4]>,
    index_of_refraction: FiniteReal,
    reflectivity: FiniteReal,
    shine: FiniteReal,
    transparency: FiniteReal,
    #[serde(flatten, serialize_with = "serialize_material_textures")]
    textures: Vec<TextureRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    channels: Vec<MaterialChannelRecord>,
    shareable: bool,
    disable_lighting: bool,
    #[serde(flatten)]
    fresnel: MaterialFresnelSlot,
    rdk_instance_uuid: Option<String>,
    diffuse_texture_alpha_transparency: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    physically_based: Option<PhysicallyBasedMaterialRecord>,
}

#[derive(Debug, Serialize)]
struct MaterialChannelRecord {
    source_uuid: String,
    channel: i32,
}

#[derive(Debug)]
struct MaterialFresnelSettings {
    reflections: bool,
    reflection_glossiness: FiniteReal,
    refraction_glossiness: FiniteReal,
    index_of_refraction: FiniteReal,
}

#[derive(Debug)]
struct MaterialFresnelSlot(Option<MaterialFresnelSettings>);

impl Serialize for MaterialFresnelSlot {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;

        let settings = self.0.as_ref();
        let mut fields = serializer.serialize_map(Some(4))?;
        fields.serialize_entry(
            "fresnel_reflections",
            &settings.as_ref().is_some_and(|value| value.reflections),
        )?;
        fields.serialize_entry(
            "reflection_glossiness",
            &settings.as_ref().map(|value| value.reflection_glossiness),
        )?;
        fields.serialize_entry(
            "refraction_glossiness",
            &settings.as_ref().map(|value| value.refraction_glossiness),
        )?;
        fields.serialize_entry(
            "fresnel_index_of_refraction",
            &settings.as_ref().map(|value| value.index_of_refraction),
        )?;
        fields.end()
    }
}

fn serialize_material_textures<S: serde::Serializer>(
    textures: &[TextureRecord],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;

    let mut fields = serializer.serialize_map(Some(2))?;
    fields.serialize_entry("texture_count", &textures.len())?;
    fields.serialize_entry("textures", textures)?;
    fields.end()
}

#[derive(Debug, Serialize)]
struct PhysicallyBasedMaterialRecord {
    #[serde(flatten)]
    revision: PhysicallyBasedMaterialRevision,
    base_color: [FiniteBinary32; 4],
    brdf: i32,
    subsurface: FiniteReal,
    subsurface_scattering_color: [FiniteBinary32; 4],
    subsurface_scattering_radius: FiniteReal,
    metallic: FiniteReal,
    specular: FiniteReal,
    specular_tint: FiniteReal,
    roughness: FiniteReal,
    anisotropic: FiniteReal,
    anisotropic_rotation: FiniteReal,
    sheen: FiniteReal,
    sheen_tint: FiniteReal,
    clearcoat: FiniteReal,
    clearcoat_roughness: FiniteReal,
    opacity_ior: FiniteReal,
    opacity: FiniteReal,
    opacity_roughness: FiniteReal,
    emission: [FiniteBinary32; 4],
}

#[derive(Debug)]
enum PhysicallyBasedMaterialRevision {
    V1,
    V2 { alpha: FiniteReal },
}

impl PhysicallyBasedMaterialRevision {
    fn version(&self) -> i32 {
        match self {
            Self::V1 => 1,
            Self::V2 { .. } => 2,
        }
    }

    fn alpha(&self) -> FiniteReal {
        match self {
            Self::V1 => FiniteReal::ONE,
            Self::V2 { alpha } => *alpha,
        }
    }
}

impl Serialize for PhysicallyBasedMaterialRevision {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;

        let mut fields = serializer.serialize_map(Some(2))?;
        fields.serialize_entry("version", &self.version())?;
        fields.serialize_entry("alpha", &self.alpha())?;
        fields.end()
    }
}

#[derive(Debug, Serialize)]
struct TextureFileReference {
    full_path: String,
    relative_path: String,
    referenced_byte_count: u64,
    hash_time: u64,
    content_time: u64,
    name_sha1: String,
    content_sha1: String,
    path_status: u32,
    embedded_file_uuid: Option<String>,
}

#[derive(Debug, Serialize)]
struct TextureRecord {
    source_offset: u64,
    source_uuid: Option<String>,
    mapping_channel_id: u32,
    legacy_file_path: String,
    enabled: bool,
    texture_type: u32,
    mode: u32,
    minification_filter: u32,
    magnification_filter: u32,
    wrap: [u32; 3],
    uvw_transform: [[FiniteReal; 4]; 4],
    border_color: NativeBytes<[u8; 4]>,
    transparent_color: NativeBytes<[u8; 4]>,
    transparency_texture_uuid: Option<String>,
    bump_scale: [FiniteReal; 2],
    alpha_blend: [FiniteReal; 5],
    rgb_blend_constant: NativeBytes<[u8; 4]>,
    rgb_blend: [FiniteReal; 4],
    blend_order: i32,
    file_reference: Option<TextureFileReference>,
    treat_as_linear: Option<bool>,
}

#[derive(Debug, Serialize)]
struct LightRecord {
    id: String,
    source_offset: u64,
    source_uuid: String,
    archive_index: i32,
    name: String,
    enabled: bool,
    style: i32,
    intensity: FiniteReal,
    watts: FiniteReal,
    ambient: NativeBytes<[u8; 4]>,
    diffuse: NativeBytes<[u8; 4]>,
    specular: NativeBytes<[u8; 4]>,
    direction: [FiniteReal; 3],
    location: [FiniteReal; 3],
    spot_angle_degrees: FiniteReal,
    spot_exponent: FiniteReal,
    attenuation: [FiniteReal; 3],
    shadow_intensity: FiniteReal,
    length: [FiniteReal; 3],
    width: [FiniteReal; 3],
    hotspot: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    attributes: Option<LightAttributesRecord>,
    links: Vec<String>,
}

struct SourceLinetypeSegment {
    length: FiniteReal,
    segment_type: u32,
}

#[derive(Debug, Serialize)]
struct LinetypeSegment {
    length_millimeters: FiniteReal,
    segment_type: u32,
}

#[derive(Debug, Serialize)]
struct LinetypeRecord {
    id: String,
    source_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    archive_index: Option<i32>,
    source_uuid: Option<String>,
    name: String,
    segments: Vec<LinetypeSegment>,
    line_cap: u8,
    line_join: u8,
    width: FiniteReal,
    width_units: u8,
    taper_points: Vec<[FiniteReal; 2]>,
    always_model_distance: bool,
}

struct SourceHatchLine {
    angle_radians: FiniteReal,
    base: [FiniteReal; 2],
    offset: [FiniteReal; 2],
    dashes: Vec<FiniteReal>,
}

#[derive(Debug, Serialize)]
struct HatchLineRecord {
    angle_radians: FiniteReal,
    base_millimeters: [FiniteReal; 2],
    offset_millimeters: [FiniteReal; 2],
    dashes_millimeters: Vec<FiniteReal>,
}

#[derive(Debug, Serialize)]
struct HatchPatternRecord {
    id: String,
    source_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    archive_index: Option<i32>,
    source_uuid: Option<String>,
    name: String,
    fill_type: i32,
    description: String,
    lines: Vec<HatchLineRecord>,
    #[serde(flatten)]
    distance_settings: Option<HatchPatternDistanceSettings>,
}

#[derive(Debug, Copy, Clone, Serialize)]
struct HatchPatternDistanceSettings {
    pattern_unit_system: u8,
    always_model_distances: bool,
}

#[derive(Debug)]
enum PatternTransferError {
    Framing(FramingError),
    UnavailableDocumentUnits,
    UnsupportedHatchUnit(u8),
}

impl From<FramingError> for PatternTransferError {
    fn from(error: FramingError) -> Self {
        Self::Framing(error)
    }
}

impl From<CodecError> for PatternTransferError {
    fn from(error: CodecError) -> Self {
        Self::Framing(error.into())
    }
}

fn pattern_unless_limit(error: PatternTransferError) -> Result<PatternTransferError, CodecError> {
    match error {
        PatternTransferError::Framing(error) => {
            error.unless_limit().map(PatternTransferError::Framing)
        }
        other => Ok(other),
    }
}

impl PatternTransferError {
    const fn cause(&self) -> Cause {
        match self {
            Self::Framing(error) => error.cause(),
            Self::UnavailableDocumentUnits | Self::UnsupportedHatchUnit(_) => Cause::Undecoded,
        }
    }
}

impl std::fmt::Display for PatternTransferError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Framing(error) => error.fmt(formatter),
            Self::UnavailableDocumentUnits => {
                formatter.write_str("document has no physical millimetre binding (unavailable)")
            }
            Self::UnsupportedHatchUnit(code) => write!(
                formatter,
                "hatch pattern unit code {code} has no physical length definition",
            ),
        }
    }
}

fn pattern_document_scale(binding: UnitBinding) -> Result<MillimeterScale, PatternTransferError> {
    match binding {
        UnitBinding::Millimeters(scale) => Ok(scale),
        UnitBinding::Unavailable => Err(PatternTransferError::UnavailableDocumentUnits),
    }
}

#[derive(Debug, Serialize)]
struct DimensionStyleRecord {
    id: String,
    source_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    archive_index: Option<i32>,
    source_uuid: Option<String>,
    name: String,
    extension_line_extension_mm: FiniteReal,
    extension_line_offset_mm: FiniteReal,
    arrow_size_mm: FiniteReal,
    /// Leader arrow size; a V5 record before minor 5 states one unit of the
    /// document scale, which no reader admits.
    leader_arrow_size_mm: f64,
    center_mark_size_mm: FiniteReal,
    text_gap_mm: FiniteReal,
    /// Text height; a V5 record before minor 1 states one unit of the document
    /// scale, which no reader admits.
    text_height_mm: f64,
    text_display_mode: u32,
    angle_format: u32,
    length_format: u32,
    angle_resolution: i32,
    length_resolution: i32,
    text_style_index: i32,
    length_factor: FiniteReal,
    alternate_enabled: bool,
    alternate_length_factor: FiniteReal,
    alternate_length_format: u32,
    alternate_length_resolution: i32,
    prefix: String,
    suffix: String,
    alternate_prefix: String,
    alternate_suffix: String,
    dimension_line_extension_mm: FiniteReal,
    suppress_extension_line_1: bool,
    suppress_extension_line_2: bool,
    #[serde(flatten)]
    details: DimensionStyleDetails,
}

#[derive(Debug)]
enum DimensionStyleDetails {
    V5 {
        controls: DimensionControlEntries,
        extra: Option<V5DimensionStyleExtraRecord>,
    },
    Modern {
        parent_style_uuid: Option<String>,
        controls: DimensionControlEntries,
    },
}

#[derive(Debug, Default)]
struct DimensionControlEntries(Vec<(String, serde_json::Value)>);

impl DimensionControlEntries {
    fn insert_with(
        &mut self,
        name: &'static str,
        value: impl FnOnce() -> Result<serde_json::Value, FramingError>,
    ) -> Result<(), FramingError> {
        match self.0.binary_search_by(|(key, _)| key.as_str().cmp(name)) {
            Ok(index) => self.0[index].1 = value()?,
            Err(index) => {
                let key = name.to_owned();

                self.0.insert(index, (key, value()?));
            }
        }
        Ok(())
    }

    fn get(&self, name: &str) -> Option<&serde_json::Value> {
        self.0
            .binary_search_by(|(key, _)| key.as_str().cmp(name))
            .ok()
            .map(|index| &self.0[index].1)
    }
}

#[cfg(test)]
impl std::ops::Index<&str> for DimensionControlEntries {
    type Output = serde_json::Value;

    fn index(&self, name: &str) -> &Self::Output {
        let index = self
            .0
            .binary_search_by(|(key, _)| key.as_str().cmp(name))
            .expect("dimension control exists");
        &self.0[index].1
    }
}

impl DimensionStyleDetails {
    fn parent_style_uuid(&self) -> Option<&String> {
        match self {
            Self::V5 { extra, .. } => extra.as_ref()?.parent_style_uuid.as_ref(),
            Self::Modern {
                parent_style_uuid, ..
            } => parent_style_uuid.as_ref(),
        }
    }

    fn controls(&self) -> &DimensionControlEntries {
        match self {
            Self::V5 { controls, .. } | Self::Modern { controls, .. } => controls,
        }
    }
}

impl Serialize for DimensionStyleDetails {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;

        let extra = match self {
            Self::V5 { extra, .. } => extra.as_ref(),
            Self::Modern { .. } => None,
        };
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("parent_style_uuid", &self.parent_style_uuid())?;
        map.serialize_entry(
            "controls",
            &DimensionStyleControls {
                controls: self.controls(),
                extra,
            },
        )?;
        if let Some(extra) = extra {
            map.serialize_entry("v5_extra", extra)?;
        }
        map.end()
    }
}

struct DimensionStyleControls<'a> {
    controls: &'a DimensionControlEntries,
    extra: Option<&'a V5DimensionStyleExtraRecord>,
}

impl Serialize for DimensionStyleControls<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;

        let mut map = serializer.serialize_map(None)?;
        for (key, value) in &self.controls.0 {
            if self.extra.is_some()
                && (key == "v5_extra_dimension_scale" || key == "v5_extra_dimension_scale_source")
            {
                continue;
            }
            map.serialize_entry(key, value)?;
        }
        if let Some(extra) = self.extra {
            map.serialize_entry("v5_extra_dimension_scale", &extra.dimension_scale)?;
            map.serialize_entry(
                "v5_extra_dimension_scale_source",
                &extra.dimension_scale_source,
            )?;
        }
        map.end()
    }
}

struct DisplayRef<'a, T: Display>(&'a T);

impl<T: Display> Serialize for DisplayRef<'_, T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self.0)
    }
}

#[derive(Debug, Serialize)]
struct V5DimensionStyleExtraRecord {
    parent_style_uuid: Option<String>,
    valid_fields: Vec<bool>,
    tolerance_style: i32,
    tolerance_resolution: i32,
    tolerance_upper_value: FiniteReal,
    tolerance_lower_value: FiniteReal,
    tolerance_height_scale: FiniteReal,
    baseline_spacing_mm: FiniteReal,
    draw_text_mask: bool,
    mask_color_source: i32,
    mask_color: NativeBytes<[u8; 4]>,
    dimension_scale: FiniteReal,
    dimension_scale_source: i32,
    source_style_uuid: Option<String>,
}

#[derive(Debug, Default, Serialize)]
struct FontRecord {
    characteristics: u32,
    #[serde(flatten)]
    weight: FontWeight,
    windows_logfont_name: String,
    postscript_name: String,
    obsolete_description: String,
    point_size: Option<FiniteReal>,
    family_name: String,
    locale_name: String,
    localized_postscript_name: String,
    english_postscript_name: String,
    localized_logfont_name: String,
    english_logfont_name: String,
    localized_family_name: String,
    english_family_name: String,
    localized_face_name: String,
    english_face_name: String,
    panose: Option<NativeBytes<[u8; 10]>>,
    quartet_member: Option<u8>,
}

#[derive(Debug, Default)]
enum FontWeight {
    #[default]
    Unspecified,
    Legacy {
        windows: i32,
        italic: bool,
    },
    Modern {
        windows: i32,
        apple: FiniteReal,
    },
}

impl Serialize for FontWeight {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        let (windows, apple) = match self {
            Self::Unspecified => (None, None),
            Self::Legacy { windows, italic } => {
                map.serialize_entry("legacy_italic", italic)?;
                (Some(*windows), None)
            }
            Self::Modern { windows, apple } => (Some(*windows), Some(*apple)),
        };
        map.serialize_entry("windows_logfont_weight", &windows)?;
        map.serialize_entry("apple_weight_trait", &apple)?;
        map.end()
    }
}

#[derive(Debug, Serialize)]
struct TextStyleRecord {
    id: String,
    source_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    archive_index: Option<i32>,
    source_uuid: Option<String>,
    name: String,
    font_description: String,
    font: FontRecord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmbeddedImageCompression {
    Raw,
    Compressed,
}

impl Serialize for EmbeddedImageCompression {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(match self {
            Self::Raw => 0,
            Self::Compressed => 1,
        })
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedImageRecord {
    id: String,
    source_offset: u64,
    source_uuid: Option<String>,
    name: String,
    file_path: String,
    image_crc32: u32,
    compression_method: EmbeddedImageCompression,
    uncompressed_byte_len: u64,
    buffer_offset: u64,
    buffer_byte_len: u64,
    buffer_sha256: String,
}

#[derive(Debug, Serialize)]
struct WindowsBitmapRecord {
    id: String,
    source_offset: u64,
    class_uuid: String,
    file_path: String,
    header_size: i32,
    width_pixels: i32,
    height_pixels: i32,
    planes: u16,
    bits_per_pixel: u16,
    compression: i32,
    image_byte_len: i32,
    pixels_per_meter: [i32; 2],
    colors_used: i32,
    important_colors: i32,
    pixel_buffer_offset: u64,
    pixel_buffer_byte_len: u64,
    pixel_buffer_sha256: String,
}

#[derive(Debug, Serialize)]
struct TextureMappingRecord {
    id: String,
    source_offset: u64,
    source_uuid: Option<String>,
    name: String,
    mapping_type: u32,
    projection: u32,
    primitive_transform: [[FiniteReal; 4]; 4],
    primitive_transform_units: &'static str,
    uvw_transform: [[FiniteReal; 4]; 4],
    primitive_class_uuid: Option<String>,
    texture_space: u32,
    capped: bool,
}

#[derive(Debug, Serialize)]
struct RenderingMaterialReference {
    plugin_uuid: String,
    front_material_uuid: String,
    #[serde(flatten)]
    back_face: RenderingMaterialBackFace,
}

#[derive(Debug, Default, Serialize)]
struct RenderingMaterialBackFace {
    back_material_uuid: Option<String>,
    material_source: Option<u8>,
}

#[derive(Debug, Serialize)]
struct RenderingMappingChannel {
    mapping_channel_id: i32,
    mapping_uuid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    object_transform: Option<[[FiniteReal; 4]; 4]>,
}

#[derive(Debug, Serialize)]
struct RenderingMappingReference {
    plugin_uuid: String,
    channels: Vec<RenderingMappingChannel>,
}

#[derive(Debug, Default)]
struct RenderingAttributesPresentation {
    materials: Vec<RenderingMaterialReference>,
    mappings: Vec<RenderingMappingReference>,
    casts_shadows: Option<bool>,
    receives_shadows: Option<bool>,
    advanced_texture_preview: Option<bool>,
}

impl Serialize for settings::LayerPerViewportSettings {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;

        let mut record = serializer.serialize_struct("LayerPerViewportPresentationRecord", 7)?;
        record.serialize_field("viewport_uuid", &DisplayRef(&self.viewport_id))?;
        record.serialize_field("settings_mask", &self.settings_mask())?;
        record.serialize_field("color", &self.color)?;
        record.serialize_field("plot_color", &self.plot_color)?;
        record.serialize_field("plot_weight_mm", &self.plot_weight_mm)?;
        record.serialize_field(
            "visible",
            &self.visible.map(settings::LayerVisibility::as_u8),
        )?;
        record.serialize_field(
            "persistent_visibility",
            &self
                .persistent_visibility
                .map(settings::LayerVisibility::as_u8),
        )?;
        record.end()
    }
}

#[derive(Debug, Default, Serialize)]
struct LayerHierarchyPresentation {
    parent_uuid: Option<String>,
    expanded: Option<bool>,
}

#[derive(Debug, Default, Serialize)]
struct LayerPlotPresentation {
    plot_color: Option<[u32; 4]>,
    plot_weight_mm: Option<FiniteReal>,
}

#[derive(Debug, Serialize)]
struct LayerPresentationRecord {
    id: String,
    source_offset: u64,
    archive_index: i32,
    source_uuid: Option<String>,
    #[serde(flatten)]
    hierarchy: LayerHierarchyPresentation,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    iges_level: Option<i32>,
    visible: bool,
    locked: bool,
    color: NativeBytes<[u8; 4]>,
    material_index: i32,
    linetype_index: Option<i32>,
    #[serde(flatten)]
    plot: LayerPlotPresentation,
    display_material_uuid: Option<String>,
    clipping_planes_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    visible_in_new_details: Option<bool>,
    rendering_materials: Vec<RenderingMaterialReference>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    per_viewport_settings: Vec<settings::LayerPerViewportSettings>,
}

#[derive(Debug, Serialize)]
struct ObjectAttributesPresentation {
    source_uuid: String,
    name: String,
    url: String,
    layer_index: i32,
    material_index: i32,
    linetype_index: i32,
    color: NativeBytes<[u8; 4]>,
    visible: bool,
    object_mode: u8,
    decoration: i32,
    wire_density: i32,
    color_source: u8,
    linetype_source: u8,
    material_source: u8,
    plot_color_source: u8,
    plot_weight_source: u8,
    plot_color: NativeBytes<[u8; 4]>,
    plot_weight_mm: FiniteReal,
    group_indexes: Vec<i32>,
    display_materials: Vec<[String; 2]>,
    active_space: u8,
    viewport_uuid: Option<String>,
    display_order: i32,
    clipping_proof: bool,
    clipping_plane_uuids: Vec<String>,
    hatch_pattern_index: i32,
    section_hatch_scale: FiniteReal,
    section_hatch_rotation: FiniteReal,
    linetype_pattern_scale: FiniteReal,
    hatch_background: NativeBytes<[u8; 4]>,
    hatch_boundary_visible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail_background_visible: Option<bool>,
    section_fill_rule: u8,
    clipping_plane_label_style: u8,
    rendering_materials: Vec<RenderingMaterialReference>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    rendering_mappings: Vec<RenderingMappingReference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    casts_shadows: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    receives_shadows: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    advanced_texture_preview: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    user_strings: Vec<UserStringRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    attribute_user_strings: Vec<UserStringRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom_render_mesh: Option<settings::MeshParameters>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mesh_modifiers: Option<crate::mesh_modifiers::MeshModifiers>,
}

#[derive(Debug, Serialize)]
struct ObjectPresentationRecord {
    id: String,
    source_offset: u64,
    #[serde(flatten)]
    attributes: ObjectAttributesPresentation,
    links: Vec<String>,
}

fn matches_default_record(
    record: &cadmpeg_ir::NativeRecord,
    default: impl Serialize,
    ignored: &[&str],
) -> bool {
    let Ok(mut actual) = record.fields() else {
        return false;
    };
    let Ok(serde_json::Value::Object(mut expected)) =
        cadmpeg_core::serde_erase::json::to_value(&default)
    else {
        return false;
    };
    for key in ignored {
        actual.remove(*key);
        expected.remove(*key);
    }
    actual == expected
}

/// Checks every serialized field of a `layers` native record against the
/// default layer written by `writer::default_layer_payload`, rejecting any
/// non-default value or unexpected field.
pub(crate) fn is_default_native_layer(record: &cadmpeg_ir::NativeRecord) -> bool {
    let default = LayerPresentationRecord {
        id: String::new(),
        source_offset: 0,
        archive_index: 0,
        source_uuid: None,
        hierarchy: LayerHierarchyPresentation::default(),
        name: "Default".to_owned(),
        description: None,
        iges_level: None,
        visible: true,
        locked: false,
        color: NativeBytes::new([0; 4]),
        material_index: -1,
        linetype_index: Some(-1),
        plot: LayerPlotPresentation {
            plot_color: Some([0; 4]),
            plot_weight_mm: Some(FiniteReal::ZERO),
        },
        display_material_uuid: None,
        clipping_planes_enabled: None,
        visible_in_new_details: None,
        rendering_materials: Vec::new(),
        per_viewport_settings: Vec::new(),
    };
    matches_default_record(record, default, &["id", "source_offset", "source_uuid"])
}

/// Checks every serialized field of an `object_presentation` native record
/// against the default object attributes written by the writer, rejecting any
/// non-default value or unexpected field.
pub(crate) fn is_default_native_presentation(record: &cadmpeg_ir::NativeRecord) -> bool {
    let default = ObjectAttributesPresentation {
        source_uuid: String::new(),
        name: String::new(),
        url: String::new(),
        layer_index: 0,
        material_index: -1,
        linetype_index: -1,
        color: NativeBytes::new([0; 4]),
        visible: true,
        object_mode: 0,
        decoration: 0,
        wire_density: 1,
        color_source: 0,
        linetype_source: 0,
        material_source: 0,
        plot_color_source: 0,
        plot_weight_source: 0,
        plot_color: NativeBytes::new([0; 4]),
        plot_weight_mm: FiniteReal::ZERO,
        group_indexes: Vec::new(),
        display_materials: Vec::new(),
        active_space: 1,
        viewport_uuid: None,
        display_order: 0,
        clipping_proof: false,
        clipping_plane_uuids: Vec::new(),
        hatch_pattern_index: -1,
        section_hatch_scale: FiniteReal::ONE,
        section_hatch_rotation: FiniteReal::ZERO,
        linetype_pattern_scale: FiniteReal::ONE,
        hatch_background: NativeBytes::new([0; 4]),
        hatch_boundary_visible: false,
        detail_background_visible: None,
        section_fill_rule: 0,
        clipping_plane_label_style: 0,
        rendering_materials: Vec::new(),
        rendering_mappings: Vec::new(),
        casts_shadows: None,
        receives_shadows: None,
        advanced_texture_preview: None,
        user_strings: Vec::new(),
        attribute_user_strings: Vec::new(),
        custom_render_mesh: None,
        mesh_modifiers: None,
    };
    matches_default_record(
        record,
        default,
        &["id", "source_offset", "source_uuid", "links"],
    )
}

#[derive(Debug, Serialize)]
struct LightAttributesRecord {
    source_offset: u64,
    #[serde(flatten)]
    attributes: ObjectAttributesPresentation,
    #[serde(skip)]
    userdata_requires_opaque: bool,
}

#[derive(Debug, Serialize)]
struct UserStringRecord {
    key: String,
    value: String,
}

fn user_string_records(entries: Vec<(String, String)>) -> Vec<UserStringRecord> {
    let mut records = Vec::new();
    for (key, value) in entries {
        records.push(UserStringRecord { key, value });
    }
    records
}

fn read_user_string_records(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    archive: ArchiveVersion,
    payload_range: Option<Range<usize>>,
    source_offset: usize,
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<UserStringRecord>, CodecError> {
    let Some(payload_range) = payload_range else {
        return Ok(Vec::new());
    };
    let mut warnings = Diagnostics::new();
    let parsed = parse_user_string_list(ctx, data, payload_range, archive, &mut warnings);
    let Some(entries) = kept(parsed, |error| {
        push_presentation_loss(
            losses,
            RhinoLossCode::ObjectDecodeDiagnostic,
            format_args!("{label} at offset {source_offset} could not be transferred: {error}"),
        );
        Ok(())
    })?
    else {
        return Ok(Vec::new());
    };
    for warning in warnings {
        push_presentation_loss(
            losses,
            warning.code.unwrap_or(RhinoLossCode::IntegrityFailure),
            format_args!("{label} at offset {source_offset}: {}", warning.message),
        );
    }
    Ok(user_string_records(entries))
}

fn first_user_string_records(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    archive: ArchiveVersion,
    class_userdata: &[UserdataDescriptor],
    attribute_userdata: &[AttributeUserdataDescriptor],
    source_offset: usize,
    losses: &mut Vec<LossNote>,
) -> Result<(Vec<UserStringRecord>, Vec<UserStringRecord>), CodecError> {
    let geometry_range = userdata_records(
        class_userdata,
        USER_STRING_LIST,
        USER_STRING_LIST,
        UserdataSource::Any,
    )
    .next()
    .map(|value| value.payload_range.clone());
    losses.extend(crate::class_wrapper::repeated_userdata(
        class_userdata,
        USER_STRING_LIST,
        UserdataSource::Any,
        format_args!("object at offset {source_offset}"),
        "first serialized record wins",
    ));
    let geometry = read_user_string_records(
        ctx,
        data,
        archive,
        geometry_range,
        source_offset,
        "object user-string userdata",
        losses,
    )?;
    let attributes_range = userdata_records(
        attribute_userdata,
        USER_STRING_LIST,
        USER_STRING_LIST,
        UserdataSource::Any,
    )
    .next()
    .map(|value| value.payload_range.clone());
    losses.extend(crate::class_wrapper::repeated_userdata(
        attribute_userdata,
        USER_STRING_LIST,
        UserdataSource::Any,
        format_args!("object attributes at offset {source_offset}"),
        "first serialized record wins",
    ));
    let mut attributes = read_user_string_records(
        ctx,
        data,
        archive,
        attributes_range,
        source_offset,
        "object-attributes user-string userdata",
        losses,
    )?;
    if let Some(index) = attributes
        .iter()
        .position(|value| value.key.eq_ignore_ascii_case("$temp_object$"))
    {
        attributes.remove(index);
    }
    Ok((geometry, attributes))
}

#[derive(Clone, Copy)]
struct ObjectPresentationSource {
    archive: ArchiveVersion,
    offset: usize,
    uuid: Uuid,
}

fn object_attributes_presentation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    attributes: &ObjectAttributes,
    class_userdata: &[UserdataDescriptor],
    attribute_userdata: &[AttributeUserdataDescriptor],
    source: ObjectPresentationSource,
    losses: &mut Vec<LossNote>,
) -> Result<ObjectAttributesPresentation, CodecError> {
    let ObjectPresentationSource {
        archive,
        offset: source_offset,
        uuid: source_uuid,
    } = source;
    let rendering = match rendering_attributes(attributes.rendering.as_ref()) {
        Ok(rendering) => rendering,
        Err(error) => {
            push_presentation_loss( losses, RhinoLossCode::PresentationRecordDropped, format_args!(
                "object rendering attributes at offset {source_offset} could not be transferred: {error}"
            ));
            RenderingAttributesPresentation::default()
        }
    };
    let (user_strings, attribute_user_strings) = first_user_string_records(
        ctx,
        data,
        archive,
        class_userdata,
        attribute_userdata,
        source_offset,
        losses,
    )?;
    let name = attributes.name.clone();
    let url = attributes.url.clone();
    let mut group_indexes = Vec::new();
    group_indexes.extend_from_slice(&attributes.groups);
    let mut display_materials = Vec::new();
    for (viewport, material) in &attributes.display_materials {
        display_materials.push([format!("{viewport}"), format!("{material}")]);
    }
    let viewport_uuid = if attributes.viewport_id.is_nil() {
        None
    } else {
        Some(format!("{}", attributes.viewport_id))
    };
    let mut clipping_plane_uuids = Vec::new();
    for id in &attributes.clipping_plane_ids {
        clipping_plane_uuids.push(format!("{id}"));
    }
    Ok(ObjectAttributesPresentation {
        source_uuid: format!("{source_uuid}"),
        name,
        url,
        layer_index: attributes.layer_index,
        material_index: attributes.material_index,
        linetype_index: attributes.linetype_index,
        color: (attributes.color).into(),
        visible: attributes.visible,
        object_mode: attributes.object_mode,
        decoration: attributes.decoration,
        wire_density: attributes.wire_density,
        color_source: attributes.color_source.as_byte(),
        linetype_source: attributes.linetype_source,
        material_source: attributes.material_source,
        plot_color_source: attributes.plot_color_source,
        plot_weight_source: attributes.plot_weight_source,
        plot_color: (attributes.plot_color).into(),
        plot_weight_mm: attributes.plot_weight,
        group_indexes,
        display_materials,
        active_space: attributes.active_space,
        viewport_uuid,
        display_order: attributes.display_order,
        clipping_proof: attributes.clipping.proof,
        clipping_plane_uuids,
        hatch_pattern_index: attributes.hatch_pattern_index,
        section_hatch_scale: attributes.section_hatch_scale,
        section_hatch_rotation: attributes.section_hatch_rotation,
        linetype_pattern_scale: attributes.linetype_pattern_scale,
        hatch_background: (attributes.hatch_background).into(),
        hatch_boundary_visible: attributes.display.hatch_boundary_visible,
        detail_background_visible: attributes.display.detail_background_visible.then_some(true),
        section_fill_rule: attributes.section_fill_rule,
        clipping_plane_label_style: attributes.clipping_plane_label_style,
        rendering_materials: rendering.materials,
        rendering_mappings: rendering.mappings,
        casts_shadows: rendering.casts_shadows,
        receives_shadows: rendering.receives_shadows,
        advanced_texture_preview: rendering.advanced_texture_preview,
        user_strings,
        attribute_user_strings,
        custom_render_mesh: attributes.custom_render_mesh.clone(),
        mesh_modifiers: attributes.mesh_modifiers.clone(),
    })
}

fn read_color_f32(
    reader: &mut BoundedReader<'_>,
    label: &str,
) -> Result<[FiniteBinary32; 4], FramingError> {
    read_finite_array::<4, FiniteBinary32>(reader, label)
}

fn finite3(reader: &mut BoundedReader<'_>, label: &str) -> Result<[FiniteReal; 3], FramingError> {
    read_finite_array::<3, FiniteReal>(reader, label)
}

fn push_integrity_warnings(
    losses: &mut Vec<LossNote>,
    warnings: Diagnostics,
    label: &str,
    source_offset: usize,
) -> bool {
    let mut failed = false;
    for warning in warnings {
        let code = warning.code.unwrap_or(RhinoLossCode::IntegrityFailure);
        if code == RhinoLossCode::IntegrityFailure {
            failed = true;
        }
        push_presentation_loss(
            losses,
            code,
            format_args!("{label} at offset {source_offset}: {}", warning.message),
        );
    }
    failed
}

fn anonymous(
    data: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
) -> Result<(Chunk, BoundedReader<'_>, (i32, i32)), FramingError> {
    crate::chunks::open_versioned_anonymous(
        data,
        range.start,
        range.end,
        archive,
        "presentation wrapper is invalid",
    )
}

fn component(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(Component, Range<usize>), FramingError> {
    let chunk = chunk_at(data, reader.position(), reader.end(), archive, false)?;
    if !matches!(chunk.typecode, MODEL_ATTRIBUTES | ANONYMOUS) {
        return Err(FramingError::structural(
            reader.position(),
            "model-component attributes are missing",
        ));
    }
    require_long(&chunk, chunk.typecode)?;
    let mut value = BoundedReader::new(data, chunk.body().start, chunk.body().end)?;
    let version = (value.i32()?, value.i32()?);
    if version.0 != 1 || version.1 < 0 {
        return Err(FramingError::unsupported(
            value.position(),
            "model-component version is unsupported",
        ));
    }
    if chunk.typecode == ANONYMOUS {
        let bits = value.u32()?;
        let id = if bits & 1 != 0 {
            uuid(&mut value)?
        } else {
            Uuid::nil()
        };
        if bits & 2 != 0 {
            value.skip(16)?;
        }
        let index = if bits & 4 != 0 {
            Some(value.i32()?)
        } else {
            None
        };
        let name = if bits & 8 != 0 {
            crate::settings::utf16_retained(ctx, &mut value, "Rhino component name")?
        } else {
            String::new()
        };
        if bits & 0x10 != 0 {
            value.skip(8)?;
        }
        value.skip_remaining()?;
        warn_checksum(data, &chunk, &[], "model-component attributes", warnings)?;
        reader.advance_past(&chunk)?;
        return Ok((Component { index, id, name }, chunk.range()));
    }
    match value.u8()? {
        0 | 2 => {}
        1 => value.skip(12)?,
        _ => {}
    }
    let id = match value.u8()? {
        0 | 2 => Uuid::nil(),
        1 => uuid(&mut value)?,
        _ => Uuid::nil(),
    };
    match value.u8()? {
        0 | 2 => {}
        1 => value.skip(4)?,
        _ => {}
    }
    let index = match value.u8()? {
        0 | 2 => None,
        1 => Some(value.i32()?),
        _ => None,
    };
    let name = match value.u8()? {
        0 | 2 => String::new(),
        1 => crate::settings::utf16_retained(ctx, &mut value, "Rhino component name")?,
        _ => String::new(),
    };
    value.skip_remaining()?;
    warn_checksum(data, &chunk, &[], "model-component attributes", warnings)?;
    reader.advance_past(&chunk)?;
    Ok((Component { index, id, name }, chunk.range()))
}

fn parse_physically_based_material(
    data: &[u8],
    payload_range: Range<usize>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<PhysicallyBasedMaterialRecord, FramingError> {
    let (chunk, mut reader, (major, version)) = anonymous(data, payload_range, archive)?;
    if major != 1 || !matches!(version, 1 | 2) {
        return Err(FramingError::unsupported(
            reader.position(),
            "physically based material payload version is unsupported",
        ));
    }
    let base_color = read_color_f32(&mut reader, "base color")?;
    let brdf = reader.i32()?;
    let subsurface = read_finite(&mut reader, "subsurface")?;
    let subsurface_scattering_color = read_color_f32(&mut reader, "subsurface scattering color")?;
    let subsurface_scattering_radius = read_finite(&mut reader, "subsurface scattering radius")?;
    let metallic = read_finite(&mut reader, "metallic")?;
    let specular = read_finite(&mut reader, "specular")?;
    let specular_tint = read_finite(&mut reader, "specular tint")?;
    let roughness = read_finite(&mut reader, "roughness")?;
    let anisotropic = read_finite(&mut reader, "anisotropic")?;
    let anisotropic_rotation = read_finite(&mut reader, "anisotropic rotation")?;
    let sheen = read_finite(&mut reader, "sheen")?;
    let sheen_tint = read_finite(&mut reader, "sheen tint")?;
    let clearcoat = read_finite(&mut reader, "clearcoat")?;
    let clearcoat_roughness = read_finite(&mut reader, "clearcoat roughness")?;
    let opacity_ior = read_finite(&mut reader, "opacity IOR")?;
    let opacity = read_finite(&mut reader, "opacity")?;
    let opacity_roughness = read_finite(&mut reader, "opacity roughness")?;
    let emission = read_color_f32(&mut reader, "emission")?;
    let revision = if version == 2 {
        PhysicallyBasedMaterialRevision::V2 {
            alpha: read_finite(&mut reader, "alpha")?,
        }
    } else {
        PhysicallyBasedMaterialRevision::V1
    };
    reader.skip_remaining()?;
    warn_checksum(data, &chunk, &[], "physically based material", warnings)?;
    Ok(PhysicallyBasedMaterialRecord {
        revision,
        base_color,
        brdf,
        subsurface,
        subsurface_scattering_color,
        subsurface_scattering_radius,
        metallic,
        specular,
        specular_tint,
        roughness,
        anisotropic,
        anisotropic_rotation,
        sheen,
        sheen_tint,
        clearcoat,
        clearcoat_roughness,
        opacity_ior,
        opacity,
        opacity_roughness,
        emission,
    })
}

fn parse_legacy_rdk_material_instance_id(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    payload_range: Range<usize>,
) -> Result<Option<Uuid>, FramingError> {
    match classify_rdk_material_payload(ctx, data, payload_range)? {
        RdkMaterialPayload::Compatibility(instance_id) => Ok(instance_id),
        RdkMaterialPayload::CallbackOwned => Ok(None),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum RdkMaterialPayload {
    Compatibility(Option<Uuid>),
    CallbackOwned,
}

fn classify_rdk_material_payload(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    payload_range: Range<usize>,
) -> Result<RdkMaterialPayload, FramingError> {
    let mut reader = BoundedReader::new(data, payload_range.start, payload_range.end)?;
    if reader.i32()? != 2 {
        return Err(FramingError::unsupported(
            payload_range.start,
            "legacy RDK material userdata version is unsupported",
        ));
    }
    let length_offset = reader.position();
    let length = reader.i32()?;
    if !(0..=1024).contains(&length) {
        return Err(FramingError::InvalidLength {
            offset: length_offset,
            value: length.into(),
        });
    }
    if length == 0 {
        reader.skip_remaining()?;
        return Ok(RdkMaterialPayload::Compatibility(None));
    }
    let xml = reader.take(usize::try_from(length).map_err(|_| {
        FramingError::structural(reader.position(), "XML length exceeds address space")
    })?)?;
    reader.skip_remaining()?;

    // The legacy writer omits the UTF-8 terminator that ON_XMLUserData::Write
    // includes. This distinguishes the compatibility carrier from callback-
    // owned RDK XML, which remains opaque in CADIR.
    if xml.last() == Some(&0) {
        return Ok(RdkMaterialPayload::CallbackOwned);
    }

    let xml = std::str::from_utf8(xml).map_err(|_| {
        FramingError::structural(payload_range.start, "legacy RDK XML is not UTF-8")
    })?;
    let document = ctx
        .parse_xml(xml, "Rhino legacy RDK XML tree")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error.into();
            };
            FramingError::structural(
                payload_range.start,
                format!("legacy RDK XML is malformed: {error}"),
            )
        })?;
    let root = document.root_element();
    if root.tag_name().name() != "xml" {
        return Err(FramingError::structural(
            payload_range.start,
            "legacy RDK XML root is not xml",
        ));
    }
    let render_data = root
        .children()
        .find(|node| node.is_element() && node.tag_name().name() == "render-content-manager-data")
        .ok_or_else(|| {
            FramingError::structural(
                payload_range.start,
                "legacy RDK XML has no render-content-manager-data element",
            )
        })?;
    let material = render_data
        .children()
        .find(|node| node.is_element() && node.tag_name().name() == "material")
        .ok_or_else(|| {
            FramingError::structural(
                payload_range.start,
                "legacy RDK XML has no material element",
            )
        })?;
    let instance_id = material.attribute("instance-id").ok_or_else(|| {
        FramingError::structural(
            payload_range.start,
            "legacy RDK material has no instance-id attribute",
        )
    })?;
    let instance_id = Uuid::from_text(instance_id).ok_or_else(|| {
        FramingError::structural(
            payload_range.start,
            "legacy RDK material instance-id is not a UUID",
        )
    })?;
    Ok(RdkMaterialPayload::Compatibility(
        (!instance_id.is_nil()).then_some(instance_id),
    ))
}

fn rdk_material_records(
    userdata: &[UserdataDescriptor],
) -> impl DoubleEndedIterator<Item = &ClassUserdata> {
    userdata_records(
        userdata,
        RDK_CLASS,
        RDK_USERDATA,
        UserdataSource::StatedOrNone(RDK_APPLICATION),
    )
}

fn find_rdk_material_userdata<'a, U, T>(
    records: impl Iterator<Item = &'a ClassUserdata>,
    mut parse: impl FnMut(Range<usize>) -> Result<U, FramingError>,
    mut accept: impl FnMut(Result<U, FramingError>) -> Option<T>,
) -> Result<Option<T>, CodecError> {
    for value in records {
        let result = crate::loss::admit_non_resource(parse(value.payload_range.clone()))
            .map_err(crate::container::framing_error)?;
        if let Some(found) = accept(result) {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

fn legacy_rdk_material_instance_id(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    userdata: &[UserdataDescriptor],
) -> Result<Option<Uuid>, CodecError> {
    find_rdk_material_userdata(
        rdk_material_records(userdata).rev(),
        |range| parse_legacy_rdk_material_instance_id(ctx, data, range),
        |result| result.ok().flatten(),
    )
}

fn rdk_material_userdata_requires_opaque(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    userdata: &[UserdataDescriptor],
) -> Result<bool, CodecError> {
    Ok(find_rdk_material_userdata(
        rdk_material_records(userdata),
        |range| classify_rdk_material_payload(ctx, data, range),
        |result| (!matches!(result, Ok(RdkMaterialPayload::Compatibility(_)))).then_some(()),
    )?
    .is_some())
}

fn wide_string(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(String, Range<usize>), FramingError> {
    let (chunk, mut value) = open_long_chunk(
        data,
        reader.position(),
        reader.end(),
        archive,
        UTF8_STRING_CHUNK,
        "wide-string wrapper is invalid",
    )?;
    let format_offset = value.position();
    let format = value.u8()?;
    let result = match format {
        0 if value.remaining() == 0 => String::new(),
        1 => {
            let bytes = value.take(value.remaining())?;
            let text = std::str::from_utf8(bytes).map_err(|_| {
                FramingError::structural(value.position(), "wide string is not UTF-8")
            })?;
            text.to_owned()
        }
        _ => {
            return Err(FramingError::unsupported(
                format_offset,
                "wide-string format is unsupported",
            ))
        }
    };
    warn_checksum(data, &chunk, &[], "wide string", warnings)?;
    reader.advance_past(&chunk)?;
    Ok((result, chunk.range()))
}

fn class_data(
    data: &[u8],
    record: &Record,
    archive: ArchiveVersion,
    expected: Uuid,
    warnings: &mut Diagnostics,
) -> Result<Range<usize>, FramingError> {
    class_data_with_userdata(data, record, archive, expected, warnings).map(|(range, _)| range)
}

fn class_data_prefix(
    data: &[u8],
    record: &Record,
    archive: ArchiveVersion,
    expected: Uuid,
    warnings: &mut Diagnostics,
) -> Result<Range<usize>, FramingError> {
    let wrapper = chunk_at(data, record.body().start, record.body().end, archive, false)?;
    let class = parse_class_wrapper(
        data,
        wrapper.header_start..wrapper.next_offset(),
        archive,
        warnings,
    )?;
    expect_class(class, record, expected)
}

fn expect_class(
    class: ClassDescriptor,
    record: &Record,
    expected: Uuid,
) -> Result<Range<usize>, FramingError> {
    if class.class_uuid != expected {
        return Err(FramingError::structural(
            record.range.start,
            "table record has the wrong class",
        ));
    }
    Ok(class.class_data_range)
}

fn parse_light_record_attributes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    record: &Record,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<LightAttributesRecord>, FramingError> {
    let mut warnings = Diagnostics::new();
    // discarded-value: the class prefix is checked and skipped; ? states the refusal and its range has no reader
    let _ = class_data_prefix(data, record, archive, LIGHT, &mut warnings)?;
    let wrapper = chunk_at(data, record.body().start, record.body().end, archive, false)?;
    let crate::objects::RecordTrailer {
        attributes_chunk,
        attributes_userdata_body_range,
        ..
    } = crate::objects::walk_record_trailer(
        data,
        wrapper.next_offset(),
        record.body().end,
        archive,
        &crate::objects::TrailerSpec {
            attributes: LIGHT_RECORD_ATTRIBUTES,
            attributes_userdata: LIGHT_RECORD_ATTRIBUTES_USERDATA,
            history: None,
            end: LIGHT_RECORD_END,
            allow_unknown: false,
            label: "light",
        },
    )?;

    let mut attributes = attributes_chunk
        .as_ref()
        .map(|chunk| {
            parse_attributes(
                ctx,
                data,
                chunk.body(),
                chunk.range(),
                archive,
                writer_version,
                &mut warnings,
            )
        })
        .transpose()?;
    let attributes_userdata = attributes_userdata_body_range
        .as_ref()
        .map(|range| parse_attribute_userdata(data, range.clone(), archive, &mut warnings))
        .transpose()?
        .unwrap_or_default();
    let mut userdata_requires_opaque = attributes_userdata
        .iter()
        .any(|descriptor| descriptor.known().is_none());
    if !userdata_requires_opaque {
        for descriptor in userdata_records(
            &attributes_userdata,
            USER_STRING_LIST,
            USER_STRING_LIST,
            UserdataSource::Any,
        ) {
            let warnings_before = warnings.len();
            match parse_user_string_list(
                ctx,
                data,
                descriptor.payload_range.clone(),
                archive,
                &mut warnings,
            ) {
                Ok(_) => {
                    if warnings[warnings_before..]
                        .iter()
                        .any(|warning| warning.code == Some(RhinoLossCode::IntegrityFailure))
                    {
                        userdata_requires_opaque = true;
                        break;
                    }
                }
                Err(error) => {
                    // discarded-value: non-limit userdata error marks the record opaque below
                    let _ = error.unless_limit()?;
                    userdata_requires_opaque = true;
                    break;
                }
            }
        }
    }
    if attributes.is_none() && !attributes_userdata.is_empty() {
        return Err(FramingError::structural(
            record.range.start,
            "light attribute userdata has no attributes owner",
        ));
    }
    if let Some(item) = attributes_chunk.as_ref() {
        let child = attributes
            .as_ref()
            .and_then(|value| value.rendering.as_ref())
            .map(|value| value.range.clone());
        if let Some(note) = checksum_note(data, item, child.as_slice())? {
            warnings.push_coded(RhinoLossCode::IntegrityFailure, note);
        }
    }
    let drain_warnings = |losses: &mut Vec<LossNote>, warnings: Diagnostics| {
        for warning in warnings {
            push_presentation_loss(
                losses,
                warning
                    .code
                    .unwrap_or(RhinoLossCode::ObjectDecodeDiagnostic),
                format_args!(
                    "light record attributes at offset {}: {}",
                    record.range.start, warning.message
                ),
            );
        }
    };
    let Some(attributes) = attributes.as_mut() else {
        drain_warnings(losses, warnings);
        return Ok(None);
    };
    apply_attribute_userdata(
        ctx,
        data,
        attributes,
        &attributes_userdata,
        archive,
        &mut warnings,
    )?;
    let presentation = object_attributes_presentation(
        ctx,
        data,
        attributes,
        &[],
        &attributes_userdata,
        ObjectPresentationSource {
            archive,
            offset: record.range.start,
            uuid: attributes.object_id,
        },
        losses,
    )
    .map_err(FramingError::from)?;
    drain_warnings(losses, warnings);
    Ok(Some(LightAttributesRecord {
        source_offset: cadmpeg_core::decode::u64_from_index(
            attributes_chunk
                .as_ref()
                .map_or(record.range.start, |chunk| chunk.header_start),
        ),
        attributes: presentation,
        userdata_requires_opaque,
    }))
}

fn class_data_with_userdata(
    data: &[u8],
    record: &Record,
    archive: ArchiveVersion,
    expected: Uuid,
    warnings: &mut Diagnostics,
) -> Result<(Range<usize>, Vec<UserdataDescriptor>), FramingError> {
    let (class, userdata) =
        parse_class_wrapper_with_userdata(data, record.body(), archive, warnings)?;
    Ok((expect_class(class, record, expected)?, userdata))
}

/// Gives a record up by stating why in `failure`.
fn state_in(
    failure: &mut (Cause, String),
) -> impl FnOnce(FramingError) -> Result<(), CodecError> + '_ {
    move |error| {
        *failure = (error.cause(), error.to_string());
        Ok(())
    }
}

fn append_file_reference_diagnostics(
    losses: &mut Vec<LossNote>,
    diagnostics: Diagnostics,
    source_offset: usize,
) {
    for diagnostic in diagnostics {
        let code = diagnostic.code.unwrap_or(RhinoLossCode::IntegrityFailure);

        let loss = code.note(format_args!(
            "texture file reference at offset {}: {}",
            source_offset, diagnostic.message
        ));

        losses.push(
            loss.with_provenance(
                SourceProvenance::root(
                    "rhino",
                    cadmpeg_core::decode::u64_from_index(source_offset),
                )
                .with_tag("PRESENTATION/TEXTURE/FILE_REFERENCE"),
            ),
        );
    }
}

fn parse_texture(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
    source_offset: usize,
    losses: &mut Vec<LossNote>,
) -> Result<TextureRecord, FramingError> {
    let (chunk, mut reader, version) = anonymous(data, range.clone(), archive)?;
    if version.0 != 1 || version.1 < 0 {
        return Err(FramingError::unsupported(
            reader.position(),
            "texture version is unsupported",
        ));
    }
    let id = uuid(&mut reader)?;
    let mapping_channel_id = reader.u32()?;
    let legacy_file_path = crate::settings::utf16_deferred(&mut reader)?;
    let enabled = reader.bool()?;
    let texture_type = reader.u32()?;
    let mode = reader.u32()?;
    let minification_filter = reader.u32()?;
    let magnification_filter = reader.u32()?;
    let wrap = [reader.u32()?, reader.u32()?, reader.u32()?];
    let uvw_transform = xform(&mut reader)?;
    let border_color = reader.array()?;
    let transparent_color = reader.array()?;
    let transparency = uuid(&mut reader)?;
    let bump_scale = read_finite_array::<2, FiniteReal>(&mut reader, "bump scale")?;
    let alpha_blend = [
        read_finite(&mut reader, "alpha blend constant")?,
        read_finite(&mut reader, "alpha blend coefficient")?,
        read_finite(&mut reader, "alpha blend coefficient")?,
        read_finite(&mut reader, "alpha blend coefficient")?,
        read_finite(&mut reader, "alpha blend coefficient")?,
    ];
    let rgb_blend_constant = reader.array()?;
    let rgb_blend = read_finite_array::<4, FiniteReal>(&mut reader, "RGB blend coefficient")?;
    let blend_order = reader.i32()?;
    let mut file_reference_range = None;
    let file_reference = if version.1 >= 1 {
        let mut diagnostics = Diagnostics::new();
        let value = match crate::instances::file_reference(
            ctx,
            data,
            &mut reader,
            archive,
            &mut diagnostics,
        ) {
            Ok(value) => value,
            Err(error) => {
                if !crate::loss::PartError::is_limit(&error) {
                    append_file_reference_diagnostics(losses, diagnostics, source_offset);
                }
                return Err(error);
            }
        };
        file_reference_range = Some(value.source_range.clone());
        append_file_reference_diagnostics(losses, diagnostics, value.source_range.start);
        Some(TextureFileReference {
            full_path: value.full_path,
            relative_path: value.relative_path,
            referenced_byte_count: value.content_hash.byte_count,
            hash_time: value.content_hash.hash_time,
            content_time: value.content_hash.content_time,
            name_sha1: lower_hex(&value.content_hash.name_sha1),
            content_sha1: lower_hex(&value.content_hash.content_sha1),
            path_status: value.path_status,
            embedded_file_uuid: value.embedded_file_id.map(|id| format!("{id}")),
        })
    } else {
        None
    };
    let legacy_file_path = legacy_file_path.admit(ctx, "Rhino texture legacy path")?;
    let treat_as_linear = (version.1 >= 2).then(|| reader.bool()).transpose()?;
    reader.skip_remaining()?;
    let mut warnings = Diagnostics::new();
    warn_checksum(
        data,
        &chunk,
        file_reference_range.as_slice(),
        "texture",
        &mut warnings,
    )?;
    push_integrity_warnings(losses, warnings, "texture", source_offset);
    Ok(TextureRecord {
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        source_uuid: (!id.is_nil()).then(|| format!("{id}")),
        mapping_channel_id,
        legacy_file_path,
        enabled,
        texture_type,
        mode,
        minification_filter,
        magnification_filter,
        wrap,
        uvw_transform,
        border_color: (border_color).into(),
        transparent_color: (transparent_color).into(),
        transparency_texture_uuid: (!transparency.is_nil()).then(|| format!("{transparency}")),
        bump_scale,
        alpha_blend,
        rgb_blend_constant: (rgb_blend_constant).into(),
        rgb_blend,
        blend_order,
        file_reference,
        treat_as_linear,
    })
}

fn texture_array(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    losses: &mut Vec<LossNote>,
    warnings: &mut Diagnostics,
) -> Result<(Vec<TextureRecord>, Range<usize>), FramingError> {
    let (chunk, mut values, version) = open_versioned_anonymous(
        data,
        reader.position(),
        reader.end(),
        archive,
        "texture array is not anonymous",
    )?;
    if version.0 != 1 || version.1 < 0 {
        return Err(FramingError::unsupported(
            values.position(),
            "texture array version is unsupported",
        ));
    }
    let count = values.checked_count(1, 1 << 16)?;
    let mut textures = Vec::new();
    let mut item_ranges = Vec::new();
    for _ in 0..count {
        let object = chunk_at(data, values.position(), values.end(), archive, false)?;
        require_long(&object, object.typecode)?;
        let class = parse_class_wrapper(
            data,
            object.header_start..object.next_offset(),
            archive,
            warnings,
        )?;
        if class.class_uuid != TEXTURE {
            return Err(FramingError::structural(
                values.position(),
                "texture array item has the wrong class",
            ));
        }
        item_ranges.push(object.range());
        textures.push(parse_texture(
            ctx,
            data,
            class.class_data_range,
            archive,
            object.header_start,
            losses,
        )?);
        values.advance_past(&object)?;
    }
    values.skip_remaining()?;
    warn_checksum(data, &chunk, &item_ranges, "texture array", warnings)?;
    reader.advance_past(&chunk)?;
    Ok((textures, chunk.range()))
}

#[derive(Clone, Copy)]
enum LegacyTextureKind {
    Bitmap,
    Bump,
    Environment,
}

impl LegacyTextureKind {
    fn texture_type(self) -> u32 {
        match self {
            Self::Bitmap => 1,
            Self::Bump => 2,
            Self::Environment => 86,
        }
    }
}

fn parse_v2_v3_texture(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    reader: &mut BoundedReader<'_>,
    source_offset: usize,
    kind: LegacyTextureKind,
) -> Result<Option<TextureRecord>, FramingError> {
    let legacy_file_path =
        crate::settings::utf16_retained(ctx, reader, "Rhino V2/V3 texture path")?;
    let mode = reader.i32()?;
    let _obsolete_index = reader.i32()?;
    let bump_scale = if matches!(kind, LegacyTextureKind::Bump) {
        [FiniteReal::ZERO, read_finite(reader, "legacy bump scale")?]
    } else {
        [FiniteReal::ZERO, FiniteReal::ONE]
    };
    if legacy_file_path.is_empty() {
        return Ok(None);
    }
    Ok(Some(TextureRecord {
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        source_uuid: None,
        mapping_channel_id: 1,
        legacy_file_path,
        enabled: true,
        texture_type: kind.texture_type(),
        mode: if mode == 2 { 2 } else { 1 },
        minification_filter: 1,
        magnification_filter: 1,
        wrap: [0, 0, 0],
        uvw_transform: [
            [
                FiniteReal::ONE,
                FiniteReal::ZERO,
                FiniteReal::ZERO,
                FiniteReal::ZERO,
            ],
            [
                FiniteReal::ZERO,
                FiniteReal::ONE,
                FiniteReal::ZERO,
                FiniteReal::ZERO,
            ],
            [
                FiniteReal::ZERO,
                FiniteReal::ZERO,
                FiniteReal::ONE,
                FiniteReal::ZERO,
            ],
            [
                FiniteReal::ZERO,
                FiniteReal::ZERO,
                FiniteReal::ZERO,
                FiniteReal::ONE,
            ],
        ],
        border_color: ([255, 255, 255, 255]).into(),
        transparent_color: ([255, 255, 255, 255]).into(),
        transparency_texture_uuid: None,
        bump_scale,
        alpha_blend: [
            FiniteReal::ONE,
            FiniteReal::ONE,
            FiniteReal::ONE,
            FiniteReal::ZERO,
            FiniteReal::ZERO,
        ],
        rgb_blend_constant: ([0, 0, 0, 0]).into(),
        rgb_blend: [
            FiniteReal::ONE,
            FiniteReal::ONE,
            FiniteReal::ZERO,
            FiniteReal::ZERO,
        ],
        blend_order: 0,
        file_reference: None,
        treat_as_linear: None,
    }))
}

fn parse_v2_v3_material(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    range: Range<usize>,
    source_offset: usize,
    physically_based: Option<PhysicallyBasedMaterialRecord>,
) -> Result<MaterialRecord, FramingError> {
    let mut reader = BoundedReader::new(data, range.start, range.end)?;
    let packed_version = reader.u8()?;
    if packed_version >> 4 != 1 {
        return Err(FramingError::unsupported(
            range.start,
            "V2/V3 material version is unsupported",
        ));
    }
    let minor = i32::from(packed_version & 0x0f);
    let ambient = reader.array()?;
    let diffuse = reader.array()?;
    let emission = reader.array()?;
    let specular = reader.array()?;
    let shine = read_finite(&mut reader, "shine")?;
    let transparency = read_finite(&mut reader, "transparency")?;
    reader.skip(4)?;
    let _obsolete_wire_color = reader.array::<4>()?;
    reader.skip(20)?;

    let mut textures = Vec::new();
    if let Some(texture) =
        parse_v2_v3_texture(ctx, &mut reader, source_offset, LegacyTextureKind::Bitmap)?
    {
        textures.push(texture);
    }
    if let Some(texture) =
        parse_v2_v3_texture(ctx, &mut reader, source_offset, LegacyTextureKind::Bump)?
    {
        textures.push(texture);
    }
    if let Some(texture) = parse_v2_v3_texture(
        ctx,
        &mut reader,
        source_offset,
        LegacyTextureKind::Environment,
    )? {
        textures.push(texture);
    }

    let archive_index = reader.i32()?;
    let plugin = uuid(&mut reader)?;
    let file_name = named(&crate::settings::utf16_retained(
        ctx,
        &mut reader,
        "Rhino V2/V3 material file name",
    )?);
    let name = crate::settings::utf16_retained(ctx, &mut reader, "Rhino V2/V3 material name")?;
    let (id, reflection, transparent, index_of_refraction) = if minor >= 1 {
        (
            uuid(&mut reader)?,
            reader.array()?,
            reader.array()?,
            read_finite(&mut reader, "index of refraction")?,
        )
    } else {
        (
            Uuid::nil(),
            [255, 255, 255, 0],
            [255, 255, 255, 0],
            FiniteReal::ONE,
        )
    };
    reader.skip_remaining()?;
    Ok(MaterialRecord {
        id: presentation_record_id("material", id, format_args!("record-{source_offset}")),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        archive_index: Some(archive_index),
        source_uuid: (!id.is_nil()).then(|| format!("{id}")),
        name,
        file_name,
        plugin_uuid: format!("{plugin}"),
        ambient: (ambient).into(),
        diffuse: (diffuse).into(),
        emission: (emission).into(),
        specular: (specular).into(),
        reflection: (reflection).into(),
        transparent: (transparent).into(),
        index_of_refraction,
        reflectivity: FiniteReal::ZERO,
        shine,
        transparency,
        textures,
        channels: Vec::new(),
        shareable: false,
        disable_lighting: false,
        fresnel: MaterialFresnelSlot(None),
        rdk_instance_uuid: None,
        diffuse_texture_alpha_transparency: None,
        physically_based,
    })
}

struct MaterialParseInput {
    range: Range<usize>,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    source_offset: usize,
    physically_based: Option<PhysicallyBasedMaterialRecord>,
}

fn parse_material(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    input: MaterialParseInput,
    losses: &mut Vec<LossNote>,
) -> Result<MaterialRecord, FramingError> {
    let MaterialParseInput {
        range,
        archive,
        writer_version,
        source_offset,
        physically_based,
    } = input;
    if matches!(archive, ArchiveVersion::V2 | ArchiveVersion::V3) {
        return parse_v2_v3_material(ctx, data, range, source_offset, physically_based);
    }
    let framed = data.get(range.start).copied() == Some(0);
    let mut warnings = Diagnostics::new();
    let (mut reader, outer_chunk, component, minor, modern, component_range) = if framed {
        let (chunk, mut reader, version) = anonymous(data, range.clone(), archive)?;
        if version.0 != 1 || version.1 < 0 {
            return Err(FramingError::unsupported(
                reader.position(),
                "material version is unsupported",
            ));
        }
        let (component, component_range) =
            component(ctx, data, &mut reader, archive, &mut warnings)?;
        (
            reader,
            Some(chunk),
            component,
            6,
            true,
            Some(component_range),
        )
    } else {
        let mut outer = BoundedReader::new(data, range.start, range.end)?;
        if outer.u8()? != 0x20 {
            return Err(FramingError::unsupported(
                range.start,
                "legacy material outer version is unsupported",
            ));
        }
        let chunk = chunk_at(data, outer.position(), outer.end(), archive, false)?;
        let mut reader = BoundedReader::new(data, chunk.body().start, chunk.body().end)?;
        let version = (reader.i32()?, reader.i32()?);
        if version.0 != 1 || version.1 < 0 {
            return Err(FramingError::unsupported(
                reader.position(),
                "legacy material version is unsupported",
            ));
        }
        let id = uuid(&mut reader)?;
        let index = reader.i32()?;
        let name = crate::settings::utf16_retained(ctx, &mut reader, "Rhino material name")?;
        (
            reader,
            None,
            Component {
                index: Some(index),
                id,
                name,
            },
            version.1,
            false,
            None,
        )
    };
    let plugin = uuid(&mut reader)?;
    let ambient = reader.array()?;
    let diffuse = reader.array()?;
    let emission = reader.array()?;
    let specular = reader.array()?;
    let reflection = reader.array()?;
    let mut transparent = reader.array()?;
    // A pre-2009 writer stores a bogus [128, 128, 128] transparent color that
    // the diffuse color replaces. Without a stamp the stored color stands, so
    // the emitted color rests on the missing stamp - but only where the two
    // readings disagree. Where diffuse already equals the stored color, both
    // readings give the same IR and nothing was substituted.
    if !modern && transparent[..3] == [128, 128, 128] {
        if writer_version.is_some_and(|version| version < 200_912_010) {
            transparent = diffuse;
        } else if writer_version.is_none() && diffuse != transparent {
            losses.push(RhinoLossCode::SourceWriterStampUnverified.note(format_args!("legacy material at offset {source_offset} kept its stored transparent color instead of the pre-2009 diffuse substitution because the archive has no writer-version stamp")));
        }
    }
    let index_of_refraction = read_finite(&mut reader, "index of refraction")?;
    let reflectivity = read_finite(&mut reader, "reflectivity")?;
    let shine = read_finite(&mut reader, "shine")?;
    let transparency = read_finite(&mut reader, "transparency")?;
    let (textures, textures_range) =
        texture_array(ctx, data, &mut reader, archive, losses, &mut warnings)?;
    let file_name = if !modern && minor >= 1 {
        named(&crate::settings::utf16_retained(
            ctx,
            &mut reader,
            "Rhino material file name",
        )?)
    } else {
        None
    };
    let mut channels = Vec::new();
    if minor >= 2 || modern {
        let count = reader.checked_count(20, 1 << 16)?;
        for _ in 0..count {
            channels.push(MaterialChannelRecord {
                source_uuid: uuid(&mut reader)?.to_string(),
                channel: reader.i32()?,
            });
        }
    }
    let shareable = if minor >= 3 || modern {
        reader.bool_with_writer_version(writer_version)?
    } else {
        false
    };
    let disable_lighting = if minor >= 3 || modern {
        reader.bool_with_writer_version(writer_version)?
    } else {
        false
    };
    let fresnel = if minor >= 4 || modern {
        Some(MaterialFresnelSettings {
            reflections: reader.bool_with_writer_version(writer_version)?,
            reflection_glossiness: read_finite(&mut reader, "reflection glossiness")?,
            refraction_glossiness: read_finite(&mut reader, "refraction glossiness")?,
            index_of_refraction: read_finite(&mut reader, "Fresnel index")?,
        })
    } else {
        None
    };
    let rdk = if minor >= 5 || modern {
        Some(uuid(&mut reader)?)
    } else {
        None
    };
    let alpha = if minor >= 6 || modern {
        Some(reader.bool_with_writer_version(writer_version)?)
    } else {
        None
    };
    reader.skip_remaining()?;
    if let Some(outer_chunk) = outer_chunk {
        let mut excluded = Vec::new();
        if let Some(component_range) = component_range {
            excluded.push(component_range);
        }
        excluded.push(textures_range);
        warn_checksum(data, &outer_chunk, &excluded, "material", &mut warnings)?;
    }
    push_integrity_warnings(losses, warnings, "material", source_offset);
    Ok(MaterialRecord {
        id: presentation_record_id(
            "material",
            component.id,
            format_args!("record-{source_offset}"),
        ),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        archive_index: component.index,
        source_uuid: (!component.id.is_nil()).then(|| format!("{}", component.id)),
        name: component.name,
        file_name,
        plugin_uuid: format!("{plugin}"),
        ambient: (ambient).into(),
        diffuse: (diffuse).into(),
        emission: (emission).into(),
        specular: (specular).into(),
        reflection: (reflection).into(),
        transparent: (transparent).into(),
        index_of_refraction,
        reflectivity,
        shine,
        transparency,
        textures,
        channels,
        shareable,
        disable_lighting,
        fresnel: MaterialFresnelSlot(fresnel),
        rdk_instance_uuid: rdk.filter(|id| !id.is_nil()).map(|id| format!("{id}")),
        diffuse_texture_alpha_transparency: alpha,
        physically_based,
    })
}

fn parse_group(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    range: Range<usize>,
    source_offset: usize,
) -> Result<GroupRecord, FramingError> {
    let mut reader = BoundedReader::new(data, range.start, range.end)?;
    let packed = reader.u8()?;
    if packed >> 4 != 1 {
        return Err(FramingError::unsupported(
            range.start,
            "group version is unsupported",
        ));
    }
    let index = reader.i32()?;
    let name = crate::settings::utf16_retained(ctx, &mut reader, "Rhino group name")?;
    let id = if packed & 0x0f >= 1 {
        Some(uuid(&mut reader)?)
    } else {
        None
    };
    reader.skip_remaining()?;
    let id = id.unwrap_or_else(Uuid::nil);
    Ok(GroupRecord {
        id: presentation_record_id("group", id, format_args!("index-{index}")),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        archive_index: index,
        source_uuid: (!id.is_nil()).then(|| format!("{id}")),
        name,
        links: Vec::new(),
    })
}

#[cfg(test)]
fn separate_repeated_ids(losses: &mut Vec<LossNote>, kind: &str, rows: Vec<(&mut String, u64)>) {
    try_separate_repeated_ids(losses, kind, rows)
        .expect("repeated presentation id count fits usize");
}

fn try_separate_repeated_ids(
    losses: &mut Vec<LossNote>,
    kind: &str,
    rows: Vec<(&mut String, u64)>,
) -> Result<(), CodecError> {
    let mut seen = HashSet::new();
    let mut separated = 0_usize;
    for (order, (id, source_offset)) in rows.into_iter().enumerate() {
        if !seen.insert(id.clone()) {
            *id = format!("{id}-source-offset-{source_offset:016x}-record-{order:06}");
            separated = separated
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("repeated presentation id count overflow"))?;
        }
    }
    if separated != 0 {
        push_presentation_loss(
            losses,
            RhinoLossCode::DuplicateRecordResolved,
            format_args!(
                "{separated} repeated {kind} source identities were disambiguated by source offset; first record owns the identity key"
            ),
        );
    }
    Ok(())
}

fn parse_light(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    range: Range<usize>,
    scale: MillimeterScale,
    source_offset: usize,
    link_order: Option<usize>,
) -> Result<LightRecord, FramingError> {
    let mut reader = BoundedReader::new(data, range.start, range.end)?;
    let packed = reader.u8()?;
    if packed >> 4 != 1 {
        return Err(FramingError::unsupported(
            range.start,
            "light version is unsupported",
        ));
    }
    let enabled = reader.i32()? != 0;
    let style = reader.i32()?;
    let intensity = read_finite(&mut reader, "light intensity")?;
    let watts = read_finite(&mut reader, "light watts")?;
    let ambient = reader.array()?;
    let diffuse = reader.array()?;
    let specular = reader.array()?;
    let direction = finite3(&mut reader, "light direction")?;
    let mut location = finite3(&mut reader, "light location")?;
    let spot_angle_degrees = read_finite(&mut reader, "spot angle")?;
    let mut spot_exponent = read_finite(&mut reader, "spot exponent")?;
    let mut attenuation = finite3(&mut reader, "light attenuation")?;
    let shadow_intensity = read_finite(&mut reader, "shadow intensity")?;
    let index = reader.i32()?;
    let id = uuid(&mut reader)?;
    let name = crate::settings::utf16_retained(ctx, &mut reader, "Rhino light name")?;
    let mut length = [FiniteReal::ZERO; 3];
    let mut width = [FiniteReal::ZERO; 3];
    if packed & 0x0f >= 1 {
        length = finite3(&mut reader, "light length")?;
        width = finite3(&mut reader, "light width")?;
    }
    let hotspot = if packed & 0x0f >= 2 {
        read_finite(&mut reader, "light hotspot")?.get()
    } else {
        let value = (1.0 - spot_exponent.get() / 128.0).clamp(0.0, 1.0);
        spot_exponent = FiniteReal::ZERO;
        value
    };
    reader.skip_remaining()?;
    for vector in [&mut location, &mut length, &mut width] {
        for value in vector {
            *value = scaled_framing_coordinate(value.get(), scale, range.start, "light geometry")?;
        }
    }
    let factor = scale.value();
    for (power, index) in [(1, 1), (2, 2)] {
        let coeff = &mut attenuation[index];
        let divisor = factor.powi(power);
        *coeff = FiniteReal::new(coeff.get() / divisor).ok_or_else(|| {
            FramingError::structural(range.start, "scaled light attenuation is invalid")
        })?;
    }
    let mut links = Vec::new();
    if let Some(order) = link_order {
        let link = crate::records::object_record_id(order).to_string();

        links.push(link);
    }
    Ok(LightRecord {
        id: presentation_record_id("light", id, format_args!("record-{source_offset}")),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        source_uuid: format!("{id}"),
        archive_index: index,
        name,
        enabled,
        style,
        intensity,
        watts,
        ambient: (ambient).into(),
        diffuse: (diffuse).into(),
        specular: (specular).into(),
        direction,
        location,
        spot_angle_degrees,
        spot_exponent,
        attenuation,
        shadow_intensity,
        length,
        width,
        hotspot,
        attributes: None,
        links,
    })
}

fn segments(reader: &mut BoundedReader<'_>) -> Result<Vec<SourceLinetypeSegment>, FramingError> {
    let mut values = Vec::new();
    settings::read_linetype_segments(reader, |length, segment_type| {
        values.push(SourceLinetypeSegment {
            length,
            segment_type,
        });
    })?;
    Ok(values)
}

fn parse_linetype(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
    binding: UnitBinding,
    source_offset: usize,
    warnings: &mut Diagnostics,
) -> Result<LinetypeRecord, PatternTransferError> {
    let (chunk, mut reader, version) = anonymous(data, range.clone(), archive)?;
    let mut style = settings::LinetypeStyle::default();
    let mut taper = Vec::new();
    let mut component_range = None;
    let (component, values) = if version.0 == 1 && version.1 >= 0 {
        let index = reader.i32()?;
        let name = crate::settings::utf16_retained(ctx, &mut reader, "Rhino legacy linetype name")?;
        let values = segments(&mut reader)?;
        let id = if version.1 >= 1 {
            uuid(&mut reader)?
        } else {
            Uuid::nil()
        };
        (
            Component {
                index: Some(index),
                id,
                name,
            },
            values,
        )
    } else if version.0 == 2 && version.1 >= 0 {
        let (component, range) = component(ctx, data, &mut reader, archive, warnings)?;
        component_range = Some(range);
        let values = segments(&mut reader)?;
        let mut finite = true;
        style = settings::read_linetype_style(&mut reader, version.1, |[first, second]| {
            match (FiniteReal::new(first), FiniteReal::new(second)) {
                (Some(first), Some(second)) => taper.push([first, second]),
                _ => finite = false,
            }
        })?;
        if !finite {
            return Err(FramingError::structural(
                reader.position(),
                "linetype taper is not finite",
            )
            .into());
        }
        (component, values)
    } else {
        return Err(FramingError::unsupported(
            reader.position(),
            "linetype version is unsupported",
        )
        .into());
    };
    reader.skip_remaining()?;
    warn_checksum(
        data,
        &chunk,
        component_range.as_slice(),
        "linetype",
        warnings,
    )?;
    let mut segments = Vec::new();
    for segment in values {
        let length_millimeters = if style.always_model_distance {
            let scale = pattern_document_scale(binding)?;
            scaled_framing_coordinate(
                segment.length.get(),
                scale,
                source_offset,
                "model-distance linetype segment",
            )?
        } else {
            segment.length
        };
        segments.push(LinetypeSegment {
            length_millimeters,
            segment_type: segment.segment_type,
        });
    }
    let id = component.id;
    Ok(LinetypeRecord {
        id: presentation_record_id("linetype", id, format_args!("record-{source_offset}")),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        archive_index: component.index,
        source_uuid: (!id.is_nil()).then(|| format!("{id}")),
        name: component.name,
        segments,
        line_cap: style.line_cap,
        line_join: style.line_join,
        width: style.width,
        width_units: style.width_units,
        taper_points: taper,
        always_model_distance: style.always_model_distance,
    })
}

fn hatch_line_v5(reader: &mut BoundedReader<'_>) -> Result<SourceHatchLine, FramingError> {
    let version_offset = reader.position();
    let packed = reader.u8()?;
    if packed >> 4 != 1 {
        return Err(FramingError::unsupported(
            version_offset,
            "hatch-line version is unsupported",
        ));
    }
    hatch_line_fields(reader)
}

fn hatch_line_fields(reader: &mut BoundedReader<'_>) -> Result<SourceHatchLine, FramingError> {
    let angle_radians = read_finite(reader, "hatch-line angle")?;
    let base = [
        read_finite(reader, "hatch-line base")?,
        read_finite(reader, "hatch-line base")?,
    ];
    let offset = [
        read_finite(reader, "hatch-line offset")?,
        read_finite(reader, "hatch-line offset")?,
    ];
    let count = reader.checked_count(8, 1 << 16)?;
    let mut dashes = Vec::new();
    for _ in 0..count {
        dashes.push(read_finite(reader, "hatch dash")?);
    }
    Ok(SourceHatchLine {
        angle_radians,
        base,
        offset,
        dashes,
    })
}

fn hatch_pattern_scale(
    settings: Option<HatchPatternDistanceSettings>,
    binding: UnitBinding,
) -> Result<MillimeterScale, PatternTransferError> {
    match settings.map(|settings| settings.pattern_unit_system) {
        None | Some(0) => pattern_document_scale(binding),
        Some(code) => StandardUnit::from_value(i32::from(code))
            .map(MillimeterScale::from)
            .ok_or(PatternTransferError::UnsupportedHatchUnit(code)),
    }
}

impl SourceHatchLine {
    fn into_millimeters(
        mut self,
        scale: MillimeterScale,
        source_offset: usize,
    ) -> Result<HatchLineRecord, FramingError> {
        for value in self
            .base
            .iter_mut()
            .chain(self.offset.iter_mut())
            .chain(self.dashes.iter_mut())
        {
            *value = scaled_framing_coordinate(value.get(), scale, source_offset, "hatch line")?;
        }
        Ok(HatchLineRecord {
            angle_radians: self.angle_radians,
            base_millimeters: self.base,
            offset_millimeters: self.offset,
            dashes_millimeters: self.dashes,
        })
    }
}

fn parse_hatch_pattern(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
    binding: UnitBinding,
    source_offset: usize,
    warnings: &mut Diagnostics,
) -> Result<HatchPatternRecord, PatternTransferError> {
    let modern = data.get(range.start).copied() == Some(0);
    let mut distance_settings = None;
    let (component, fill_type, description, lines) = if modern {
        let (outer_chunk, mut reader, version) = anonymous(data, range, archive)?;
        if version.0 != 1 || version.1 < 0 {
            return Err(FramingError::unsupported(
                reader.position(),
                "hatch-pattern version is unsupported",
            )
            .into());
        }
        let (component, component_range) = component(ctx, data, &mut reader, archive, warnings)?;
        let fill_type = reader.i32()?;
        let description =
            crate::settings::utf16_retained(ctx, &mut reader, "Rhino hatch description")?;
        let chunk = chunk_at(data, reader.position(), reader.end(), archive, false)?;
        let mut line_reader = BoundedReader::new(data, chunk.body().start, chunk.body().end)?;
        let count = line_reader.checked_count(1, 1 << 16)?;
        let mut lines = Vec::new();
        let mut line_ranges = Vec::new();
        for _ in 0..count {
            let line = chunk_at(
                data,
                line_reader.position(),
                line_reader.end(),
                archive,
                false,
            )?;
            let mut payload = BoundedReader::new(data, line.body().start, line.body().end)?;
            let version = (payload.i32()?, payload.i32()?);
            if version.0 != 1 || version.1 < 0 {
                return Err(FramingError::unsupported(
                    payload.position(),
                    "hatch-line version is unsupported",
                )
                .into());
            }
            lines.push(hatch_line_fields(&mut payload)?);
            payload.skip_remaining()?;
            warn_checksum(data, &line, &[], "hatch line", warnings)?;
            line_ranges.push(line.range());
            line_reader.advance_past(&line)?;
        }
        line_reader.skip_remaining()?;
        warn_checksum(data, &chunk, &line_ranges, "hatch lines", warnings)?;
        reader.advance_past(&chunk)?;
        if archive.value() >= 90 {
            distance_settings = Some(HatchPatternDistanceSettings {
                pattern_unit_system: reader.u8()?,
                always_model_distances: reader.bool()?,
            });
        }
        reader.skip_remaining()?;
        warn_checksum(
            data,
            &outer_chunk,
            &[component_range, chunk.range()],
            "hatch pattern",
            warnings,
        )?;
        (component, fill_type, description, lines)
    } else {
        let mut reader = BoundedReader::new(data, range.start, range.end)?;
        let packed = reader.u8()?;
        if packed >> 4 != 1 {
            return Err(FramingError::unsupported(
                range.start,
                "legacy hatch-pattern version is unsupported",
            )
            .into());
        }
        let index = reader.i32()?;
        let fill_type = reader.i32()?;
        let name = crate::settings::utf16_retained(ctx, &mut reader, "Rhino hatch name")?;
        let description =
            crate::settings::utf16_retained(ctx, &mut reader, "Rhino hatch description")?;
        let count_offset = reader.position();
        let count = if fill_type == 1 { reader.i32()? } else { 0 };
        let count = usize::try_from(count)
            .map_err(|_| FramingError::structural(count_offset, "negative hatch-line count"))?;
        if count > 1 << 16 {
            return Err(
                FramingError::unsupported(count_offset, "hatch-line count exceeds limit").into(),
            );
        }
        let mut lines = Vec::new();
        for _ in 0..count {
            lines.push(hatch_line_v5(&mut reader)?);
        }
        let id = if packed & 0x0f >= 2 {
            uuid(&mut reader)?
        } else {
            Uuid::nil()
        };
        reader.skip_remaining()?;
        (
            Component {
                index: Some(index),
                id,
                name,
            },
            fill_type,
            description,
            lines,
        )
    };
    let lines = if lines.is_empty() {
        Vec::new()
    } else {
        let scale = hatch_pattern_scale(distance_settings, binding)?;
        let mut projected = Vec::new();
        for line in lines {
            projected.push(line.into_millimeters(scale, source_offset)?);
        }
        projected
    };
    Ok(HatchPatternRecord {
        id: presentation_record_id(
            "hatch_pattern",
            component.id,
            format_args!("record-{source_offset}"),
        ),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        archive_index: component.index,
        source_uuid: (!component.id.is_nil()).then(|| format!("{}", component.id)),
        name: component.name,
        fill_type,
        description,
        lines,
        distance_settings,
    })
}

fn scaled_length(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    label: &str,
) -> Result<FiniteReal, FramingError> {
    read_scaled_length(reader, scale, label)
}

fn named_child_with(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    decode: impl FnOnce(Range<usize>) -> Result<Option<serde_json::Value>, FramingError>,
) -> Result<(serde_json::Value, Range<usize>), FramingError> {
    let offset = reader.position();
    let chunk = long_chunk_at(
        data,
        offset,
        reader.end(),
        archive,
        ANONYMOUS,
        "dimension-style child wrapper is invalid",
    )?;
    let next = chunk.next_offset();
    let byte_len = next
        .checked_sub(offset)
        .ok_or(FramingError::Overflow { offset })?;
    reader.skip(byte_len)?;
    let mut meta = cadmpeg_core::json!({
        "offset": offset,
        "byte_len": byte_len,
        "sha256": lower_hex(&cadmpeg_ir::hash::sha256(&data[offset..next])),
    });
    if !chunk.body().is_empty() {
        if let Some(decoded) = decode(chunk.range())? {
            meta["decoded"] = decoded;
        }
    }
    Ok((meta, chunk.range()))
}

fn parse_dimstyle_text_mask(
    data: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
) -> Result<Option<serde_json::Value>, FramingError> {
    let (_, mut reader, version) = anonymous(data, range, archive)?;
    if version.0 != 1 || version.1 < 0 {
        return Err(FramingError::unsupported(
            reader.position(),
            "text-mask version is unsupported",
        ));
    }
    if reader.remaining() == 0 {
        return Ok(None);
    }
    let draw_mask = reader.bool()?;
    let mask_type = reader.i32()?;
    let mask_color: [u8; 4] = reader.array()?;
    let mask_border = read_finite(&mut reader, "text mask border")?;
    let mask_frame = (version.1 >= 1).then(|| reader.i32()).transpose()?;
    reader.skip_remaining()?;
    let mut value = cadmpeg_core::json!({
        "draw_mask": draw_mask,
        "mask_type": mask_type,
        "mask_color": mask_color,
        "mask_border": mask_border,
    });
    if let Some(frame) = mask_frame {
        value["mask_frame"] = cadmpeg_core::json!(frame);
    }
    Ok(Some(value))
}

fn parse_dimstyle_length_value(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
) -> Result<serde_json::Value, FramingError> {
    let (chunk, mut body, (major, minor)) = open_versioned_anonymous(
        data,
        reader.position(),
        reader.end(),
        archive,
        "length-value wrapper is invalid",
    )?;
    if major != 1 || minor < 0 {
        return Err(FramingError::unsupported(
            body.position(),
            "length-value version is unsupported",
        ));
    }
    let length = read_finite(&mut body, "length value")?;
    let unit_chunk = chunk_at(data, body.position(), body.end(), archive, false)?;
    let (_, mut unit_reader, unit_version) = anonymous(data, unit_chunk.range(), archive)?;
    if unit_version.0 != 1 || unit_version.1 < 0 {
        return Err(FramingError::unsupported(
            unit_reader.position(),
            "unit-system version is unsupported",
        ));
    }
    let unit_system = unit_reader.u32()?;
    let meters_per_unit = read_finite(&mut unit_reader, "length-value meters per unit")?;
    let custom_unit_name =
        crate::settings::utf16_retained(ctx, &mut unit_reader, "Rhino length-value unit name")?;
    unit_reader.skip_remaining()?;
    body.advance_past(&unit_chunk)?;
    let context_angle_unit = body.i32()?;
    let context_locale_id = body.i32()?;
    let length_as_string =
        crate::settings::utf16_retained(ctx, &mut body, "Rhino length value text")?;
    let string_format = (minor >= 1).then(|| body.i32()).transpose()?;
    body.skip_remaining()?;
    reader.advance_past(&chunk)?;
    let mut value = cadmpeg_core::json!({
        "length": length,
        "unit_system": unit_system,
        "context_angle_unit": context_angle_unit,
        "context_locale_id": context_locale_id,
        "text": length_as_string,
    });
    if unit_system == 11 {
        value["meters_per_unit"] = cadmpeg_core::json!(meters_per_unit);
        value["custom_unit_name"] = cadmpeg_core::json!(custom_unit_name);
    }
    if let Some(fmt) = string_format {
        value["string_format"] = cadmpeg_core::json!(fmt);
    }
    Ok(value)
}

fn parse_dimstyle_scale_value(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
) -> Result<Option<serde_json::Value>, FramingError> {
    let (_, mut reader, version) = anonymous(data, range, archive)?;
    if version.0 != 1 || version.1 < 0 {
        return Err(FramingError::unsupported(
            reader.position(),
            "scale-value version is unsupported",
        ));
    }
    if reader.remaining() == 0 {
        return Ok(None);
    }
    let left_to_right_scale = read_finite(&mut reader, "left-to-right scale")?;
    let right_to_left_scale = read_finite(&mut reader, "right-to-left scale")?;
    let context_locale_id = reader.i32()?;
    let context_length_unit = reader.i32()?;
    let context_angle_unit = reader.i32()?;
    let scale_as_string =
        crate::settings::utf16_retained(ctx, &mut reader, "Rhino scale value text")?;
    let left_length = parse_dimstyle_length_value(ctx, data, &mut reader, archive)?;
    let right_length = parse_dimstyle_length_value(ctx, data, &mut reader, archive)?;
    let string_format_preference = (version.1 >= 1).then(|| reader.i32()).transpose()?;
    reader.skip_remaining()?;
    let mut value = cadmpeg_core::json!({
        "left_to_right_scale": left_to_right_scale,
        "right_to_left_scale": right_to_left_scale,
        "context_locale_id": context_locale_id,
        "context_length_unit": context_length_unit,
        "context_angle_unit": context_angle_unit,
        "text": scale_as_string,
        "left_length": left_length,
        "right_length": right_length,
    });
    if let Some(pref) = string_format_preference {
        value["string_format_preference"] = cadmpeg_core::json!(pref);
    }
    Ok(Some(value))
}

const DIMSTYLE_NO_ARROW_BLOCK_UUIDS_MAX_VERSION: i64 = 2_348_833_437;

#[derive(Clone, Copy)]
struct DimStyleControlsInput<'a> {
    ctx: &'a cadmpeg_core::decode::DecodeContext<'a>,
    data: &'a [u8],
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    scale: MillimeterScale,
    minor: i32,
}

fn dimension_style_controls(
    input: DimStyleControlsInput<'_>,
    reader: &mut BoundedReader<'_>,
    child_ranges: &mut Vec<Range<usize>>,
    warnings: &mut Diagnostics,
) -> Result<DimensionControlEntries, FramingError> {
    let DimStyleControlsInput {
        ctx,
        data,
        archive,
        writer_version,
        scale,
        minor,
    } = input;
    let mut values = DimensionControlEntries::default();
    macro_rules! put {
        ($name:literal, $value:expr) => {{
            values.insert_with($name, || Ok(cadmpeg_core::json!($value)))?;
        }};
    }
    put!("legacy_override_parent_count", reader.u32()?);
    let overrides = reader.bool()?;
    put!("has_field_overrides", overrides);
    if overrides {
        let count = reader.checked_count(1, 1 << 16)?;
        let mut bits = Vec::new();
        for bit in reader.take(count)? {
            bits.push(serde_json::Value::from(*bit));
        }
        values.insert_with("field_override_bits", || Ok(serde_json::Value::Array(bits)))?;
    }
    put!("tolerance_format", reader.u32()?);
    put!("tolerance_resolution", reader.i32()?);
    put!("tolerance_upper", read_finite(reader, "upper tolerance")?);
    put!("tolerance_lower", read_finite(reader, "lower tolerance")?);
    put!(
        "tolerance_height_scale",
        read_finite(reader, "tolerance height scale")?
    );
    put!(
        "baseline_spacing_mm",
        scaled_length(reader, scale, "baseline spacing")?
    );
    put!("draw_text_mask_legacy", reader.bool()?);
    put!("mask_fill_type_legacy", reader.u32()?);
    put!("mask_color_legacy", reader.array::<4>()?);
    put!("dimension_scale", read_finite(reader, "dimension scale")?);
    put!("dimension_scale_source", reader.i32()?);
    let source = uuid(reader)?;
    put!(
        "source_dimension_style_uuid",
        (!source.is_nil()).then(|| format!("{source}"))
    );
    put!("color_sources", reader.array::<4>()?);
    put!(
        "colors",
        [
            reader.array::<4>()?,
            reader.array()?,
            reader.array()?,
            reader.array()?
        ]
    );
    put!("plot_color_sources", reader.array::<4>()?);
    put!(
        "plot_colors",
        [
            reader.array::<4>()?,
            reader.array()?,
            reader.array()?,
            reader.array()?
        ]
    );
    put!("plot_weight_sources", reader.array::<2>()?);
    put!(
        "extension_line_plot_weight_mm",
        read_finite(reader, "extension plot weight")?
    );
    put!(
        "dimension_line_plot_weight_mm",
        read_finite(reader, "dimension plot weight")?
    );
    put!(
        "fixed_extension_length_mm",
        scaled_length(reader, scale, "fixed extension length")?
    );
    put!("fixed_extension_length_enabled", reader.bool()?);
    put!(
        "text_rotation_radians",
        read_finite(reader, "text rotation")?
    );
    put!("alternate_tolerance_resolution", reader.i32()?);
    put!(
        "tolerance_text_height_fraction",
        read_finite(reader, "tolerance text fraction")?
    );
    put!("suppress_arrow_1", reader.bool()?);
    put!("suppress_arrow_2", reader.bool()?);
    put!("text_move_leader", reader.i32()?);
    put!("arc_length_symbol", reader.i32()?);
    put!(
        "stack_text_height_fraction",
        read_finite(reader, "stack text fraction")?
    );
    put!("stack_format", reader.u32()?);
    put!(
        "alternate_rounding",
        read_finite(reader, "alternate rounding")?
    );
    put!("rounding", read_finite(reader, "rounding")?);
    put!("angular_rounding", read_finite(reader, "angular rounding")?);
    put!("alternate_zero_suppression", reader.u32()?);
    put!("obsolete_tolerance_zero_suppression", reader.u32()?);
    put!("zero_suppression", reader.u32()?);
    put!("angular_zero_suppression", reader.u32()?);
    put!("alternate_below", reader.bool()?);
    put!("arrow_types", [reader.u32()?, reader.u32()?, reader.u32()?]);
    if minor == 0
        && archive == ArchiveVersion::V6
        && writer_version
            .is_some_and(|version| version <= DIMSTYLE_NO_ARROW_BLOCK_UUIDS_MAX_VERSION)
    {
        return Ok(values);
    }
    put!(
        "arrow_block_uuids",
        [
            format!("{}", uuid(reader)?),
            format!("{}", uuid(reader)?),
            format!("{}", uuid(reader)?)
        ]
    );
    if minor >= 1 {
        put!("obsolete_leader_content_type", reader.u32()?);
        put!("obsolete_text_vertical_alignment", reader.u32()?);
        put!("obsolete_leader_vertical_alignment", reader.u32()?);
        put!("leader_content_angle_style", reader.u32()?);
        put!("leader_curve_type", reader.u32()?);
        put!(
            "leader_content_angle_radians",
            read_finite(reader, "leader content angle")?
        );
        put!("leader_has_landing", reader.bool()?);
        put!(
            "leader_landing_length_mm",
            scaled_length(reader, scale, "leader landing length")?
        );
        put!("obsolete_text_horizontal_alignment", reader.u32()?);
        put!("obsolete_leader_horizontal_alignment", reader.u32()?);
        put!("draw_forward", reader.bool()?);
        put!("signed_ordinate", reader.bool()?);
        let (scale_value, range) = named_child_with(data, reader, archive, |range| {
            parse_dimstyle_scale_value(ctx, data, range, archive)
        })?;
        child_ranges.push(range);
        put!("scale_value", scale_value);
        put!("unit_system", reader.u32()?);
    }
    if minor >= 2 {
        let (font_characteristics, range) = named_child_with(data, reader, archive, |range| {
            let (_, body, _) = anonymous(data, range.clone(), archive)?;
            if body.remaining() == 0 {
                return Ok(None);
            }
            let mut sub = BoundedReader::new(data, range.start, range.end)?;
            let (font, _) = parse_font(ctx, data, &mut sub, archive, writer_version, warnings)?;
            Ok(Some(
                cadmpeg_core::serde_erase::json::to_value(&font).map_err(|error| {
                    FramingError::structural(range.start, format!("font JSON: {error}"))
                })?,
            ))
        })?;
        child_ranges.push(range);
        put!("font_characteristics", font_characteristics);
    }
    if minor >= 3 {
        let (text_mask, range) = named_child_with(data, reader, archive, |range| {
            parse_dimstyle_text_mask(data, range, archive)
        })?;
        child_ranges.push(range);
        put!("text_mask", text_mask);
    }
    if minor >= 4 {
        for name in [
            "dimension_text_location",
            "radial_text_location",
            "text_vertical_alignment",
            "text_horizontal_alignment",
            "leader_text_vertical_alignment",
            "leader_text_horizontal_alignment",
            "text_orientation",
            "leader_text_orientation",
            "dimension_text_orientation",
            "radial_text_orientation",
            "dimension_text_angle_style",
            "radial_text_angle_style",
        ] {
            values.insert_with(name, || Ok(cadmpeg_core::json!(reader.u32()?)))?;
        }
        put!("text_underlined", reader.bool()?);
    }
    if minor >= 5 {
        put!("dimension_length_unit", reader.u32()?);
        put!("alternate_dimension_length_unit", reader.u32()?);
    }
    if minor >= 6 {
        put!("dimension_length_display", reader.u32()?);
        put!("alternate_dimension_length_display", reader.u32()?);
    }
    if minor >= 7 {
        put!("center_mark_style", reader.u32()?);
    }
    if minor >= 8 {
        put!("force_dimension_line", reader.bool()?);
        put!("text_fit", reader.u32()?);
        put!("arrow_fit", reader.u32()?);
    }
    if minor >= 9 {
        put!("decimal_separator", reader.u32()?);
    }
    if minor >= 10 {
        put!("use_kerning", reader.bool()?);
    }
    if minor >= 11 {
        put!("line_space_scale", read_finite(reader, "line-space scale")?);
    }
    reader.skip_remaining()?;
    Ok(values)
}

fn parse_v5_dimension_style_extra(
    data: &[u8],
    extra: &ClassUserdata,
    archive: ArchiveVersion,
    scale: MillimeterScale,
    warnings: &mut Diagnostics,
) -> Result<V5DimensionStyleExtraRecord, FramingError> {
    let (chunk, mut reader, version) = anonymous(data, extra.payload_range.clone(), archive)?;
    if version.0 != 1 || version.1 < 0 {
        let pos = reader.position();
        let version_offset = pos
            .checked_sub(8)
            .ok_or(FramingError::Overflow { offset: pos })?;
        return Err(FramingError::unsupported(
            version_offset,
            "V5 dimension-style extra version is unsupported",
        ));
    }
    let parent_style_uuid = uuid(&mut reader)?;
    let byte_count = reader.checked_count(1, MAX_DIMSTYLE_EXTRA_FIELDS)?;
    let mut valid_fields = Vec::new();
    for value in reader.take(byte_count)? {
        valid_fields.push(*value != 0);
    }
    let tolerance_style = reader.i32()?;
    let tolerance_resolution = reader.i32()?;
    let tolerance_upper_value = read_finite(&mut reader, "tolerance upper value")?;
    let tolerance_lower_value = read_finite(&mut reader, "tolerance lower value")?;
    let tolerance_height_scale = read_finite(&mut reader, "tolerance height scale")?;
    let baseline_spacing_mm = scaled_length(&mut reader, scale, "baseline spacing")?;
    let (draw_text_mask, mask_color_source, mask_color) = if version.1 >= 1 {
        (reader.bool()?, reader.i32()?, reader.array()?)
    } else {
        (false, 0, [255, 255, 255, 0])
    };
    let (dimension_scale, dimension_scale_source) = if version.1 >= 2 {
        (read_finite(&mut reader, "dimension scale")?, reader.i32()?)
    } else {
        (FiniteReal::ONE, 0)
    };
    let source_style_uuid = if version.1 >= 3 {
        uuid(&mut reader)?
    } else {
        Uuid::nil()
    };
    reader.skip_remaining()?;
    warn_checksum(data, &chunk, &[], "V5 dimension-style extra", warnings)?;
    Ok(V5DimensionStyleExtraRecord {
        parent_style_uuid: (!parent_style_uuid.is_nil()).then(|| format!("{parent_style_uuid}")),
        valid_fields,
        tolerance_style,
        tolerance_resolution,
        tolerance_upper_value,
        tolerance_lower_value,
        tolerance_height_scale,
        baseline_spacing_mm,
        draw_text_mask,
        mask_color_source,
        mask_color: (mask_color).into(),
        dimension_scale,
        dimension_scale_source,
        source_style_uuid: (!source_style_uuid.is_nil()).then(|| format!("{source_style_uuid}")),
    })
}

fn parse_v5_dimension_style(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    range: Range<usize>,
    scale: MillimeterScale,
    source_offset: usize,
    extra: Option<V5DimensionStyleExtraRecord>,
) -> Result<DimensionStyleRecord, FramingError> {
    let mut reader = BoundedReader::new(data, range.start, range.end)?;
    let packed = reader.u8()?;
    let major = packed >> 4;
    let minor = packed & 0x0f;
    if major != 1 {
        return Err(FramingError::unsupported(
            range.start,
            "V5 dimension-style version is unsupported",
        ));
    }
    let archive_index = reader.i32()?;
    let name = crate::settings::utf16_retained(ctx, &mut reader, "Rhino V5 dimension name")?;
    let extension_line_extension_mm =
        scaled_length(&mut reader, scale, "extension-line extension")?;
    let extension_line_offset_mm = scaled_length(&mut reader, scale, "extension-line offset")?;
    let arrow_size_mm = scaled_length(&mut reader, scale, "arrow size")?;
    let center_mark_size_mm = scaled_length(&mut reader, scale, "center-mark size")?;
    let text_gap_mm = scaled_length(&mut reader, scale, "text gap")?;
    let text_display_mode = reader.u32()?;
    let arrow_type = reader.i32()?;
    let angular_units = reader.i32()?;
    let length_format = reader.u32()?;
    let angle_format = reader.u32()?;
    let length_resolution = reader.i32()?;
    let angle_resolution = reader.i32()?;
    let text_style_index = reader.i32()?;
    let text_height_mm = if minor >= 1 {
        scaled_length(&mut reader, scale, "text height")?.get()
    } else {
        scale.value()
    };
    let mut controls = DimensionControlEntries::default();
    controls.insert_with("v5_version", || {
        Ok(cadmpeg_core::json!({ "major": major, "minor": minor }))
    })?;
    controls.insert_with("v5_arrow_type", || Ok(cadmpeg_core::json!(arrow_type)))?;
    controls.insert_with("v5_angular_units", || {
        Ok(cadmpeg_core::json!(angular_units))
    })?;
    let (
        length_factor,
        alternate_enabled,
        alternate_length_factor,
        alternate_length_format,
        alternate_length_resolution,
        prefix,
        suffix,
        alternate_prefix,
        alternate_suffix,
    ) = if minor >= 2 {
        let length_factor = read_finite(&mut reader, "length factor")?;
        let prefix =
            crate::settings::utf16_retained(ctx, &mut reader, "Rhino V5 dimension prefix")?;
        let suffix =
            crate::settings::utf16_retained(ctx, &mut reader, "Rhino V5 dimension suffix")?;
        let alternate_enabled = reader.bool()?;
        let alternate_length_factor = read_finite(&mut reader, "alternate length factor")?;
        let alternate_length_format = reader.u32()?;
        let alternate_length_resolution = reader.i32()?;
        let alternate_angle_format = reader.u32()?;
        let alternate_angle_resolution = reader.i32()?;
        let alternate_prefix = crate::settings::utf16_retained(
            ctx,
            &mut reader,
            "Rhino V5 dimension alternate prefix",
        )?;
        let alternate_suffix = crate::settings::utf16_retained(
            ctx,
            &mut reader,
            "Rhino V5 dimension alternate suffix",
        )?;
        let unused = reader.u32()?;
        controls.insert_with("v5_length_factor", || {
            Ok(cadmpeg_core::json!(length_factor))
        })?;
        controls.insert_with("v5_alternate_angle_format", || {
            Ok(cadmpeg_core::json!(alternate_angle_format))
        })?;
        controls.insert_with("v5_alternate_angle_resolution", || {
            Ok(cadmpeg_core::json!(alternate_angle_resolution))
        })?;
        controls.insert_with("v5_unused", || Ok(cadmpeg_core::json!(unused)))?;
        (
            length_factor,
            alternate_enabled,
            alternate_length_factor,
            alternate_length_format,
            alternate_length_resolution,
            prefix,
            suffix,
            alternate_prefix,
            alternate_suffix,
        )
    } else {
        (
            FiniteReal::ONE,
            false,
            FiniteReal::ONE,
            0,
            2,
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        )
    };
    let id = if minor >= 3 {
        uuid(&mut reader)?
    } else {
        Uuid::nil()
    };
    let dimension_line_extension_mm = if minor >= 4 {
        scaled_length(&mut reader, scale, "dimension-line extension")?
    } else {
        FiniteReal::ZERO
    };
    let (
        leader_arrow_size_mm,
        leader_arrow_type,
        suppress_extension_line_1,
        suppress_extension_line_2,
    ) = if minor >= 5 {
        (
            scaled_length(&mut reader, scale, "leader arrow size")?.get(),
            reader.i32()?,
            reader.bool()?,
            reader.bool()?,
        )
    } else {
        (scale.value(), 0, false, false)
    };
    reader.skip_remaining()?;
    controls.insert_with("v5_leader_arrow_type", || {
        Ok(cadmpeg_core::json!(leader_arrow_type))
    })?;
    Ok(DimensionStyleRecord {
        id: presentation_record_id(
            "dimension_style",
            id,
            format_args!("record-{source_offset}"),
        ),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        archive_index: Some(archive_index),
        source_uuid: (!id.is_nil()).then(|| format!("{id}")),
        name,
        extension_line_extension_mm,
        extension_line_offset_mm,
        arrow_size_mm,
        leader_arrow_size_mm,
        center_mark_size_mm,
        text_gap_mm,
        text_height_mm,
        text_display_mode,
        angle_format,
        length_format,
        angle_resolution,
        length_resolution,
        text_style_index,
        length_factor,
        alternate_enabled,
        alternate_length_factor,
        alternate_length_format,
        alternate_length_resolution,
        prefix,
        suffix,
        alternate_prefix,
        alternate_suffix,
        dimension_line_extension_mm,
        suppress_extension_line_1,
        suppress_extension_line_2,
        details: DimensionStyleDetails::V5 { controls, extra },
    })
}

#[derive(Clone, Copy)]
pub(crate) struct DimensionStyleStamp {
    pub(crate) archive: ArchiveVersion,
    pub(crate) writer_version: Option<i64>,
}

fn parse_dimension_style(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    range: Range<usize>,
    stamp: DimensionStyleStamp,
    scale: MillimeterScale,
    source_offset: usize,
    warnings: &mut Diagnostics,
) -> Result<DimensionStyleRecord, FramingError> {
    let DimensionStyleStamp {
        archive,
        writer_version,
    } = stamp;
    let (chunk, mut reader, version) = anonymous(data, range.clone(), archive)?;
    if version.0 != 1 || version.1 < 0 {
        return Err(FramingError::unsupported(
            reader.position(),
            "dimension-style version is unsupported",
        ));
    }
    let (component, component_range) = component(ctx, data, &mut reader, archive, warnings)?;
    let extension_line_extension_mm =
        scaled_length(&mut reader, scale, "extension-line extension")?;
    let extension_line_offset_mm = scaled_length(&mut reader, scale, "extension-line offset")?;
    let arrow_size_mm = scaled_length(&mut reader, scale, "arrow size")?;
    let leader_arrow_size_mm = scaled_length(&mut reader, scale, "leader arrow size")?.get();
    let center_mark_size_mm = scaled_length(&mut reader, scale, "center-mark size")?;
    let text_gap_mm = scaled_length(&mut reader, scale, "text gap")?;
    let text_height_mm = scaled_length(&mut reader, scale, "text height")?.get();
    let text_display_mode = reader.u32()?;
    let angle_format = reader.u32()?;
    let length_format = reader.u32()?;
    let angle_resolution = reader.i32()?;
    let length_resolution = reader.i32()?;
    let text_style_index = reader.i32()?;
    let length_factor = read_finite(&mut reader, "length factor")?;
    let alternate_enabled = reader.bool()?;
    let alternate_length_factor = read_finite(&mut reader, "alternate length factor")?;
    let alternate_length_format = reader.u32()?;
    let alternate_length_resolution = reader.i32()?;
    let prefix = crate::settings::utf16_retained(ctx, &mut reader, "Rhino dimension prefix")?;
    let suffix = crate::settings::utf16_retained(ctx, &mut reader, "Rhino dimension suffix")?;
    let alternate_prefix =
        crate::settings::utf16_retained(ctx, &mut reader, "Rhino dimension alternate prefix")?;
    let alternate_suffix =
        crate::settings::utf16_retained(ctx, &mut reader, "Rhino dimension alternate suffix")?;
    let dimension_line_extension_mm =
        scaled_length(&mut reader, scale, "dimension-line extension")?;
    let suppress_extension_line_1 = reader.bool()?;
    let suppress_extension_line_2 = reader.bool()?;
    let parent = uuid(&mut reader)?;
    let mut child_ranges = vec![component_range];
    let controls = dimension_style_controls(
        DimStyleControlsInput {
            ctx,
            data,
            archive,
            writer_version,
            scale,
            minor: version.1,
        },
        &mut reader,
        &mut child_ranges,
        warnings,
    )?;
    warn_checksum(data, &chunk, &child_ranges, "dimension style", warnings)?;
    Ok(DimensionStyleRecord {
        id: presentation_record_id(
            "dimension_style",
            component.id,
            format_args!("record-{source_offset}"),
        ),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        archive_index: component.index,
        source_uuid: (!component.id.is_nil()).then(|| format!("{}", component.id)),
        name: component.name,
        extension_line_extension_mm,
        extension_line_offset_mm,
        arrow_size_mm,
        leader_arrow_size_mm,
        center_mark_size_mm,
        text_gap_mm,
        text_height_mm,
        text_display_mode,
        angle_format,
        length_format,
        angle_resolution,
        length_resolution,
        text_style_index,
        length_factor,
        alternate_enabled,
        alternate_length_factor,
        alternate_length_format,
        alternate_length_resolution,
        prefix,
        suffix,
        alternate_prefix,
        alternate_suffix,
        dimension_line_extension_mm,
        suppress_extension_line_1,
        suppress_extension_line_2,
        details: DimensionStyleDetails::Modern {
            parent_style_uuid: (!parent.is_nil()).then(|| format!("{parent}")),
            controls,
        },
    })
}

/// Formatting fields explicitly overridden on a per-dimension `ON_DimStyle`
/// override wrapper (bit indices match `ON_DimStyle::field` in
/// `opennurbs_dimensionstyle.h:718-1018`, checked from `Index + 1 = 3` per
/// `opennurbs_dimensionstyle.cpp:2986`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DimStyleOverride {
    pub(crate) text_height_mm: Option<cadmpeg_ir::scalar::PositiveLength>,
    pub(crate) length_resolution: Option<u8>,
    pub(crate) angle_resolution: Option<u8>,
    pub(crate) prefix: Option<String>,
    pub(crate) suffix: Option<String>,
    pub(crate) dimension_scale: Option<cadmpeg_ir::scalar::PositiveReal>,
    pub(crate) rounding: Option<FiniteReal>,
    pub(crate) angular_rounding: Option<FiniteReal>,
    pub(crate) angular_zero_suppression: Option<u32>,
    pub(crate) zero_suppression: Option<u32>,
    pub(crate) unapplied_override_count: usize,
}

pub(crate) fn parse_dimension_style_override(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    range: Range<usize>,
    stamp: DimensionStyleStamp,
    scale: MillimeterScale,
    source_offset: usize,
    warnings: &mut Diagnostics,
) -> Result<DimStyleOverride, FramingError> {
    let record = parse_dimension_style(ctx, data, range, stamp, scale, source_offset, warnings)?;
    let DimensionStyleDetails::Modern { controls, .. } = record.details else {
        return Ok(DimStyleOverride::default());
    };
    if !controls
        .get("has_field_overrides")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return Ok(DimStyleOverride::default());
    }
    let Some(bits) = controls
        .get("field_override_bits")
        .and_then(serde_json::Value::as_array)
    else {
        return Ok(DimStyleOverride::default());
    };
    let mut out = DimStyleOverride::default();
    let bump = |count: &mut usize| -> Result<(), FramingError> {
        *count = count.checked_add(1).ok_or(FramingError::Overflow {
            offset: source_offset,
        })?;
        Ok(())
    };
    for (index, bit) in bits.iter().enumerate() {
        if index < 3 || bit.as_u64().is_none_or(|value| value == 0) {
            continue;
        }
        match index {
            // ON_DimStyle::field::TextHeight
            9 => match cadmpeg_ir::scalar::PositiveLength::new(record.text_height_mm) {
                Some(height) => out.text_height_mm = Some(height),
                None => bump(&mut out.unapplied_override_count)?,
            },
            // ON_DimStyle::field::LengthResolution
            12 => match u8::try_from(record.length_resolution) {
                Ok(decimals) => out.length_resolution = Some(decimals),
                Err(_) => bump(&mut out.unapplied_override_count)?,
            },
            // ON_DimStyle::field::AngleResolution
            14 => match u8::try_from(record.angle_resolution) {
                Ok(decimals) => out.angle_resolution = Some(decimals),
                Err(_) => bump(&mut out.unapplied_override_count)?,
            },
            // ON_DimStyle::field::Prefix
            21 => out.prefix = Some(record.prefix.clone()),
            // ON_DimStyle::field::Suffix
            22 => out.suffix = Some(record.suffix.clone()),
            // ON_DimStyle::field::DimensionScale
            59 => match controls
                .get("dimension_scale")
                .and_then(serde_json::Value::as_f64)
                .and_then(cadmpeg_ir::scalar::PositiveReal::new)
            {
                Some(value) => out.dimension_scale = Some(value),
                None => bump(&mut out.unapplied_override_count)?,
            },
            // ON_DimStyle::field::Round
            71 => match controls
                .get("rounding")
                .and_then(serde_json::Value::as_f64)
                .and_then(FiniteReal::new)
            {
                Some(value) => out.rounding = Some(value),
                None => bump(&mut out.unapplied_override_count)?,
            },
            // ON_DimStyle::field::AngularRound
            72 => match controls
                .get("angular_rounding")
                .and_then(serde_json::Value::as_f64)
                .and_then(FiniteReal::new)
            {
                Some(value) => out.angular_rounding = Some(value),
                None => bump(&mut out.unapplied_override_count)?,
            },
            // ON_DimStyle::field::AngleZeroSuppress
            75 => match controls
                .get("angular_zero_suppression")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
            {
                Some(value) => out.angular_zero_suppression = Some(value),
                None => bump(&mut out.unapplied_override_count)?,
            },
            // ON_DimStyle::field::ZeroSuppress
            76 => match controls
                .get("zero_suppression")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
            {
                Some(value) => out.zero_suppression = Some(value),
                None => bump(&mut out.unapplied_override_count)?,
            },
            _ => bump(&mut out.unapplied_override_count)?,
        }
    }
    Ok(out)
}

fn xform(reader: &mut BoundedReader<'_>) -> Result<[[FiniteReal; 4]; 4], FramingError> {
    let flat = read_finite_array::<16, FiniteReal>(reader, "texture transform")?;
    Ok([
        [flat[0], flat[1], flat[2], flat[3]],
        [flat[4], flat[5], flat[6], flat[7]],
        [flat[8], flat[9], flat[10], flat[11]],
        [flat[12], flat[13], flat[14], flat[15]],
    ])
}

fn finite_rows(rows: [[f64; 4]; 4]) -> Option<[[FiniteReal; 4]; 4]> {
    let mut admitted = [[FiniteReal::ZERO; 4]; 4];
    for (target, value) in admitted
        .iter_mut()
        .flatten()
        .zip(rows.into_iter().flatten())
    {
        *target = FiniteReal::new(value)?;
    }
    Some(admitted)
}

fn parse_embedded_image(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
    source_offset: usize,
) -> Result<EmbeddedImageRecord, FramingError> {
    let mut reader = BoundedReader::new(data, range.start, range.end)?;
    let packed = reader.u8()?;
    if packed >> 4 != 1 {
        return Err(FramingError::unsupported(
            range.start,
            "embedded-image version is unsupported",
        ));
    }
    let file_path = crate::settings::utf16_retained(ctx, &mut reader, "Rhino image path")?;
    let image_crc32 = reader.u32()?;
    let method_offset = reader.position();
    let compression_method = match reader.i32()? {
        0 => EmbeddedImageCompression::Raw,
        1 => EmbeddedImageCompression::Compressed,
        _ => {
            return Err(FramingError::unsupported(
                method_offset,
                "embedded-image compression method is unsupported",
            ));
        }
    };
    let buffer_offset = reader.position();
    let uncompressed_byte_len = u64::from(reader.u32()?);
    match compression_method {
        EmbeddedImageCompression::Raw => {
            if uncompressed_byte_len != 0 {
                let size = usize::try_from(uncompressed_byte_len)
                    .map_err(|_| FramingError::structural(buffer_offset, "image size overflow"))?;
                reader.skip(size)?;
            }
        }
        EmbeddedImageCompression::Compressed => {
            if uncompressed_byte_len != 0 {
                reader.skip(4)?;
                let method_offset = reader.position();
                let method = reader.u8()?;
                if method > 1 {
                    return Err(FramingError::unsupported(
                        method_offset,
                        "embedded-image buffer method is unsupported",
                    ));
                }
                if method == 0 {
                    let size = usize::try_from(uncompressed_byte_len).map_err(|_| {
                        FramingError::structural(buffer_offset, "image size overflow")
                    })?;
                    reader.skip(size)?;
                } else {
                    let chunk = crate::chunks::anonymous_chunk(
                        &reader,
                        archive,
                        "compressed image chunk is invalid",
                    )?;
                    reader.advance_past(&chunk)?;
                }
            }
        }
    }
    let buffer_end = reader.position();
    let source_uuid = if packed & 0x0f >= 1 {
        Some(uuid(&mut reader)?)
    } else {
        None
    };
    let name = if packed & 0x0f >= 1 {
        crate::settings::utf16_retained(ctx, &mut reader, "Rhino image name")?
    } else {
        String::new()
    };
    reader.skip_remaining()?;
    let source_uuid = source_uuid.unwrap_or_else(Uuid::nil);
    let buffer_byte_len = buffer_end
        .checked_sub(buffer_offset)
        .ok_or(FramingError::Overflow {
            offset: buffer_offset,
        })?;
    Ok(EmbeddedImageRecord {
        id: presentation_record_id("image", source_uuid, format_args!("record-{source_offset}")),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        source_uuid: (!source_uuid.is_nil()).then(|| format!("{source_uuid}")),
        name,
        file_path,
        image_crc32,
        compression_method,
        uncompressed_byte_len,
        buffer_offset: cadmpeg_core::decode::u64_from_index(buffer_offset),
        buffer_byte_len: cadmpeg_core::decode::u64_from_index(buffer_byte_len),
        buffer_sha256: lower_hex(&cadmpeg_ir::hash::sha256(&data[buffer_offset..buffer_end])),
    })
}

fn bitmap_buffer(
    expand: crate::mesh::MeshExpand<'_>,
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    budget: &mut crate::mesh::MeshBudget,
    warnings: &mut Diagnostics,
) -> Result<(Range<usize>, usize), FramingError> {
    let start = reader.position();
    let uncompressed_byte_len = crate::mesh::read_compressed_buffer(
        expand,
        reader,
        "Windows bitmap",
        warnings,
        budget,
        archive,
    )
    .map_err(|error| match error {
        crate::geometry_error::GeometryError::UnsupportedVersion { offset, message } => {
            FramingError::unsupported(offset, message)
        }
        crate::geometry_error::GeometryError::Codec(error) => match error {
            CodecError::ResourceLimit(limit) => FramingError::Resource(limit),
            other => FramingError::structural(start, other.to_string()),
        },
        crate::geometry_error::GeometryError::Malformed(error) => error,
    })?
    .map_or(0, |bytes| bytes.len());
    Ok((start..reader.position(), uncompressed_byte_len))
}

struct WindowsBitmapInput {
    range: Range<usize>,
    class_uuid: Uuid,
    archive: ArchiveVersion,
    source_offset: usize,
}

fn parse_windows_bitmap(
    expand: crate::mesh::MeshExpand<'_>,
    data: &[u8],
    input: WindowsBitmapInput,
    budget: &mut crate::mesh::MeshBudget,
    warnings: &mut Diagnostics,
) -> Result<WindowsBitmapRecord, FramingError> {
    let WindowsBitmapInput {
        range,
        class_uuid,
        archive,
        source_offset,
    } = input;
    let mut reader = BoundedReader::new(data, range.start, range.end)?;
    let file_path = if class_uuid == WINDOWS_BITMAP_EX {
        let version_offset = reader.position();
        if reader.u8()? >> 4 != 1 {
            return Err(FramingError::unsupported(
                version_offset,
                "Windows bitmap version is unsupported",
            ));
        }
        crate::settings::utf16_retained(expand.ctx(), &mut reader, "Rhino Windows bitmap path")?
    } else {
        String::new()
    };
    let header_size = reader.i32()?;
    let width_pixels = reader.i32()?;
    let height_pixels = reader.i32()?;
    let planes = reader.u16()?;
    let bits_per_pixel = reader.u16()?;
    let compression = reader.i32()?;
    let image_byte_len = reader.i32()?;
    let pixels_per_meter = [reader.i32()?, reader.i32()?];
    let colors_used = reader.i32()?;
    let important_colors = reader.i32()?;
    if image_byte_len < 0 || colors_used < 0 {
        return Err(FramingError::structural(
            reader.position(),
            "Windows bitmap header is invalid",
        ));
    }
    let palette_color_count = if colors_used != 0 {
        usize::try_from(colors_used).map_err(|_| {
            FramingError::structural(reader.position(), "Windows bitmap palette count overflows")
        })?
    } else {
        match bits_per_pixel {
            1 => 2,
            4 => 16,
            8 => 256,
            _ => 0,
        }
    };
    let palette_byte_len = palette_color_count.checked_mul(4).ok_or_else(|| {
        FramingError::structural(reader.position(), "Windows bitmap palette overflows")
    })?;
    let image_byte_len = usize::try_from(image_byte_len).map_err(|_| {
        FramingError::structural(reader.position(), "Windows bitmap image overflows")
    })?;
    let pixel_buffer_offset = reader.position();
    let pixel_buffer_end = if archive == ArchiveVersion::V1 && class_uuid == WINDOWS_BITMAP {
        let raw_size = palette_byte_len
            .checked_add(image_byte_len)
            .ok_or_else(|| {
                FramingError::structural(pixel_buffer_offset, "Windows bitmap size overflows")
            })?;
        reader.skip(raw_size)?;
        reader.position()
    } else {
        let (first_buffer, first_size) =
            bitmap_buffer(expand, &mut reader, archive, budget, warnings)?;
        let combined_size = palette_byte_len
            .checked_add(image_byte_len)
            .ok_or_else(|| {
                FramingError::structural(first_buffer.start, "Windows bitmap size overflows")
            })?;
        if first_size != combined_size {
            if first_size != palette_byte_len || image_byte_len == 0 {
                return Err(FramingError::structural(
                    first_buffer.start,
                    "Windows bitmap buffer size does not match the header",
                ));
            }
            let (_, second_size) = bitmap_buffer(expand, &mut reader, archive, budget, warnings)?;
            if second_size != image_byte_len {
                return Err(FramingError::structural(
                    reader.position(),
                    "Windows bitmap image buffer size does not match the header",
                ));
            }
        }
        reader.position()
    };
    reader.skip_remaining()?;
    let buffer = &data[pixel_buffer_offset..pixel_buffer_end];
    Ok(WindowsBitmapRecord {
        id: format!("rhino:presentation:windows_bitmap#offset-{source_offset}"),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        class_uuid: format!("{class_uuid}"),
        file_path,
        header_size,
        width_pixels,
        height_pixels,
        planes,
        bits_per_pixel,
        compression,
        image_byte_len: i32::try_from(image_byte_len).map_err(|_| {
            FramingError::structural(reader.position(), "Windows bitmap image exceeds i32")
        })?,
        pixels_per_meter,
        colors_used,
        important_colors,
        pixel_buffer_offset: cadmpeg_core::decode::u64_from_index(pixel_buffer_offset),
        pixel_buffer_byte_len: cadmpeg_core::decode::u64_from_index(buffer.len()),
        pixel_buffer_sha256: lower_hex(&cadmpeg_ir::hash::sha256(buffer)),
    })
}

struct ParsedTextureMapping {
    value: TextureMappingRecord,
    cache_requires_opaque: bool,
}

fn parse_mapping_crc_cache(data: &[u8], payload_range: Range<usize>) -> Result<(), FramingError> {
    let mut reader = BoundedReader::new(data, payload_range.start, payload_range.end)?;
    let version = reader.i32()?;
    if version != 1 {
        return Err(FramingError::unsupported(
            payload_range.start,
            "MappingCRCCache version is unsupported",
        ));
    }
    let _mapping_crc = reader.i32()?;
    reader.skip_remaining()?;
    Ok(())
}

fn parse_texture_mapping(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
    physical_scale: Option<MillimeterScale>,
    source_offset: usize,
    warnings: &mut Diagnostics,
) -> Result<ParsedTextureMapping, FramingError> {
    let (chunk, mut reader, version) = anonymous(data, range.clone(), archive)?;
    if version.0 != 1 || version.1 < 0 {
        return Err(FramingError::unsupported(
            reader.position(),
            "texture-mapping version is unsupported",
        ));
    }
    let id = uuid(&mut reader)?;
    let mapping_type = reader.u32()?;
    let projection = reader.u32()?;
    let mut primitive_transform = xform(&mut reader)?;
    let primitive_transform_units = if let Some(scale) = physical_scale {
        let factor = scale.value();
        for row in &mut primitive_transform {
            for entry in &mut row[..3] {
                *entry = FiniteReal::new(entry.get() / factor).ok_or_else(|| {
                    FramingError::structural(
                        reader.position(),
                        "scaled texture mapping primitive transform is invalid",
                    )
                })?;
            }
        }
        "millimeter"
    } else {
        "file_units"
    };
    let uvw_transform = xform(&mut reader)?;
    let name = crate::settings::utf16_retained(ctx, &mut reader, "Rhino texture mapping name")?;
    let object = chunk_at(data, reader.position(), reader.end(), archive, false)?;
    let (primitive_class_uuid, cache_requires_opaque) = if object.short() {
        (None, false)
    } else {
        let (value, userdata) =
            parse_class_wrapper_with_userdata(data, object.range(), archive, warnings)?;
        let cache_requires_opaque = userdata_records(
            &userdata,
            MAPPING_CRC_CACHE,
            MAPPING_CRC_CACHE,
            UserdataSource::Any,
        )
        .any(|value| parse_mapping_crc_cache(data, value.payload_range.clone()).is_err());
        (Some(format!("{}", value.class_uuid)), cache_requires_opaque)
    };
    reader.advance_past(&object)?;
    let texture_space = if version.1 >= 1 { reader.u32()? } else { 0 };
    let capped = version.1 >= 1 && reader.bool()?;
    let mut parent = BoundedReader::new(data, range.start, range.end)?;
    crate::chunks::finish_anonymous_direct_chunk(
        &mut parent,
        &chunk,
        &reader,
        std::slice::from_ref(&object.range()),
        "texture mapping",
        warnings,
    )?;
    Ok(ParsedTextureMapping {
        value: TextureMappingRecord {
            id: presentation_record_id(
                "texture_mapping",
                id,
                format_args!("record-{source_offset}"),
            ),
            source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
            source_uuid: (!id.is_nil()).then(|| format!("{id}")),
            name,
            mapping_type,
            projection,
            primitive_transform,
            primitive_transform_units,
            uvw_transform,
            primitive_class_uuid,
            texture_space,
            capped,
        },
        cache_requires_opaque,
    })
}

fn rendering_attributes(
    rendering: Option<&settings::RenderingAttributes>,
) -> Result<RenderingAttributesPresentation, FramingError> {
    let Some(rendering) = rendering else {
        return Ok(RenderingAttributesPresentation::default());
    };
    let values = rendering.values.as_ref().map_err(Clone::clone)?;
    Ok(RenderingAttributesPresentation {
        materials: values
            .materials
            .iter()
            .map(|material| RenderingMaterialReference {
                plugin_uuid: material.plugin.to_string(),
                front_material_uuid: material.front.to_string(),
                back_face: material.back_face.map_or_else(
                    RenderingMaterialBackFace::default,
                    |(back, source)| RenderingMaterialBackFace {
                        back_material_uuid: (!back.is_nil()).then(|| back.to_string()),
                        material_source: Some(source),
                    },
                ),
            })
            .collect(),
        mappings: values
            .mappings
            .iter()
            .map(|mapping| RenderingMappingReference {
                plugin_uuid: mapping.plugin.to_string(),
                channels: mapping
                    .channels
                    .iter()
                    .map(|channel| RenderingMappingChannel {
                        mapping_channel_id: channel.mapping_channel_id,
                        mapping_uuid: channel.mapping.to_string(),
                        object_transform: channel.object_transform.and_then(finite_rows),
                    })
                    .collect(),
            })
            .collect(),
        casts_shadows: values.casts_shadows,
        receives_shadows: values.receives_shadows,
        advanced_texture_preview: values.advanced_texture_preview,
    })
}

fn parse_font(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    warnings: &mut Diagnostics,
) -> Result<(FontRecord, Range<usize>), FramingError> {
    let (chunk, mut value, (major, minor)) = open_versioned_anonymous(
        data,
        reader.position(),
        reader.end(),
        archive,
        "font wrapper is invalid",
    )?;
    if major != 1 || minor < 0 {
        return Err(FramingError::unsupported(
            value.position(),
            "font version is unsupported",
        ));
    }
    let characteristics = value.u32()?;
    let (windows_logfont_name, logfont_name_range) =
        wide_string(data, &mut value, archive, warnings)?;
    let mut child_ranges = vec![logfont_name_range];
    let mut font = FontRecord {
        characteristics,
        windows_logfont_name,
        postscript_name: crate::settings::utf16_retained(
            ctx,
            &mut value,
            "Rhino font PostScript name",
        )?,
        ..FontRecord::default()
    };
    if minor >= 1 {
        font.obsolete_description =
            crate::settings::utf16_retained(ctx, &mut value, "Rhino font obsolete description")?;
    }
    if minor >= 2 {
        font.weight = FontWeight::Modern {
            windows: value.i32()?,
            apple: read_finite(&mut value, "Apple font weight trait")?,
        };
    }
    if minor >= 3 {
        font.point_size = Some(read_finite(&mut value, "font point size")?);
        if value.bool_with_writer_version(writer_version)? {
            value.skip(20)?;
        }
    }
    if minor >= 4 {
        font.family_name =
            crate::settings::utf16_retained(ctx, &mut value, "Rhino font family name")?;
    }
    if minor >= 5 {
        font.locale_name =
            crate::settings::utf16_retained(ctx, &mut value, "Rhino font locale name")?;
        font.localized_postscript_name = crate::settings::utf16_retained(
            ctx,
            &mut value,
            "Rhino font localized PostScript name",
        )?;
        font.english_postscript_name =
            crate::settings::utf16_retained(ctx, &mut value, "Rhino font English PostScript name")?;
        font.localized_logfont_name =
            crate::settings::utf16_retained(ctx, &mut value, "Rhino font localized LOGFONT name")?;
        font.english_logfont_name =
            crate::settings::utf16_retained(ctx, &mut value, "Rhino font English LOGFONT name")?;
        font.localized_family_name =
            crate::settings::utf16_retained(ctx, &mut value, "Rhino font localized family name")?;
        font.english_family_name =
            crate::settings::utf16_retained(ctx, &mut value, "Rhino font English family name")?;
        font.localized_face_name =
            crate::settings::utf16_retained(ctx, &mut value, "Rhino font localized face name")?;
        font.english_face_name =
            crate::settings::utf16_retained(ctx, &mut value, "Rhino font English face name")?;
        let (panose, mut bytes, panose_version) =
            anonymous(data, value.position()..value.end(), archive)?;
        if panose_version.0 != 1 || panose_version.1 < 1 {
            return Err(FramingError::unsupported(
                bytes.position(),
                "font PANOSE version is unsupported",
            ));
        }
        font.panose = Some(bytes.array()?.into());
        bytes.skip_remaining()?;
        warn_checksum(data, &panose, &[], "font PANOSE", warnings)?;
        child_ranges.push(panose.range());
        value.advance_past(&panose)?;
    }
    if minor >= 6 {
        font.quartet_member = Some(value.u8()?);
    }
    value.skip_remaining()?;
    warn_checksum(data, &chunk, &child_ranges, "font", warnings)?;
    reader.advance_past(&chunk)?;
    Ok((font, chunk.range()))
}

struct TextStyleParseInput {
    range: Range<usize>,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    apple_runtime: bool,
    source_offset: usize,
}

fn parse_text_style(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    input: TextStyleParseInput,
    losses: &mut Vec<LossNote>,
) -> Result<TextStyleRecord, FramingError> {
    let TextStyleParseInput {
        range,
        archive,
        writer_version,
        apple_runtime,
        source_offset,
    } = input;
    if data.get(range.start).copied() != Some(0) {
        let mut reader = BoundedReader::new(data, range.start, range.end)?;
        let packed = reader.u8()?;
        if packed >> 4 != 1 {
            return Err(FramingError::unsupported(
                range.start,
                "legacy text-style version is unsupported",
            ));
        }
        let index = reader.i32()?;
        let description = crate::settings::utf16_retained(
            ctx,
            &mut reader,
            "Rhino legacy text style description",
        )?;
        let face_bytes = reader.take(128)?;
        let windows_logfont_name = cadmpeg_core::decode::utf16le_lossy_text(face_bytes, 64, true)?;
        let named_description =
            !description.is_empty() && !description.eq_ignore_ascii_case("Default");
        let postscript_name = if named_description
            && (apple_runtime || writer_version.is_some_and(|version| version > 201_802_230))
        {
            description.clone()
        } else {
            if named_description && !apple_runtime && writer_version.is_none() {
                losses.push(RhinoLossCode::SourceWriterStampUnverified.note(format_args!("legacy text style at offset {source_offset} dropped the PostScript font name \"{description}\" because the archive has no writer-version stamp")));
            }
            String::new()
        };
        let mut font = FontRecord {
            windows_logfont_name,
            postscript_name,
            obsolete_description: description.clone(),
            ..FontRecord::default()
        };
        if packed & 0x0f >= 1 {
            let windows = reader.i32()?;
            let italic_offset = reader.position();
            let italic = reader.i32()?;
            if !matches!(italic, 0 | 1) {
                return Err(FramingError::structural(
                    italic_offset,
                    "legacy font italic flag is invalid",
                ));
            }
            let _linefeed_ratio = read_finite(&mut reader, "legacy font linefeed ratio")?;
            font.weight = FontWeight::Legacy {
                windows,
                italic: italic != 0,
            };
        }
        let id = if packed & 0x0f >= 2 {
            uuid(&mut reader)?
        } else {
            Uuid::nil()
        };
        reader.skip_remaining()?;
        return Ok(TextStyleRecord {
            id: presentation_record_id(
                "text_style",
                id,
                format_args!("index-{index}-offset-{source_offset}"),
            ),
            source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
            archive_index: Some(index),
            source_uuid: (!id.is_nil()).then(|| format!("{id}")),
            name: description.clone(),
            font_description: description,
            font,
        });
    }

    let mut warnings = Diagnostics::new();
    let (chunk, mut reader, version) = anonymous(data, range.clone(), archive)?;
    if version.0 != 1 || version.1 < 0 {
        return Err(FramingError::unsupported(
            reader.position(),
            "text-style version is unsupported",
        ));
    }
    let (component, component_range) = component(ctx, data, &mut reader, archive, &mut warnings)?;
    let font_description = if reader.bool_with_writer_version(writer_version)? {
        crate::settings::utf16_retained(ctx, &mut reader, "Rhino text style font description")?
    } else {
        String::new()
    };
    let (font, font_range) = if reader.bool_with_writer_version(writer_version)? {
        let (font, range) = parse_font(
            ctx,
            data,
            &mut reader,
            archive,
            writer_version,
            &mut warnings,
        )?;
        (font, Some(range))
    } else {
        (FontRecord::default(), None)
    };
    let (id, name) = if version.1 >= 1 {
        (
            uuid(&mut reader)?,
            crate::settings::utf16_retained(ctx, &mut reader, "Rhino text style name")?,
        )
    } else {
        (component.id, component.name)
    };
    reader.skip_remaining()?;
    let mut excluded = vec![component_range];
    if let Some(font_range) = font_range {
        excluded.push(font_range);
    }
    warn_checksum(data, &chunk, &excluded, "text style", &mut warnings)?;
    push_integrity_warnings(losses, warnings, "text style", source_offset);
    let index = component.index;
    Ok(TextStyleRecord {
        id: presentation_record_id(
            "text_style",
            id,
            format_args!(
                "{}",
                index.map_or_else(
                    || format!("offset-{source_offset}"),
                    |index| format!("index-{index}-offset-{source_offset}"),
                )
            ),
        ),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        archive_index: index,
        source_uuid: (!id.is_nil()).then(|| format!("{id}")),
        name,
        font_description,
        font,
    })
}

fn unbound_presentation_text(record: &Record, binding: UnitBinding, kind: &str) -> String {
    format!(
        "{}: {kind} record at offset {} was retained as complete source because the document has no physical millimetre binding ({})",
        RhinoLossCode::PresentationRecordDropped.kind(),
        record.range.start,
        binding.label()
    )
}

/// A stored name, where it is not blank.
pub(crate) fn named(name: &str) -> Option<String> {
    (!name.trim().is_empty()).then(|| name.to_owned())
}

pub(crate) struct LayerKey {
    /// The UUID of the layer, where no other layer has it.
    pub(crate) uuid: Option<Uuid>,
    pub(crate) key: String,
}

impl LayerKey {
    pub(crate) fn record_id(&self) -> String {
        format!("rhino:presentation:layer#{}", self.key)
    }
}

pub(crate) fn layer_keys(layers: &[settings::LayerRecord]) -> Vec<LayerKey> {
    let mut seen = HashSet::new();
    layers
        .iter()
        .map(|layer| {
            let id = layer.id.unwrap_or_else(Uuid::nil);
            let had_id = !id.is_nil() && !seen.contains(&id);
            let key = crate::wire::record_key(
                &mut seen,
                id,
                format_args!("index-{}-offset-{}", layer.index, layer.source.range.start),
            );
            LayerKey {
                uuid: had_id.then_some(id),
                key,
            }
        })
        .collect()
}

pub(crate) fn material_diffuse_colors(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    tables: &[crate::records::Table],
) -> Result<HashMap<i32, Option<[u8; 4]>>, CodecError> {
    let mut colors = HashMap::new();
    for table in tables {
        if table.typecode & !0x0000_8000 != MATERIAL_TABLE {
            continue;
        }
        for record in &table.records {
            // Material table records are read and reported in `install`.
            let mut wrapper_warnings = Diagnostics::new();
            let Some((range, _userdata)) = kept(
                class_data_with_userdata(data, record, archive, MATERIAL, &mut wrapper_warnings),
                |_| Ok(()),
            )?
            else {
                continue;
            };
            let material = parse_material(
                ctx,
                data,
                MaterialParseInput {
                    range,
                    archive,
                    writer_version,
                    source_offset: record.range.start,
                    physically_based: None,
                },
                &mut Vec::new(),
            );
            let Some(material) = kept(material, |_| Ok(()))? else {
                continue;
            };
            if let Some(index) = material.archive_index {
                cadmpeg_core::decode::insert_unique(
                    &mut colors,
                    index,
                    material.diffuse.into_inner(),
                );
            }
        }
    }
    Ok(colors)
}

fn presentation_record_id(kind: &str, id: Uuid, fallback: std::fmt::Arguments<'_>) -> String {
    if id.is_nil() {
        format!("rhino:presentation:{kind}#{fallback}")
    } else {
        format!("rhino:presentation:{kind}#{id}")
    }
}

pub(crate) fn install(
    expand: crate::mesh::MeshExpand<'_>,
    token: NativeToken,
    scan: &Scan<'_>,
    ir: &mut CadIr,
) -> Result<NativeInstall, CodecError> {
    let ctx = expand.ctx();
    let mut bitmap_budget = crate::mesh::MeshBudget::new();
    let binding = UnitBinding::from_units(scan.metadata.settings.units.as_ref());
    let physical_scale = binding.neutral_scale();
    let mut groups = Vec::new();
    let mut materials = Vec::new();
    let mut lights = Vec::new();
    let mut linetypes = Vec::new();
    let mut hatch_patterns = Vec::new();
    let mut dimension_styles = Vec::new();
    let mut images = Vec::new();
    let mut windows_bitmaps = Vec::new();
    let mut texture_mappings = Vec::new();
    let mut text_styles = Vec::new();
    let mut layers = Vec::new();
    let mut object_presentation = Vec::new();

    let mut losses = Vec::new();
    let mut opaque_records = Vec::new();
    let mut given_up = Vec::new();
    for table in &scan.tables {
        let table_type = table.typecode & !0x0000_8000;
        for record in &table.records {
            let recognized = matches!(
                table_type,
                GROUP_TABLE
                    | MATERIAL_TABLE
                    | LIGHT_TABLE
                    | LINETYPE_TABLE
                    | HATCH_PATTERN_TABLE
                    | DIMSTYLE_TABLE
                    | BITMAP_TABLE
                    | TEXTURE_MAPPING_TABLE
                    | FONT_TABLE
            );
            let mut parsed = false;
            let mut failure = (Cause::Unreadable, String::new());
            let mut wrapper_warnings = Diagnostics::new();
            let record_losses = losses.len();
            if table_type == GROUP_TABLE {
                if let Some(range) = kept(
                    class_data(
                        scan.data,
                        record,
                        scan.archive,
                        GROUP,
                        &mut wrapper_warnings,
                    ),
                    state_in(&mut failure),
                )? {
                    if let Some(group) = kept(
                        parse_group(ctx, scan.data, range, record.range.start),
                        state_in(&mut failure),
                    )? {
                        groups.push(group);
                        parsed = true;
                    }
                }
            } else if table_type == MATERIAL_TABLE {
                if let Some((range, userdata)) = kept(
                    class_data_with_userdata(
                        scan.data,
                        record,
                        scan.archive,
                        MATERIAL,
                        &mut wrapper_warnings,
                    ),
                    state_in(&mut failure),
                )? {
                    let mut material_requires_opaque = false;
                    if rdk_material_records(&userdata).nth(1).is_some() {
                        push_presentation_loss(
                            &mut losses,
                            RhinoLossCode::DuplicateRecordResolved,
                            format_args!(
                                "material record at offset {} has duplicate RDK userdata; last valid record wins",
                                record.range.start
                            ),
                        );
                    }
                    let legacy_rdk_instance_id =
                        legacy_rdk_material_instance_id(ctx, scan.data, &userdata)?;
                    if rdk_material_userdata_requires_opaque(ctx, scan.data, &userdata)? {
                        material_requires_opaque = true;
                        push_presentation_loss( &mut losses, RhinoLossCode::PresentationRecordDropped, format_args!(
                            "RDK material userdata at offset {} could not be transferred: callback-owned or unsupported payload",
                            record.range.start
                        ));
                    }
                    if let Some(value) = crate::class_wrapper::repeated_userdata(
                        &userdata,
                        PHYSICALLY_BASED_MATERIAL_USERDATA,
                        UserdataSource::StatedOrNone(OPENNURBS6_APPLICATION),
                        format_args!("material record at offset {}", record.range.start),
                        "first serialized record wins",
                    ) {
                        losses.push(value);
                    }
                    let physically_based = if let Some(value) = userdata_records(
                        &userdata,
                        PHYSICALLY_BASED_MATERIAL_USERDATA,
                        PHYSICALLY_BASED_MATERIAL_USERDATA,
                        UserdataSource::StatedOrNone(OPENNURBS6_APPLICATION),
                    )
                    .next()
                    {
                        let mut warnings = Diagnostics::new();
                        let read = kept(
                            parse_physically_based_material(
                                scan.data,
                                value.payload_range.clone(),
                                scan.archive,
                                &mut warnings,
                            ),
                            |error| {
                                material_requires_opaque = true;
                                push_presentation_loss(&mut losses, RhinoLossCode::PresentationRecordDropped, format_args!(
                                "physically based material userdata at offset {} could not be transferred: {error}",
                                record.range.start
                            ));
                                Ok(())
                            },
                        )?;
                        if read.is_some()
                            && push_integrity_warnings(
                                &mut losses,
                                warnings,
                                "physically based material",
                                record.range.start,
                            )
                        {
                            material_requires_opaque = true;
                        }
                        read
                    } else {
                        None
                    };
                    if let Some(mut material) = kept(
                        parse_material(
                            ctx,
                            scan.data,
                            MaterialParseInput {
                                range,
                                archive: scan.archive,
                                writer_version: scan.metadata.properties.writer_version,
                                source_offset: record.range.start,
                                physically_based,
                            },
                            &mut losses,
                        ),
                        state_in(&mut failure),
                    )? {
                        if let Some(instance_id) = legacy_rdk_instance_id {
                            material.plugin_uuid = format!("{UNIVERSAL_RENDER_ENGINE}");
                            material.rdk_instance_uuid = Some(format!("{instance_id}"));
                        }

                        materials.push(material);
                        if material_requires_opaque
                            || losses[record_losses..]
                                .iter()
                                .any(|loss| loss.code == RhinoLossCode::IntegrityFailure.kind())
                        {
                            push_opaque_record(&mut opaque_records, table.typecode, record);
                        }
                        parsed = true;
                    }
                }
            } else if table_type == LIGHT_TABLE {
                let Some(scale) = physical_scale else {
                    given_up.push(give_up_part(
                        ctx,
                        scan.data,
                        TABLE_RECORD_PART,
                        record.range.clone(),
                        Cause::Undecoded,
                        unbound_presentation_text(record, binding, "light"),
                    )?);
                    push_opaque_record(&mut opaque_records, table.typecode, record);
                    continue;
                };
                if let Some(range) = kept(
                    class_data_prefix(
                        scan.data,
                        record,
                        scan.archive,
                        LIGHT,
                        &mut wrapper_warnings,
                    ),
                    state_in(&mut failure),
                )? {
                    if let Some(mut light) = kept(
                        parse_light(ctx, scan.data, range, scale, record.range.start, None),
                        state_in(&mut failure),
                    )? {
                        let attributes = kept(
                            parse_light_record_attributes(
                                ctx,
                                scan.data,
                                record,
                                scan.archive,
                                scan.metadata.properties.writer_version,
                                &mut losses,
                            ),
                            |error| {
                                push_presentation_loss(
                                    &mut losses,
                                    RhinoLossCode::ObjectAttributesDegraded,
                                    format_args!(
                                "light attributes at offset {} could not be transferred: {error}",
                                record.range.start
                            ),
                                );
                                push_opaque_record(&mut opaque_records, table.typecode, record);
                                Ok(())
                            },
                        )?;
                        if let Some(value) = attributes.flatten() {
                            if value.userdata_requires_opaque {
                                push_opaque_record(&mut opaque_records, table.typecode, record);
                            }
                            light.attributes = Some(value);
                        }
                        lights.push(light);
                        parsed = true;
                    }
                }
            } else if table_type == LINETYPE_TABLE {
                if let Some(range) = kept(
                    class_data(
                        scan.data,
                        record,
                        scan.archive,
                        LINETYPE,
                        &mut wrapper_warnings,
                    ),
                    state_in(&mut failure),
                )? {
                    let mut warnings = Diagnostics::new();
                    match parse_linetype(
                        ctx,
                        scan.data,
                        range,
                        scan.archive,
                        binding,
                        record.range.start,
                        &mut warnings,
                    ) {
                        Ok(value) => {
                            if push_integrity_warnings(
                                &mut losses,
                                warnings,
                                "linetype",
                                record.range.start,
                            ) {
                                push_opaque_record(&mut opaque_records, table.typecode, record);
                            }
                            linetypes.push(value);
                        }
                        Err(error) => {
                            let error = pattern_unless_limit(error)?;
                            given_up.push(give_up_part(
                                ctx,
                                scan.data,
                                TABLE_RECORD_PART,
                                record.range.clone(),
                                error.cause(),
                                format_args!(
                                    "{}: linetype record at offset {} was retained as complete source: {error}",
                                    RhinoLossCode::PresentationRecordDropped.kind(),
                                    record.range.start,
                                ),
                            )?);
                            push_opaque_record(&mut opaque_records, table.typecode, record);
                        }
                    }
                    parsed = true;
                }
            } else if table_type == HATCH_PATTERN_TABLE {
                if let Some(range) = kept(
                    class_data(
                        scan.data,
                        record,
                        scan.archive,
                        HATCH_PATTERN,
                        &mut wrapper_warnings,
                    ),
                    state_in(&mut failure),
                )? {
                    let mut warnings = Diagnostics::new();
                    match parse_hatch_pattern(
                        ctx,
                        scan.data,
                        range,
                        scan.archive,
                        binding,
                        record.range.start,
                        &mut warnings,
                    ) {
                        Ok(value) => {
                            if push_integrity_warnings(
                                &mut losses,
                                warnings,
                                "hatch pattern",
                                record.range.start,
                            ) {
                                push_opaque_record(&mut opaque_records, table.typecode, record);
                            }
                            hatch_patterns.push(value);
                        }
                        Err(error) => {
                            let error = pattern_unless_limit(error)?;
                            given_up.push(give_up_part(
                                ctx,
                                scan.data,
                                TABLE_RECORD_PART,
                                record.range.clone(),
                                error.cause(),
                                format_args!(
                                    "{}: hatch pattern record at offset {} was retained as complete source: {error}",
                                    RhinoLossCode::PresentationRecordDropped.kind(),
                                    record.range.start,
                                ),
                            )?);
                            push_opaque_record(&mut opaque_records, table.typecode, record);
                        }
                    }
                    parsed = true;
                }
            } else if table_type == DIMSTYLE_TABLE {
                let Some(scale) = physical_scale else {
                    given_up.push(give_up_part(
                        ctx,
                        scan.data,
                        TABLE_RECORD_PART,
                        record.range.clone(),
                        Cause::Undecoded,
                        unbound_presentation_text(record, binding, "dimension style"),
                    )?);
                    push_opaque_record(&mut opaque_records, table.typecode, record);
                    continue;
                };
                if scan.archive.value() < 60 {
                    let mut extra_requires_opaque = false;
                    if let Some((range, userdata)) = kept(
                        class_data_with_userdata(
                            scan.data,
                            record,
                            scan.archive,
                            V5_DIMSTYLE,
                            &mut wrapper_warnings,
                        ),
                        state_in(&mut failure),
                    )? {
                        if let Some(value) = crate::class_wrapper::repeated_userdata(
                            &userdata,
                            DIMSTYLE_EXTRA,
                            UserdataSource::Any,
                            format_args!("dimension style record at offset {}", record.range.start),
                            "first serialized record wins",
                        ) {
                            losses.push(value);
                        }
                        let extra = userdata_records(
                            &userdata,
                            DIMSTYLE_EXTRA,
                            DIMSTYLE_EXTRA,
                            UserdataSource::Any,
                        )
                        .next();
                        let extra = match extra {
                            Some(value) => {
                                let mut warnings = Diagnostics::new();
                                let read = kept(
                                    parse_v5_dimension_style_extra(
                                        scan.data,
                                        value,
                                        scan.archive,
                                        scale,
                                        &mut warnings,
                                    ),
                                    |error| {
                                        extra_requires_opaque = true;
                                        push_presentation_loss(&mut losses, RhinoLossCode::PresentationRecordDropped, format_args!(
                                "V5 dimension-style userdata at offset {} could not be transferred: {error}",
                                record.range.start
                            ));
                                        Ok(())
                                    },
                                )?;
                                if read.is_some()
                                    && push_integrity_warnings(
                                        &mut losses,
                                        warnings,
                                        "V5 dimension-style userdata",
                                        record.range.start,
                                    )
                                {
                                    extra_requires_opaque = true;
                                }
                                read
                            }
                            None => None,
                        };
                        if let Some(value) = kept(
                            parse_v5_dimension_style(
                                ctx,
                                scan.data,
                                range,
                                scale,
                                record.range.start,
                                extra,
                            ),
                            state_in(&mut failure),
                        )? {
                            dimension_styles.push(value);
                            if extra_requires_opaque {
                                push_opaque_record(&mut opaque_records, table.typecode, record);
                            }
                            parsed = true;
                        }
                    }
                } else if let Some(range) = kept(
                    class_data(
                        scan.data,
                        record,
                        scan.archive,
                        DIMSTYLE,
                        &mut wrapper_warnings,
                    ),
                    state_in(&mut failure),
                )? {
                    let mut warnings = Diagnostics::new();
                    if let Some(value) = kept(
                        parse_dimension_style(
                            ctx,
                            scan.data,
                            range,
                            DimensionStyleStamp {
                                archive: scan.archive,
                                writer_version: scan.metadata.properties.writer_version,
                            },
                            scale,
                            record.range.start,
                            &mut warnings,
                        ),
                        state_in(&mut failure),
                    )? {
                        if push_integrity_warnings(
                            &mut losses,
                            warnings,
                            "dimension style",
                            record.range.start,
                        ) {
                            push_opaque_record(&mut opaque_records, table.typecode, record);
                        }
                        dimension_styles.push(value);
                        parsed = true;
                    }
                }
            } else if table_type == BITMAP_TABLE {
                if let Some(range) = kept(
                    class_data(
                        scan.data,
                        record,
                        scan.archive,
                        EMBEDDED_BITMAP,
                        &mut wrapper_warnings,
                    ),
                    state_in(&mut failure),
                )? {
                    if let Some(value) = kept(
                        parse_embedded_image(
                            ctx,
                            scan.data,
                            range,
                            scan.archive,
                            record.range.start,
                        ),
                        state_in(&mut failure),
                    )? {
                        images.push(value);
                        parsed = true;
                    }
                } else if let Some(class) = kept(
                    parse_class_wrapper(
                        scan.data,
                        record.body(),
                        scan.archive,
                        &mut wrapper_warnings,
                    ),
                    state_in(&mut failure),
                )? {
                    if matches!(class.class_uuid, WINDOWS_BITMAP | WINDOWS_BITMAP_EX) {
                        let mut warnings = Diagnostics::new();
                        if let Some(value) = kept(
                            parse_windows_bitmap(
                                expand,
                                scan.data,
                                WindowsBitmapInput {
                                    range: class.class_data_range,
                                    class_uuid: class.class_uuid,
                                    archive: scan.archive,
                                    source_offset: record.range.start,
                                },
                                &mut bitmap_budget,
                                &mut warnings,
                            ),
                            state_in(&mut failure),
                        )? {
                            push_integrity_warnings(
                                &mut losses,
                                warnings,
                                "Windows bitmap",
                                record.range.start,
                            );
                            windows_bitmaps.push(value);
                            parsed = true;
                        }
                    } else {
                        failure = (
                            Cause::Undecoded,
                            format!("bitmap class {} has no typed reading", class.class_uuid),
                        );
                    }
                }
            } else if table_type == TEXTURE_MAPPING_TABLE {
                if let Some(range) = kept(
                    class_data(
                        scan.data,
                        record,
                        scan.archive,
                        TEXTURE_MAPPING,
                        &mut wrapper_warnings,
                    ),
                    state_in(&mut failure),
                )? {
                    let mut warnings = Diagnostics::new();
                    if let Some(value) = kept(
                        parse_texture_mapping(
                            ctx,
                            scan.data,
                            range,
                            scan.archive,
                            physical_scale,
                            record.range.start,
                            &mut warnings,
                        ),
                        state_in(&mut failure),
                    )? {
                        let integrity_failed = push_integrity_warnings(
                            &mut losses,
                            warnings,
                            "texture mapping",
                            record.range.start,
                        );
                        texture_mappings.push(value.value);
                        if value.cache_requires_opaque || integrity_failed {
                            if value.cache_requires_opaque {
                                push_presentation_loss(
                                    &mut losses,
                                    RhinoLossCode::PresentationRecordDropped,
                                    format_args!(
                                    "MappingCRCCache userdata at offset {} could not be transferred",
                                    record.range.start
                                ),
                                );
                            }
                            push_opaque_record(&mut opaque_records, table.typecode, record);
                        }
                        parsed = true;
                    }
                }
            } else if table_type == FONT_TABLE {
                if let Some(range) = kept(
                    class_data(
                        scan.data,
                        record,
                        scan.archive,
                        TEXT_STYLE,
                        &mut wrapper_warnings,
                    ),
                    state_in(&mut failure),
                )? {
                    if let Some(value) = kept(
                        parse_text_style(
                            ctx,
                            scan.data,
                            TextStyleParseInput {
                                range,
                                archive: scan.archive,
                                writer_version: scan.metadata.properties.writer_version,
                                apple_runtime: scan
                                    .metadata
                                    .properties
                                    .application
                                    .as_ref()
                                    .is_some_and(|application| {
                                        application
                                            .name
                                            .as_bytes()
                                            .windows(3)
                                            .any(|part| part.eq_ignore_ascii_case(b"mac"))
                                    }),
                                source_offset: record.range.start,
                            },
                            &mut losses,
                        ),
                        state_in(&mut failure),
                    )? {
                        if losses[record_losses..]
                            .iter()
                            .any(|loss| loss.code == RhinoLossCode::IntegrityFailure.kind())
                        {
                            push_opaque_record(&mut opaque_records, table.typecode, record);
                        }
                        text_styles.push(value);
                        parsed = true;
                    }
                }
            }
            if recognized && !parsed {
                losses.truncate(record_losses);
                push_integrity_warnings(
                    &mut losses,
                    wrapper_warnings,
                    "table record wrapper",
                    record.range.start,
                );
                let (cause, reason) = failure;
                given_up.push(give_up_part(
                    ctx,
                    scan.data,
                    TABLE_RECORD_PART,
                    record.range.clone(),
                    cause,
                    format_args!(
                        "{}: record at offset {} in table {table_type:#x} could not be transferred: {reason}",
                        RhinoLossCode::PresentationRecordDropped.kind(),
                        record.range.start
                    ),
                )?);
                push_opaque_record(&mut opaque_records, table.typecode, record);
            } else {
                push_integrity_warnings(
                    &mut losses,
                    wrapper_warnings,
                    "table record wrapper",
                    record.range.start,
                );
            }
        }
    }
    let mut group_members = HashMap::<i32, Vec<String>>::new();

    for (source_order, object) in scan.objects.iter().enumerate() {
        let Some(object) = object.framed() else {
            continue;
        };
        if let Some(attributes) = object.attributes.parsed() {
            for group in &attributes.groups {
                let members = group_members.entry(*group).or_default();

                members.push(object.identity.record_id().to_string());
            }
        }
        if object.class_uuid == LIGHT {
            if let Some(scale) = physical_scale {
                lights.extend(kept(
                    parse_light(
                        ctx,
                        scan.data,
                        object.class_data_range.clone(),
                        scale,
                        object.range.start,
                        Some(source_order),
                    ),
                    |error| {
                        given_up.push(crate::container::give_up_object_record(
                            ctx,
                            scan.data,
                            source_order,
                            object.range.clone(),
                            error.cause(),
                            format_args!(
                                "{}: light object at offset {} could not be transferred: {error}",
                                RhinoLossCode::PresentationRecordDropped.kind(),
                                object.range.start
                            ),
                        )?);
                        Ok(())
                    },
                )?);
            } else {
                given_up.push(crate::container::give_up_object_record(
                    ctx,
                    scan.data,
                    source_order,
                    object.range.clone(),
                    Cause::Undecoded,
                    format_args!(
                        "{}: light object at offset {} was retained as complete source because the document has no physical millimetre binding ({})",
                        RhinoLossCode::PresentationRecordDropped.kind(),
                        object.range.start,
                        binding.label()
                    ),
                )?);
            }
        }
        if let Some(attributes) = object.attributes.parsed() {
            let identity = &object.identity;
            let attributes_presentation = object_attributes_presentation(
                ctx,
                scan.data,
                attributes,
                &object.userdata,
                &object.attributes_userdata,
                ObjectPresentationSource {
                    archive: scan.archive,
                    offset: object.range.start,
                    uuid: identity.object_id,
                },
                &mut losses,
            )?;
            object_presentation.push(ObjectPresentationRecord {
                id: format!("rhino:presentation:object#{}", identity.key),
                source_offset: cadmpeg_core::decode::u64_from_index(object.range.start),
                attributes: attributes_presentation,
                links: vec![identity.record_id().to_string()],
            });
        }
    }
    for (layer, key) in scan
        .metadata
        .layers
        .iter()
        .zip(layer_keys(&scan.metadata.layers))
    {
        let rendering = match rendering_attributes(layer.rendering.as_ref()) {
            Ok(rendering) => rendering,
            Err(error) => {
                push_presentation_loss(
                    &mut losses,
                    RhinoLossCode::PresentationRecordDropped,
                    format_args!(
                        "layer rendering attributes at offset {} could not be transferred: {error}",
                        layer.source.range.start
                    ),
                );
                RenderingAttributesPresentation::default()
            }
        };
        let mut per_viewport_settings = Vec::new();
        per_viewport_settings.extend_from_slice(&layer.per_viewport_settings);

        layers.push(LayerPresentationRecord {
            id: key.record_id(),
            source_offset: cadmpeg_core::decode::u64_from_index(layer.source.range.start),
            archive_index: layer.index,
            source_uuid: layer.id.map(|id| format!("{id}")),
            hierarchy: layer
                .hierarchy
                .map_or_else(LayerHierarchyPresentation::default, |value| {
                    LayerHierarchyPresentation {
                        parent_uuid: (!value.parent_id.is_nil())
                            .then(|| value.parent_id.to_string()),
                        expanded: Some(value.expanded),
                    }
                }),
            name: layer.name.clone(),
            description: layer
                .description
                .as_deref()
                .map(std::borrow::ToOwned::to_owned),
            iges_level: layer.iges_level,
            visible: layer.visible,
            locked: layer.locked,
            color: (layer.color).into(),
            material_index: layer.render_material_index,
            linetype_index: layer.linetype_index,
            plot: layer
                .plot
                .map_or_else(LayerPlotPresentation::default, |value| {
                    LayerPlotPresentation {
                        plot_color: Some(value.color.map(u32::from)),
                        plot_weight_mm: Some(value.weight_mm),
                    }
                }),
            display_material_uuid: layer
                .display_material_id
                .filter(|id| !id.is_nil())
                .map(|id| format!("{id}")),
            clipping_planes_enabled: layer.no_clipping_planes.map(|value| !value),
            visible_in_new_details: layer.visible_in_new_details,
            rendering_materials: rendering.materials,
            per_viewport_settings,
        });
    }
    let mut group_index_counts = std::collections::BTreeMap::<i32, usize>::new();
    for group in &groups {
        let count = group_index_counts.entry(group.archive_index).or_default();
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("group index count overflow"))?;
    }
    for (index, count) in &group_index_counts {
        if *count > 1 {
            push_presentation_loss(
                &mut losses,
                RhinoLossCode::DuplicateRecordResolved,
                format_args!(
                    "group index {index} occurs {count} times; member links resolve to the first group record"
                ),
            );
        }
    }
    macro_rules! separate_repeated_ids {
        ($($kind:literal: $records:ident),* $(,)?) => {$(
            try_separate_repeated_ids(
                &mut losses,
                $kind,
                $records
                    .iter_mut()
                    .map(|record| (&mut record.id, record.source_offset))
                    .collect(),
            )?;
        )*};
    }
    separate_repeated_ids!(
        "group": groups,
        "material": materials,
        "light": lights,
        "linetype": linetypes,
        "hatch pattern": hatch_patterns,
        "dimension style": dimension_styles,
        "embedded image": images,
        "texture mapping": texture_mappings,
        "text style": text_styles,
    );
    for group in &mut groups {
        group.links = group_members
            .remove(&group.archive_index)
            .unwrap_or_default();
        group.links.sort();
    }
    let mut undefined_groups = group_members
        .into_iter()
        .filter(|(index, _)| !group_index_counts.contains_key(index))
        .collect::<Vec<_>>();
    undefined_groups.sort_by_key(|(index, _)| *index);
    for (index, members) in undefined_groups {
        push_presentation_loss(
            &mut losses,
            RhinoLossCode::PresentationRecordDropped,
            format_args!(
                "group index {index} is not defined; {} member link(s) were dropped",
                members.len()
            ),
        );
    }
    let namespace = ir.native.own_mut(token);
    namespace.set_arena(ctx, "groups", &groups)?;
    namespace.set_arena(ctx, "materials", &materials)?;
    namespace.set_arena(ctx, "lights", &lights)?;
    namespace.set_arena(ctx, "linetypes", &linetypes)?;
    namespace.set_arena(ctx, "hatch_patterns", &hatch_patterns)?;
    namespace.set_arena(ctx, "dimension_styles", &dimension_styles)?;
    namespace.set_arena(ctx, "embedded_images", &images)?;
    namespace.set_arena(ctx, "windows_bitmaps", &windows_bitmaps)?;
    namespace.set_arena(ctx, "texture_mappings", &texture_mappings)?;
    namespace.set_arena(ctx, "text_styles", &text_styles)?;
    namespace.set_arena(ctx, "layers", &layers)?;
    namespace.set_arena(ctx, "object_presentation", &object_presentation)?;
    Ok(NativeInstall {
        losses,
        opaque_records,
        given_up,
    })
}

#[cfg(test)]
mod tests;
