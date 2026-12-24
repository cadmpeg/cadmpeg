// SPDX-License-Identifier: Apache-2.0
//! Decode Fusion `.protein` appearance assets and bind them to B-rep bodies.
//!
//! Material and appearance semantics are defined in [spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials).
//! [`decode`] reads appearance records without resolving body bindings.
//! [`decode_with_body_bindings`] joins Protein assets, Design assignments, ACT
//! channels, and blob-qualified Design body-map bindings through the
//! design-entity join backbone in
//! [spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials).

use cadmpeg_core::decode::{index_from_u32, u64_from_index};

use crate::records::references::DesignVisualToken;
use cadmpeg_core::container::ContainerRole;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Write};

use crate::design::decode::body::BodyBinding;
use crate::design::decode::presentation::{BodyPresentation, BodyPresentationOwner};
use crate::history_records::fast_map::FastMap;
use crate::records::{bodies::DesignBodyBinding, references::DesignMaterialAssignment};
use cadmpeg_container::ArchiveSnapshot;
use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{bounded_len, ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{AppearanceId, BodyId};
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::topology::Color;
use cadmpeg_protein::appearance::{
    is_physical_schema, neutral_property_name, texture_asset, TextureAssetResult,
};
use cadmpeg_protein::{
    CONTINUATION_MARKER, PAGE_SIZE, RECORD_MARKER, STREAM_HEADER_LEN, TERMINAL_MARKER,
};

use crate::bytes::zero_fill_to;
use crate::bytes::{
    is_guid_prefix, local_reference_target, lp_utf16_bounded, skip_lp_u32_bytes, take_lp_utf8,
};
use crate::container::ContainerScan;
use crate::loss::F3dLossCode;
use crate::records::presentation::{
    APPEARANCE_LIBRARY_ID, GUID_LEN, MODERN_APPEARANCE_LIBRARY_IDS as APPEARANCE_LIBRARY_ID_PAIR,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

pub(crate) mod appearance_index;
pub(crate) mod face_choice;
mod face_entries;
pub(crate) mod occurrences;

use appearance_index::{AppearanceIndex, BodySelections, Selection};
use face_entries::{face_entries, is_body_entry, FaceEntries};

/// The `AssetLibID` [`encode_protein`] writes for an appearance that names no
/// library. A stored library identifier is a library GUID or a library path;
/// the null GUID names neither.
const NO_ASSET_LIB_ID: &str = "00000000-0000-0000-0000-000000000000";

/// The type versions of a body-presentation record for which Fusion shows the
/// appearance of the last visual token on the body.
const SETTLED_BODY_APPEARANCE_VERSIONS: [u32; 4] = [15, 16, 18, 19];

/// The type versions of a body-presentation record that store the appearance
/// entry of the body as the settled versions do, before the end of the record.
const BODY_ENTRY_VERSIONS: [u32; 3] = [10, 12, 17];

/// The largest difference between a component of a face entry, stored as f32,
/// and the equal component of its appearance.
const FACE_COLOR_TOLERANCE: f64 = 1.0e-6;

/// The library identifier an `InstanceProperties` record stores, when it names
/// a library.
fn library_id(asset_lib_id: &str) -> Option<String> {
    if asset_lib_id.is_empty() || asset_lib_id == NO_ASSET_LIB_ID {
        return None;
    }
    Some(asset_lib_id.to_owned())
}

fn named_act_channels(
    owner: std::fmt::Arguments<'_>,
    channels: Option<&BTreeMap<String, String>>,
) -> Result<BTreeMap<cadmpeg_core::text::NonBlankString, String>, CodecError> {
    Ok(cadmpeg_core::text::named_entries(
        owner,
        channels.cloned().unwrap_or_default(),
    )?)
}

fn lp_ascii_printable(bytes: &[u8], at: usize) -> Result<Option<(String, usize)>, CodecError> {
    let Some(length) = View::u32_le_at(bytes, at).and_then(|value| usize::try_from(value).ok())
    else {
        return Ok(None);
    };
    if !(1..=64).contains(&length) {
        return Ok(None);
    }
    let Some(start) = at.checked_add(4) else {
        return Ok(None);
    };
    let Some(end) = start.checked_add(length) else {
        return Ok(None);
    };
    let Some(raw) = bytes.get(start..end) else {
        return Ok(None);
    };
    if !raw.iter().all(|byte| (0x20..0x7f).contains(byte)) {
        return Ok(None);
    }
    let text = std::str::from_utf8(raw)
        .map_err(|_| CodecError::Malformed("F3D printable ASCII validation failed".into()))?;
    Ok(Some((text.to_owned(), end)))
}

pub(crate) fn encode_protein(appearance: &Appearance) -> Result<Vec<u8>, CodecError> {
    if !appearance.textures.is_empty() {
        return Err(CodecError::NotImplemented(
            "source-less F3D cannot synthesize connected Protein texture assets".into(),
        ));
    }
    let schema = appearance.schema.as_deref().unwrap_or("GenericSchema");
    let guid = appearance
        .visual_guid
        .as_deref()
        .or(appearance.asset_guid.as_deref())
        .ok_or_else(|| {
            CodecError::Malformed("source-less appearance lacks an asset GUID".into())
        })?;
    let name = appearance.name.as_deref().unwrap_or("Prism-001");
    let mut logical = RECORD_MARKER.to_vec();
    for value in [
        schema,
        guid,
        name,
        appearance.library_id.as_deref().unwrap_or(NO_ASSET_LIB_ID),
    ] {
        push_lp(&mut logical, value)?;
    }
    let value_block = logical.len();
    match schema {
        "GenericSchema" => {
            zero_fill_to(&mut logical, value_block + 209);
            write_color(&mut logical, value_block + 112, appearance.base_color)?;
            if let Some(value) = appearance.properties.get("reflectivity_at_0deg") {
                logical[value_block + 171..value_block + 175].copy_from_slice(b"\x0c\x00\x00\x00");
                logical[value_block + 175..value_block + 183]
                    .copy_from_slice(&value.get().to_le_bytes());
            }
            if let Some(value) = appearance.properties.get("refraction_index") {
                logical[value_block + 197..value_block + 201].copy_from_slice(b"\x0c\x00\x00\x00");
                logical[value_block + 201..value_block + 209]
                    .copy_from_slice(&value.get().to_le_bytes());
            }
        }
        "PrismOpaqueSchema" | "PrismMetalSchema" => {
            zero_fill_to(&mut logical, value_block + 96);
            write_color(&mut logical, value_block + 8, appearance.base_color)?;
            if let Some(value) = appearance.properties.get("surface_roughness") {
                logical[value_block + 64..value_block + 68].copy_from_slice(b"\x0e\x20\x00\x00");
                logical[value_block + 68..value_block + 76]
                    .copy_from_slice(&value.get().to_le_bytes());
            }
        }
        "PrismTransparentSchema" => {
            zero_fill_to(&mut logical, value_block + 177);
            write_color(&mut logical, value_block + 121, appearance.base_color)?;
            if let Some(value) = appearance.properties.get("refraction_index") {
                logical[value_block + 169..value_block + 177]
                    .copy_from_slice(&value.get().to_le_bytes());
            }
        }
        "PhysMatSchema"
        | "StructuralMetalSchema"
        | "StructuralPlasticSchema"
        | "ThermalSolidSchema" => zero_fill_to(&mut logical, value_block + 8),
        _ => {
            return Err(CodecError::NotImplemented(format!(
                "source-less Protein schema {schema} is unsupported"
            )));
        }
    }
    let instance = page_logical(&logical)?;
    let mut catalog = RECORD_MARKER.to_vec();
    push_lp(&mut catalog, schema)?;
    catalog.push(0);
    push_lp(&mut catalog, name)?;
    push_lp(&mut catalog, name)?;
    catalog.extend_from_slice(&2_u32.to_le_bytes());
    push_lp(
        &mut catalog,
        appearance.category.as_deref().unwrap_or("Generated"),
    )?;
    push_lp(&mut catalog, "Default")?;
    push_lp(&mut catalog, "")?;
    catalog.extend_from_slice(&0_u32.to_le_bytes());
    catalog.extend_from_slice(&1_u32.to_le_bytes());
    push_lp(&mut catalog, "")?;
    let catalog = page_logical(&catalog)?;
    let options = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("AssetData/InstanceProperties.bin", options)
        .map_err(|error| {
            CodecError::malformed(format_args!("cannot create Protein instance: {error}"))
        })?;
    zip.write_all(&instance)?;
    zip.start_file("AssetData/DefinitionIteratorProperties.bin", options)
        .map_err(|error| {
            CodecError::malformed(format_args!("cannot create Protein catalog: {error}"))
        })?;
    zip.write_all(&catalog)?;
    Ok(zip
        .finish()
        .map_err(|error| {
            CodecError::malformed(format_args!("cannot finish Protein asset: {error}"))
        })?
        .into_inner())
}

fn push_lp(out: &mut Vec<u8>, value: &str) -> Result<(), CodecError> {
    let length = u32::try_from(value.len())
        .map_err(|_| CodecError::Malformed("Protein string exceeds u32::MAX".into()))?;
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(value.as_bytes());
    Ok(())
}

fn write_color(out: &mut [u8], offset: usize, color: Option<Color>) -> Result<(), CodecError> {
    let color = color.ok_or_else(|| {
        CodecError::Malformed("visual source-less Protein appearance lacks base_color".into())
    })?;
    for (ordinal, value) in [color.r(), color.g(), color.b(), color.a()]
        .into_iter()
        .enumerate()
    {
        let at = offset + ordinal * 8;
        out[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    Ok(())
}

fn page_logical(logical: &[u8]) -> Result<Vec<u8>, CodecError> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(
        &u32::try_from(PAGE_SIZE)
            .map_err(|_| CodecError::malformed("Protein page size exceeds u32"))?
            .to_le_bytes(),
    );
    bytes.extend_from_slice(&[0xff; 8]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    let first = logical.len().min(PAGE_SIZE - 4);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&logical[..first]);
    zero_fill_to(&mut bytes, STREAM_HEADER_LEN + PAGE_SIZE);
    let mut rest = &logical[first..];
    while rest.len() > PAGE_SIZE - 8 {
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(CONTINUATION_MARKER);
        bytes.extend_from_slice(&rest[..PAGE_SIZE - 8]);
        rest = &rest[PAGE_SIZE - 8..];
    }
    if !rest.is_empty() {
        bytes.extend_from_slice(TERMINAL_MARKER);
        let length = u16::try_from(rest.len())
            .map_err(|_| CodecError::Malformed("Protein tail page exceeds u16::MAX".into()))?;
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(rest);
        let end = STREAM_HEADER_LEN + (bytes.len() - STREAM_HEADER_LEN).next_multiple_of(PAGE_SIZE);
        zero_fill_to(&mut bytes, end);
    }
    Ok(bytes)
}

#[derive(Default)]
pub(crate) struct ProteinAppearanceEdit {
    pub(crate) color: Option<Color>,
    pub(crate) properties: BTreeMap<String, f64>,
}

pub(crate) struct ProteinArchive<'a> {
    root: View<'a>,
    index: ArchiveSnapshot<'a>,
    reads: Option<std::sync::Arc<ProteinReads>>,
}

#[derive(Default)]
pub(crate) struct ProteinReads {
    members: std::sync::Mutex<BTreeMap<String, HeldProteinMember>>,
    schemas: std::sync::Mutex<ProteinSchemas>,
}

#[derive(Default)]
enum ProteinSchemas {
    #[default]
    Unread,
    Absent,
    Present(cadmpeg_protein::SchemaCatalog),
}

enum HeldProteinMember {
    Stored(cadmpeg_core::decode::ByteRange),
    Expanded(std::sync::Arc<[u8]>),
}

enum ProteinMember<'a> {
    View(View<'a>),
    Held(std::sync::Arc<[u8]>),
}

impl AsRef<[u8]> for ProteinMember<'_> {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::View(view) => view.window(),
            Self::Held(bytes) => bytes,
        }
    }
}

impl<'a> ProteinArchive<'a> {
    pub(crate) fn read(
        ctx: &DecodeContext<'a>,
        root: View<'a>,
        reads: Option<std::sync::Arc<ProteinReads>>,
    ) -> Result<Self, CodecError> {
        Ok(Self {
            root,
            index: ArchiveSnapshot::new(ctx, root)?,
            reads,
        })
    }

    fn open(&self, ctx: &DecodeContext<'a>, name: &str) -> Result<ProteinMember<'a>, CodecError> {
        let Some(reads) = &self.reads else {
            return self.index.open(ctx, name).map(ProteinMember::View);
        };
        let mut members = reads.members.lock().map_err(CodecError::malformed)?;
        let held = match members.entry(name.to_owned()) {
            std::collections::btree_map::Entry::Occupied(member) => member.into_mut(),
            std::collections::btree_map::Entry::Vacant(slot) => {
                let entry = self.index.entry(name).ok_or_else(|| {
                    CodecError::malformed(format_args!("Protein ZIP entry {name} is absent"))
                })?;
                let member = if entry.compression == cadmpeg_container::ZipCompression::Stored {
                    self.index.open(ctx, name)?;
                    HeldProteinMember::Stored(entry.stored_range()?)
                } else {
                    let arena = cadmpeg_core::decode::DecodeArena::new();
                    let expanded = ctx.with_arena(&arena, |ctx| {
                        self.index
                            .open(ctx, name)
                            .map(|view| std::sync::Arc::from(view.window()))
                    })?;
                    HeldProteinMember::Expanded(expanded)
                };
                slot.insert(member)
            }
        };
        match held {
            HeldProteinMember::Expanded(bytes) => {
                Ok(ProteinMember::Held(std::sync::Arc::clone(bytes)))
            }
            HeldProteinMember::Stored(range) => {
                let bounds = |offset| {
                    usize::try_from(offset)
                        .ok()
                        .and_then(|offset| self.root.start().checked_add(offset))
                };
                bounds(range.start)
                    .zip(bounds(range.end))
                    .and_then(|(start, end)| self.root.child(start, end))
                    .map(ProteinMember::View)
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "Protein ZIP entry {name} escapes its archive"
                        ))
                    })
            }
        }
    }

    fn schema_records(
        &self,
        ctx: &DecodeContext<'a>,
        frames: &[cadmpeg_protein::framing::RecordFrame],
    ) -> Result<Option<cadmpeg_protein::DecodeOutcome>, CodecError> {
        let load = || {
            cadmpeg_protein::SchemaCatalog::load_indexed(ctx, &self.index, |name| {
                self.open(ctx, name)
            })
        };
        let Some(reads) = &self.reads else {
            return load()?
                .map(|mut catalog| cadmpeg_protein::decode_frames(ctx, &mut catalog, frames))
                .transpose();
        };
        let mut schemas = reads.schemas.lock().map_err(CodecError::malformed)?;
        if matches!(*schemas, ProteinSchemas::Unread) {
            *schemas = match load()? {
                Some(catalog) => ProteinSchemas::Present(catalog),
                None => ProteinSchemas::Absent,
            };
        }
        let ProteinSchemas::Present(catalog) = &mut *schemas else {
            return Ok(None);
        };
        cadmpeg_protein::decode_frames(ctx, catalog, frames).map(Some)
    }

    fn member_ending(
        &self,
        ctx: &DecodeContext<'a>,
        suffix: &str,
    ) -> Result<Option<(String, ProteinMember<'a>)>, CodecError> {
        self.index
            .entries()
            .iter()
            .find(|entry| entry.name.ends_with(suffix))
            .map(|entry| {
                self.open(ctx, &entry.name)
                    .map(|view| (entry.name.clone(), view))
            })
            .transpose()
    }
}

