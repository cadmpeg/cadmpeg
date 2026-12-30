// SPDX-License-Identifier: Apache-2.0
//! Decode Fusion `.protein` appearance assets and bind them to B-rep bodies.
//!
//! Material and appearance semantics are defined in [spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials).
//! [`decode_assets`] reads appearance records without resolving body bindings.
//! [`bind_with_body_bindings`] joins Protein assets, Design assignments, ACT
//! channels, and blob-qualified Design body-map bindings through the
//! design-entity join backbone in
//! [spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{index_from_u32, u64_from_index};
use cadmpeg_core::parallelism::Schedule;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_f3d_native::records::references::DesignVisualToken;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Cursor, Write};

use crate::design::decode::body::BodyBinding;
use crate::design::decode::presentation::{BodyPresentation, BodyPresentationOwner};
use cadmpeg_container::ArchiveSnapshot;
static ROUGHNESS_MARKER_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(b"\x0e\x20\x00\x00"));
use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::records::act::ActEntity;
use cadmpeg_f3d_native::records::{
    bodies::DesignBodyBinding, references::DesignMaterialAssignment,
};
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{AppearanceId, BodyId};
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Color;
use cadmpeg_protein::appearance::{
    appearance_catalog, base_color_property, is_physical_schema, library_id, AppearanceCatalog,
    NO_ASSET_LIB_ID,
};
use cadmpeg_protein::catalog::{decode_definition_catalog, DefinitionCatalog};
use cadmpeg_protein::framing::page_logical;
use cadmpeg_protein::guid_identity_key;
use cadmpeg_protein::physics::{
    insert_physical_material_def, physical_materials, DecodedPhysicalMaterial,
};
use cadmpeg_protein::{
    CONTINUATION_MARKER, PAGE_SIZE, RECORD_MARKER, STREAM_HEADER_LEN, TERMINAL_MARKER,
};