#[cfg(test)]
pub(crate) fn patch_protein_appearances(
    protein: &[u8],
    edits: &BTreeMap<String, ProteinAppearanceEdit>,
    notes: &mut Vec<String>,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<(Vec<u8>, std::collections::BTreeSet<String>), CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    ctx.with_arena(&arena, |ctx| {
        let source = ProteinArchive::read(ctx, View::over_retained(protein), None)?;
        patch_protein_source(&source, edits, notes, ctx)
    })
}

pub(crate) fn patch_protein_source<'a>(
    source: &ProteinArchive<'a>,
    edits: &BTreeMap<String, ProteinAppearanceEdit>,
    notes: &mut Vec<String>,
    ctx: &DecodeContext<'a>,
) -> Result<(Vec<u8>, std::collections::BTreeSet<String>), CodecError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(source.root.window())).map_err(|error| {
        CodecError::malformed(format_args!("cannot open nested Protein ZIP: {error}"))
    })?;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut patched = std::collections::BTreeSet::new();
    let mut total_inflated = 0_u64;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(|error| {
            CodecError::malformed(format_args!("cannot read nested Protein entry: {error}"))
        })?;
        let name = entry
            .name()
            .map_err(|error| {
                CodecError::malformed(format_args!("invalid ZIP entry name: {error}"))
            })?
            .into_owned();
        let options = crate::zip_write::file_options(entry.compression());
        let zstd = entry.compression() == zip::CompressionMethod::ZSTD;
        let declared_size = entry.size();
        total_inflated = total_inflated.checked_add(declared_size).ok_or_else(|| {
            CodecError::Malformed("Protein ZIP total inflated size overflows u64".into())
        })?;
        if total_inflated > crate::container::MAX_ARCHIVE_BYTES {
            return Err(CodecError::malformed(format_args!(
                "Protein ZIP entries declare {total_inflated} inflated bytes; total limit is {}",
                crate::container::MAX_ARCHIVE_BYTES
            )));
        }
        crate::zip_write::check_member_size(ctx, &name, declared_size)?;
        let payload = match ctx.run_part(|| source.open(ctx, &name))? {
            Ok(payload) => payload,
            Err(error) => {
                return Err(CodecError::malformed(format_args!(
                    "ZIP entry {name}: {error}"
                )));
            }
        };
        let expanded = payload.as_ref();
        drop(entry);
        let mut bytes = expanded.to_vec();
        if name.ends_with("AssetData/InstanceProperties.bin") {
            patch_instance_colors(ctx, source, &mut bytes, edits, &mut patched, notes)?;
        }
        if zstd {
            crate::zip_write::write_zstd_member(
                &mut zip,
                &mut archive,
                index,
                expanded,
                &bytes,
                notes,
            )?;
            continue;
        }
        zip.start_file(name, options).map_err(|error| {
            CodecError::malformed(format_args!("cannot write nested Protein entry: {error}"))
        })?;
        zip.write_all(&bytes)?;
    }
    let bytes = zip
        .finish()
        .map_err(|error| CodecError::malformed(format_args!("cannot finish Protein ZIP: {error}")))?
        .into_inner();
    Ok((bytes, patched))
}

fn patch_instance_colors<'a>(
    ctx: &DecodeContext<'a>,
    source: &ProteinArchive<'a>,
    bytes: &mut [u8],
    edits: &BTreeMap<String, ProteinAppearanceEdit>,
    patched: &mut std::collections::BTreeSet<String>,
    notes: &mut Vec<String>,
) -> Result<(), CodecError> {
    let frames = cadmpeg_protein::framing::record_frames(bytes)?;
    let outcome = source.schema_records(ctx, &frames)?;
    let schema_driven = outcome.is_some();
    let decoded = if let Some(outcome) = outcome {
        notes.extend(outcome.rejected.iter().map(|rejected| {
            format!(
                "Protein record {} rejected: {}",
                rejected.ordinal, rejected.detail
            )
        }));
        outcome.records
    } else {
        Vec::new()
    };
    for frame in frames {
        let record = frame.bytes();
        let mut position = RECORD_MARKER.len();
        let schema = take_lp_utf8(record, &mut position).ok_or_else(|| {
            CodecError::Malformed("Protein appearance schema is truncated".into())
        })?;
        let guid = take_lp_utf8(record, &mut position)
            .ok_or_else(|| CodecError::Malformed("Protein appearance GUID is truncated".into()))?;
        skip_lp_u32_bytes(record, &mut position).ok_or_else(|| {
            CodecError::Malformed(
                "Protein appearance record is truncated at the string after its GUID".into(),
            )
        })?;
        skip_lp_u32_bytes(record, &mut position).ok_or_else(|| {
            CodecError::Malformed(
                "Protein appearance record is truncated at the second string after its GUID".into(),
            )
        })?;
        let Some(edit) = edits.get(&guid) else {
            continue;
        };
        let decoded_record = if schema_driven {
            Some(
                decoded
                    .iter()
                    .find(|decoded| {
                        decoded.logical_offset == frame.logical_offset()
                            && decoded.schema == schema
                            && decoded.guid == guid
                    })
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "Protein appearance {guid} has no decoded schema record"
                        ))
                    })?,
            )
        } else {
            None
        };
        if let Some(color) = edit.color {
            let relative = if let Some(decoded_record) = decoded_record {
                let property_id =
                    appearance_base_color_property_id(decoded_record).ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "Protein appearance {guid} has no schema-selected color carrier"
                        ))
                    })?;
                let property = decoded_record
                    .properties
                    .get(property_id)
                    .filter(|property| {
                        matches!(
                            property.value(),
                            Some(cadmpeg_protein::property::PropertyValue::Color(_))
                        )
                    })
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "Protein appearance {guid} has no {property_id} color carrier"
                        ))
                    })?;
                property.value_offset
            } else {
                match schema.as_str() {
                    "GenericSchema" => {
                        position
                            + 112
                            + generic_connection_delta(record, position).ok_or_else(|| {
                                CodecError::Malformed(
                                    "Protein GenericSchema connection list is malformed".into(),
                                )
                            })?
                    }
                    "PrismOpaqueSchema" | "PrismMetalSchema" => position + 8,
                    "PrismTransparentSchema" => position + 121,
                    _ => {
                        return Err(CodecError::NotImplemented(format!(
                            "Protein schema {schema} has no writable color carrier"
                        )));
                    }
                }
            };
            for (ordinal, value) in [color.r(), color.g(), color.b(), color.a()]
                .into_iter()
                .enumerate()
            {
                patch_logical_f64(
                    bytes,
                    frame.logical_offset() + relative + ordinal * 8,
                    value,
                )?;
            }
        }
        for (name, value) in &edit.properties {
            let relative = if let Some(decoded_record) = decoded_record {
                let property_id = match (schema.as_str(), name.as_str()) {
                    ("GenericSchema", "reflectivity_at_0deg") => "generic_reflectivity_at_0deg",
                    ("GenericSchema", "refraction_index") => "generic_refraction_index",
                    ("PrismOpaqueSchema", "surface_roughness") => "surface_roughness",
                    ("PrismTransparentSchema", "refraction_index") => {
                        "transparent_refraction_index"
                    }
                    _ => {
                        return Err(CodecError::NotImplemented(format!(
                            "Protein schema {schema} property {name} has no writable carrier"
                        )));
                    }
                };
                decoded_record
                    .properties
                    .get(property_id)
                    .filter(|property| {
                        property
                            .value()
                            .and_then(cadmpeg_protein::property::PropertyValue::float_value)
                            .is_some()
                    })
                    .map(|property| property.value_offset)
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "Protein appearance {guid} has no {property_id} scalar carrier"
                        ))
                    })?
            } else {
                match (schema.as_str(), name.as_str()) {
                    ("GenericSchema", "reflectivity_at_0deg") => {
                        position
                            + 175
                            + generic_connection_delta(record, position).ok_or_else(|| {
                                CodecError::Malformed(
                                    "Protein GenericSchema connection list is malformed".into(),
                                )
                            })?
                    }
                    ("GenericSchema", "refraction_index") => {
                        position
                            + 201
                            + generic_connection_delta(record, position).ok_or_else(|| {
                                CodecError::Malformed(
                                    "Protein GenericSchema connection list is malformed".into(),
                                )
                            })?
                    }
                    ("PrismOpaqueSchema", "surface_roughness") => {
                        find_from(record, b"\x0e\x20\x00\x00", position)
                            .map(|marker| marker + 4)
                            .ok_or_else(|| {
                                CodecError::Malformed("Protein roughness carrier is absent".into())
                            })?
                    }
                    ("PrismTransparentSchema", "refraction_index") => position + 169,
                    _ => {
                        return Err(CodecError::NotImplemented(format!(
                            "Protein schema {schema} property {name} has no writable carrier"
                        )));
                    }
                }
            };
            patch_logical_f64(bytes, frame.logical_offset() + relative, *value)?;
        }
        patched.insert(guid);
    }
    Ok(())
}

fn patch_logical_f64(
    bytes: &mut [u8],
    logical_offset: usize,
    value: f64,
) -> Result<(), CodecError> {
    for (ordinal, byte) in value.to_le_bytes().into_iter().enumerate() {
        let physical = logical_to_physical(bytes, logical_offset + ordinal).ok_or_else(|| {
            CodecError::Malformed("Protein scalar offset is outside paged storage".into())
        })?;
        bytes[physical] = byte;
    }
    Ok(())
}

fn logical_to_physical(bytes: &[u8], logical_offset: usize) -> Option<usize> {
    let mut logical_start = 0usize;
    for (index, page) in bytes
        .get(STREAM_HEADER_LEN..)?
        .chunks_exact(PAGE_SIZE)
        .enumerate()
    {
        let (physical_in_page, length) = if page.get(4..8) == Some(RECORD_MARKER) {
            (4, PAGE_SIZE - 4)
        } else if page.get(4..8) == Some(CONTINUATION_MARKER) {
            (8, PAGE_SIZE - 8)
        } else if page.get(0..4) == Some(TERMINAL_MARKER) {
            (8, usize::from(View::u16_le_at(page, 4)?))
        } else {
            return None;
        };
        if logical_offset < logical_start + length {
            return Some(
                STREAM_HEADER_LEN + index * PAGE_SIZE + physical_in_page + logical_offset
                    - logical_start,
            );
        }
        logical_start += length;
    }
    None
}

/// Appearance assets and body bindings from one material decode.
///
/// Bindings follow the design-entity join backbone in
/// [spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials).
#[derive(Default)]
pub(crate) struct DecodedMaterials {
    /// Merged appearance records, deduplicated by [`AppearanceId`].
    pub(crate) appearances: Vec<Appearance>,
    /// Body-to-appearance bindings resolved through ACT and Design body-map joins.
    pub(crate) bindings: Vec<AppearanceBinding>,
    /// Per-face appearance assignments awaiting the BREP face-attribute join.
    pub(crate) face_assignments: Vec<FaceAppearanceAssignment>,
    /// The GUIDs of the faces with an appearance entry that is not read.
    pub(crate) unread_faces: BTreeSet<String>,
    /// Whether the document serializes any body or face appearance assignment.
    ///
    /// Protein assets form a document-local appearance catalog and need not be
    /// assigned to topology. This distinguishes an unassigned catalog from an
    /// assignment that failed to resolve.
    pub(crate) has_topology_assignments: bool,
    /// Distance-valued texture properties omitted because their unit tag has
    /// no defined model-space conversion.
    pub(crate) untyped_distance_properties: usize,
    /// Protein entries and records the decode leaves out, given up as
    /// parts.
    pub(crate) given_up: Vec<GivenUpPart>,
    /// Physical materials referenced by bound model bodies.
    pub(crate) physical_materials: Vec<PhysicalMaterial>,
    /// Per-body mass properties linking bound model bodies to their physical
    /// materials.
    pub(crate) mass_properties: Vec<MassProperties>,
    /// Pre-scanned per-stream body display names keyed by `(stream, entity_suffix)`.
    pub(crate) body_presentation_names: BTreeMap<(String, u64), Option<String>>,
    /// Appearances set on occurrences, awaiting the product structure.
    pub(crate) occurrence_appearances: occurrences::OccurrenceAppearances,
    /// Losses charged while joining appearances to topology.
    pub(crate) losses: Vec<LossNote>,
}

struct ScannedDesignBulkStream {
    stream: String,
    body_map: Vec<BodyBinding>,
    body_appearances: BodyAppearances,
    occurrence_appearances: occurrences::OccurrenceAppearances,
    presentations: Vec<BodyPresentation>,
}

/// Decode `.protein` assets and Design and ACT assignments without resolved
/// Design body-map bindings.
///
/// The [spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials)
/// Design body-map join is skipped. Use [`decode_with_body_bindings`] when the
/// resolved map pairs are available.
pub(crate) fn decode<'a>(
    ctx: &DecodeContext<'a>,
    scan: &ContainerScan<'a>,
) -> Result<DecodedMaterials, CodecError> {
    decode_with_body_bindings(ctx, scan, &[])
}

/// Decoded `.protein` appearance assets and ACT/face lookup tables, ready to
/// join against design assignments and body bindings.
#[derive(Default)]
pub(crate) struct DecodedMaterialAssets {
    pub(crate) appearances: Vec<Appearance>,
    phys_defs: BTreeMap<String, DecodedPhysicalMaterial>,
    untyped_distance_properties: usize,
    given_up: Vec<GivenUpPart>,
    act_channels: std::collections::HashMap<u64, BTreeMap<String, String>>,
    face_appearances: FaceAppearances,
    bulkstreams: Vec<ScannedDesignBulkStream>,
}

struct DecodedProteinEntry {
    appearances: Vec<Appearance>,
    phys_defs: Vec<DecodedPhysicalMaterial>,
    untyped_distance_properties: usize,
    given_up: Vec<GivenUpPart>,
}

pub(crate) fn protein_source<'a>(
    ctx: &DecodeContext<'a>,
    scan: &ContainerScan<'a>,
    name: &str,
) -> Result<ProteinArchive<'a>, CodecError> {
    let view = scan
        .entry_view(name)
        .ok_or_else(|| CodecError::malformed(format_args!("Protein ZIP entry {name} is absent")))?;
    let reads = scan.cached_protein_slot::<ProteinReads>(name)?;
    ProteinArchive::read(ctx, view, reads)
}

fn decode_protein_entry<'a>(
    ctx: &DecodeContext<'a>,
    scan: &ContainerScan<'a>,
    entry: &cadmpeg_core::ContainerEntry,
) -> Result<DecodedProteinEntry, CodecError> {
    let mut given_up = Vec::new();
    let mut phys_defs = Vec::new();
    let mut untyped_distance_properties = 0usize;
    let source = protein_source(ctx, scan, &entry.name);
    let (source, instance_name, record_frames) = match source.and_then(|source| {
        Ok(instance_records(ctx, &source)?.map(|(name, frames)| (source, name, frames)))
    }) {
        Ok(Some(found)) => found,
        Ok(None) => {
            return Ok(DecodedProteinEntry {
                appearances: Vec::new(),
                phys_defs,
                untyped_distance_properties,
                given_up,
            });
        }
        Err(error) => {
            let cause = Cause::Unreadable.of(&error);
            given_up.extend(scan.give_up_entry(ctx, &entry.name, cause, error)?);
            return Ok(DecodedProteinEntry {
                appearances: Vec::new(),
                phys_defs,
                untyped_distance_properties,
                given_up,
            });
        }
    };
    let (catalog, descriptions) = definition_catalog_with_descriptions(ctx, &source)?;
    let mut appearances = if let Some(outcome) = source.schema_records(ctx, &record_frames)? {
        let stream = scan.entry_stream(&format!("{}/{instance_name}", entry.name))?;
        for rejected in &outcome.rejected {
            let frame = usize::try_from(rejected.ordinal)
                .ok()
                .and_then(|ordinal| record_frames.get(ordinal))
                .ok_or_else(|| {
                    CodecError::malformed("Protein rejected record names no record frame")
                })?;
            // The fixed source-less layouts read some records the schema
            // path rejects; those records stay in the document.
            if decode_fixed_record(frame.bytes())?.is_some() {
                continue;
            }
            let part = Part::at(
                "f3d",
                PROTEIN_RECORD_PART,
                u64_from_index(frame.logical_offset()),
                frame.bytes(),
                [ArenaClass::Model],
            )
            .in_stream(stream.clone());
            given_up.push(ctx.give_up_part(
                part,
                Cause::Undecoded,
                crate::loss::give_up_error(
                    Cause::Undecoded,
                    format_args!(
                        "Protein record {} rejected: {}",
                        rejected.ordinal, rejected.detail
                    ),
                ),
            )?);
        }
        let records = outcome.records;
        let (mut decoded, untyped_count) = appearances_from_schema_records(ctx, &records)?;
        untyped_distance_properties = untyped_distance_properties
            .checked_add(untyped_count)
            .ok_or_else(|| {
                CodecError::Malformed("untyped material distance count overflows".into())
            })?;
        phys_defs.extend(physical_materials_from_schema_records(
            &records,
            &descriptions,
        ));
        let decoded_ids = decoded
            .iter()
            .map(|appearance| appearance.id.as_str())
            .collect::<std::collections::HashSet<_>>();
        let mut fixed = decode_fixed_logical_records(&record_frames)?;
        fixed.retain(|appearance| !decoded_ids.contains(appearance.id.as_str()));
        for appearance in &fixed {
            if let Some(phys) = physical_material_from_appearance(appearance) {
                phys_defs.push(phys);
            }
        }
        decoded.append(&mut fixed);
        decoded
    } else {
        let fixed = decode_fixed_logical_records(&record_frames)?;
        for appearance in &fixed {
            if let Some(phys) = physical_material_from_appearance(appearance) {
                phys_defs.push(phys);
            }
        }
        fixed
    };
    let mut definitions = std::collections::HashMap::<&str, Vec<_>>::new();
    for ((asset_id, schema), category) in &catalog {
        definitions
            .entry(asset_id.as_str())
            .or_default()
            .push((schema, category));
    }
    for appearance in &mut appearances {
        if let Some(name) = appearance.name.as_deref() {
            let mut matches = definitions
                .get(name)
                .into_iter()
                .flatten()
                .filter(|(schema, _)| {
                    appearance
                        .schema
                        .as_ref()
                        .is_none_or(|expected| expected == *schema)
                });
            if let Some((schema, category)) = matches.next() {
                if matches.next().is_none() {
                    appearance.schema = Some((*schema).clone());
                    appearance.category = (category.as_deref()).map(std::borrow::ToOwned::to_owned);
                }
            }
        }
    }
    Ok(DecodedProteinEntry {
        appearances,
        phys_defs,
        untyped_distance_properties,
        given_up,
    })
}

/// Decode `.protein` assets, ACT channels, and per-face appearance assignments
/// concurrently across Protein entries.
pub(crate) fn decode_assets<'a>(
    ctx: &DecodeContext<'a>,
    scan: &ContainerScan<'a>,
) -> Result<DecodedMaterialAssets, CodecError> {
    let protein_entries = scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_asset_entry(entry, ContainerRole::ProteinAssets))
        .collect::<Vec<_>>();
    let bulk_entries = scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
        .collect::<Vec<_>>();
    let workers = cadmpeg_core::parallelism();
    let (((act_channels, face_appearances), bulkstreams), decoded_entries) = crate::scoped::join(
        workers > 1,
        || {
            crate::scoped::join(
                workers > 2 && !bulk_entries.is_empty(),
                || {
                    (
                        decode_act_channels(scan),
                        decode_face_appearance_assignments(scan),
                    )
                },
                || scan_design_bulkstreams(scan, &bulk_entries, workers),
            )
        },
        || {
            let mut out = Vec::with_capacity(protein_entries.len());
            let mut done = 0usize;
            if workers > 1 && protein_entries.len() > 1 {
                let forks = ctx.fork_each(workers, &protein_entries, |local, &entry| {
                    decode_protein_entry(local, scan, entry).ok()
                });
                for fork in forks {
                    if !ctx.commit_fork(&fork) {
                        break;
                    }
                    out.push(fork.value);
                    done += 1;
                }
            }
            for &entry in &protein_entries[done..] {
                out.push(decode_protein_entry(ctx, scan, entry)?);
            }
            Ok::<_, CodecError>(out)
        },
    );
    let decoded_entries = decoded_entries?;
    let act_channels = act_channels?;
    let mut face_appearances = face_appearances?;
    let bulkstreams = bulkstreams?;
    let mut out = Vec::new();
    let mut phys_defs = BTreeMap::<String, DecodedPhysicalMaterial>::new();
    let mut given_up = Vec::new();
    let mut untyped_distance_properties = 0usize;
    for mut entry in decoded_entries {
        untyped_distance_properties = untyped_distance_properties
            .checked_add(entry.untyped_distance_properties)
            .ok_or_else(|| {
                CodecError::Malformed("untyped material distance count overflows".into())
            })?;
        for phys in entry.phys_defs {
            insert_physical_material_def(&mut phys_defs, phys)?;
        }
        given_up.append(&mut entry.given_up);
        out.append(&mut entry.appearances);
    }
    out.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    if let Some(pair) = out
        .windows(2)
        .find(|pair| pair[0].id == pair[1].id && pair[0] != pair[1])
    {
        return Err(CodecError::malformed(format_args!(
            "F3D appearance asset {} has conflicting payloads",
            pair[0].id
        )));
    }
    out.dedup_by(|a, b| a.id == b.id);
    face_appearances.refuse_other_colors(&out);
    Ok(DecodedMaterialAssets {
        appearances: out,
        phys_defs,
        untyped_distance_properties,
        given_up,
        act_channels,
        face_appearances,
        bulkstreams,
    })
}

/// Bind pre-decoded `.protein` assets, ACT channels, and Design assignments
/// to resolved Design body-map bindings.
pub(crate) fn bind_with_body_bindings<'a>(
    ctx: &DecodeContext<'a>,
    _scan: &ContainerScan<'a>,
    assets: DecodedMaterialAssets,
    assignments: &[DesignMaterialAssignment],
    body_bindings: &[DesignBodyBinding],
) -> Result<DecodedMaterials, CodecError> {
    let DecodedMaterialAssets {
        mut appearances,
        phys_defs,
        untyped_distance_properties,
        given_up,
        act_channels,
        face_appearances,
        bulkstreams,
    } = assets;
    let FaceAppearances {
        settled: mut face_assignments,
        assumed: assumed_faces,
        assumed_default_colors,
        unread: unread_faces,
    } = face_appearances;
    let assumed_face_entries = assumed_faces.len();
    face_assignments.extend(assumed_faces);
    let mut index = AppearanceIndex::new(&appearances);
    let mut shared_presets = 0_usize;
    for assignment in assignments {
        let by_token = index.token(&appearances, &assignment.visual_guid);
        if !matches!(by_token, Selection::Absent) {
            continue;
        }
        match index.assignment(&appearances, assignment) {
            Selection::One(_) | Selection::Assumed(_) => continue,
            Selection::Several => shared_presets += 1,
            Selection::Absent => {}
        }
        appearances.push(Appearance {
            id: crate::ids::appearance_id(assignment.visual_guid.identity_key()),
            name: (assignment
                .visual_preset
                .as_ref()
                .map(|field| field.value.as_str()))
            .map(std::borrow::ToOwned::to_owned),
            asset_guid: Some((*assignment.visual_guid).to_owned()),
            library_id: None,
            visual_guid: Some((*assignment.visual_guid).to_owned()),
            physical_token: (assignment
                .physical_token
                .as_ref()
                .map(|field| field.value.as_str()))
            .map(std::borrow::ToOwned::to_owned),
            schema: None,
            category: None,
            base_color: None,
            properties: BTreeMap::new(),
            textures: Vec::new(),
        });
        let position = appearances.len() - 1;
        index.insert(position, &appearances[position]);
    }
    let mut first_assignments = BTreeMap::<AppearanceId, &DesignMaterialAssignment>::new();
    for assignment in assignments {
        let selected = index.token(&appearances, &assignment.visual_guid);
        if let Some(appearance) = selected.appearance() {
            first_assignments
                .entry(appearance.id.clone())
                .or_insert(assignment);
        }
    }
    for appearance in &mut appearances {
        if let Some(assignment) = first_assignments.get(&appearance.id) {
            appearance.physical_token = (assignment
                .physical_token
                .as_ref()
                .map(|field| field.value.as_str()))
            .map(std::borrow::ToOwned::to_owned);
        }
    }
    let body_index = index_body_bindings(body_bindings);
    let mut selections = BodySelections::default();
    let mut bindings = bind_bodies(
        &appearances,
        assignments,
        &act_channels,
        &body_index,
        &mut selections,
    )?;
    let body_maps = bulkstreams
        .iter()
        .map(|stream| index_body_map(&stream.body_map))
        .collect::<Vec<_>>();
    for face in &mut face_assignments {
        let EntryOwner::Record { stream, entity } = &face.owner else {
            continue;
        };
        let body = bulkstreams
            .iter()
            .zip(&body_maps)
            .find(|(scanned, _)| scanned.stream == *stream)
            .filter(|(_, body_map)| matches!(body_map.get(entity), Some(BodyMapEntry::Unique(_))))
            .and_then(|(scanned, body_map)| {
                appearance_body(scanned, body_map, &body_index, *entity)
                    .ok()
                    .flatten()
            });
        face.owner = body.map_or(EntryOwner::Unknown, EntryOwner::Body);
    }
    let body_overrides =
        decode_body_appearance_overrides(ctx, &bulkstreams, &body_maps, &body_index)?;
    let mut losses = Vec::new();
    if shared_presets != 0 {
        losses.push(F3dLossCode::BodyAppearanceUnread.note(format!(
            "{shared_presets} visual token(s) of material assignments name no decoded appearance, and several appearances that differ have the preset stored with them; the bodies state the name of the preset alone (DR-4246A)."
        )));
    }
    let (physical_materials, mass_properties) = resolve_body_physical_materials(
        &bulkstreams,
        &body_maps,
        &body_index,
        &phys_defs,
        &mut losses,
    )?;
    let mut body_presentation_names = BTreeMap::<(String, u64), Option<String>>::new();
    for stream in &bulkstreams {
        crate::design::decode::presentation::collect_body_presentation_names(
            &stream.stream,
            &stream.presentations,
            &mut body_presentation_names,
        );
    }
    let mut material_appearances = Vec::new();
    let mut stored_appearances = BTreeSet::new();
    let mut occurrence_appearances = occurrences::OccurrenceAppearances::default();
    let mut version_assumed = BTreeSet::new();
    let mut owner_assumed = BTreeSet::new();
    let mut map_assumed = BTreeSet::new();
    let mut doubled = 0_usize;
    for (stream, body_map) in bulkstreams.iter().zip(&body_maps) {
        for (entity_suffix, visual_guid) in &stream.body_appearances.material {
            if let Some(body) = appearance_body(stream, body_map, &body_index, *entity_suffix)? {
                material_appearances.push(BodyAppearance {
                    body,
                    entity_suffix: *entity_suffix,
                    visual_guid: visual_guid.clone(),
                });
            }
        }
        occurrence_appearances.extend(stream.occurrence_appearances.clone());
        for (entity_suffix, origin) in &stream.body_appearances.own {
            if let Some(body) = appearance_body(stream, body_map, &body_index, *entity_suffix)? {
                occurrence_appearances.insert_own(body, *origin);
            }
        }
        for (given, assumed) in [
            (
                &stream.body_appearances.version_assumed,
                &mut version_assumed,
            ),
            (&stream.body_appearances.owner_assumed, &mut owner_assumed),
            (&stream.body_appearances.map_assumed, &mut map_assumed),
        ] {
            for (entity_suffix, visual_guid) in given {
                if let (Some(body), Some(appearance)) = (
                    appearance_body(stream, body_map, &body_index, *entity_suffix)?,
                    index.token(&appearances, visual_guid).appearance(),
                ) {
                    assumed.insert((body, appearance.id.clone()));
                }
            }
        }
        let given = &stream.body_appearances;
        doubled += given
            .stored
            .iter()
            .chain(
                given
                    .set
                    .iter()
                    .chain(&given.material)
                    .map(|(entity, _)| entity),
            )
            .filter(|entity| matches!(body_map.get(entity), Some(BodyMapEntry::Ambiguous)))
            .collect::<BTreeSet<_>>()
            .len();
        for entity_suffix in &stream.body_appearances.stored {
            stored_appearances.extend(appearance_body(
                stream,
                body_map,
                &body_index,
                *entity_suffix,
            )?);
        }
    }
    if doubled != 0 {
        losses.push(F3dLossCode::BodyPresentationOwnerUnresolved.note(format!(
            "{doubled} body entity or entities have a visual token and several body-map entries; the appearance stays unbound."
        )));
    }
    let mut record_binding = |over: &BodyAppearance| {
        let selection = index.token(&appearances, &over.visual_guid);
        // An assignment with the same visual token gives the body the
        // appearance of its preset.
        if selection == Selection::Absent
            && !selections
                .assigned
                .contains(&(over.body.clone(), over.visual_guid.to_ascii_lowercase()))
        {
            selections.absent.insert(over.body.clone());
        }
        let Some(appearance) = selections.select(&over.body, selection) else {
            return Ok::<_, CodecError>(None);
        };
        // The override is assumed to take precedence over the body's material
        // assignment, so it replaces that binding. The override record stores
        // only the body's entity suffix, not the component-qualified entity ID
        // that names an ACT entity, so the binding has no source entity.
        Ok(Some(AppearanceBinding {
            id: crate::ids::body_appearance_binding_id(
                over.entity_suffix,
                over.visual_guid.identity_key(),
            ),
            target: AppearanceTarget::Body(over.body.clone()).into(),
            appearance: appearance.id.clone(),
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: named_act_channels(
                format_args!(
                    "f3d:appearance:body#{}:{}",
                    over.entity_suffix, over.visual_guid
                ),
                act_channels.get(&over.entity_suffix),
            )?,
            native_ref: None,
        }))
    };
    // A body without a material assignment takes the appearance of its
    // material from its record.
    let assigned = bindings
        .iter()
        .map(|binding| binding.target.entity.clone())
        .collect::<BTreeSet<_>>();
    for material in &material_appearances {
        if !assigned.contains(&AppearanceTarget::Body(material.body.clone())) {
            bindings.extend(record_binding(material)?);
        }
    }
    let mut overrides = Vec::with_capacity(body_overrides.len());
    for over in &body_overrides {
        overrides.extend(record_binding(over)?);
    }
    bind_body_overrides(&mut bindings, &mut BTreeSet::new(), &mut losses, overrides);
    let mut versions = 0_usize;
    let mut owners = 0_usize;
    let mut mapped = 0_usize;
    let mut assumed_tokens = 0_usize;
    stored_appearances.retain(|body| !selections.several.contains(body));
    for binding in &bindings {
        if let AppearanceTarget::Body(body) = &binding.target.entity {
            stored_appearances.remove(body);
            let shown = (body.clone(), binding.appearance.clone());
            versions += usize::from(version_assumed.contains(&shown));
            owners += usize::from(owner_assumed.contains(&shown));
            mapped += usize::from(map_assumed.contains(&shown));
            assumed_tokens += usize::from(selections.assumed.contains(&shown));
        }
    }
    if assumed_tokens != 0 {
        losses.push(F3dLossCode::VisualTokenAssumed.note(format!(
            "{assumed_tokens} body or bodies have a visual token or a preset that several decoded appearances have, and take the one with the letter case of the token, or the first of several that show the same; that the design means it is assumed (DR-4246A)."
        )));
    }
    if !selections.several.is_empty() {
        losses.push(F3dLossCode::BodyAppearanceUnread.note(format!(
            "{} body or bodies do not take an appearance that their records name, because several decoded appearances that differ have its visual token (DR-4246A); each keeps the appearance that another record gives it, or states none.",
            selections.several.len()
        )));
    }
    selections
        .absent
        .retain(|body| !stored_appearances.contains(body));
    if !selections.absent.is_empty() {
        losses.push(F3dLossCode::BodyAppearanceUnread.note(format!(
            "{} body or bodies do not take an appearance that a record names, because no decoded appearance has its visual token; each keeps the appearance that another record gives it, or states none.",
            selections.absent.len()
        )));
    }
    if versions != 0 {
        losses.push(F3dLossCode::BodyPresentationVersionAssumed.note(format!(
            "{versions} body or bodies take their appearance from a body-presentation record of a type version for which that reading is assumed (DR-4237A)."
        )));
    }
    if owners != 0 {
        losses.push(F3dLossCode::BodyAppearanceOwnerAssumed.note(format!(
            "{owners} body or bodies take their appearance from the body-presentation record of another body, whose browser-node GUID names them; that they show it is assumed (DR-4237)."
        )));
    }
    if mapped != 0 {
        losses.push(F3dLossCode::BodyAppearanceOwnerAssumed.note(format!(
            "{mapped} body or bodies take their appearance from a body-presentation record that the body map alone, or a browser node of an unsettled form, joins to them; that the record describes them is assumed (DR-4237)."
        )));
    }
    if assumed_face_entries != 0 {
        losses.push(F3dLossCode::BodyPresentationVersionAssumed.note(format!(
            "{assumed_face_entries} face entry or entries of body-presentation records have an inline type GUID, or a colour beside a shader family of form 0, in a combination for which that they set the appearance of the face is assumed (DR-4320)."
        )));
    }
    if assumed_default_colors != 0 {
        losses.push(F3dLossCode::BodyPresentationVersionAssumed.note(format!(
            "{assumed_default_colors} face entry or entries of body-presentation records store the default colour in a type version for which it is assumed to state no colour (DR-4237A)."
        )));
    }
    if !stored_appearances.is_empty() {
        losses.push(F3dLossCode::BodyAppearanceUnread.note(format!(
            "{} body or bodies state no appearance although their records store a visual token; the token names no decoded appearance, the library after it is not read, or the record does not name its body.",
            stored_appearances.len()
        )));
    }
    let has_topology_assignments = !assignments.is_empty()
        || !body_overrides.is_empty()
        || !material_appearances.is_empty()
        || !face_assignments.is_empty();
    Ok(DecodedMaterials {
        appearances,
        bindings,
        face_assignments,
        unread_faces,
        has_topology_assignments,
        untyped_distance_properties,
        given_up,
        physical_materials,
        mass_properties,
        body_presentation_names,
        occurrence_appearances,
        losses,
    })
}