use crate::container::ContainerScan;
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::bytes::{
    is_guid_prefix, local_reference_target, lp_utf16_bounded, push_lp_text, skip_lp_u32_bytes,
    take_lp_utf8, zero_fill_to,
};
use cadmpeg_f3d_native::records::presentation::{
    APPEARANCE_LIBRARY_ID, GUID_LEN, MODERN_APPEARANCE_LIBRARY_IDS as APPEARANCE_LIBRARY_ID_PAIR,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

pub(crate) mod appearance_index;
pub(crate) mod face_choice;
mod face_entries;
pub(crate) mod identifiers;
pub(crate) mod occurrences;

use appearance_index::{AppearanceIndex, BodySelections, Selection};
use face_entries::{body_entry, face_entries, FaceEntries};

const SETTLED_BODY_APPEARANCE_VERSIONS: [u32; 4] = [15, 16, 18, 19];

const BODY_ENTRY_VERSIONS: [u32; 7] = [10, 12, 15, 16, 17, 18, 19];

const FACE_COLOR_TOLERANCE: f64 = 1.0e-6;

fn asset_scope(id: &str) -> Option<String> {
    let stream = cadmpeg_f3d_native::ids::native_stream(id).unwrap_or(id);
    let entry =
        cadmpeg_f3d_native::ids::stream_entry_name(stream).unwrap_or_else(|| stream.to_owned());
    entry
        .rsplit_once('/')
        .and_then(|(parent, _)| parent.rsplit_once('/').map(|(asset, _)| asset.to_owned()))
        .or_else(|| entry.rsplit_once('/').map(|(asset, _)| asset.to_owned()))
}

#[derive(Clone, Copy)]
enum ActLookup<'a> {
    Absent,
    Ambiguous,
    One(&'a ActEntity),
}

impl<'a> ActLookup<'a> {
    fn from_entry(entry: Option<Option<&'a ActEntity>>) -> Self {
        match entry {
            Some(Some(entity)) => Self::One(entity),
            Some(None) => Self::Ambiguous,
            None => Self::Absent,
        }
    }
}

fn named_act_channels(
    owner: std::fmt::Arguments<'_>,
    entity: ActLookup<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<cadmpeg_core::text::NonBlankString, String>, CodecError> {
    let entity = match entity {
        ActLookup::One(entity) => Some(entity),
        ActLookup::Ambiguous => {
            losses.push(F3dLossCode::ActEntityAmbiguous.note(format!(
                "{owner}: multiple ACT entities share the same entity suffix in this asset scope; ACT channels are omitted."
            )));
            None
        }
        ActLookup::Absent => None,
    };
    Ok(cadmpeg_core::text::named_entries(
        owner,
        entity
            .into_iter()
            .flat_map(|entity| entity.channel_group().channels())
            .map(|(name, guid)| (name.clone(), guid.value.as_str().to_owned())),
    )?)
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
        push_lp_text(&mut logical, value)?;
    }
    let value_block = logical.len();
    let block_at = |delta: usize| -> Result<usize, CodecError> {
        value_block
            .checked_add(delta)
            .ok_or_else(|| CodecError::Malformed("source-less Protein offset overflow".into()))
    };
    match schema {
        "GenericSchema" => {
            zero_fill_to(&mut logical, block_at(209)?);
            write_color(&mut logical, block_at(112)?, appearance.base_color)?;
            if let Some(value) = appearance.properties.get("reflectivity_at_0deg") {
                logical[block_at(171)?..block_at(175)?].copy_from_slice(b"\x0c\x00\x00\x00");
                logical[block_at(175)?..block_at(183)?].copy_from_slice(&value.get().to_le_bytes());
            }
            if let Some(value) = appearance.properties.get("refraction_index") {
                logical[block_at(197)?..block_at(201)?].copy_from_slice(b"\x0c\x00\x00\x00");
                logical[block_at(201)?..block_at(209)?].copy_from_slice(&value.get().to_le_bytes());
            }
        }
        "PrismOpaqueSchema" | "PrismMetalSchema" => {
            zero_fill_to(&mut logical, block_at(96)?);
            write_color(&mut logical, block_at(8)?, appearance.base_color)?;
            if let Some(value) = appearance.properties.get("surface_roughness") {
                logical[block_at(64)?..block_at(68)?].copy_from_slice(b"\x0e\x20\x00\x00");
                logical[block_at(68)?..block_at(76)?].copy_from_slice(&value.get().to_le_bytes());
            }
        }
        "PrismTransparentSchema" => {
            zero_fill_to(&mut logical, block_at(177)?);
            write_color(&mut logical, block_at(121)?, appearance.base_color)?;
            if let Some(value) = appearance.properties.get("refraction_index") {
                logical[block_at(169)?..block_at(177)?].copy_from_slice(&value.get().to_le_bytes());
            }
        }
        "PhysMatSchema"
        | "StructuralMetalSchema"
        | "StructuralPlasticSchema"
        | "ThermalSolidSchema" => zero_fill_to(&mut logical, block_at(8)?),
        _ => {
            return Err(CodecError::NotImplemented(format!(
                "source-less Protein schema {schema} is unsupported"
            )));
        }
    }
    let instance = page_logical(&logical)?;
    let mut catalog = RECORD_MARKER.to_vec();
    push_lp_text(&mut catalog, schema)?;
    catalog.push(0);
    push_lp_text(&mut catalog, name)?;
    push_lp_text(&mut catalog, name)?;
    catalog.extend_from_slice(&2_u32.to_le_bytes());
    push_lp_text(
        &mut catalog,
        appearance.category.as_deref().unwrap_or("Generated"),
    )?;
    push_lp_text(&mut catalog, "Default")?;
    push_lp_text(&mut catalog, "")?;
    catalog.extend_from_slice(&0_u32.to_le_bytes());
    catalog.extend_from_slice(&1_u32.to_le_bytes());
    push_lp_text(&mut catalog, "")?;
    let catalog = page_logical(&catalog)?;
    let options = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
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

fn write_color(out: &mut [u8], offset: usize, color: Option<Color>) -> Result<(), CodecError> {
    let color = color.ok_or_else(|| {
        CodecError::Malformed("visual source-less Protein appearance lacks base_color".into())
    })?;
    for (ordinal, value) in [color.r(), color.g(), color.b(), color.a()]
        .into_iter()
        .enumerate()
    {
        let at = ordinal
            .checked_mul(8)
            .and_then(|delta| offset.checked_add(delta))
            .ok_or_else(|| CodecError::Malformed("Protein color offset overflow".into()))?;
        let end = at
            .checked_add(8)
            .ok_or_else(|| CodecError::Malformed("Protein color offset overflow".into()))?;
        out[at..end].copy_from_slice(&value.to_le_bytes());
    }
    Ok(())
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

type SchemaError = (String, Cause, String);

#[derive(Default)]
enum ProteinSchemas {
    #[default]
    Unread,
    Loaded {
        catalog: Option<cadmpeg_protein::SchemaCatalog>,
        errors: Vec<SchemaError>,
    },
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

    fn recovery_loss(&self, name: &str) -> Option<LossNote> {
        self.index
            .recovery_note()
            .map(|note| F3dLossCode::ContainerDirectoryRecovered.note(format!("{name}: {note}")))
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
    ) -> Result<(Option<cadmpeg_protein::DecodeOutcome>, Vec<SchemaError>), CodecError> {
        let load = || -> Result<_, CodecError> {
            let outcome =
                cadmpeg_protein::SchemaCatalog::load_indexed_isolated(ctx, &self.index, |name| {
                    self.open(ctx, name)
                })?;
            let errors = outcome
                .errors
                .into_iter()
                .map(|(name, error)| (name, Cause::Unreadable.of(&error), error.to_string()))
                .collect::<Vec<_>>();
            Ok((outcome.catalog, errors))
        };
        let Some(reads) = &self.reads else {
            let (catalog, errors) = load()?;
            let decoded = catalog
                .map(|mut catalog| cadmpeg_protein::decode_frames(ctx, &mut catalog, frames))
                .transpose()?;
            return Ok((decoded, errors));
        };
        let mut schemas = reads.schemas.lock().map_err(CodecError::malformed)?;
        if matches!(*schemas, ProteinSchemas::Unread) {
            let (catalog, errors) = load()?;
            *schemas = ProteinSchemas::Loaded { catalog, errors };
        }
        let ProteinSchemas::Loaded { catalog, errors } = &mut *schemas else {
            return Ok((None, Vec::new()));
        };
        let decoded = catalog
            .as_mut()
            .map(|catalog| cadmpeg_protein::decode_frames(ctx, catalog, frames))
            .transpose()?;
        Ok((decoded, errors.clone()))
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
    let mut patched = std::collections::BTreeSet::new();
    let mut total_inflated = 0_u64;
    let bytes = crate::zip_write::rewrite(
        ctx,
        source.root.window(),
        "Protein",
        notes,
        |name, entry| {
            total_inflated = total_inflated.checked_add(entry.size()).ok_or_else(|| {
                CodecError::Malformed("Protein ZIP total inflated size overflows u64".into())
            })?;
            if total_inflated > crate::container::MAX_ARCHIVE_BYTES {
                return Err(CodecError::malformed(format_args!(
                    "Protein ZIP entries declare {total_inflated} inflated bytes; total limit is {}",
                    crate::container::MAX_ARCHIVE_BYTES
                )));
            }
            ctx.run_part(|| source.open(ctx, name))?
                .map_err(|error| CodecError::malformed(format_args!("ZIP entry {name}: {error}")))
        },
        |name, bytes, notes| {
            if name.ends_with("AssetData/InstanceProperties.bin") {
                patch_instance_colors(ctx, source, bytes, edits, &mut patched, notes)?;
            }
            Ok(())
        },
    )?;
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
    let (outcome, schema_errors) = source.schema_records(ctx, &frames)?;
    for (name, _, detail) in schema_errors {
        notes.push(format!("Protein schema {name} failed to load: {detail}"));
    }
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
                let property_id = base_color_property(decoded_record).ok_or_else(|| {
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
                        let delta =
                            generic_connection_delta(record, position).ok_or_else(|| {
                                CodecError::Malformed(
                                    "Protein GenericSchema connection list is malformed".into(),
                                )
                            })?;
                        position
                            .checked_add(112)
                            .and_then(|at| at.checked_add(delta))
                            .ok_or_else(|| {
                                CodecError::Malformed(
                                    "Protein GenericSchema offset overflow".into(),
                                )
                            })?
                    }
                    "PrismOpaqueSchema" | "PrismMetalSchema" => {
                        position.checked_add(8).ok_or_else(|| {
                            CodecError::Malformed("Protein PrismSchema offset overflow".into())
                        })?
                    }
                    "PrismTransparentSchema" => position.checked_add(121).ok_or_else(|| {
                        CodecError::Malformed("Protein PrismTransparent offset overflow".into())
                    })?,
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
                let offset = ordinal
                    .checked_mul(8)
                    .and_then(|delta| relative.checked_add(delta))
                    .and_then(|local| frame.logical_offset().checked_add(local))
                    .ok_or_else(|| CodecError::Malformed("Protein color offset overflow".into()))?;
                patch_logical_f64(bytes, offset, value)?;
            }
        }
        for (name, value) in &edit.properties {
            let relative = if let Some(decoded_record) = decoded_record {
                let property_id = match (schema.as_str(), name.as_str()) {
                    ("GenericSchema", "reflectivity_at_0deg") => "generic_reflectivity_at_0deg",
                    ("GenericSchema", "refraction_index") => "generic_refraction_index",
                    ("PrismOpaqueSchema" | "PrismMetalSchema", "surface_roughness") => {
                        "surface_roughness"
                    }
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
                        let delta =
                            generic_connection_delta(record, position).ok_or_else(|| {
                                CodecError::Malformed(
                                    "Protein GenericSchema connection list is malformed".into(),
                                )
                            })?;
                        position
                            .checked_add(175)
                            .and_then(|at| at.checked_add(delta))
                            .ok_or_else(|| {
                                CodecError::Malformed(
                                    "Protein GenericSchema offset overflow".into(),
                                )
                            })?
                    }
                    ("GenericSchema", "refraction_index") => {
                        let delta =
                            generic_connection_delta(record, position).ok_or_else(|| {
                                CodecError::Malformed(
                                    "Protein GenericSchema connection list is malformed".into(),
                                )
                            })?;
                        position
                            .checked_add(201)
                            .and_then(|at| at.checked_add(delta))
                            .ok_or_else(|| {
                                CodecError::Malformed(
                                    "Protein GenericSchema offset overflow".into(),
                                )
                            })?
                    }
                    ("PrismOpaqueSchema" | "PrismMetalSchema", "surface_roughness") => record
                        .get(position..)
                        .and_then(|rest| ROUGHNESS_MARKER_FINDER.find(rest))
                        .and_then(|rel| position.checked_add(rel)?.checked_add(4))
                        .ok_or_else(|| {
                            CodecError::Malformed("Protein roughness carrier is absent".into())
                        })?,
                    ("PrismTransparentSchema", "refraction_index") => {
                        position.checked_add(169).ok_or_else(|| {
                            CodecError::Malformed("Protein PrismTransparent offset overflow".into())
                        })?
                    }
                    _ => {
                        return Err(CodecError::NotImplemented(format!(
                            "Protein schema {schema} property {name} has no writable carrier"
                        )));
                    }
                }
            };
            let offset = frame
                .logical_offset()
                .checked_add(relative)
                .ok_or_else(|| CodecError::Malformed("Protein scalar offset overflow".into()))?;
            patch_logical_f64(bytes, offset, *value)?;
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
        let target = logical_offset.checked_add(ordinal).ok_or_else(|| {
            CodecError::Malformed("Protein scalar offset overflows paged storage".into())
        })?;
        let physical = logical_to_physical(bytes, target).ok_or_else(|| {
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
            (4_usize, PAGE_SIZE.checked_sub(4)?)
        } else if page.get(4..8) == Some(CONTINUATION_MARKER) {
            (8_usize, PAGE_SIZE.checked_sub(8)?)
        } else if page.get(0..4) == Some(TERMINAL_MARKER) {
            (8_usize, usize::from(View::u16_le_at(page, 4)?))
        } else {
            return None;
        };
        let logical_end = logical_start.checked_add(length)?;
        if logical_offset < logical_end {
            let page_base = STREAM_HEADER_LEN
                .checked_add(index.checked_mul(PAGE_SIZE)?)?
                .checked_add(physical_in_page)?;
            let within_page = logical_offset.checked_sub(logical_start)?;
            return page_base.checked_add(within_page);
        }
        logical_start = logical_end;
    }
    None
}

/// Appearance assets and body bindings from one material decode.
///
/// Bindings follow the design-entity join backbone in
/// [spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials).
#[derive(Default)]
pub(crate) struct DecodedMaterials {
    pub(crate) appearances: Vec<Appearance>,
    pub(crate) bindings: Vec<AppearanceBinding>,
    pub(crate) face_assignments: Vec<FaceAppearanceAssignment>,
    pub(crate) unread_faces: BTreeSet<String>,
    pub(crate) has_topology_assignments: bool,
    pub(crate) untyped_distance_properties: usize,
    pub(crate) untyped_distance_textures: NamedRecords,
    pub(crate) given_up: Vec<GivenUpPart>,
    pub(crate) physical_materials: Vec<PhysicalMaterial>,
    pub(crate) mass_properties: Vec<MassProperties>,
    pub(crate) body_presentation_names: BTreeMap<(String, u64), Option<String>>,
    pub(crate) occurrence_appearances: occurrences::OccurrenceAppearances,
    /// The appearances of material assignments that no asset gives a look.
    pub(crate) placeholders: BTreeSet<AppearanceId>,
    pub(crate) losses: Vec<LossNote>,
}

impl DecodedMaterials {
    pub(crate) fn decoded_appearances(&self) -> usize {
        let mut count = 0_usize;
        if let Some(diff) = self.appearances.len().checked_sub(self.placeholders.len()) {
            count = diff;
        }
        count
    }
}

struct ScannedDesignBulkStream {
    stream: String,
    body_map: Vec<BodyBinding>,
    body_appearances: BodyAppearances,
    occurrence_appearances: occurrences::OccurrenceAppearances,
    presentations: Vec<BodyPresentation>,
    names_without_material: Vec<(u64, Option<String>)>,
}

#[derive(Default)]
pub(crate) struct DecodedMaterialAssets {
    pub(crate) appearances: Vec<Appearance>,
    phys_defs: BTreeMap<String, DecodedPhysicalMaterial>,
    untyped_distance_properties: usize,
    untyped_distance_textures: NamedRecords,
    given_up: Vec<GivenUpPart>,
    losses: Vec<LossNote>,
    face_appearances: FaceAppearances,
    bulkstreams: Vec<ScannedDesignBulkStream>,
}

#[derive(Default)]
struct DecodedProteinEntry {
    appearances: Vec<Appearance>,
    phys_defs: Vec<DecodedPhysicalMaterial>,
    untyped_distance_properties: usize,
    untyped_distance_textures: Vec<String>,
    given_up: Vec<GivenUpPart>,
    losses: Vec<LossNote>,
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
    let mut untyped_distance_textures = Vec::new();
    let source = protein_source(ctx, scan, &entry.name);
    let mut losses: Vec<_> = source
        .iter()
        .filter_map(|source| source.recovery_loss(&entry.name))
        .collect();
    let (source, instance_name, record_frames) = match source.and_then(|source| {
        Ok(instance_records(ctx, &source)?.map(|(name, frames)| (source, name, frames)))
    }) {
        Ok(Some(found)) => found,
        Ok(None) => {
            return Ok(DecodedProteinEntry {
                given_up,
                losses,
                ..DecodedProteinEntry::default()
            });
        }
        Err(error) => {
            let cause = Cause::Unreadable.of(&error);
            given_up.extend(scan.give_up_entry(ctx, &entry.name, cause, error)?);
            return Ok(DecodedProteinEntry {
                given_up,
                losses,
                ..DecodedProteinEntry::default()
            });
        }
    };
    let mut unread = Vec::new();
    let definitions = match source
        .member_ending(ctx, "AssetData/DefinitionIteratorProperties.bin")
        .and_then(|found| match found {
            Some((_, entry)) => {
                let frames = cadmpeg_protein::framing::record_frames(entry.as_ref())?;
                decode_definition_catalog(&frames)
            }
            None => Ok(DefinitionCatalog::default()),
        }) {
        Ok(definitions) => definitions,
        Err(error) => {
            unread.push((Cause::Unreadable.of(&error), error));
            DefinitionCatalog::default()
        }
    };
    let schema_records = match source.schema_records(ctx, &record_frames) {
        Ok((outcome, schema_errors)) => {
            for (name, cause, detail) in schema_errors {
                unread.push((cause, cause.error(format!("{name}: {detail}"))));
            }
            outcome
        }
        Err(error) => {
            unread.push((Cause::Unreadable.of(&error), error));
            None
        }
    };
    for (cause, error) in unread {
        given_up.extend(scan.give_up_entry(ctx, &entry.name, cause, error)?);
    }
    let instance_stream = scan.entry_stream(&format!("{}/{instance_name}", entry.name))?;
    let mut give_up_protein_frame = |frame: &cadmpeg_protein::framing::RecordFrame,
                                     detail: String|
     -> Result<(), CodecError> {
        let part = Part::at(
            "f3d",
            PROTEIN_RECORD_PART,
            u64_from_index(frame.logical_offset()),
            frame.bytes(),
            [ArenaClass::Model],
        )
        .in_stream(instance_stream.clone());
        given_up.push(ctx.give_up_part(part, Cause::Undecoded, Cause::Undecoded.error(detail))?);
        Ok(())
    };
    for conflict in &definitions.conflicts {
        losses.push(F3dLossCode::MaterialCatalogConflict.note(conflict.clone()));
    }
    let mut appearances = if let Some(outcome) = schema_records {
        for rejected in &outcome.rejected {
            let frame = usize::try_from(rejected.ordinal)
                .ok()
                .and_then(|ordinal| record_frames.get(ordinal))
                .ok_or_else(|| {
                    CodecError::malformed("Protein rejected record names no record frame")
                })?;
            if decode_fixed_record(frame.bytes())?.is_some() {
                continue;
            }
            give_up_protein_frame(
                frame,
                format!(
                    "Protein record {} rejected: {}",
                    rejected.ordinal, rejected.detail
                ),
            )?;
        }
        let records = outcome.records;
        let catalog = appearances_from_schema_records(&records)?;
        losses.extend(
            catalog
                .unresolved_texture_messages()
                .map(|message| F3dLossCode::MaterialTextureUnresolved.note(message)),
        );
        let AppearanceCatalog {
            appearances: mut decoded,
            untyped_distances,
            untyped_distance_textures: untyped,
            ambiguous_textures,
            invalid_transparencies,
            ..
        } = catalog;
        if !ambiguous_textures.is_empty() {
            losses.push(F3dLossCode::MaterialTextureAmbiguous.note(format!(
                "{} Protein texture GUID(s) name textures that differ; the first of each was used",
                ambiguous_textures.len()
            )));
        }
        if !invalid_transparencies.is_empty() {
            losses.push(F3dLossCode::MaterialTransparencyInvalid.note(format!(
                "{} Protein appearance(s) state a transparency outside [0, 1]; their base colors keep the opacity of the color member.",
                invalid_transparencies.len()
            )));
        }
        untyped_distance_properties = untyped_distances;
        untyped_distance_textures = untyped;
        let extracted = physical_materials(&records, &definitions);
        for issue in extracted.density_issues {
            losses.push(F3dLossCode::MaterialDensityUnitUnrecognized.note(issue));
        }
        phys_defs.extend(extracted.materials);
        let decoded_ids = decoded
            .iter()
            .map(|appearance| appearance.id.as_str())
            .collect::<std::collections::HashSet<_>>();
        let mut fixed = Vec::new();
        for frame in &record_frames {
            if let Some(appearance) = decode_fixed_record(frame.bytes())? {
                fixed.push(appearance);
            }
        }
        fixed.retain(|appearance| !decoded_ids.contains(appearance.id.as_str()));
        for appearance in &fixed {
            if let Some(phys) = physical_material_from_appearance(appearance) {
                phys_defs.push(phys);
            }
        }
        decoded.append(&mut fixed);
        decoded
    } else {
        let mut fixed = Vec::new();
        for (ordinal, frame) in record_frames.iter().enumerate() {
            if let Some(appearance) = decode_fixed_record(frame.bytes())? {
                fixed.push(appearance);
            } else {
                give_up_protein_frame(
                    frame,
                    format!("Protein record {ordinal} has no recognized fixed layout"),
                )?;
            }
        }
        for appearance in &fixed {
            if let Some(phys) = physical_material_from_appearance(appearance) {
                phys_defs.push(phys);
            }
        }
        fixed
    };
    definitions.apply_to_appearances(&mut appearances);
    Ok(DecodedProteinEntry {
        appearances,
        phys_defs,
        untyped_distance_properties,
        untyped_distance_textures,
        given_up,
        losses,
    })
}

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
    let ((face_appearances, bulkstreams), decoded_entries) = cadmpeg_f3d_native::scoped::join(
        workers > 1,
        || {
            cadmpeg_f3d_native::scoped::join(
                workers > 2 && !bulk_entries.is_empty(),
                || decode_face_appearance_assignments(scan, workers),
                || scan_design_bulkstreams(scan, &bulk_entries, workers),
            )
        },
        || {
            ctx.try_map_ordered_with(
                Schedule::at_once(workers),
                &protein_entries,
                |ctx, &entry| decode_protein_entry(ctx, scan, entry),
            )
        },
    );
    let decoded_entries = decoded_entries?;
    let mut face_appearances = face_appearances?;
    let bulkstreams = bulkstreams?;
    let mut out = Vec::new();
    let mut phys_defs = BTreeMap::<String, DecodedPhysicalMaterial>::new();
    let mut given_up = Vec::new();
    let mut losses = Vec::new();
    let mut untyped_distance_properties = 0usize;
    let mut untyped_distance_textures = NamedRecords::default();
    for mut entry in decoded_entries {
        untyped_distance_properties = untyped_distance_properties
            .checked_add(entry.untyped_distance_properties)
            .ok_or_else(|| {
                CodecError::Malformed("untyped material distance count overflows".into())
            })?;
        for texture in &entry.untyped_distance_textures {
            untyped_distance_textures.push(texture);
        }
        for phys in entry.phys_defs {
            let guid = phys.guid.clone();
            if let Err(error) = insert_physical_material_def(&mut phys_defs, phys) {
                losses.push(F3dLossCode::MaterialGuidAmbiguous.note(format!(
                    "Protein physical material {guid} has conflicting payloads ({error}); the first reading was used."
                )));
            }
        }
        given_up.append(&mut entry.given_up);
        losses.append(&mut entry.losses);
        out.append(&mut entry.appearances);
    }
    out.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    let mut kept = Vec::<Appearance>::with_capacity(out.len());
    for appearance in out {
        match kept.last() {
            Some(previous) if previous.id == appearance.id => {
                if previous != &appearance {
                    losses.push(F3dLossCode::MaterialGuidAmbiguous.note(format!(
                        "Protein appearance {} has conflicting payloads; the first reading was used.",
                        appearance.id
                    )));
                }
            }
            _ => kept.push(appearance),
        }
    }
    let out = kept;
    face_appearances.refuse_other_colors(&out);
    Ok(DecodedMaterialAssets {
        appearances: out,
        phys_defs,
        untyped_distance_properties,
        untyped_distance_textures,
        given_up,
        losses,
        face_appearances,
        bulkstreams,
    })
}

pub(crate) fn bind_with_body_bindings(
    assets: DecodedMaterialAssets,
    act_entities: &[ActEntity],
    assignments: &[DesignMaterialAssignment],
    body_bindings: &[DesignBodyBinding],
) -> Result<DecodedMaterials, CodecError> {
    let DecodedMaterialAssets {
        mut appearances,
        phys_defs,
        untyped_distance_properties,
        untyped_distance_textures,
        given_up,
        mut losses,
        face_appearances,
        bulkstreams,
    } = assets;
    let FaceAppearances {
        settled: mut face_assignments,
        assumed: assumed_faces,
        assumed_default_colors,
        unread: unread_faces,
    } = face_appearances;
    let assumed_face_entries = assumed_faces
        .iter()
        .map(|face| face.face_guid.as_str())
        .collect::<NamedRecords>();
    face_assignments.extend(assumed_faces);
    let mut index = AppearanceIndex::new(&appearances);
    let mut shared_presets = NamedRecords::default();
    let mut undecoded = BTreeSet::new();
    let mut placeholders = BTreeSet::new();
    for assignment in assignments {
        let by_token = index.token(&appearances, &assignment.visual_guid);
        if !matches!(by_token, Selection::Absent) {
            continue;
        }
        let id = cadmpeg_f3d_native::ids::appearance_id(assignment.visual_guid.identity_key());
        match index.assignment(&appearances, assignment) {
            Selection::One(_) | Selection::Assumed(_) => continue,
            Selection::Several => shared_presets.push(&assignment.visual_guid),
            Selection::Absent => {
                undecoded.insert(id.clone());
            }
        }
        placeholders.insert(id.clone());
        appearances.push(Appearance {
            name: (assignment
                .visual_preset
                .as_ref()
                .map(|field| field.value.as_str()))
            .map(std::borrow::ToOwned::to_owned),
            asset_guid: Some((*assignment.visual_guid).to_owned()),
            visual_guid: Some((*assignment.visual_guid).to_owned()),
            physical_token: (assignment
                .physical_token
                .as_ref()
                .map(|field| field.value.as_str()))
            .map(std::borrow::ToOwned::to_owned),
            ..Appearance::new(id)
        });
        if let Some(position) = appearances.len().checked_sub(1) {
            index.insert(position, &appearances[position]);
        }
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
    let mut act_map = HashMap::<(Option<String>, u64), Option<&ActEntity>>::new();
    for entity in act_entities {
        let Some(suffix) = entity.entity_suffix() else {
            continue;
        };
        let key = (asset_scope(entity.id()), suffix);
        cadmpeg_core::decode::insert_unique(&mut act_map, key, entity);
    }
    let mut selections = BodySelections::default();
    let mut bindings = bind_bodies(
        &appearances,
        assignments,
        &act_map,
        &body_index,
        &mut selections,
        &mut losses,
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
            .filter(|(_, body_map)| matches!(body_map.get(entity), Some(Some(_))))
            .and_then(|(scanned, body_map)| {
                appearance_body(scanned, body_map, &body_index, *entity)
                    .ok()
                    .flatten()
            });
        face.owner = body.map_or(EntryOwner::Unknown, EntryOwner::Body);
    }
    let body_overrides = decode_body_appearance_overrides(&bulkstreams, &body_maps, &body_index)?;
    let snapshot_bodies = body_bindings
        .iter()
        .filter(|binding| binding.of_snapshot_map())
        .filter_map(|binding| binding.body.as_ref())
        .collect::<BTreeSet<_>>();
    let mut snapshot_owners = NamedRecords::default();
    for (stream, body_map) in bulkstreams.iter().zip(&body_maps) {
        for &entity in &stream.body_appearances.records {
            if appearance_body(stream, body_map, &body_index, entity)?
                .is_some_and(|body| snapshot_bodies.contains(&body))
            {
                snapshot_owners.push(&format!(
                    "{} entity {entity}",
                    cadmpeg_f3d_native::ids::native_scope(&stream.stream)
                ));
            }
        }
    }
    if !snapshot_owners.is_empty() {
        losses.push(F3dLossCode::SnapshotBodyMapOwnerAssumed.note_records(
            &snapshot_owners,
            "body-presentation record(s) give the appearance, physical material, face appearances, display name, display flag, and opacity that they state to the body of the snapshot body-map pair with their entity suffix; that the pair names their body is assumed (DR-4351).",
        ));
    }
    if !shared_presets.is_empty() {
        losses.push(F3dLossCode::BodyAppearanceUnread.note_records(
            &shared_presets,
            "visual token(s) of material assignments name no decoded appearance, and several appearances that differ have the preset stored with them; the bodies state the name of the preset alone (DR-4246A).",
        ));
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
    let mut named_bodies = BTreeSet::new();
    for (stream, body_map) in bulkstreams.iter().zip(&body_maps) {
        for presentation in &stream.presentations {
            let entity = (stream.stream.clone(), presentation.entity_suffix);
            if body_presentation_names.contains_key(&entity) {
                named_bodies.extend(appearance_body(stream, body_map, &body_index, entity.1)?);
            }
        }
    }
    let mut assumed_names = 0_usize;
    for (stream, body_map) in bulkstreams.iter().zip(&body_maps) {
        for (entity_suffix, name) in &stream.names_without_material {
            if appearance_body(stream, body_map, &body_index, *entity_suffix)?
                .is_none_or(|body| named_bodies.contains(&body))
            {
                continue;
            }
            if let Some(next) = assumed_names.checked_add(usize::from(name.is_some())) {
                assumed_names = next;
            }
            body_presentation_names.insert((stream.stream.clone(), *entity_suffix), name.clone());
        }
    }
    if assumed_names != 0 {
        losses.push(F3dLossCode::BodyDisplayNameAssumed.note(format!(
            "{assumed_names} body or bodies take their display name from a body-presentation record whose material members are not read, or whose scene node neither its position nor a browser node joins to the body; the text after the scene-node reference of the record is assumed to be the name (DR-4237D)."
        )));
    }
    let mut material_appearances = Vec::new();
    let mut stored_appearances = BTreeSet::new();
    let mut occurrence_appearances = occurrences::OccurrenceAppearances::default();
    let mut version_assumed = BTreeSet::new();
    let mut owner_assumed = BTreeSet::new();
    let mut doubled = NamedRecords::default();
    for (stream, body_map) in bulkstreams.iter().zip(&body_maps) {
        for (entity_suffix, visual_guid) in &stream.body_appearances.material {
            if let Some(body) = appearance_body(stream, body_map, &body_index, *entity_suffix)? {
                material_appearances.push(BodyAppearance {
                    body,
                    asset_scope: asset_scope(&stream.stream),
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
        let entities = given
            .stored
            .iter()
            .chain(
                given
                    .set
                    .iter()
                    .chain(&given.material)
                    .map(|(entity, _)| entity),
            )
            .filter(|entity| matches!(body_map.get(entity), Some(None)))
            .collect::<BTreeSet<_>>();
        for entity in entities {
            doubled.push(&format!(
                "{} entity {entity}",
                cadmpeg_f3d_native::ids::native_scope(&stream.stream)
            ));
        }
        for entity_suffix in &stream.body_appearances.stored {
            stored_appearances.extend(appearance_body(
                stream,
                body_map,
                &body_index,
                *entity_suffix,
            )?);
        }
    }
    if !doubled.is_empty() {
        losses.push(F3dLossCode::BodyPresentationOwnerUnresolved.note_records(
            &doubled,
            "body entity or entities have a visual token and several body-map entries; the appearance stays unbound.",
        ));
    }
    let mut record_binding = |over: &BodyAppearance| {
        let selection = index.token(&appearances, &over.visual_guid);
        let is_undecoded = match selection {
            Selection::Absent => true,
            Selection::Several => false,
            Selection::One(appearance) | Selection::Assumed(appearance) => {
                placeholders.contains(&appearance.id)
            }
        };
        if is_undecoded
            && !selections
                .assigned
                .contains(&(over.body.clone(), over.visual_guid.to_ascii_lowercase()))
        {
            selections.absent.insert(over.body.clone());
        }
        let Some(appearance) = selections.select(&over.body, selection) else {
            return Ok::<_, CodecError>(None);
        };
        Ok(Some(AppearanceBinding {
            channels: named_act_channels(
                format_args!(
                    "f3d:appearance:body#{}:{}",
                    over.entity_suffix, over.visual_guid
                ),
                ActLookup::from_entry(
                    act_map
                        .get(&(over.asset_scope.clone(), over.entity_suffix))
                        .copied(),
                ),
                &mut losses,
            )?,
            ..AppearanceBinding::new(
                cadmpeg_f3d_native::ids::body_appearance_binding_id(
                    over.entity_suffix,
                    over.visual_guid.identity_key(),
                ),
                AppearanceTarget::Body(over.body.clone()),
                appearance.id.clone(),
            )
        }))
    };
    let assigned_looks = bindings
        .iter()
        .map(|binding| (binding.target.entity.clone(), binding.appearance.clone()))
        .collect::<BTreeSet<_>>();
    let assigned = assigned_looks
        .iter()
        .map(|(entity, _)| entity)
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
    let undecoded_overrides = bind_body_overrides(
        &mut bindings,
        &mut BTreeSet::new(),
        &mut losses,
        overrides,
        &placeholders,
    );
    let mut versions = NamedRecords::default();
    let mut owners = NamedRecords::default();
    let mut assumed_tokens = NamedRecords::default();
    let mut unread_assignments = NamedRecords::default();
    let mut shown_bodies = BTreeSet::new();
    stored_appearances.retain(|body| !selections.several.contains(body));
    for binding in &bindings {
        if let AppearanceTarget::Body(body) = &binding.target.entity {
            stored_appearances.remove(body);
            let shown = (body.clone(), binding.appearance.clone());
            for (bodies, assumed) in [
                (&mut versions, &version_assumed),
                (&mut owners, &owner_assumed),
                (&mut assumed_tokens, &selections.assumed),
            ] {
                if assumed.contains(&shown) {
                    bodies.push(body.as_str());
                }
            }
            if !placeholders.contains(&binding.appearance) {
                if !undecoded_overrides.contains(&binding.target.entity) {
                    shown_bodies.insert(body);
                }
            } else if undecoded.contains(&binding.appearance)
                && snapshot_bodies.contains(body)
                && assigned_looks
                    .contains(&(binding.target.entity.clone(), binding.appearance.clone()))
            {
                unread_assignments.push(body.as_str());
            }
        }
    }
    occurrence_appearances
        .yield_undecoded(|body| snapshot_bodies.contains(body) && !shown_bodies.contains(body));
    if !unread_assignments.is_empty() {
        losses.push(F3dLossCode::BodyAppearanceUnread.note_records(
            &unread_assignments,
            "body or bodies of a snapshot body map have a material assignment whose visual token and preset no decoded appearance has; each states the identifiers of the record and no colour, unless it takes the appearance of an occurrence.",
        ));
    }
    if !assumed_tokens.is_empty() {
        losses.push(F3dLossCode::VisualTokenAssumed.note_records(
            &assumed_tokens,
            "body or bodies have a visual token or a preset that several decoded appearances have, and take the one with the letter case of the token, or the first of several that show the same; that the design means it is assumed (DR-4246A).",
        ));
    }
    if !selections.several.is_empty() {
        losses.push(F3dLossCode::BodyAppearanceUnread.note_records(
            &selections.several.iter().map(BodyId::as_str).collect(),
            "body or bodies do not take an appearance that their records name, because several decoded appearances that differ have its visual token (DR-4246A); each keeps the appearance that another record gives it, or states none.",
        ));
    }
    selections
        .absent
        .retain(|body| !stored_appearances.contains(body));
    if !selections.absent.is_empty() {
        losses.push(F3dLossCode::BodyAppearanceUnread.note_records(
            &selections.absent.iter().map(BodyId::as_str).collect(),
            "body or bodies do not take an appearance that a record names, because no decoded appearance has its visual token; each keeps the appearance that another record gives it, or states no look.",
        ));
    }
    if !versions.is_empty() {
        losses.push(F3dLossCode::BodyPresentationVersionAssumed.note_records(
            &versions,
            "body or bodies take their appearance from a body-presentation record of a type version for which that reading is assumed (DR-4237A).",
        ));
    }
    if !owners.is_empty() {
        losses.push(F3dLossCode::BodyAppearanceOwnerAssumed.note_records(
            &owners,
            "body or bodies take their appearance from the body-presentation record of another body, whose browser-node GUID names them; that they show it is assumed (DR-4237).",
        ));
    }
    if !assumed_face_entries.is_empty() {
        losses.push(F3dLossCode::BodyPresentationVersionAssumed.note_records(
            &assumed_face_entries,
            "face entry or entries of body-presentation records have an inline type GUID, or a colour beside a shader family of form 0, in a combination for which that they set the appearance of the face is assumed (DR-4320).",
        ));
    }
    if !assumed_default_colors.is_empty() {
        losses.push(F3dLossCode::BodyPresentationVersionAssumed.note_records(
            &assumed_default_colors,
            "face entry or entries of body-presentation records store the default colour in a type version for which it is assumed to state no colour (DR-4237A).",
        ));
    }
    if !stored_appearances.is_empty() {
        losses.push(F3dLossCode::BodyAppearanceUnread.note_records(
            &stored_appearances.iter().map(BodyId::as_str).collect(),
            "body or bodies state no appearance although their records store a visual token; the token names no decoded appearance, the library after it is not read, or the record does not name its body.",
        ));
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
        untyped_distance_textures,
        given_up,
        physical_materials,
        mass_properties,
        body_presentation_names,
        occurrence_appearances,
        placeholders,
        losses,
    })
}

fn scan_design_bulkstreams(
    scan: &ContainerScan<'_>,
    entries: &[&cadmpeg_core::ContainerEntry],
    workers: usize,
) -> Result<Vec<ScannedDesignBulkStream>, CodecError> {
    let inner_workers = if entries.len() == 1 { workers } else { 1 };
    let scanned = Schedule::at_once(workers).map(entries.len(), |index| {
        scan_one_design_bulkstream(scan, &entries[index].name, inner_workers)
    });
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
    workers: usize,
) -> Result<Option<ScannedDesignBulkStream>, CodecError> {
    let bytes = scan.entry_bytes(stream_name)?;
    let Some(metadata) = crate::design::decode::meta::metadata_for_bulk_stream(scan, stream_name)?
    else {
        return Ok(None);
    };
    let body_map = crate::design::decode::body::body_bindings(bytes, &metadata)?;
    let body_appearances = collect_body_appearances(bytes, &metadata, workers)?;
    let occurrence_appearances = occurrences::read_stream(stream_name, bytes, &metadata)?;
    let presentations = crate::design::decode::presentation::scan_body_presentations(
        scan,
        stream_name,
        bytes,
        &metadata,
    )?;
    let names_without_material = crate::design::decode::presentation::scan_names_without_material(
        scan,
        stream_name,
        bytes,
        &metadata,
        &presentations,
    )?;
    Ok(Some(ScannedDesignBulkStream {
        stream: stream_name.to_owned(),
        body_map,
        body_appearances,
        occurrence_appearances,
        presentations,
        names_without_material,
    }))
}

fn appearances_from_schema_records(
    records: &[cadmpeg_protein::DecodedRecord],
) -> Result<AppearanceCatalog, CodecError> {
    appearance_catalog(records.iter().map(|record| ((), record)), |(), record| {
        Ok(cadmpeg_f3d_native::ids::appearance_id(guid_identity_key(
            &record.guid,
        )))
    })
}

impl DecodedMaterialAssets {
    pub(crate) fn design_assignments(&self) -> Vec<DesignMaterialAssignment> {
        assignments_from_streams(&self.bulkstreams)
    }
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
                id: cadmpeg_f3d_native::ids::native_scoped_id(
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
                physical_token: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                    value: material.physical_token,
                    offset: material.physical_token_offset,
                }),
                visual_preset: material.visual_preset.map(|field| {
                    cadmpeg_f3d_native::records::identity::RecordedValue {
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

struct BodyAppearance {
    body: BodyId,
    asset_scope: Option<String>,
    entity_suffix: u64,
    visual_guid: DesignVisualToken,
}

/// Decode per-body appearance overrides from browser body records in every
/// Design `BulkStream` and join them through the exact BREP body-map pair
/// ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).
///
/// Deduplicates in a single pass and sorts by `(body, entity_suffix,
/// visual_guid)` so the earliest override in that order wins deterministically
/// (`DR-4065P`).
fn decode_body_appearance_overrides(
    bulkstreams: &[ScannedDesignBulkStream],
    body_maps: &[FastMap<u64, Option<&BodyBinding>>],
    body_index: &FastMap<(&str, u64, u64, u64, u64), Option<&DesignBodyBinding>>,
) -> Result<Vec<BodyAppearance>, CodecError> {
    let mut seen = FastSet::<(BodyId, u64, String)>::default();
    let mut out = Vec::new();
    for (stream, body_map) in bulkstreams.iter().zip(body_maps) {
        let scope = asset_scope(&stream.stream);
        let bare = stream
            .presentations
            .iter()
            .filter(|presentation| presentation.owner == BodyPresentationOwner::Bare)
            .filter_map(|presentation| {
                let material = presentation.material.as_ref()?;
                if presentation.browser_node.is_none() && material.rgba.is_none() {
                    return None;
                }
                Some((presentation.entity_suffix, material.visual_guid.clone()))
            });
        for (entity_suffix, visual_guid) in stream
            .body_appearances
            .set
            .iter()
            .map(|(entity, token)| (*entity, token.clone()))
            .chain(bare)
        {
            let Some(body) = appearance_body(stream, body_map, body_index, entity_suffix)? else {
                continue;
            };
            if !seen.insert((body.clone(), entity_suffix, (*visual_guid).to_owned())) {
                continue;
            }
            out.push(BodyAppearance {
                body,
                asset_scope: scope.clone(),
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
    Ok(out)
}

fn appearance_body(
    stream: &ScannedDesignBulkStream,
    body_map: &FastMap<u64, Option<&BodyBinding>>,
    body_index: &FastMap<(&str, u64, u64, u64, u64), Option<&DesignBodyBinding>>,
    entity_suffix: u64,
) -> Result<Option<BodyId>, CodecError> {
    let Some(map_pair) = unique_body_map_pair_indexed(body_map, entity_suffix) else {
        return Ok(None);
    };
    let binding = binding_for_map_pair(
        body_index,
        &cadmpeg_f3d_native::ids::native_design_body_binding_id(
            &stream.stream,
            map_pair.asm_key_offset,
        ),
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
    pub(crate) face_guid: String,
    pub(crate) visual_guid: DesignVisualToken,
    pub(crate) color: Option<Color>,
    pub(crate) owner: EntryOwner,
    pub(crate) common_form: bool,
}

const COMMON_VISUAL_TOKEN_UNITS: usize = 256;

fn is_common_visual_token(token: &DesignVisualToken) -> bool {
    token.len() <= COMMON_VISUAL_TOKEN_UNITS
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EntryOwner {
    Unknown,
    Record { stream: String, entity: u64 },
    Body(BodyId),
}

#[derive(Default)]
struct FaceAppearances {
    settled: Vec<FaceAppearanceAssignment>,
    assumed: Vec<FaceAppearanceAssignment>,
    assumed_default_colors: NamedRecords,
    unread: BTreeSet<String>,
}

impl FaceAppearances {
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
static LIBRARY_PAIR_0_LP: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| {
    let id = APPEARANCE_LIBRARY_ID_PAIR[0];
    let cap = id
        .len()
        .checked_mul(2_usize)
        .and_then(|n| n.checked_add(4_usize));
    let mut buf = cap.map_or_else(Vec::new, Vec::with_capacity);
    buf.extend_from_slice(&u32::try_from(id.len()).unwrap_or(0).to_le_bytes());
    for unit in id.encode_utf16() {
        buf.extend_from_slice(&unit.to_le_bytes());
    }
    buf
});
static LIBRARY_PAIR_0_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(LIBRARY_PAIR_0_LP.as_slice()));

fn decode_face_appearance_assignments(
    scan: &ContainerScan,
    workers: usize,
) -> Result<FaceAppearances, CodecError> {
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
        let versions = metadata
            .typed_versions(cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_GUID);
        let frames = crate::metastream::primary_record_frames(&metadata, bytes.len())?;
        let divisor = workers.max(1);
        let chunk_len = frames
            .len()
            .checked_sub(1_usize)
            .and_then(|n| n.checked_div(divisor))
            .and_then(|n| n.checked_add(1_usize))
            .map_or(1_usize, |n| n.max(1_usize));
        let decoded = Schedule::at_once(workers)
            .when(frames.len() >= 64)
            .map_chunks(&frames, chunk_len, |frame| {
                let presentation = versions.get(&frame.entity_id).copied();
                let record = &bytes[frame.start..frame.end];
                let (entries, paired) = record_face_appearances(record, presentation.flatten());
                (frame.entity_id, presentation.is_some(), entries, paired)
            });
        for (entity_id, is_presentation, mut entries, mut paired) in decoded {
            if is_presentation {
                for face in entries
                    .settled
                    .iter_mut()
                    .chain(&mut entries.assumed)
                    .chain(&mut paired)
                {
                    face.owner = EntryOwner::Record {
                        stream: entry.name.clone(),
                        entity: entity_id,
                    };
                }
                out.unread.extend(entries.unread);
                out.assumed.extend(entries.assumed);
            }
            for face in &entries.assumed_default_colors {
                out.assumed_default_colors.push(face);
            }
            out.settled.extend(entries.settled);
            out.settled.extend(paired);
        }
    }
    Ok(out)
}

fn record_face_appearances(
    record: &[u8],
    version: Option<u32>,
) -> (FaceEntries, Vec<FaceAppearanceAssignment>) {
    let mut entries = face_entries(record, version);
    let paired = if LIBRARY_PAIR_0_FINDER.find(record).is_some() {
        modern_face_appearance_assignments(record, &lp_utf16_strings(record))
    } else {
        Vec::new()
    };
    entries
        .unread
        .retain(|guid| paired.iter().all(|face| face.face_guid != *guid));
    (entries, paired)
}

#[cfg(test)]
fn face_appearance_assignments(bytes: &[u8]) -> Vec<FaceAppearanceAssignment> {
    let (entries, paired) = record_face_appearances(bytes, None);
    entries.settled.into_iter().chain(paired).collect()
}

fn stated_face_color(color: Color) -> Option<Color> {
    ([color.r(), color.g(), color.b()] != [0.0; 3]).then_some(color)
}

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
            || index
                .checked_add(1)
                .and_then(|next| strings.get(next))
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
        if index
            .checked_add(1)
            .and_then(|next| strings.get(next))
            .map(|(at, _)| *at)
            != Some(second_library_at)
        {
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

fn is_face_to_visual_gap(gap: Option<&[u8]>) -> bool {
    gap.is_some_and(|gap| {
        gap.len() == 28
            && gap.get(0..12) == Some(&[0; 12])
            && gap.get(12..16) == Some(&1_f32.to_le_bytes())
            && local_reference_target(gap, 16, false).is_some_and(|target| target != 0)
            && gap.get(27) == Some(&0)
    })
}

fn is_lowercase_guid(value: &str) -> bool {
    value.len() == GUID_LEN
        && is_guid_prefix(value)
        && value[..GUID_LEN]
            .bytes()
            .all(|byte| !byte.is_ascii_uppercase())
}

#[derive(Default)]
struct BodyAppearances {
    /// The entity suffix of each body-presentation record.
    records: BTreeSet<u64>,
    set: Vec<(u64, DesignVisualToken)>,
    material: Vec<(u64, DesignVisualToken)>,
    stored: Vec<u64>,
    own: Vec<(u64, occurrences::OwnAppearance)>,
    version_assumed: Vec<(u64, DesignVisualToken)>,
    owner_assumed: Vec<(u64, DesignVisualToken)>,
}

fn collect_body_appearances(
    bytes: &[u8],
    metadata: &crate::metastream::MetaStream,
    workers: usize,
) -> Result<BodyAppearances, CodecError> {
    let bodies = metadata
        .typed_versions(cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_GUID);
    let mut out = BodyAppearances {
        records: bodies.keys().copied().collect(),
        ..BodyAppearances::default()
    };
    if bodies.is_empty() {
        return Ok(out);
    }
    let frames = crate::metastream::primary_record_frames(metadata, bytes.len())?;
    let nodes =
        crate::design::decode::presentation::typed_browser_node_entities(bytes, metadata, &frames);
    let containers = metadata
        .entities_for_guid(cadmpeg_f3d_native::records::presentation::BREP_CONTAINER_TYPE_GUID)
        .collect::<FastSet<u64>>();
    let matched: Vec<_> = frames
        .into_iter()
        .filter_map(|frame| {
            bodies
                .get(&frame.entity_id)
                .map(|&version| (frame, version))
        })
        .collect();
    let divisor = workers.max(1);
    let chunk_len = matched
        .len()
        .checked_sub(1_usize)
        .and_then(|n| n.checked_div(divisor))
        .and_then(|n| n.checked_add(1_usize))
        .map_or(1_usize, |n| n.max(1_usize));
    let per_frame = Schedule::at_once(workers)
        .when(matched.len() >= 64)
        .map_chunks(&matched, chunk_len, |&(frame, version)| {
            let stored_record = &bytes[frame.start..frame.end];
            let record = lp_utf16_strings(stored_record);
            let stored = StoredAppearance::read(&record, |visual| {
                let version = version.filter(|version| BODY_ENTRY_VERSIONS.contains(version))?;
                body_entry(stored_record, record[visual].0, version, |entity| {
                    containers.contains(&entity)
                })
            });
            let settled = |entity: u64, token: &str| {
                version.is_some_and(|version| SETTLED_BODY_APPEARANCE_VERSIONS.contains(&version))
                    || (entity == frame.entity_id
                        && stored
                            .as_ref()
                            .is_some_and(|own| own.is_entry && record[own.visual].1 == token))
            };
            let set = body_record_appearances(&record, &nodes, stored.as_ref(), frame.entity_id);
            let version_assumed: Vec<_> = set
                .iter()
                .filter(|(entity, token)| !settled(*entity, token))
                .cloned()
                .collect();
            let own = own_appearances(&record, &nodes, stored.as_ref(), frame.entity_id);
            let (stored_id, material, extra_version_assumed) = match &stored {
                None => (
                    stores_unread_token(&record, &nodes).then_some(frame.entity_id),
                    None,
                    None,
                ),
                Some(stored) => {
                    let mat = if stored.origin == AppearanceOrigin::Material
                        && (stored.is_entry
                            || record_node_candidate(&record, stored.visual, &nodes)
                                == Some(frame.entity_id))
                    {
                        DesignVisualToken::try_from(record[stored.visual].1.clone()).ok()
                    } else {
                        None
                    };
                    let extra = mat
                        .as_ref()
                        .filter(|token| !settled(frame.entity_id, token))
                        .map(|token| (frame.entity_id, token.clone()));
                    (
                        Some(frame.entity_id),
                        mat.map(|token| (frame.entity_id, token)),
                        extra,
                    )
                }
            };
            (
                frame.entity_id,
                set,
                version_assumed,
                own,
                stored_id,
                material,
                extra_version_assumed,
            )
        });
    let mut owned = FastSet::default();
    for (entity_id, set, version_assumed, own, stored_id, material, extra_version_assumed) in
        per_frame
    {
        out.version_assumed.extend(version_assumed);
        for given in &set {
            if given.0 == entity_id {
                owned.insert(given.clone());
            } else {
                out.owner_assumed.push(given.clone());
            }
        }
        out.set.extend(set);
        out.own.extend(own);
        if let Some(id) = stored_id {
            out.stored.push(id);
        }
        if let Some(extra) = extra_version_assumed {
            out.version_assumed.push(extra);
        }
        if let Some(mat) = material {
            out.material.push(mat);
        }
    }
    out.owner_assumed.retain(|given| !owned.contains(given));
    Ok(out)
}

fn preset_names_another_material(strings: &[(usize, String)], visual: usize) -> bool {
    let material =
        named_physical_library(strings).and_then(|library| strings.get(library.checked_add(1)?));
    let preset_material = visual
        .checked_add(2)
        .and_then(|next| strings.get(next))
        .and_then(|(_, preset)| preset.split_once(MATERIAL_ASPECTS));
    preset_material
        .zip(material)
        .is_some_and(|((named, _), (_, material))| named != material)
}

fn own_appearances(
    strings: &[(usize, String)],
    nodes: &FastMap<String, u64>,
    own: Option<&StoredAppearance>,
    entity: u64,
) -> Vec<(u64, occurrences::OwnAppearance)> {
    use occurrences::OwnAppearance;

    let stored = match own {
        Some(own) if own.origin == AppearanceOrigin::Material => {
            Some(if preset_names_another_material(strings, own.visual) {
                OwnAppearance::Assumed
            } else {
                OwnAppearance::Unclear
            })
        }
        Some(own)
            if own.origin == AppearanceOrigin::Set
                && (own.is_entry
                    || record_node_candidate(strings, own.visual, nodes)
                        .is_none_or(|named| named == entity)) =>
        {
            Some(OwnAppearance::Set)
        }
        Some(_) => Some(OwnAppearance::Assumed),
        None => stores_unread_token(strings, nodes).then_some(OwnAppearance::Assumed),
    };
    let named = body_record_appearances(strings, nodes, own, entity)
        .into_iter()
        .filter(|(named, _)| *named != entity)
        .map(|(named, _)| (named, OwnAppearance::Assumed));
    stored
        .map(|origin| (entity, origin))
        .into_iter()
        .chain(named)
        .collect()
}

fn body_record_appearances(
    strings: &[(usize, String)],
    nodes: &FastMap<String, u64>,
    own: Option<&StoredAppearance>,
    entity: u64,
) -> Vec<(u64, DesignVisualToken)> {
    let own_visual = own.map(|own| own.visual);
    let mut window = BodyNodeWindow::new(strings, nodes);
    let mut out = marked_visual_tokens(strings)
        .filter_map(|(index, visual)| {
            let entity = if Some(index) == own_visual {
                record_node_candidate(strings, index, nodes)
            } else {
                window.candidate(index)
            };
            entity.map(|entity| (entity, visual))
        })
        .collect::<Vec<_>>();
    if let Some(token) = own
        .filter(|own| own.is_entry && own.origin == AppearanceOrigin::Set)
        .and_then(|own| DesignVisualToken::try_from(strings[own.visual].1.clone()).ok())
    {
        let given = (entity, token);
        if !out.contains(&given) {
            out.push(given);
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppearanceOrigin {
    Set,
    Material,
    Unclear,
}

#[derive(Clone, Copy, Debug)]
struct StoredAppearance {
    visual: usize,
    origin: AppearanceOrigin,
    is_entry: bool,
}

impl StoredAppearance {
    fn read(
        strings: &[(usize, String)],
        entry: impl Fn(usize) -> Option<face_entries::NamedAppearance>,
    ) -> Option<Self> {
        if let Some((visual, library)) = stored_appearance(strings) {
            return Some(Self {
                visual,
                origin: match library {
                    APPEARANCE_LIBRARY_ID => AppearanceOrigin::Set,
                    cadmpeg_f3d_native::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID => {
                        AppearanceOrigin::Material
                    }
                    _ => AppearanceOrigin::Unclear,
                },
                is_entry: entry(visual).is_some(),
            });
        }
        let (visual, named) = (0..strings.len())
            .rev()
            .filter(|&index| names_guid(&strings[index].1))
            .find_map(|index| Some((index, entry(index)?)))?;
        Some(Self {
            visual,
            origin: if named.preset.contains(MATERIAL_ASPECTS) {
                AppearanceOrigin::Material
            } else {
                AppearanceOrigin::Set
            },
            is_entry: true,
        })
    }
}

const MATERIAL_ASPECTS: &str = "_physmat_aspects";

fn named_physical_library(strings: &[(usize, String)]) -> Option<usize> {
    strings.windows(2).position(names_physical_material)
}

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
    cadmpeg_f3d_native::records::presentation::visual_token(value).is_some()
}

fn physical_library(strings: &[(usize, String)]) -> Option<usize> {
    named_physical_library(strings).or_else(|| {
        strings.iter().position(|(_, value)| {
            value == cadmpeg_f3d_native::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID
        })
    })
}

fn stored_appearance(strings: &[(usize, String)]) -> Option<(usize, &str)> {
    use cadmpeg_f3d_native::records::presentation::{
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
        && library
            .checked_add(1)
            .and_then(|start| strings.get(start..))
            .is_some_and(|tail| {
                tail.iter().all(|(_, value)| {
                    !names_guid(value) || value == MODERN_APPEARANCE_LIBRARY_IDS[1]
                })
            });
    let visual = library.checked_sub(1)?;
    (after_material || (at_end && names_guid(&strings[visual].1)))
        .then(|| (visual, strings[library].1.as_str()))
}

fn stores_unread_token(strings: &[(usize, String)], nodes: &FastMap<String, u64>) -> bool {
    let is_token =
        |value: &str| names_guid(value) && !nodes.contains_key(&value.to_ascii_lowercase());
    match named_physical_library(strings) {
        Some(library) => library
            .checked_add(2)
            .and_then(|start| strings.get(start..))
            .is_some_and(|tail| tail.iter().any(|(_, value)| is_token(value))),
        None => strings
            .iter()
            .any(|(_, value)| is_token(value) && !is_lowercase_guid(value)),
    }
}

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

#[cfg(test)]
fn dedup_browser_body_appearances(
    ctx: &DecodeContext<'_>,
    mut out: Vec<(u64, DesignVisualToken)>,
) -> Result<Vec<(u64, DesignVisualToken)>, CodecError> {
    let mut keep = ctx.alloc_filled(out.len(), false, "mark F3D unique browser appearances")?;
    let mut seen = FastSet::with_capacity_and_hasher(
        out.len(),
        cadmpeg_ir::identity_hash::FastBuildHasher::default(),
    );
    for (index, (entity_suffix, visual)) in out.iter().enumerate() {
        let text: &str = visual;
        if seen.contains(&(*entity_suffix, text)) {
            continue;
        }

        seen.insert((*entity_suffix, text));
        keep[index] = true;
    }
    drop(seen);
    let mut index = 0_usize;
    out.retain(|_| {
        let retain = keep[index];
        if let Some(next) = index.checked_add(1) {
            index = next;
        }
        retain
    });
    Ok(out)
}

#[cfg(test)]
pub(crate) fn browser_body_appearances(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Vec<(u64, DesignVisualToken)>, CodecError> {
    let nodes = crate::design::decode::body::scanned_browser_node_entities(bytes, 1);
    let strings = lp_utf16_strings(bytes);
    let own = StoredAppearance::read(&strings, |_| None);
    dedup_browser_body_appearances(
        ctx,
        body_record_appearances(&strings, &nodes, own.as_ref(), 0),
    )
}

#[derive(Clone, Copy)]
enum NamedEntity {
    None,
    One(u64),
    Several,
}

fn window_start(library: usize) -> usize {
    let mut start = 0_usize;
    if let Some(diff) = library.checked_sub(3) {
        start = diff;
    }
    start
}

fn physical_library_span(strings: &[(usize, String)], index: usize) -> Option<(usize, usize)> {
    if strings[index].1 == cadmpeg_f3d_native::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID {
        Some((index, index))
    } else {
        index
            .checked_sub(1)
            .filter(|&prev| names_physical_material(&strings[prev..=index]))
            .map(|prev| (prev, index))
    }
}

fn push_node(named: &mut NamedEntity, entity: u64) {
    *named = match *named {
        NamedEntity::None => NamedEntity::One(entity),
        NamedEntity::One(previous) if previous == entity => NamedEntity::One(entity),
        NamedEntity::One(_) | NamedEntity::Several => NamedEntity::Several,
    };
}

struct BodyNodeWindow<'a> {
    strings: &'a [(usize, String)],
    nodes: &'a FastMap<String, u64>,
    end: usize,
    named: Option<NamedEntity>,
}

impl<'a> BodyNodeWindow<'a> {
    fn new(strings: &'a [(usize, String)], nodes: &'a FastMap<String, u64>) -> Self {
        Self {
            strings,
            nodes,
            end: 0,
            named: None,
        }
    }

    fn candidate(&mut self, visual_index: usize) -> Option<u64> {
        for index in self.end..=visual_index {
            if let Some((library, end)) = physical_library_span(self.strings, index) {
                if library == index || self.named.is_none() {
                    self.open(library, end);
                }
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
        if let Some(&entity) = self.nodes.get(&self.strings[index].1.to_ascii_lowercase()) {
            push_node(named, entity);
        }
    }
}

fn record_node_candidate(
    strings: &[(usize, String)],
    visual_index: usize,
    nodes: &FastMap<String, u64>,
) -> Option<u64> {
    let library = (0..=visual_index)
        .rev()
        .find_map(|index| physical_library_span(strings, index).map(|(start, _)| start))
        .unwrap_or(0);
    let mut named = NamedEntity::None;
    for (_, value) in &strings[window_start(library)..visual_index] {
        if let Some(&entity) = nodes.get(&value.to_ascii_lowercase()) {
            push_node(&mut named, entity);
            if matches!(named, NamedEntity::Several) {
                return None;
            }
        }
    }
    match named {
        NamedEntity::One(entity) => Some(entity),
        NamedEntity::None | NamedEntity::Several => None,
    }
}

fn bind_bodies(
    appearances: &[Appearance],
    assignments: &[DesignMaterialAssignment],
    act_map: &HashMap<(Option<String>, u64), Option<&ActEntity>>,
    body_index: &FastMap<(&str, u64, u64, u64, u64), Option<&DesignBodyBinding>>,
    selections: &mut BodySelections,
    losses: &mut Vec<LossNote>,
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
            source_entity_id: Some(assignment.entity_id.as_str().to_owned()),
            channels: named_act_channels(
                format_args!(
                    "f3d:appearance:binding#{}:{}",
                    assignment.entity_id.as_str(),
                    assignment.visual_guid
                ),
                ActLookup::from_entry(
                    act_map
                        .get(&(asset_scope(&assignment.id), assignment.entity_id.suffix()))
                        .copied(),
                ),
                losses,
            )?,
            ..AppearanceBinding::new(
                cadmpeg_f3d_native::ids::assignment_appearance_binding_id(
                    assignment.entity_id.as_str(),
                    assignment.visual_guid.identity_key(),
                )
                .map_err(|error| {
                    CodecError::malformed(format_args!(
                        "F3D appearance binding identity is invalid: {error}"
                    ))
                })?,
                AppearanceTarget::Body(body),
                appearance.id.clone(),
            )
        });
    }
    Ok(out)
}

fn index_body_bindings<'a>(
    body_bindings: &'a [DesignBodyBinding],
) -> FastMap<(&'a str, u64, u64, u64, u64), Option<&'a DesignBodyBinding>> {
    let mut map: FastMap<(&'a str, u64, u64, u64, u64), Option<&'a DesignBodyBinding>> =
        FastMap::default();
    map.reserve(body_bindings.len());
    for binding in body_bindings {
        let Some(stream) = cadmpeg_f3d_native::ids::native_stream(binding.id()) else {
            continue;
        };
        let key = (
            stream,
            binding.asm_body_key,
            binding.asm_body_key_offset(),
            binding.entity_suffix,
            binding.entity_suffix_offset(),
        );
        cadmpeg_core::decode::insert_unique(&mut map, key, binding);
    }
    map
}

fn binding_for_map_pair<'a>(
    body_index: &FastMap<(&str, u64, u64, u64, u64), Option<&'a DesignBodyBinding>>,
    owner_id: &str,
    asm_body_key: u64,
    asm_body_key_offset: u64,
    entity_suffix: u64,
    entity_suffix_offset: u64,
) -> Result<Option<&'a DesignBodyBinding>, CodecError> {
    let owner_stream = cadmpeg_f3d_native::ids::native_stream(owner_id).ok_or_else(|| {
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
        Some(Some(binding)) => Ok(Some(binding)),
        Some(None) => Err(CodecError::malformed(format_args!(
            "F3D material owner {owner_id} matches multiple exact body-map pairs"
        ))),
    }
}

fn lp_utf16_strings(bytes: &[u8]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut offset = 0_usize;
    while let Some(header_end) = offset.checked_add(4) {
        if header_end > bytes.len() {
            break;
        }
        let Some(next_byte) = offset.checked_add(1) else {
            break;
        };
        let Some(header) = bytes.get(offset..header_end) else {
            break;
        };
        // Fast-skip offsets whose 4-byte length prefix exceeds the upper bound
        // of both general strings (2..=256) and visual tokens (..=4096).
        // If byte 3 is non-zero, offset + 1 also has a non-zero byte 2.
        if header[3] != 0 {
            let Some(next_two) = offset.checked_add(2) else {
                break;
            };
            offset = next_two;
            continue;
        }
        if header[2] != 0 {
            offset = next_byte;
            continue;
        }
        let Some(count) = View::u16_le_at(bytes, offset).map(usize::from) else {
            offset = next_byte;
            continue;
        };
        let fits = count
            .checked_mul(2)
            .and_then(|payload_len| header_end.checked_add(payload_len))
            .is_some_and(|end| end <= bytes.len());
        if !(2..=4096).contains(&count)
            || !fits
            || !utf16_string_prefix_is_text(bytes, header_end, count)
        {
            offset = next_byte;
            continue;
        }
        if let Some((value, record_len)) = lp_utf16_string_at(bytes, offset) {
            out.push((offset, value));
            let Some(next) = offset.checked_add(record_len) else {
                break;
            };
            offset = next;
        } else {
            offset = next_byte;
        }
    }
    out
}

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
        .or_else(|| cadmpeg_f3d_native::records::presentation::lp_visual_token(bytes, offset))?;
    if value.chars().any(char::is_control) {
        return None;
    }
    Some((value, end.checked_sub(offset)?))
}

fn index_body_map(body_map: &[BodyBinding]) -> FastMap<u64, Option<&BodyBinding>> {
    let mut map: FastMap<u64, Option<&BodyBinding>> = FastMap::default();
    map.reserve(body_map.len());
    cadmpeg_core::decode::extend_unique(
        &mut map,
        body_map
            .iter()
            .map(|binding| (binding.entity_suffix, binding)),
    );
    map
}

fn unique_body_map_pair_indexed<'a>(
    body_map: &FastMap<u64, Option<&'a BodyBinding>>,
    entity_suffix: u64,
) -> Option<&'a BodyBinding> {
    body_map.get(&entity_suffix).copied().flatten()
}

const PROTEIN_RECORD_PART: &str = "protein-record";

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

fn resolve_body_physical_materials(
    bulkstreams: &[ScannedDesignBulkStream],
    body_maps: &[FastMap<u64, Option<&BodyBinding>>],
    body_index: &FastMap<(&str, u64, u64, u64, u64), Option<&DesignBodyBinding>>,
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
                BodyPresentationOwner::Named { .. } => cadmpeg_f3d_native::ids::native_scoped_id(
                    &stream.stream,
                    "material-assignment",
                    presentation.byte_offset,
                ),
                BodyPresentationOwner::Bare => {
                    cadmpeg_f3d_native::ids::native_design_body_binding_id(
                        &stream.stream,
                        map_pair.asm_key_offset,
                    )
                }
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
                losses.push(F3dLossCode::BodyPhysicalMaterialUnresolved.note(format!(
                    "Body {body} names the physical material {} ({}), which no Protein library of the document states once; its physical material and density stay unbound.",
                    material.physical_token,
                    material.physical_guid.as_deref().unwrap_or("no asset GUID"),
                )));
                continue;
            };
            let material_id = cadmpeg_f3d_native::ids::physical_material_id(guid_identity_key(
                &phys_def.guid.to_ascii_lowercase(),
            ));
            materials_by_id
                .entry(material_id.clone())
                .or_insert_with(|| PhysicalMaterial {
                    name: phys_def.name.clone(),
                    density: phys_def.density,
                    ..PhysicalMaterial::new(material_id.clone())
                });
            let mass_id = cadmpeg_f3d_native::ids::body_mass_properties_id(&body);
            match mass_by_body.entry(body.clone()) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(MassProperties {
                        id: mass_id,
                        target: PhysicsTarget::Body { body }.into(),
                        mass: None,
                        density: phys_def.density,
                        center_of_mass: None,
                        inertia: None,
                        material: Some(material_id),
                    });
                }
                std::collections::btree_map::Entry::Occupied(slot) => {
                    let existing = slot.get();
                    if existing.material.as_ref() != Some(&material_id)
                        || existing.density != phys_def.density
                    {
                        losses.push(F3dLossCode::BodyPhysicalMaterialConflict.note(format!(
                            "Body {body} has conflicting physical material assignments ({} vs {}); keeping the first.",
                            existing
                                .material
                                .as_ref()
                                .map_or("none", |id| id.as_str()),
                            material_id
                        )));
                    }
                }
            }
        }
    }
    let mut mass_properties = mass_by_body.into_values().collect::<Vec<_>>();
    mass_properties.sort_by(|left, right| left.id.cmp(&right.id));
    Ok((materials_by_id.into_values().collect(), mass_properties))
}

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
            position
                .checked_add(112)
                .and_then(|at| at.checked_add(delta))
                .and_then(|at| fixed_rgba(record, at))
        }
        "PrismOpaqueSchema" | "PrismMetalSchema" => position
            .checked_add(8)
            .and_then(|at| fixed_rgba(record, at)),
        "PrismTransparentSchema" => position
            .checked_add(121)
            .and_then(|at| fixed_rgba(record, at)),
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
        if let Some(at) = position
            .checked_add(171)
            .and_then(|at| at.checked_add(delta))
        {
            fixed_tagged_scalar(&mut properties, "reflectivity_at_0deg", record, at);
        }
        if let Some(at) = position
            .checked_add(197)
            .and_then(|at| at.checked_add(delta))
        {
            fixed_tagged_scalar(&mut properties, "refraction_index", record, at);
        }
    } else if matches!(schema.as_str(), "PrismOpaqueSchema" | "PrismMetalSchema") {
        if let Some(at) = record
            .get(position..)
            .and_then(|rest| ROUGHNESS_MARKER_FINDER.find(rest))
            .and_then(|rel| position.checked_add(rel)?.checked_add(4))
        {
            fixed_scalar(&mut properties, "surface_roughness", record, at);
        }
    } else if schema == "PrismTransparentSchema" {
        if let Some(at) = position.checked_add(169) {
            fixed_scalar(&mut properties, "refraction_index", record, at);
        }
    }
    let properties = cadmpeg_core::text::named_entries(
        format_args!("f3d:design:appearance#{guid}"),
        properties,
    )?;
    let id = cadmpeg_f3d_native::ids::appearance_id(guid_identity_key(&guid));
    Ok(Some(Appearance {
        name: Some(base),
        asset_guid: Some(guid.clone()),
        library_id: library_id(&asset_lib_id),
        visual_guid: (!is_physical_schema(&schema)).then_some(guid),
        schema: Some(schema),
        base_color: color,
        properties,
        ..Appearance::new(id)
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
    let Some(end) = offset.checked_add(4) else {
        return;
    };
    if bytes.get(offset..end) == Some(b"\x0c\x00\x00\x00") {
        fixed_scalar(out, name, bytes, end);
    }
}

fn fixed_rgba(bytes: &[u8], offset: usize) -> Option<Color> {
    let channel = |ordinal: usize| {
        let at = offset.checked_add(ordinal.checked_mul(8)?)?;
        View::f64_le_at(bytes, at)
    };
    Color::new(channel(0)?, channel(1)?, channel(2)?, channel(3)?)
}

fn generic_connection_delta(record: &[u8], value_block: usize) -> Option<usize> {
    let slot = value_block.checked_add(102)?;
    match record.get(slot) {
        Some(0) => Some(0),
        Some(1) => {
            let count_at = slot.checked_add(2)?;
            let mut position = slot.checked_add(6)?;
            if position > record.len() {
                return None;
            }
            let count = index_from_u32(View::u32_le_at(record, count_at)?);
            if count > 8 {
                return None;
            }
            for _ in 0..count {
                let length = index_from_u32(View::u32_le_at(record, position)?);
                position = position.checked_add(4)?;
                let end = position.checked_add(length)?;
                record.get(position..end)?;
                position = end;
            }
            position.checked_sub(slot.checked_add(1)?)
        }
        _ => None,
    }
}

/// Binds the first override of each body in place of the appearance that it has,
/// unless that one is decoded and the override is one of `placeholders`. Returns
/// the bodies of these overrides.
fn bind_body_overrides(
    bindings: &mut Vec<AppearanceBinding>,
    overridden: &mut BTreeSet<AppearanceTarget>,
    losses: &mut Vec<LossNote>,
    overrides: impl IntoIterator<Item = AppearanceBinding>,
    placeholders: &BTreeSet<AppearanceId>,
) -> BTreeSet<AppearanceTarget> {
    let mut bound = BTreeMap::<AppearanceTarget, Vec<AppearanceId>>::new();
    for existing in bindings.iter() {
        bound
            .entry(existing.target.entity.clone())
            .or_default()
            .push(existing.appearance.clone());
    }
    let mut replaced = BTreeSet::new();
    let mut undecoded = BTreeSet::new();
    let mut added = Vec::new();
    for binding in overrides {
        let entity = &binding.target.entity;
        let current = bound.get(entity).map_or(&[][..], Vec::as_slice);
        if current.contains(&binding.appearance) {
            continue;
        }
        if !overridden.insert(entity.clone()) {
            losses.push(F3dLossCode::BodyOverrideSuperseded.note(format!(
                "A body-override appearance {} was not bound because another override for the body precedes it in (body, entity_suffix, visual_guid) order; that override is assumed to count.",
                binding.appearance
            )));
            continue;
        }
        let is_decoded = |appearance: &AppearanceId| !placeholders.contains(appearance);
        if !is_decoded(&binding.appearance) && current.iter().any(is_decoded) {
            undecoded.insert(entity.clone());
            bound
                .entry(entity.clone())
                .or_default()
                .push(binding.appearance);
            continue;
        }
        if !current.is_empty() {
            losses.push(F3dLossCode::BodyOverridePrecedenceAssumed.note(format!(
                "A body-override appearance {} replaced the appearance named by the body's material assignment; the override is assumed to take precedence.",
                binding.appearance
            )));
            replaced.insert(entity.clone());
        }
        bound.insert(entity.clone(), vec![binding.appearance.clone()]);
        added.push(binding);
    }
    bindings.retain(|existing| !replaced.contains(&existing.target.entity));
    bindings.append(&mut added);
    undecoded
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod lp_utf16_fast_skip_tests {
    use super::{lp_utf16_string_at, lp_utf16_strings, utf16_string_prefix_is_text};
    use cadmpeg_core::decode::View;

    fn lp_utf16_strings_ref(bytes: &[u8]) -> Vec<(usize, String)> {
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

    fn push_lp_utf16(buf: &mut Vec<u8>, s: &str) {
        let units: Vec<u16> = s.encode_utf16().collect();
        let len = u32::try_from(units.len()).expect("len fits in u32");
        buf.extend_from_slice(&len.to_le_bytes());
        for u in units {
            buf.extend_from_slice(&u.to_le_bytes());
        }
    }

    #[test]
    fn fast_skip_matches_reference_scan() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF, 0x01, 0x00, 0x00, 0x00]);
        push_lp_utf16(&mut buf, "Steel");
        buf.extend_from_slice(&[0x12, 0x34, 0x01, 0x02]);
        buf.extend_from_slice(&0x0001_0002_u32.to_le_bytes());
        push_lp_utf16(&mut buf, "Ab");
        buf.extend_from_slice(&[0x00, 0x00, 0x01, 0x00]);
        push_lp_utf16(&mut buf, "a");
        buf.extend_from_slice(&257_u32.to_le_bytes());
        buf.extend_from_slice(&[0x41, 0x00]);
        push_lp_utf16(&mut buf, "Aluminum - Satin");
        assert_eq!(lp_utf16_strings(&buf), lp_utf16_strings_ref(&buf));
        let mut noise = vec![0xAA; 1024];
        noise[100..104].copy_from_slice(&5_u32.to_le_bytes());
        for (i, ch) in "Hello".encode_utf16().enumerate() {
            noise[104 + i * 2..106 + i * 2].copy_from_slice(&ch.to_le_bytes());
        }
        assert_eq!(lp_utf16_strings(&noise), lp_utf16_strings_ref(&noise));
    }
}