fn scan_design_bulkstreams(
    scan: &ContainerScan<'_>,
    entries: &[&cadmpeg_core::ContainerEntry],
    workers: usize,
) -> Result<Vec<ScannedDesignBulkStream>, CodecError> {
    let scanned = if workers > 1 && entries.len() > 1 {
        crate::scoped::ordered(entries.len(), |index| {
            scan_one_design_bulkstream(scan, &entries[index].name)
        })
    } else {
        entries
            .iter()
            .map(|entry| scan_one_design_bulkstream(scan, &entry.name))
            .collect()
    };
    let mut out = Vec::with_capacity(entries.len());
    for entry in scanned {
        if let Some(stream) = entry? {
            out.push(stream);
        }
    }
    Ok(out)
}

fn scan_one_design_bulkstream(
    scan: &ContainerScan<'_>,
    stream_name: &str,
) -> Result<Option<ScannedDesignBulkStream>, CodecError> {
    let bytes = scan.entry_bytes(stream_name)?;
    let Some(metadata) = crate::design::decode::meta::metadata_for_bulk_stream(scan, stream_name)?
    else {
        return Ok(None);
    };
    let body_map = crate::design::decode::body::body_bindings(bytes, &metadata)?;
    let mut body_appearances = collect_body_appearances(bytes, &metadata)?;
    let occurrence_appearances = occurrences::read_stream(stream_name, bytes, &metadata)?;
    let presentations = crate::design::decode::presentation::scan_body_presentations(
        scan,
        stream_name,
        bytes,
        &metadata,
    )?;
    body_appearances.map_assumed.retain(|(entity, token)| {
        !presentations.iter().any(|presentation| {
            presentation.entity_suffix == *entity
                && matches!(presentation.owner, BodyPresentationOwner::Named { .. })
                && presentation
                    .material
                    .as_ref()
                    .is_some_and(|material| material.visual_guid == *token)
        })
    });
    Ok(Some(ScannedDesignBulkStream {
        stream: stream_name.to_owned(),
        body_map,
        body_appearances,
        occurrence_appearances,
        presentations,
    }))
}

/// Decode appearance assets and resolve body bindings through the ordered,
/// blob-qualified Design body-map pairs, closing the design-entity join
/// backbone in [spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials).
pub(crate) fn decode_with_body_bindings<'a>(
    ctx: &DecodeContext<'a>,
    scan: &ContainerScan<'a>,
    body_bindings: &[DesignBodyBinding],
) -> Result<DecodedMaterials, CodecError> {
    let assets = decode_assets(ctx, scan)?;
    let assignments = assets.design_assignments();
    bind_with_body_bindings(ctx, scan, assets, &assignments, body_bindings)
}

fn appearances_from_schema_records(
    ctx: &DecodeContext<'_>,
    records: &[cadmpeg_protein::DecodedRecord],
) -> Result<(Vec<Appearance>, usize), CodecError> {
    let mut textures = BTreeMap::new();
    let mut untyped_distance_properties = 0usize;
    for record in records {
        let texture = match texture_asset(ctx, record)? {
            TextureAssetResult::NotTexture => continue,
            TextureAssetResult::UnknownDistanceUnit { count } => {
                untyped_distance_properties = untyped_distance_properties
                    .checked_add(count)
                    .ok_or_else(|| {
                        CodecError::Malformed("untyped material distance count overflows".into())
                    })?;
                continue;
            }
            TextureAssetResult::Usable(texture) => *texture,
        };
        match textures.get(&texture.asset_guid) {
            None => {
                let key = texture.asset_guid.clone();
                textures.insert(key, texture);
            }
            Some(existing) if existing == &texture => {}
            Some(_) => {
                return Err(CodecError::malformed(format_args!(
                    "Protein texture asset {} has conflicting payloads",
                    texture.asset_guid
                )));
            }
        }
    }
    let mut appearances = Vec::new();
    for record in records.iter().filter(|record| {
        !matches!(
            record.schema.as_str(),
            "UnifiedBitmapSchema" | "BumpMapSchema"
        )
    }) {
        let mut properties = BTreeMap::new();
        let mut connected = Vec::new();
        for (id, property) in &record.properties {
            if let Some(value) = property
                .value()
                .and_then(cadmpeg_protein::property::PropertyValue::float_value)
            {
                properties.insert(neutral_property_name(id).to_owned(), value);
            }
            for guid in property.connections() {
                if let Some(texture) = textures.get(guid) {
                    let reference = texture.to_ref(ctx, id)?;
                    connected.push(reference);
                }
            }
        }
        connected.sort_by(|left, right| {
            left.slot
                .cmp(&right.slot)
                .then_with(|| left.asset_guid.cmp(&right.asset_guid))
        });
        let base_color = appearance_base_color(record)
            .map(|color| appearance_opacity(record, color))
            .transpose()?;
        let appearance = Appearance {
            id: crate::ids::appearance_id(appearance_key(&record.guid)?),
            name: Some(record.base.clone()),
            asset_guid: Some(record.guid.clone()),
            library_id: library_id(&record.asset_lib_id),
            visual_guid: if is_physical_schema(&record.schema) {
                None
            } else {
                Some(record.guid.clone())
            },
            physical_token: None,
            schema: Some(record.schema.clone()),
            category: None,
            base_color,
            properties: cadmpeg_core::text::named_entries(
                format_args!("f3d:design:appearance#{}", record.guid),
                properties,
            )?,
            textures: connected,
        };
        appearances.push(appearance);
    }
    Ok((appearances, untyped_distance_properties))
}

/// Resolve the one schema member that supplies an appearance's neutral base
/// colour. An enabled common tint replaces the shader family's primary colour;
/// a disabled or absent tint does not participate in selection.
fn appearance_base_color(record: &cadmpeg_protein::DecodedRecord) -> Option<Color> {
    color_property(record, appearance_base_color_property_id(record)?)
}

fn appearance_opacity(
    record: &cadmpeg_protein::DecodedRecord,
    color: Color,
) -> Result<Color, CodecError> {
    if record.schema != "GenericSchema" {
        return Ok(color);
    }
    let Some(property) = record.properties.get("generic_transparency") else {
        return Ok(color);
    };
    let transparency = property
        .value()
        .and_then(cadmpeg_protein::property::PropertyValue::float_value)
        .filter(|value| (0.0..=1.0).contains(&value.get()))
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "Protein asset {} generic_transparency must be a scalar in [0, 1]",
                record.guid
            ))
        })?;
    color
        .with_alpha(1.0 - transparency.get())
        .ok_or_else(|| CodecError::Malformed("Protein opacity is outside [0, 1]".into()))
}

/// Select the serialized color carrier that represents the neutral base color.
fn appearance_base_color_property_id(
    record: &cadmpeg_protein::DecodedRecord,
) -> Option<&'static str> {
    if matches!(
        record
            .properties
            .get("common_Tint_toggle")
            .and_then(|property| property.value()),
        Some(cadmpeg_protein::property::PropertyValue::Boolean(true))
    ) {
        return Some("common_Tint_color");
    }

    let id = match record.schema.as_str() {
        "GenericSchema" => "generic_diffuse",
        "MetalSchema" => "metal_color",
        "MetallicPaintSchema" => "metallicpaint_base_color",
        "PlasticVinylSchema" => "plasticvinyl_color",
        "PrismLayeredSchema" => "layered_diffuse",
        "PrismMetalSchema" => "metal_f0",
        "PrismOpaqueSchema" => "opaque_albedo",
        "PrismTransparentSchema" => "transparent_color",
        // `PrismCommonSchema` supplies the common fallback used by derived
        // families that do not define one primary constant-colour member.
        _ if record.properties.contains_key("surface_albedo") => "surface_albedo",
        _ => return None,
    };
    Some(id)
}

fn color_property(record: &cadmpeg_protein::DecodedRecord, id: &str) -> Option<Color> {
    let cadmpeg_protein::property::PropertyValue::Color([r, g, b, a]) =
        record
            .properties
            .get(id)
            .and_then(|property| property.value())?
    else {
        return None;
    };
    decoded_color([r.get(), g.get(), b.get(), a.get()])
}

fn decoded_color(values: [f64; 4]) -> Option<Color> {
    values
        .iter()
        .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
        .then(|| Color::new(values[0], values[1], values[2], values[3]))
        .flatten()
}

impl DecodedMaterialAssets {
    pub(crate) fn design_assignments(&self) -> Vec<DesignMaterialAssignment> {
        assignments_from_streams(&self.bulkstreams)
    }
}

#[cfg(test)]
fn decode_design_assignments(
    scan: &ContainerScan,
) -> Result<Vec<DesignMaterialAssignment>, CodecError> {
    let entries = scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
        .collect::<Vec<_>>();
    Ok(assignments_from_streams(&scan_design_bulkstreams(
        scan, &entries, 1,
    )?))
}

fn assignments_from_streams(streams: &[ScannedDesignBulkStream]) -> Vec<DesignMaterialAssignment> {
    let mut out = Vec::new();
    for stream in streams {
        let body_map = index_body_map(&stream.body_map);
        for presentation in &stream.presentations {
            let Some(material) = presentation.material.clone() else {
                continue;
            };
            let crate::design::decode::presentation::BodyPresentationOwner::Named {
                entity_id,
                entity_id_offset,
            } = presentation.owner.clone()
            else {
                continue;
            };
            let Some(body_binding) =
                unique_body_map_pair_indexed(&body_map, presentation.entity_suffix)
            else {
                continue;
            };
            let assignment = DesignMaterialAssignment {
                id: crate::ids::native_scoped_id(
                    &stream.stream,
                    "material-assignment",
                    presentation.byte_offset,
                ),
                asm_body_key: body_binding.asm_key,
                asm_body_key_offset: u64_from_index(body_binding.asm_key_offset),

                entity_suffix_offset: u64_from_index(body_binding.entity_suffix_offset()),
                entity_id,
                entity_id_offset,
                visual_guid: material.visual_guid,
                visual_guid_offset: material.visual_guid_offset,
                physical_token: Some(crate::records::identity::RecordedValue {
                    value: material.physical_token,
                    offset: material.physical_token_offset,
                }),
                visual_preset: material.visual_preset.map(|field| {
                    crate::records::identity::RecordedValue {
                        value: field.value,
                        offset: field.offset,
                    }
                }),
            };
            out.push(assignment);
        }
    }
    out
}

/// One per-body appearance joined through its exact Design body-map pair.
struct BodyAppearance {
    /// Solved body selected by the exact blob-qualified body-map pair.
    body: BodyId,
    /// The body's design-entity suffix.
    entity_suffix: u64,
    /// Complete serialized visual token bound by the body record.
    visual_guid: DesignVisualToken,
}

/// Decode per-body appearance overrides from browser body records in every
/// Design `BulkStream` and join them through the exact BREP body-map pair
/// ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).
fn decode_body_appearance_overrides(
    ctx: &DecodeContext<'_>,
    bulkstreams: &[ScannedDesignBulkStream],
    body_maps: &[FastMap<u64, BodyMapEntry<'_>>],
    body_index: &FastMap<(&str, u64, u64, u64, u64), ResolvedBodyEntry<'_>>,
) -> Result<Vec<BodyAppearance>, CodecError> {
    let mut out = Vec::new();
    for (stream, body_map) in bulkstreams.iter().zip(body_maps) {
        let mut appearances =
            dedup_browser_body_appearances(ctx, stream.body_appearances.set.clone())?;
        for presentation in &stream.presentations {
            if presentation.owner != BodyPresentationOwner::Bare {
                continue;
            }
            let Some(material) = &presentation.material else {
                continue;
            };
            if presentation.browser_node.is_none() && material.rgba.is_none() {
                continue;
            }
            appearances.push((presentation.entity_suffix, material.visual_guid.clone()));
        }
        for (entity_suffix, visual_guid) in appearances {
            let Some(body) = appearance_body(stream, body_map, body_index, entity_suffix)? else {
                continue;
            };
            out.push(BodyAppearance {
                body,
                entity_suffix,
                visual_guid,
            });
        }
    }
    out.sort_by(|left, right| {
        left.body
            .cmp(&right.body)
            .then_with(|| left.entity_suffix.cmp(&right.entity_suffix))
            .then_with(|| left.visual_guid.cmp(&right.visual_guid))
    });
    out.dedup_by(|left, right| {
        left.body == right.body
            && left.entity_suffix == right.entity_suffix
            && left.visual_guid == right.visual_guid
    });
    Ok(out)
}

/// The body that `entity_suffix` names in the body map of `stream`.
fn appearance_body(
    stream: &ScannedDesignBulkStream,
    body_map: &FastMap<u64, BodyMapEntry<'_>>,
    body_index: &FastMap<(&str, u64, u64, u64, u64), ResolvedBodyEntry<'_>>,
    entity_suffix: u64,
) -> Result<Option<BodyId>, CodecError> {
    let Some(map_pair) = unique_body_map_pair_indexed(body_map, entity_suffix) else {
        return Ok(None);
    };
    let binding = binding_for_map_pair(
        body_index,
        &crate::ids::native_design_body_binding_id(&stream.stream, map_pair.asm_key_offset),
        map_pair.asm_key,
        u64_from_index(map_pair.asm_key_offset),
        map_pair.entity_suffix,
        u64_from_index(map_pair.entity_suffix_offset()),
    )?;
    Ok(binding.and_then(|binding| binding.body.clone()))
}

/// One per-face appearance assignment from a Design `BulkStream`.
///
/// The face GUID joins the BREP face that carries the same GUID in its
/// `NEUTRON_Material_attrib_def` attribute
/// ([spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials)).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FaceAppearanceAssignment {
    /// The face GUID shared with the BREP face attribute.
    pub(crate) face_guid: String,
    /// Complete serialized visual token bound by the face record.
    pub(crate) visual_guid: DesignVisualToken,
    /// Face-local neutral color carried by a legacy assignment entry.
    pub(crate) color: Option<Color>,
    pub(crate) owner: EntryOwner,
    /// The entry has no inline type GUID, the selector name of its form, and a
    /// visual token of the common length.
    pub(crate) common_form: bool,
}

/// The most code units of a visual token of the common length.
const COMMON_VISUAL_TOKEN_UNITS: usize = 256;

/// Whether `token`, which is ASCII, has the common length.
fn is_common_visual_token(token: &DesignVisualToken) -> bool {
    token.len() <= COMMON_VISUAL_TOKEN_UNITS
}

/// The body whose record stores a face entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EntryOwner {
    /// No body-presentation record stores the entry, or no body joins it.
    Unknown,
    /// The Design stream and the entity suffix of a body-presentation record.
    Record {
        stream: String,
        entity: u64,
    },
    Body(BodyId),
}

/// The per-face appearance assignments of a design.
#[derive(Default)]
struct FaceAppearances {
    settled: Vec<FaceAppearanceAssignment>,
    /// The assignments of entries whose reading is assumed.
    assumed: Vec<FaceAppearanceAssignment>,
    /// The settled entries whose default colour is assumed to state no colour.
    assumed_default_colors: usize,
    /// The face GUIDs of the entries that are not read.
    unread: BTreeSet<String>,
}

impl FaceAppearances {
    /// Refuse each assumed entry whose stored colour differs from that of the
    /// appearance that it names.
    fn refuse_other_colors(&mut self, appearances: &[Appearance]) {
        if self.assumed.is_empty() {
            return;
        }
        let index = AppearanceIndex::new(appearances);
        for assignment in std::mem::take(&mut self.assumed) {
            let shown = index
                .token(appearances, &assignment.visual_guid)
                .appearance()
                .and_then(|appearance| appearance.base_color);
            let differs = assignment
                .color
                .zip(shown)
                .is_some_and(|(stored, shown)| !same_face_color(stored, shown));
            if differs {
                self.unread.insert(assignment.face_guid);
            } else {
                self.assumed.push(assignment);
            }
        }
    }
}

fn same_face_color(left: Color, right: Color) -> bool {
    [
        (left.r(), right.r()),
        (left.g(), right.g()),
        (left.b(), right.b()),
    ]
    .iter()
    .all(|(left, right)| (left - right).abs() <= FACE_COLOR_TOLERANCE)
}

/// Decode per-face appearance assignments from every Design `BulkStream`.
///
/// [`face_entries`] decodes the counted entries of a record, and
/// [`modern_face_appearance_assignments`] the paired-library form. Both forms
/// stay inside one exact primary-index frame
/// ([spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials)).
fn decode_face_appearance_assignments(scan: &ContainerScan) -> Result<FaceAppearances, CodecError> {
    let mut out = FaceAppearances::default();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        let Some(metadata) =
            crate::design::decode::meta::metadata_for_bulk_stream(scan, &entry.name)?
        else {
            continue;
        };
        let versions = body_presentation_versions(&metadata);
        for frame in crate::metastream::primary_record_frames(&metadata, bytes.len())? {
            let version = versions.get(&frame.entity_id).copied();
            let record = &bytes[frame.start..frame.end];
            let (mut entries, mut paired) = record_face_appearances(record, version);
            if version.is_some() {
                for face in entries
                    .settled
                    .iter_mut()
                    .chain(&mut entries.assumed)
                    .chain(&mut paired)
                {
                    face.owner = EntryOwner::Record {
                        stream: entry.name.clone(),
                        entity: frame.entity_id,
                    };
                }
                out.unread.extend(entries.unread);
                out.assumed.extend(entries.assumed);
            }
            out.assumed_default_colors += entries.assumed_default_colors;
            out.settled.extend(entries.settled);
            out.settled.extend(paired);
        }
    }
    Ok(out)
}

/// Decode the entries and the paired-library assignments of one Design
/// primary-index frame. The paired-library form starts as an entry does, and
/// is no unread entry.
fn record_face_appearances(
    record: &[u8],
    version: Option<u32>,
) -> (FaceEntries, Vec<FaceAppearanceAssignment>) {
    let mut entries = face_entries(record, version);
    let paired = modern_face_appearance_assignments(record, &lp_utf16_strings(record));
    entries
        .unread
        .retain(|guid| paired.iter().all(|face| face.face_guid != *guid));
    (entries, paired)
}

/// Decode a synthetic test slice as one Design primary-index frame.
#[cfg(test)]
fn face_appearance_assignments(bytes: &[u8]) -> Vec<FaceAppearanceAssignment> {
    let (entries, paired) = record_face_appearances(bytes, None);
    entries.settled.into_iter().chain(paired).collect()
}

/// The colour that a face entry states. An entry whose components are the
/// default `(0, 0, 0, 1)` states none, and its face takes the colour of its
/// appearance.
fn stated_face_color(color: Color) -> Option<Color> {
    ([color.r(), color.g(), color.b()] != [0.0; 3]).then_some(color)
}

/// Decode a face-scoped appearance assignment from the paired-library marker
/// form.
///
/// The assignment envelope ends with the visual token and the two library
/// marker GUIDs. Two lower-case GUIDs precede the tail through fixed carrier
/// gaps; the second is the B-rep face-attribute identity. Other paired-library
/// envelopes do not satisfy this grammar.
fn modern_face_appearance_assignments(
    bytes: &[u8],
    strings: &[(usize, String)],
) -> Vec<FaceAppearanceAssignment> {
    const LP_GUID_BYTES: usize = 4 + GUID_LEN * 2;
    const FIRST_GUID_GAP: usize = 25;
    const FACE_GUID_GAP: usize = 28;

    let mut out = Vec::new();
    for (index, (marker_at, marker)) in strings.iter().enumerate() {
        if marker != APPEARANCE_LIBRARY_ID_PAIR[0]
            || strings
                .get(index + 1)
                .is_none_or(|(_, next)| next != APPEARANCE_LIBRARY_ID_PAIR[1])
        {
            continue;
        }
        let Some((visual_at, visual)) = index.checked_sub(1).and_then(|at| strings.get(at)) else {
            continue;
        };
        let Some((_, visual_len)) = lp_utf16_string_at(bytes, *visual_at) else {
            continue;
        };
        if visual_at.checked_add(visual_len) != Some(*marker_at) {
            continue;
        }

        let visual_text = visual.to_owned();
        let Ok(visual) = DesignVisualToken::try_from(visual_text) else {
            continue;
        };
        let Some((_, first_library_len)) = lp_utf16_string_at(bytes, *marker_at) else {
            continue;
        };
        let Some(second_library_at) = marker_at.checked_add(first_library_len).and_then(|end| {
            let separator_end = end.checked_add(4)?;
            (bytes.get(end..separator_end) == Some(&[0; 4])).then_some(separator_end)
        }) else {
            continue;
        };
        if strings.get(index + 1).map(|(at, _)| *at) != Some(second_library_at) {
            continue;
        }

        let Some(face_end) = visual_at.checked_sub(FACE_GUID_GAP) else {
            continue;
        };
        let Some(face_at) = face_end.checked_sub(LP_GUID_BYTES) else {
            continue;
        };
        let Some((face_guid, face_len)) = lp_utf16_string_at(bytes, face_at) else {
            continue;
        };
        if face_at.checked_add(face_len) != Some(face_end)
            || !is_lowercase_guid(&face_guid)
            || !is_face_to_visual_gap(bytes.get(face_end..*visual_at))
        {
            continue;
        }

        let Some(first_guid_end) = face_at.checked_sub(FIRST_GUID_GAP) else {
            continue;
        };
        let Some(first_guid_at) = first_guid_end.checked_sub(LP_GUID_BYTES) else {
            continue;
        };
        let Some((first_guid, first_guid_len)) = lp_utf16_string_at(bytes, first_guid_at) else {
            continue;
        };
        if first_guid_at.checked_add(first_guid_len) != Some(first_guid_end)
            || !is_lowercase_guid(&first_guid)
            || !is_first_guid_to_face_gap(bytes.get(first_guid_end..face_at))
        {
            continue;
        }
        out.push(FaceAppearanceAssignment {
            face_guid,
            common_form: is_common_visual_token(&visual),
            visual_guid: visual,
            color: None,
            owner: EntryOwner::Unknown,
        });
    }
    out
}

/// Validate the fixed carrier gap after the first lower-case GUID of a paired
/// face-appearance envelope. Its leading eight-byte field is not framing; the
/// remaining bytes are invariant.
fn is_first_guid_to_face_gap(gap: Option<&[u8]>) -> bool {
    gap.is_some_and(|gap| {
        gap.len() == 25
            && gap.get(8..16) == Some(&[0; 8])
            && gap.get(16..20) == Some(&1_u32.to_le_bytes())
            && gap.get(20..22) == Some(&[1, 1])
            && gap.get(22..25) == Some(&[0; 3])
    })
}

/// Validate the fixed presentation tail between the B-rep face GUID and the
/// visual token.
fn is_face_to_visual_gap(gap: Option<&[u8]>) -> bool {
    gap.is_some_and(|gap| {
        gap.len() == 28
            && gap.get(0..12) == Some(&[0; 12])
            && gap.get(12..16) == Some(&1_f32.to_le_bytes())
            && local_reference_target(gap, 16, false).is_some_and(|target| target != 0)
            && gap.get(27) == Some(&0)
    })
}

/// Whether the complete value is a lower-case hyphenated hexadecimal GUID.
fn is_lowercase_guid(value: &str) -> bool {
    value.len() == GUID_LEN
        && is_guid_prefix(value)
        && value[..GUID_LEN]
            .bytes()
            .all(|byte| !byte.is_ascii_uppercase())
}

/// The appearances that one Design `BulkStream` states for its bodies, by
/// entity suffix.
#[derive(Default)]
struct BodyAppearances {
    /// The appearances set on a body.
    set: Vec<(u64, DesignVisualToken)>,
    /// The appearances of the materials of the bodies, and those set on a body
    /// that the record of another body replaces.
    material: Vec<(u64, DesignVisualToken)>,
    /// The bodies whose record stores a visual token.
    stored: Vec<u64>,
    /// The bodies that have, or can have, an appearance of their own.
    own: Vec<(u64, occurrences::OwnAppearance)>,
    /// The members of `set` and `material` from a record of a type version
    /// without a settled meaning.
    version_assumed: Vec<(u64, DesignVisualToken)>,
    /// The members of `set` that only the record of another body gives.
    owner_assumed: Vec<(u64, DesignVisualToken)>,
    /// The appearances of a record that the body map alone, or a browser node
    /// of a form that is not settled, joins to a body, without those of a named
    /// owner.
    map_assumed: Vec<(u64, DesignVisualToken)>,
}

/// The type version of each body-presentation record, by its entity ID.
fn body_presentation_versions(
    metadata: &crate::metastream::MetaStream,
) -> std::collections::HashMap<u64, u32> {
    metadata
        .types
        .iter()
        .filter(|row| {
            row.type_guid
                .as_str()
                .eq_ignore_ascii_case(crate::records::presentation::BODY_PRESENTATION_TYPE_GUID)
        })
        .flat_map(|row| {
            let version = row.version;
            row.entities.values().map(move |entity| (*entity, version))
        })
        .collect()
}

/// Read the body-presentation records of one Design `BulkStream`.
///
/// The appearance records of faces and features store the same library marker
/// after a visual token and name no body.
fn collect_body_appearances(
    bytes: &[u8],
    metadata: &crate::metastream::MetaStream,
) -> Result<BodyAppearances, CodecError> {
    let bodies = body_presentation_versions(metadata);
    let mut out = BodyAppearances::default();
    if bodies.is_empty() {
        return Ok(out);
    }
    let scanned = crate::design::decode::body::scanned_browser_node_entities(bytes);
    let stream_nodes =
        crate::design::decode::presentation::browser_node_guids(bytes, metadata, &scanned)?;
    let nodes = &stream_nodes.named;
    let is_node = |guid: &str| scanned.contains_key(guid) || stream_nodes.every.contains_key(guid);
    let mut unnamed_set = Vec::new();
    let containers = metadata
        .types
        .iter()
        .filter(|row| {
            row.type_guid
                .as_str()
                .eq_ignore_ascii_case(crate::records::presentation::BREP_CONTAINER_TYPE_GUID)
        })
        .flat_map(|row| row.entities.values().copied())
        .collect::<BTreeSet<u64>>();
    let mut owned = BTreeSet::new();
    for frame in crate::metastream::primary_record_frames(metadata, bytes.len())? {
        if let Some(version) = bodies.get(&frame.entity_id) {
            let stored_record = &bytes[frame.start..frame.end];
            let record = lp_utf16_strings(stored_record);
            // The entry that names the appearance of the body itself.
            let own = stored_appearance(&record).filter(|(visual, _)| {
                BODY_ENTRY_VERSIONS.contains(version)
                    && is_body_entry(stored_record, record[*visual].0, *version, |entity| {
                        containers.contains(&entity)
                    })
            });
            let settled = |entity: u64, token: &str| {
                SETTLED_BODY_APPEARANCE_VERSIONS.contains(version)
                    || (entity == frame.entity_id
                        && own.is_some_and(|(visual, _)| record[visual].1 == token))
            };
            let set = body_record_appearances(&record, nodes);
            let names_assumed_node = record
                .iter()
                .any(|(_, value)| stream_nodes.assumed.contains(&value.to_ascii_lowercase()));
            if names_assumed_node {
                out.map_assumed.extend(set.iter().cloned());
            }
            out.version_assumed.extend(
                set.iter()
                    .filter(|(entity, token)| !settled(*entity, token))
                    .cloned(),
            );
            for given in &set {
                if given.0 == frame.entity_id {
                    owned.insert(given.clone());
                } else {
                    out.owner_assumed.push(given.clone());
                }
            }
            let names_body = set.iter().any(|(entity, _)| *entity == frame.entity_id);
            out.set.extend(set);
            out.own
                .extend(own_appearances(&record, nodes, is_node, frame.entity_id));
            let Some((visual, library)) = stored_appearance(&record) else {
                if stores_unread_token(&record, is_node) {
                    out.stored.push(frame.entity_id);
                }
                continue;
            };
            out.stored.push(frame.entity_id);
            let unnamed = *version < crate::records::presentation::BODY_PRESENTATION_TYPE_VERSION
                && !names_body
                && names_no_other_body(&record, &stream_nodes.every, frame.entity_id);
            let names_node = record_node_candidate(&record, visual, nodes) == Some(frame.entity_id);
            let given = match library {
                APPEARANCE_LIBRARY_ID if unnamed => &mut unnamed_set,
                crate::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID
                    if unnamed || names_node =>
                {
                    &mut out.material
                }
                _ => continue,
            };
            if let Ok(token) = DesignVisualToken::try_from(record[visual].1.clone()) {
                if !settled(frame.entity_id, &token) {
                    out.version_assumed.push((frame.entity_id, token.clone()));
                }
                if !names_node || names_assumed_node {
                    out.map_assumed.push((frame.entity_id, token.clone()));
                }
                owned.insert((frame.entity_id, token.clone()));
                given.push((frame.entity_id, token));
            }
        }
    }
    out.owner_assumed.retain(|given| !owned.contains(given));
    let named = out
        .set
        .iter()
        .map(|(entity, _)| *entity)
        .collect::<BTreeSet<_>>();
    // Which of the two the body shows is open (DR-4237): the appearance from
    // the record of another body replaces the one from the body's own record.
    let (replaced, set) = unnamed_set
        .into_iter()
        .partition::<Vec<_>, _>(|(entity, _)| named.contains(entity));
    out.material.extend(replaced);
    out.set.extend(set);
    Ok(out)
}

/// Whether the preset of an appearance of the physical-material library names
/// another material than that of the body, so that it is not the appearance of
/// that material.
fn preset_names_another_material(strings: &[(usize, String)], visual: usize) -> bool {
    let material =
        named_physical_library(strings).and_then(|library| strings.get(library.checked_add(1)?));
    let preset_material = strings
        .get(visual + 2)
        .and_then(|(_, preset)| preset.split_once("_physmat_aspects"));
    preset_material
        .zip(material)
        .is_some_and(|((named, _), (_, material))| named != material)
}

/// The bodies to which the body-presentation record of `entity` gives an
/// appearance of their own.
fn own_appearances(
    strings: &[(usize, String)],
    nodes: &std::collections::HashMap<String, u64>,
    is_node: impl Fn(&str) -> bool,
    entity: u64,
) -> Vec<(u64, occurrences::OwnAppearance)> {
    use occurrences::OwnAppearance;

    let stored = match stored_appearance(strings) {
        Some((visual, crate::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID)) => {
            Some(if preset_names_another_material(strings, visual) {
                OwnAppearance::Assumed
            } else {
                OwnAppearance::Unclear
            })
        }
        Some((visual, APPEARANCE_LIBRARY_ID))
            if record_node_candidate(strings, visual, nodes)
                .is_none_or(|named| named == entity) =>
        {
            Some(OwnAppearance::Set)
        }
        Some(_) => Some(OwnAppearance::Assumed),
        None => stores_unread_token(strings, is_node).then_some(OwnAppearance::Assumed),
    };
    let named = body_record_appearances(strings, nodes)
        .into_iter()
        .filter(|(named, _)| *named != entity)
        .map(|(named, _)| (named, OwnAppearance::Assumed));
    stored
        .map(|origin| (entity, origin))
        .into_iter()
        .chain(named)
        .collect()
}

/// The appearances that the strings of one body-presentation record state for its body
/// through a browser-node GUID. The face entries of a record precede its
/// physical-material library identifier, so no candidate window reaches them.
fn body_record_appearances(
    strings: &[(usize, String)],
    nodes: &std::collections::HashMap<String, u64>,
) -> Vec<(u64, DesignVisualToken)> {
    let own = stored_appearance(strings).map(|(visual, _)| visual);
    let mut window = BodyNodeWindow::new(strings, nodes);
    marked_visual_tokens(strings)
        .filter_map(|(index, visual)| {
            let entity = if Some(index) == own {
                record_node_candidate(strings, index, nodes)
            } else {
                window.candidate(index)
            };
            entity.map(|entity| (entity, visual))
        })
        .collect()
}

/// The index of the library identifier of the physical material: the one before
/// the first physical-material token.
fn named_physical_library(strings: &[(usize, String)]) -> Option<usize> {
    strings.windows(2).position(names_physical_material)
}

/// Whether `pair` is a library identifier and a physical-material token.
fn names_physical_material(pair: &[(usize, String)]) -> bool {
    let [(_, library), (_, token)] = pair else {
        return false;
    };
    names_guid(library)
        && token
            .strip_prefix("Prism")
            .unwrap_or(token)
            .strip_prefix("Material-")
            .is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            })
}

fn names_guid(value: &str) -> bool {
    crate::records::presentation::visual_token(value).is_some()
}

/// The index of the physical-material library identifier, with or without a
/// physical-material token after it.
fn physical_library(strings: &[(usize, String)]) -> Option<usize> {
    named_physical_library(strings).or_else(|| {
        strings.iter().position(|(_, value)| {
            value == crate::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID
        })
    })
}

/// The index of the visual token of the body of one body-presentation record,
/// and the library identifier after it. The face entries of a record precede
/// the library identifier of its physical material. A record whose physical
/// material has neither the standard library nor a numbered token ends with the
/// two strings and a preset.
fn stored_appearance(strings: &[(usize, String)]) -> Option<(usize, &str)> {
    use crate::records::presentation::{
        MODERN_APPEARANCE_LIBRARY_IDS, PHYSICAL_MATERIAL_LIBRARY_ID,
    };
    let is_library = |value: &str| {
        value == PHYSICAL_MATERIAL_LIBRARY_ID
            || value == APPEARANCE_LIBRARY_ID
            || value == MODERN_APPEARANCE_LIBRARY_IDS[0]
    };
    let library = strings.iter().rposition(|(_, value)| is_library(value))?;
    let after_material = physical_library(strings).is_some_and(|physical| library > physical);
    let at_end = named_physical_library(strings).is_none()
        && strings[library + 1..]
            .iter()
            .all(|(_, value)| !names_guid(value) || value == MODERN_APPEARANCE_LIBRARY_IDS[1]);
    let visual = library.checked_sub(1)?;
    (after_material || (at_end && names_guid(&strings[visual].1)))
        .then(|| (visual, strings[library].1.as_str()))
}

/// Whether no string of the body-presentation record of `entity` is the GUID
/// of a browser node of another body. The body-map pair of the record then
/// names its body.
fn names_no_other_body(
    strings: &[(usize, String)],
    stream_nodes: &std::collections::HashMap<String, Option<u64>>,
    entity: u64,
) -> bool {
    strings.iter().all(|(_, value)| {
        stream_nodes
            .get(&value.to_ascii_lowercase())
            .is_none_or(|named| *named == Some(entity))
    })
}

/// Whether a record in which [`stored_appearance`] finds no visual token
/// stores one in a form that the decoder does not read.
fn stores_unread_token(strings: &[(usize, String)], is_node: impl Fn(&str) -> bool) -> bool {
    let is_token = |value: &str| names_guid(value) && !is_node(&value.to_ascii_lowercase());
    match named_physical_library(strings) {
        Some(library) => strings[library + 2..]
            .iter()
            .any(|(_, value)| is_token(value)),
        // The GUIDs of the faces of a record are lower-case.
        None => strings
            .iter()
            .any(|(_, value)| is_token(value) && !is_lowercase_guid(value)),
    }
}

/// Each visual token that an appearance-library marker follows, with the index
/// of the token among `strings`.
fn marked_visual_tokens(
    strings: &[(usize, String)],
) -> impl Iterator<Item = (usize, DesignVisualToken)> + '_ {
    strings
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[1].1 == APPEARANCE_LIBRARY_ID)
        .filter_map(|(index, pair)| {
            DesignVisualToken::try_from(pair[0].1.clone())
                .ok()
                .map(|visual| (index, visual))
        })
}

fn dedup_browser_body_appearances(
    ctx: &DecodeContext<'_>,
    mut out: Vec<(u64, DesignVisualToken)>,
) -> Result<Vec<(u64, DesignVisualToken)>, CodecError> {
    let mut keep = ctx.alloc_filled(out.len(), false, "mark F3D unique browser appearances")?;
    let mut seen = std::collections::HashSet::with_capacity(out.len());
    for (index, (entity_suffix, visual)) in out.iter().enumerate() {
        let text: &str = visual;
        if seen.contains(&(*entity_suffix, text)) {
            continue;
        }

        seen.insert((*entity_suffix, text));
        keep[index] = true;
    }
    drop(seen);
    let mut index = 0;
    out.retain(|_| {
        let retain = keep[index];
        index += 1;
        retain
    });
    Ok(out)
}

#[cfg(test)]
pub(crate) fn browser_body_appearances(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    nodes: &std::collections::HashMap<String, u64>,
) -> Result<Vec<(u64, DesignVisualToken)>, CodecError> {
    dedup_browser_body_appearances(
        ctx,
        body_record_appearances(&lp_utf16_strings(bytes), nodes),
    )
}

/// The browser-node entities a run of strings names.
#[derive(Clone, Copy)]
enum NamedEntity {
    None,
    One(u64),
    Several,
}

/// The first string of the candidate window that the library identifier at
/// `library` opens: the third string before it.
fn window_start(library: usize) -> usize {
    library - library.min(3)
}

/// The candidate window of successive visual tokens: the three strings before
/// the library identifier of the physical material, and every string from it
/// to the token, which is outside the window. The identifier is the last one of
/// the standard library at or before the token, or else the first one before a
/// physical-material token.
struct BodyNodeWindow<'a> {
    strings: &'a [(usize, String)],
    nodes: &'a std::collections::HashMap<String, u64>,
    /// The end of the window.
    end: usize,
    /// The entities the window names, where an identifier opens one.
    named: Option<NamedEntity>,
}

impl<'a> BodyNodeWindow<'a> {
    fn new(
        strings: &'a [(usize, String)],
        nodes: &'a std::collections::HashMap<String, u64>,
    ) -> Self {
        Self {
            strings,
            nodes,
            end: 0,
            named: None,
        }
    }

    /// The one entity the window of the token at `visual_index` names. The
    /// indexes of successive calls do not decrease.
    fn candidate(&mut self, visual_index: usize) -> Option<u64> {
        for index in self.end..=visual_index {
            if self.strings[index].1 == crate::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID {
                self.open(index, index);
            } else if self.named.is_none()
                && index > 0
                && names_physical_material(&self.strings[index - 1..=index])
            {
                self.open(index - 1, index);
            }
            if index < visual_index {
                self.include(index);
            }
        }
        self.end = visual_index;
        match self.named {
            Some(NamedEntity::One(entity)) => Some(entity),
            Some(NamedEntity::None | NamedEntity::Several) | None => None,
        }
    }

    /// Opens the window of the identifier at `library`, up to `end`.
    fn open(&mut self, library: usize, end: usize) {
        self.named = Some(NamedEntity::None);
        for index in window_start(library)..end {
            self.include(index);
        }
    }

    fn include(&mut self, index: usize) {
        let Some(named) = &mut self.named else {
            return;
        };
        if matches!(named, NamedEntity::Several) {
            return;
        }
        let Some(&entity) = self.nodes.get(&self.strings[index].1.to_ascii_lowercase()) else {
            return;
        };
        *named = match *named {
            NamedEntity::None => NamedEntity::One(entity),
            NamedEntity::One(previous) if previous == entity => NamedEntity::One(entity),
            NamedEntity::One(_) | NamedEntity::Several => NamedEntity::Several,
        };
    }
}

/// The one browser-node entity that the strings before the visual token of the
/// body in a body-presentation record name: those of a [`BodyNodeWindow`], or
/// every one where the record has no library identifier of a physical material.
fn record_node_candidate(
    strings: &[(usize, String)],
    visual_index: usize,
    nodes: &std::collections::HashMap<String, u64>,
) -> Option<u64> {
    let read = &strings[..=visual_index];
    let library = read
        .iter()
        .rposition(|(_, value)| value == crate::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID)
        .or_else(|| named_physical_library(read))
        .unwrap_or(0);
    let mut named = strings[window_start(library)..visual_index]
        .iter()
        .filter_map(|(_, value)| nodes.get(&value.to_ascii_lowercase()).copied());
    let first = named.next()?;
    named.all(|entity| entity == first).then_some(first)
}

/// Admit an appearance asset GUID as an appearance identity key.
fn appearance_key(guid: &str) -> Result<cadmpeg_ir::ids::IdentityKey, CodecError> {
    cadmpeg_ir::ids::IdentityKey::try_new(guid).map_err(|error| {
        CodecError::malformed(format_args!("F3D appearance identity is invalid: {error}"))
    })
}

fn bind_bodies(
    appearances: &[Appearance],
    assignments: &[DesignMaterialAssignment],
    act_channels: &std::collections::HashMap<u64, BTreeMap<String, String>>,
    body_index: &FastMap<(&str, u64, u64, u64, u64), ResolvedBodyEntry<'_>>,
    selections: &mut BodySelections,
) -> Result<Vec<AppearanceBinding>, CodecError> {
    let index = AppearanceIndex::new(appearances);
    let mut out = Vec::new();
    for assignment in assignments {
        let Some(body) = binding_for_map_pair(
            body_index,
            &assignment.id,
            assignment.asm_body_key,
            assignment.asm_body_key_offset,
            assignment.entity_id.suffix(),
            assignment.entity_suffix_offset,
        )?
        .and_then(|binding| binding.body.clone()) else {
            continue;
        };
        selections
            .assigned
            .insert((body.clone(), assignment.visual_guid.to_ascii_lowercase()));
        let selection = index.assignment(appearances, assignment);
        let Some(appearance) = selections.select(&body, selection) else {
            continue;
        };
        out.push(AppearanceBinding {
            id: crate::ids::assignment_appearance_binding_id(
                assignment.entity_id.as_str(),
                assignment.visual_guid.identity_key(),
            )
            .map_err(|error| {
                CodecError::malformed(format_args!(
                    "F3D appearance binding identity is invalid: {error}"
                ))
            })?,
            target: AppearanceTarget::Body(body).into(),
            appearance: appearance.id.clone(),
            precedence: None,
            source_entity_id: Some(assignment.entity_id.as_str().to_owned()),
            visible: None,
            channels: named_act_channels(
                format_args!(
                    "f3d:appearance:binding#{}:{}",
                    assignment.entity_id.as_str(),
                    assignment.visual_guid
                ),
                act_channels.get(&assignment.entity_id.suffix()),
            )?,
            native_ref: None,
        });
    }
    Ok(out)
}

enum ResolvedBodyEntry<'a> {
    Unique(&'a DesignBodyBinding),
    Ambiguous,
}

fn index_body_bindings<'a>(
    body_bindings: &'a [DesignBodyBinding],
) -> FastMap<(&'a str, u64, u64, u64, u64), ResolvedBodyEntry<'a>> {
    let mut map: FastMap<(&'a str, u64, u64, u64, u64), ResolvedBodyEntry<'a>> = FastMap::default();
    map.reserve(body_bindings.len());
    for binding in body_bindings {
        let Some(stream) = crate::ids::native_stream(binding.id()) else {
            continue;
        };
        let key = (
            stream,
            binding.asm_body_key,
            binding.asm_body_key_offset(),
            binding.entity_suffix,
            binding.entity_suffix_offset(),
        );
        map.entry(key)
            .and_modify(|entry| *entry = ResolvedBodyEntry::Ambiguous)
            .or_insert(ResolvedBodyEntry::Unique(binding));
    }
    map
}

/// Resolve one material owner through its exact ordered body-map pair.
///
/// ASM keys are local to the pair's BREP basename.
fn binding_for_map_pair<'a>(
    body_index: &FastMap<(&str, u64, u64, u64, u64), ResolvedBodyEntry<'a>>,
    owner_id: &str,
    asm_body_key: u64,
    asm_body_key_offset: u64,
    entity_suffix: u64,
    entity_suffix_offset: u64,
) -> Result<Option<&'a DesignBodyBinding>, CodecError> {
    let owner_stream = crate::ids::native_stream(owner_id).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "F3D material owner has no native stream: {owner_id}"
        ))
    })?;
    match body_index.get(&(
        owner_stream,
        asm_body_key,
        asm_body_key_offset,
        entity_suffix,
        entity_suffix_offset,
    )) {
        None => Ok(None),
        Some(ResolvedBodyEntry::Unique(binding)) => Ok(Some(binding)),
        Some(ResolvedBodyEntry::Ambiguous) => Err(CodecError::malformed(format_args!(
            "F3D material owner {owner_id} matches multiple exact body-map pairs"
        ))),
    }
}

fn decode_act_channels(
    scan: &ContainerScan,
) -> Result<std::collections::HashMap<u64, BTreeMap<String, String>>, CodecError> {
    let mut out = std::collections::HashMap::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_act_stream(entry))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        let mut position = 0usize;
        while position + 4 <= bytes.len() {
            let Some((tag, after_tag)) = lp_ascii_printable(bytes, position)? else {
                position += 1;
                continue;
            };
            if tag.len() != 3 || !tag.bytes().all(|byte| byte.is_ascii_digit()) {
                position += 1;
                continue;
            }
            let Some(count) = View::u32_le_at(bytes, after_tag + 14) else {
                break;
            };
            if bytes.get(after_tag + 4..after_tag + 14) != Some(&[0u8; 10]) {
                position += 1;
                continue;
            }
            if !(1..=8).contains(&count) {
                position += 1;
                continue;
            }
            let mut cursor = after_tag + 18;
            let mut channels = BTreeMap::new();
            let mut valid = true;
            for _ in 0..count {
                let Some((name, after_name)) = lp_ascii_printable(bytes, cursor)? else {
                    valid = false;
                    break;
                };
                let Some((guid, after_guid)) = lp_utf16_bounded(bytes, after_name, 1..=64) else {
                    valid = false;
                    break;
                };
                if guid.len() != 36 {
                    valid = false;
                    break;
                }
                channels.insert(name, guid);
                cursor = after_guid;
            }
            if valid {
                if let Some((entity, end)) = lp_utf16_bounded(bytes, cursor, 1..=64) {
                    if let Some(suffix) = entity_suffix(&entity) {
                        out.insert(suffix, channels);
                    }
                    position = end;
                    continue;
                }
            }
            position += 1;
        }
    }
    Ok(out)
}

fn entity_suffix(value: &str) -> Option<u64> {
    let (_, suffix) = value.split_once('_')?;
    suffix.parse().ok()
}

fn lp_utf16_strings(bytes: &[u8]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    while offset + 4 <= bytes.len() {
        let Some(count) =
            View::u32_le_at(bytes, offset).and_then(|count| usize::try_from(count).ok())
        else {
            offset += 1;
            continue;
        };
        let Some(payload_at) = offset.checked_add(4) else {
            offset += 1;
            continue;
        };
        if count < 2 || !utf16_string_prefix_is_text(bytes, payload_at, count) {
            offset += 1;
            continue;
        }
        if let Some((value, record_len)) = lp_utf16_string_at(bytes, offset) {
            out.push((offset, value));
            offset += record_len;
        } else {
            offset += 1;
        }
    }
    out
}

/// Reject an unframed string candidate before decoding its full declared run.
///
/// Appearance streams contain several unrelated binary records, so scanning
/// every byte can encounter a plausible length word whose payload is not text.
/// Checking only the first four code units keeps the heuristic bounded while
/// accepting supplementary-plane characters whose surrogate pair spans the
/// prefix boundary. The full strict decode remains authoritative.
fn utf16_string_prefix_is_text(bytes: &[u8], payload_at: usize, count: usize) -> bool {
    let prefix_count = count.min(4);
    let mut high_surrogate = false;
    for ordinal in 0..prefix_count {
        let Some(unit_offset) = ordinal
            .checked_mul(2)
            .and_then(|delta| payload_at.checked_add(delta))
        else {
            return false;
        };
        let Some(unit) = View::u16_le_at(bytes, unit_offset) else {
            return false;
        };
        if high_surrogate && !(0xdc00..=0xdfff).contains(&unit) {
            return false;
        }
        match unit {
            0 => return false,
            0xd800..=0xdbff => high_surrogate = true,
            0xdc00..=0xdfff if !high_surrogate => return false,
            0xdc00..=0xdfff => high_surrogate = false,
            value if char::from_u32(u32::from(value)).is_some_and(|value| !value.is_control()) => {
                high_surrogate = false;
            }
            _ => return false,
        }
    }
    true
}

/// Decode one LP-UTF16 string at `offset`. Rejects invalid UTF-16, a control
/// character, and a count outside 2..=256 of a string that is no visual token.
fn lp_utf16_string_at(bytes: &[u8], offset: usize) -> Option<(String, usize)> {
    let (value, end) = lp_utf16_bounded(bytes, offset, 2..=256)
        .or_else(|| crate::records::presentation::lp_visual_token(bytes, offset))?;
    if value.chars().any(char::is_control) {
        return None;
    }
    Some((value, end - offset))
}

/// Select the sole ordered body-map pair carrying one material owner's Design
/// entity suffix. More than one pair leaves the owner ambiguous.
enum BodyMapEntry<'a> {
    Unique(&'a BodyBinding),
    Ambiguous,
}

fn index_body_map(body_map: &[BodyBinding]) -> FastMap<u64, BodyMapEntry<'_>> {
    let mut map: FastMap<u64, BodyMapEntry<'_>> = FastMap::default();
    map.reserve(body_map.len());
    for binding in body_map {
        map.entry(binding.entity_suffix)
            .and_modify(|entry| *entry = BodyMapEntry::Ambiguous)
            .or_insert(BodyMapEntry::Unique(binding));
    }
    map
}

fn unique_body_map_pair_indexed<'a>(
    body_map: &FastMap<u64, BodyMapEntry<'a>>,
    entity_suffix: u64,
) -> Option<&'a BodyBinding> {
    match body_map.get(&entity_suffix)? {
        BodyMapEntry::Unique(binding) => Some(binding),
        BodyMapEntry::Ambiguous => None,
    }
}

/// Part kind of a Protein instance record given up over its bytes in the
/// dechunked instance stream.
const PROTEIN_RECORD_PART: &str = "protein-record";

/// The member name and logical records of the instance stream of a Protein
/// archive, opened through the session archive expander so per-expand and
/// cumulative decompressed ceilings bind. `None` when the archive holds no
/// instance stream.
///
/// # Errors
///
/// The error of an archive that does not open or an instance stream whose
/// pages frame no records.
fn instance_records<'a>(
    ctx: &DecodeContext<'a>,
    protein: &ProteinArchive<'a>,
) -> Result<Option<(String, Vec<cadmpeg_protein::framing::RecordFrame>)>, CodecError> {
    let Some((name, instance)) = protein.member_ending(ctx, "AssetData/InstanceProperties.bin")?
    else {
        return Ok(None);
    };
    let frames = cadmpeg_protein::framing::record_frames(instance.as_ref())?;
    Ok(Some((name, frames)))
}

type CatalogDescriptionMap = std::collections::HashMap<(String, String), Option<String>>;

fn definition_catalog_with_descriptions<'a>(
    ctx: &DecodeContext<'a>,
    protein: &ProteinArchive<'a>,
) -> Result<(CatalogDescriptionMap, CatalogDescriptionMap), CodecError> {
    let Some((_, entry)) =
        protein.member_ending(ctx, "AssetData/DefinitionIteratorProperties.bin")?
    else {
        return Ok((
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
        ));
    };
    let frames = cadmpeg_protein::framing::record_frames(entry.as_ref())?;
    let mut definitions = std::collections::HashMap::new();
    let mut descriptions =
        std::collections::HashMap::<(String, String), Option<Option<String>>>::new();
    for frame in &frames {
        let (definition, description) = decode_definition_catalog_entry(frame.bytes())?;
        let key = (definition.asset_id.clone(), definition.schema.clone());
        let description = (!description.trim().is_empty()).then(|| description.trim().to_owned());
        match descriptions.entry(key) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(Some(description));
            }
            std::collections::hash_map::Entry::Occupied(mut slot) => {
                if slot.get().as_ref() != Some(&description) {
                    slot.insert(None);
                }
            }
        }
        merge_definition_catalog_record(&mut definitions, definition);
    }

    let mut catalog = std::collections::HashMap::new();
    for ((asset_id, schema), definition) in definitions {
        catalog.insert((asset_id, schema), definition.category);
    }
    let descriptions = descriptions
        .into_iter()
        .map(|(key, value)| (key, value.flatten()))
        .collect();
    Ok((catalog, descriptions))
}

#[derive(Debug, PartialEq, Eq)]
struct DefinitionCatalog {
    schema: String,
    asset_id: String,
    category: Option<String>,
}

fn merge_definition_catalog_record(
    definitions: &mut std::collections::HashMap<(String, String), DefinitionCatalog>,
    definition: DefinitionCatalog,
) {
    let key = (definition.asset_id.clone(), definition.schema.clone());
    match definitions.entry(key) {
        std::collections::hash_map::Entry::Vacant(entry) => {
            entry.insert(definition);
        }
        std::collections::hash_map::Entry::Occupied(mut entry) => {
            if entry.get().category != definition.category {
                entry.get_mut().category = None;
            }
        }
    }
}

#[cfg(test)]
fn decode_definition_catalog_record(record: &[u8]) -> Result<DefinitionCatalog, CodecError> {
    decode_definition_catalog_entry(record).map(|(catalog, _)| catalog)
}

fn decode_definition_catalog_entry(
    record: &[u8],
) -> Result<(DefinitionCatalog, String), CodecError> {
    let malformed = malformed_definition_catalog_record;
    if !record.starts_with(RECORD_MARKER) {
        return Err(malformed("marker", 0));
    }
    let mut position = RECORD_MARKER.len();
    let schema =
        take_lp_utf8(record, &mut position).ok_or_else(|| malformed("schema", position))?;
    let flag = *record
        .get(position)
        .ok_or_else(|| malformed("flag", position))?;
    if flag > 1 {
        return Err(malformed("flag", position));
    }
    position += 1;
    let asset_id = take_lp_utf8(record, &mut position)
        .ok_or_else(|| malformed("asset identifier", position))?;
    take_lp_utf8(record, &mut position)
        .ok_or_else(|| malformed("base asset identifier", position))?;
    let version =
        View::u32_le_at(record, position).ok_or_else(|| malformed("format version", position))?;
    position += 4;
    if version > 3 {
        return Err(malformed("format version", position - 4));
    }
    let category = if version >= 2 {
        Some(take_lp_utf8(record, &mut position).ok_or_else(|| malformed("category", position))?)
    } else {
        None
    };
    if version >= 1 {
        take_lp_utf8(record, &mut position).ok_or_else(|| malformed("group", position))?;
    }
    if version == 3 {
        take_lp_utf8(record, &mut position).ok_or_else(|| malformed("subgroup", position))?;
    }
    let description =
        take_lp_utf8(record, &mut position).ok_or_else(|| malformed("description", position))?;
    consume_catalog_strings(record, &mut position)?;
    consume_catalog_strings(record, &mut position)?;
    if record[position..].iter().any(|byte| *byte != 0) {
        return Err(malformed("trailing padding", position));
    }
    Ok((
        DefinitionCatalog {
            schema,
            asset_id,
            category,
        },
        description,
    ))
}

#[derive(Clone, Debug, PartialEq)]
struct DecodedPhysicalMaterial {
    guid: String,
    token: String,
    name: Option<String>,
    density: Option<PositiveReal>,
}

const KILOGRAM_PER_CUBIC_METER_UNIT: u32 = 0x11001;
const KG_PER_M3_TO_KG_PER_MM3: f64 = 1e-9;

fn insert_physical_material_def(
    defs: &mut BTreeMap<String, DecodedPhysicalMaterial>,
    material: DecodedPhysicalMaterial,
) -> Result<(), CodecError> {
    let key = material.guid.to_ascii_lowercase();
    match defs.entry(key) {
        std::collections::btree_map::Entry::Vacant(slot) => {
            slot.insert(material);
        }
        std::collections::btree_map::Entry::Occupied(slot) if slot.get() == &material => {}
        std::collections::btree_map::Entry::Occupied(_) => {
            return Err(CodecError::malformed(format_args!(
                "F3D physical material asset {} has conflicting payloads",
                material.guid
            )));
        }
    }
    Ok(())
}

fn physical_material_from_appearance(appearance: &Appearance) -> Option<DecodedPhysicalMaterial> {
    if appearance.schema.as_deref() != Some("PhysMatSchema") {
        return None;
    }
    let guid = appearance.asset_guid.clone()?;
    let token = appearance.name.clone().unwrap_or_default();
    let name = (!token.trim().is_empty()).then(|| token.trim().to_owned());
    Some(DecodedPhysicalMaterial {
        guid,
        token,
        name,
        density: None,
    })
}

fn physical_materials_from_schema_records(
    records: &[cadmpeg_protein::DecodedRecord],
    descriptions: &CatalogDescriptionMap,
) -> Vec<DecodedPhysicalMaterial> {
    let by_guid = records
        .iter()
        .map(|record| (record.guid.to_ascii_lowercase(), record))
        .collect::<std::collections::HashMap<_, _>>();
    let mut out = Vec::new();
    for record in records
        .iter()
        .filter(|record| record.schema == "PhysMatSchema")
    {
        let label = record
            .properties
            .get("physmat_Label")
            .and_then(cadmpeg_protein::property::DecodedProperty::value)
            .and_then(|value| match value {
                cadmpeg_protein::property::PropertyValue::String(text)
                    if !text.trim().is_empty() =>
                {
                    Some(text.trim().to_owned())
                }
                _ => None,
            });
        let description = descriptions
            .get(&(record.base.clone(), "PhysMatSchema".to_owned()))
            .and_then(|value| value.as_deref())
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned);
        let base_name = (!record.base.trim().is_empty()).then(|| record.base.trim().to_owned());
        let name = label.or(description).or(base_name);
        let density = physical_density_for_aspects(record, &by_guid);
        out.push(DecodedPhysicalMaterial {
            guid: record.guid.clone(),
            token: record.base.clone(),
            name,
            density,
        });
    }
    out
}

fn physical_density_for_aspects(
    physmat: &cadmpeg_protein::DecodedRecord,
    by_guid: &std::collections::HashMap<String, &cadmpeg_protein::DecodedRecord>,
) -> Option<PositiveReal> {
    let aspects = physmat.properties.get("physmat_aspects").map_or(
        &[][..],
        cadmpeg_protein::property::DecodedProperty::connections,
    );
    let read_density = |aspect: &cadmpeg_protein::DecodedRecord, key: &str| match aspect
        .properties
        .get(key)?
        .value()?
    {
        cadmpeg_protein::property::PropertyValue::UnitFloat { unit, value }
            if *unit == KILOGRAM_PER_CUBIC_METER_UNIT =>
        {
            PositiveReal::new(value.get() * KG_PER_M3_TO_KG_PER_MM3)
        }
        _ => None,
    };
    aspects
        .iter()
        .filter_map(|guid| by_guid.get(&guid.to_ascii_lowercase()).copied())
        .filter(|aspect| aspect.schema.starts_with("Structural"))
        .find_map(|aspect| read_density(aspect, "structural_Density"))
        .or_else(|| {
            aspects
                .iter()
                .filter_map(|guid| by_guid.get(&guid.to_ascii_lowercase()).copied())
                .filter(|aspect| aspect.schema.starts_with("Thermal"))
                .find_map(|aspect| read_density(aspect, "thermal_Density"))
        })
}

fn resolve_body_physical_materials(
    bulkstreams: &[ScannedDesignBulkStream],
    body_maps: &[FastMap<u64, BodyMapEntry<'_>>],
    body_index: &FastMap<(&str, u64, u64, u64, u64), ResolvedBodyEntry<'_>>,
    phys_defs: &BTreeMap<String, DecodedPhysicalMaterial>,
    losses: &mut Vec<LossNote>,
) -> Result<(Vec<PhysicalMaterial>, Vec<MassProperties>), CodecError> {
    let mut materials_by_id =
        BTreeMap::<cadmpeg_ir::ids::PhysicalMaterialId, PhysicalMaterial>::new();
    let mut mass_by_body = BTreeMap::<BodyId, MassProperties>::new();
    for (stream, body_map) in bulkstreams.iter().zip(body_maps) {
        for presentation in &stream.presentations {
            let Some(material) = &presentation.material else {
                continue;
            };
            if presentation.owner == BodyPresentationOwner::Bare
                && presentation.browser_node.is_none()
                && material.rgba.is_none()
            {
                continue;
            }
            let Some(map_pair) = unique_body_map_pair_indexed(body_map, presentation.entity_suffix)
            else {
                losses.push(F3dLossCode::BodyPresentationOwnerUnresolved.note(format!(
                    "Body-presentation owner entity suffix {} in {}:{} resolves to no single body-map entry; appearance, physical material, and display name stay unbound.",
                    presentation.entity_suffix, stream.stream, presentation.byte_offset
                )));
                continue;
            };
            let owner_id = match &presentation.owner {
                BodyPresentationOwner::Named { .. } => crate::ids::native_scoped_id(
                    &stream.stream,
                    "material-assignment",
                    presentation.byte_offset,
                ),
                BodyPresentationOwner::Bare => crate::ids::native_design_body_binding_id(
                    &stream.stream,
                    map_pair.asm_key_offset,
                ),
            };
            let binding = binding_for_map_pair(
                body_index,
                &owner_id,
                map_pair.asm_key,
                u64_from_index(map_pair.asm_key_offset),
                presentation.entity_suffix,
                u64_from_index(map_pair.entity_suffix_offset()),
            )?;
            let Some(body) = binding.and_then(|binding| binding.body.clone()) else {
                // The owner is a body outside the current model, which
                // `HistoryOnlyBodyOmitted` reports with its presentation.
                if binding.is_some_and(|binding| binding.history_only) {
                    continue;
                }
                losses.push(F3dLossCode::BodyPresentationOwnerUnresolved.note(format!(
                    "Body-presentation owner {owner_id} (ASM body key {}) resolves to no active model body; its native record stays retained and its appearance, physical material, and display name stay unbound.",
                    map_pair.asm_key
                )));
                continue;
            };
            let phys_def = match material.physical_guid.as_deref() {
                Some(guid) => phys_defs.get(&guid.to_ascii_lowercase()),
                None => {
                    let mut matches = phys_defs
                        .values()
                        .filter(|def| def.token == material.physical_token);
                    match (matches.next(), matches.next()) {
                        (Some(only), None) => Some(only),
                        _ => None,
                    }
                }
            };
            let Some(phys_def) = phys_def else {
                continue;
            };
            let material_id = crate::ids::physical_material_id(appearance_key(&phys_def.guid)?);
            materials_by_id
                .entry(material_id.clone())
                .or_insert_with(|| PhysicalMaterial {
                    id: material_id.clone(),
                    name: phys_def.name.clone(),
                    density: phys_def.density,
                    static_friction: None,
                    dynamic_friction: None,
                    restitution: None,
                });
            let mass_id = crate::ids::body_mass_properties_id(&body);
            mass_by_body
                .entry(body.clone())
                .or_insert_with(|| MassProperties {
                    id: mass_id,
                    target: PhysicsTarget::Body { body }.into(),
                    mass: None,
                    density: phys_def.density,
                    center_of_mass: None,
                    inertia: None,
                    material: Some(material_id),
                });
        }
    }
    let mut mass_properties = mass_by_body.into_values().collect::<Vec<_>>();
    mass_properties.sort_by(|left, right| left.id.cmp(&right.id));
    Ok((materials_by_id.into_values().collect(), mass_properties))
}

fn malformed_definition_catalog_record(_field: &str, _position: usize) -> CodecError {
    CodecError::Malformed("Protein definition catalog record is malformed".into())
}

fn consume_catalog_strings(record: &[u8], position: &mut usize) -> Result<(), CodecError> {
    let count = View::u32_le_at(record, *position)
        .ok_or_else(|| malformed_definition_catalog_record("string count", *position))?;
    *position += 4;
    let count = record
        .len()
        .checked_sub(*position)
        .and_then(|left| bounded_len(u64::from(count), 4, left))
        .ok_or_else(|| malformed_definition_catalog_record("string count", *position))?;
    for _ in 0..count {
        take_lp_utf8(record, position)
            .ok_or_else(|| malformed_definition_catalog_record("string", *position))?;
    }
    Ok(())
}

/// Decode the fixed source-less layouts emitted by [`encode_protein`]. Native
/// Protein assets package schemas and use the schema-driven path instead.
fn decode_fixed_logical_records(
    frames: &[cadmpeg_protein::framing::RecordFrame],
) -> Result<Vec<Appearance>, CodecError> {
    let mut appearances = Vec::new();
    for frame in frames {
        if let Some(appearance) = decode_fixed_record(frame.bytes())? {
            appearances.push(appearance);
        }
    }
    Ok(appearances)
}

/// Decode one record of a fixed source-less layout.
///
/// The schema set here is exactly the set [`encode_protein`] emits, and the
/// offsets are that encoder's own layout rather than a property order stated by
/// the format. A record carrying any other schema declines: its member offsets
/// follow from the schema packaged beside it, which the schema-driven path
/// reads. That covers the `interior_model` subtypes with no fixed layout here,
/// `PrismLayeredSchema` and `PrismWoodSchema`, whose colour offset must not be
/// assumed from the opaque, metal, or transparent layouts.
fn decode_fixed_record(record: &[u8]) -> Result<Option<Appearance>, CodecError> {
    let mut position = RECORD_MARKER.len();
    let Some(schema) = take_lp_utf8(record, &mut position) else {
        return Ok(None);
    };
    let Some(guid) = take_lp_utf8(record, &mut position) else {
        return Ok(None);
    };
    let Some(base) = take_lp_utf8(record, &mut position) else {
        return Ok(None);
    };
    let Some(asset_lib_id) = take_lp_utf8(record, &mut position) else {
        return Ok(None);
    };
    let color = match schema.as_str() {
        "GenericSchema" => {
            let Some(delta) = generic_connection_delta(record, position) else {
                return Ok(None);
            };
            fixed_rgba(record, position + 112 + delta)
        }
        "PrismOpaqueSchema" | "PrismMetalSchema" => fixed_rgba(record, position + 8),
        "PrismTransparentSchema" => fixed_rgba(record, position + 121),
        "PhysMatSchema"
        | "StructuralMetalSchema"
        | "StructuralPlasticSchema"
        | "ThermalSolidSchema" => None,
        _ => return Ok(None),
    };
    let mut properties = BTreeMap::new();
    if schema == "GenericSchema" {
        let Some(delta) = generic_connection_delta(record, position) else {
            return Ok(None);
        };
        fixed_tagged_scalar(
            &mut properties,
            "reflectivity_at_0deg",
            record,
            position + 171 + delta,
        );
        fixed_tagged_scalar(
            &mut properties,
            "refraction_index",
            record,
            position + 197 + delta,
        );
    } else if schema == "PrismOpaqueSchema" {
        if let Some(marker) = find_from(record, b"\x0e\x20\x00\x00", position) {
            fixed_scalar(&mut properties, "surface_roughness", record, marker + 4);
        }
    } else if schema == "PrismTransparentSchema" {
        fixed_scalar(&mut properties, "refraction_index", record, position + 169);
    }
    let properties = cadmpeg_core::text::named_entries(
        format_args!("f3d:design:appearance#{guid}"),
        properties,
    )?;
    Ok(Some(Appearance {
        id: crate::ids::appearance_id(appearance_key(&guid)?),
        name: Some(base),
        asset_guid: Some(guid.clone()),
        library_id: library_id(&asset_lib_id),
        visual_guid: (!matches!(
            schema.as_str(),
            "PhysMatSchema"
                | "StructuralMetalSchema"
                | "StructuralPlasticSchema"
                | "ThermalSolidSchema"
        ))
        .then_some(guid),
        physical_token: None,
        schema: Some(schema),
        category: None,
        base_color: color,
        properties,
        textures: Vec::new(),
    }))
}

fn fixed_scalar(out: &mut BTreeMap<String, FiniteReal>, name: &str, bytes: &[u8], offset: usize) {
    if let Some(value) = View::f64_le_at(bytes, offset).and_then(FiniteReal::new) {
        out.insert(name.to_owned(), value);
    }
}

fn fixed_tagged_scalar(
    out: &mut BTreeMap<String, FiniteReal>,
    name: &str,
    bytes: &[u8],
    offset: usize,
) {
    if bytes.get(offset..offset + 4) == Some(b"\x0c\x00\x00\x00") {
        fixed_scalar(out, name, bytes, offset + 4);
    }
}

fn fixed_rgba(bytes: &[u8], offset: usize) -> Option<Color> {
    let mut values = [0.0; 4];
    for (ordinal, value) in values.iter_mut().enumerate() {
        let at = offset + ordinal * 8;
        *value = View::f64_le_at(bytes, at)?;
    }
    decoded_color(values)
}

fn generic_connection_delta(record: &[u8], value_block: usize) -> Option<usize> {
    let slot = value_block.checked_add(102)?;
    match record.get(slot) {
        Some(0) => Some(0),
        Some(1) if slot + 6 <= record.len() => {
            let count = index_from_u32(View::u32_le_at(record, slot + 2)?);
            if count > 8 {
                return None;
            }
            let mut position = slot + 6;
            for _ in 0..count {
                let length = index_from_u32(View::u32_le_at(record, position)?);
                position += 4;
                record.get(position..position + length)?;
                position += length;
            }
            position.checked_sub(slot + 1)
        }
        _ => None,
    }
}

/// Binds a body-override appearance. The override is assumed to take
/// precedence over the body's material assignment: a binding of the same body
/// to another appearance is replaced and charged as a loss, and a binding to
/// the same appearance is kept with its assignment provenance. No stored order
/// among several differing overrides of one body is known, so the decoder
/// assumes the first in decode order binds and charges each later differing
/// override it drops.
/// Binds each body override in order. A repeat of an appearance already
/// bound to its body changes nothing and does not consume the body's
/// override; the first override of a body replaces the body's other
/// bindings.
fn bind_body_overrides(
    bindings: &mut Vec<AppearanceBinding>,
    overridden: &mut BTreeSet<AppearanceTarget>,
    losses: &mut Vec<LossNote>,
    overrides: impl IntoIterator<Item = AppearanceBinding>,
) {
    let mut bound = BTreeMap::<AppearanceTarget, Vec<AppearanceId>>::new();
    for existing in bindings.iter() {
        bound
            .entry(existing.target.entity.clone())
            .or_default()
            .push(existing.appearance.clone());
    }
    let mut replaced = BTreeSet::new();
    let mut added = Vec::new();
    for binding in overrides {
        let entity = &binding.target.entity;
        let current = bound.get(entity).map_or(&[][..], Vec::as_slice);
        if current.contains(&binding.appearance) {
            continue;
        }
        if !overridden.insert(entity.clone()) {
            losses.push(F3dLossCode::BodyOverrideSuperseded.note(format!(
                "A body-override appearance {} was not bound because an earlier body-override appearance already binds the body; the first override is assumed to bind.",
                binding.appearance
            )));
            continue;
        }
        if !current.is_empty() {
            losses.push(F3dLossCode::BodyOverridePrecedenceAssumed.note(format!(
                "A body-override appearance {} replaced an appearance from the material or the own record of the body; the override is assumed to take precedence.",
                binding.appearance
            )));
            replaced.insert(entity.clone());
        }
        bound.insert(entity.clone(), vec![binding.appearance.clone()]);
        added.push(binding);
    }
    bindings.retain(|existing| !replaced.contains(&existing.target.entity));
    bindings.append(&mut added);
}

#[cfg(test)]
mod tests;
