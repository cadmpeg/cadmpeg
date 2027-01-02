// SPDX-License-Identifier: Apache-2.0
//! Read-only, schema-driven decoder for Autodesk Protein appearance and
//! material packages (`Schemas/*Schema.xml` plus paged `InstanceProperties`
//! streams).
//!
//! Use [`decode_detailed`] to decode asset records while collecting per-record
//! rejections, [`SchemaCatalog::load`] to parse the schemas alone, [`framing`]
//! for paged logical-record assembly, [`property`] for typed property carriers,
//! and [`appearance`] for neutral material and texture projection.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_container::{ArchiveSnapshot, EntryRecord};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

/// Neutral material and texture projection.
pub mod appearance;

/// Definition catalog decoding (`DefinitionIteratorProperties.bin`).
pub mod catalog;

/// Paged logical-record framing.
pub mod framing;

/// Physical material extraction from `PhysMatSchema` records and aspects.
pub mod physics;

/// Decoded property carriers and their serialized representation.
pub mod property;
use cadmpeg_ir::scalar::FiniteReal;
use property::{DecodedProperty, PropertyContent, PropertyValue, RepeatedValues};

/// Byte-offset constants generated from `docs/layouts/protein.toml`.
mod layout;
use layout::{continuation_page, record_start_page, terminal_page};

/// Instance-stream header length in bytes.
pub const STREAM_HEADER_LEN: usize = layout::instance_stream_header::LEN;
/// Instance-page length in bytes (`0x88`).
pub const PAGE_SIZE: usize = layout::record_start_page::LEN;
/// Record-start marker at page bytes 4..8.
pub const RECORD_MARKER: &[u8] = &record_start_page::MARKER_VALUE;
/// Continuation marker at page bytes 4..8.
pub const CONTINUATION_MARKER: &[u8] = &continuation_page::MARKER_VALUE;
/// Terminal marker at page bytes 0..4.
pub const TERMINAL_MARKER: &[u8] = &terminal_page::MARKER_VALUE;
// resource-cap: MAX_SCHEMA_BYTES = 2
const MAX_SCHEMA_BYTES: u64 = 128 * 1024 * 1024;
// resource-cap: MAX_RECOVERY_VALUES = 2
const MAX_RECOVERY_VALUES: u64 = 1_024;
// resource-cap: MAX_INHERITED_PROPERTIES = 4
const MAX_INHERITED_PROPERTIES: usize = 1 << 18;

pub(crate) fn take_lp_utf8(bytes: &[u8], at: &mut usize) -> Option<String> {
    take_lp_utf8_capped(bytes, at, 1_048_576)
}

fn take_lp_utf8_capped(bytes: &[u8], at: &mut usize, max: usize) -> Option<String> {
    let count = usize::try_from(View::u32_le_at(bytes, *at)?).ok()?;
    let start = at.checked_add(4)?;
    *at = start;
    if count > max {
        return None;
    }
    let raw = cadmpeg_core::bytes::take_at(bytes, at, count)?;
    Some(std::str::from_utf8(raw).ok()?.to_owned())
}

fn schema_too_large(bytes: u64) -> CodecError {
    CodecError::NotImplemented(format!(
        "Protein schema of {bytes} bytes exceeds the {MAX_SCHEMA_BYTES}-byte schema cap"
    ))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ValueCarrier {
    Boolean,
    Integer,
    Float,
    UnitFloat,
    Distance,
    String,
    Color,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ValueLayout {
    Single(ValueCarrier),
    Multiple(ValueCarrier),
    TextureUri,
}

#[derive(Clone, Debug)]
enum Property {
    Reference {
        multiple: bool,
    },
    Value {
        layout: ValueLayout,
        connectable: bool,
    },
}

#[derive(Debug, Default)]
struct Schema {
    base: Option<String>,
    properties: BTreeMap<String, Property>,
    /// The element type and identifier of each property whose type has no
    /// value layout here.
    unsupported: Vec<String>,
}

/// Result of fault-isolating schema loading from one Protein archive.
#[derive(Default)]
pub struct SchemaLoadOutcome {
    /// Catalog containing every admitted schema, or `None` when none loaded.
    pub catalog: Option<SchemaCatalog>,
    /// Non-fatal per-member schema errors paired with their archive entry name.
    pub errors: Vec<(String, CodecError)>,
}

/// Parsed Protein schemas with inherited properties resolved once per schema.
#[derive(Default)]
pub struct SchemaCatalog {
    schemas: HashMap<String, Schema>,
    properties: HashMap<String, BTreeMap<String, Property>>,
    inherited_entries: usize,
}

impl SchemaCatalog {
    /// Parse the schemas in one nested Protein archive through the decode session.
    /// Returns `None` when the archive has no schema entries.
    pub fn load<'a>(
        ctx: &DecodeContext<'a>,
        protein: View<'a>,
    ) -> Result<Option<Self>, CodecError> {
        let archive = ArchiveSnapshot::new(ctx, protein)?;
        Self::load_indexed(ctx, &archive, |name| {
            archive.open(ctx, name).map(View::window)
        })
    }

    /// Parse schemas using the admitted member names and a loader for their
    /// validated views.
    pub fn load_indexed<'a, Payload: AsRef<[u8]>>(
        ctx: &DecodeContext<'a>,
        archive: &ArchiveSnapshot<'a>,
        open: impl FnMut(&str) -> Result<Payload, CodecError>,
    ) -> Result<Option<Self>, CodecError> {
        let outcome = Self::load_indexed_isolated(ctx, archive, open)?;
        if let Some((_, error)) = outcome.errors.into_iter().next() {
            return Err(error);
        }
        Ok(outcome.catalog)
    }

    /// Parse schemas while isolating individual member failures so healthy
    /// schemas remain available. Session-fatal errors are returned in `Err`.
    pub fn load_indexed_isolated<'a, Payload: AsRef<[u8]>>(
        ctx: &DecodeContext<'a>,
        archive: &ArchiveSnapshot<'a>,
        mut open: impl FnMut(&str) -> Result<Payload, CodecError>,
    ) -> Result<SchemaLoadOutcome, CodecError> {
        let mut catalog = Self::default();
        let mut errors = Vec::new();
        for entry in archive
            .entries()
            .iter()
            .filter(|entry| is_schema_entry(&entry.name))
        {
            match ctx.run_part(|| catalog.admit_member(ctx, archive, entry, &mut open))? {
                Ok(()) => {}
                Err(error) => errors.push((entry.name.clone(), error)),
            }
        }
        Ok(SchemaLoadOutcome {
            catalog: (!catalog.is_empty()).then_some(catalog),
            errors,
        })
    }

    /// Whether the catalog contains any admitted schema.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.schemas.is_empty()
    }

    /// Opens one selected schema member and admits its XML declaration.
    pub fn read_member<'a>(
        &mut self,
        ctx: &DecodeContext<'a>,
        archive: &ArchiveSnapshot<'a>,
        entry: &EntryRecord,
    ) -> Result<(), CodecError> {
        self.admit_member(ctx, archive, entry, |name| {
            archive.open(ctx, name).map(View::window)
        })
    }

    fn admit_member<Payload: AsRef<[u8]>>(
        &mut self,
        ctx: &DecodeContext<'_>,
        archive: &ArchiveSnapshot<'_>,
        entry: &EntryRecord,
        mut open: impl FnMut(&str) -> Result<Payload, CodecError>,
    ) -> Result<(), CodecError> {
        archive.validate_member(&entry.name)?;
        if entry.uncompressed_size > MAX_SCHEMA_BYTES {
            return Err(schema_too_large(entry.uncompressed_size));
        }
        let xml = open(&entry.name)?;
        parse_schema_document(ctx, &entry.name, xml.as_ref(), &mut self.schemas)
    }

    /// Names, in the error of a record of schema `name`, the properties of its
    /// inheritance closure that have no value layout here. The closure must
    /// have resolved.
    fn name_unsupported(&self, name: &str, error: CodecError) -> CodecError {
        if matches!(error, CodecError::ResourceLimit(_)) {
            return error;
        }
        let closure = std::iter::successors(self.schemas.get(name), |schema| {
            self.schemas.get(schema.base.as_deref()?)
        });
        let unsupported: Vec<&str> = closure
            .flat_map(|schema| schema.unsupported.iter().map(String::as_str))
            .collect();
        if unsupported.is_empty() {
            return error;
        }
        CodecError::malformed(format_args!(
            "{error}; the schema declares properties of unsupported types: {}",
            unsupported.join(", ")
        ))
    }

    fn properties_for(
        &mut self,
        ctx: &DecodeContext<'_>,
        name: &str,
    ) -> Result<&BTreeMap<String, Property>, CodecError> {
        resolve_inheritance(
            ctx,
            &self.schemas,
            &mut self.properties,
            &mut self.inherited_entries,
            name,
        )?;
        self.properties.get(name).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "Protein instance references absent schema {name}"
            ))
        })
    }
}

fn resolve_inheritance(
    ctx: &DecodeContext<'_>,
    schemas: &HashMap<String, Schema>,
    resolved: &mut HashMap<String, BTreeMap<String, Property>>,
    inherited_entries: &mut usize,
    name: &str,
) -> Result<(), CodecError> {
    let mut path = Vec::new();
    let mut active = BTreeSet::new();
    let mut depth_guards = Vec::new();
    let mut current = name;
    while !resolved.contains_key(current) {
        if active.contains(current) {
            return Err(CodecError::malformed(format_args!(
                "Protein schema inheritance contains a cycle at {current}"
            )));
        }
        let schema = schemas.get(current).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "Protein instance references absent schema {current}"
            ))
        })?;
        depth_guards.push(ctx.enter_nested("Protein schema inheritance")?);
        active.insert(current);
        path.push(current);
        let Some(base) = schema.base.as_deref() else {
            break;
        };
        current = base;
    }
    while let Some(current) = path.pop() {
        let schema = schemas.get(current).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "Protein instance references absent schema {current}"
            ))
        })?;
        let inherited = schema.base.as_deref().and_then(|base| resolved.get(base));
        inherited
            .map_or(0, BTreeMap::len)
            .checked_add(schema.properties.len())
            .and_then(|entries| entries.checked_add(*inherited_entries))
            .filter(|entries| *entries <= MAX_INHERITED_PROPERTIES)
            .ok_or_else(|| inherited_properties_exceeded(current))?;
        let mut properties = inherited.cloned().unwrap_or_default();
        properties.extend(schema.properties.clone());
        *inherited_entries = inherited_entries
            .checked_add(properties.len())
            .ok_or_else(|| inherited_properties_exceeded(current))?;
        resolved.insert(current.to_owned(), properties);
        drop(depth_guards.pop());
    }
    Ok(())
}

fn inherited_properties_exceeded(schema: &str) -> CodecError {
    CodecError::NotImplemented(format!(
        "Protein schema {schema} inherits past the {MAX_INHERITED_PROPERTIES}-entry inherited property cap"
    ))
}

/// One paged Protein instance record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DecodedRecord {
    /// Zero-based logical-record ordinal in the paged instance stream.
    pub ordinal: u64,
    /// Byte offset of the record in the dechunked logical stream.
    pub logical_offset: usize,
    /// Schema identifier selected by the record.
    pub schema: String,
    /// Asset instance GUID.
    pub guid: String,
    /// Base asset identifier.
    pub base: String,
    /// Library holding the preset this asset instantiates: a GUID for a shipped
    /// library, a path for a user library.
    pub asset_lib_id: String,
    /// Properties keyed by schema property identifier.
    pub properties: BTreeMap<String, DecodedProperty>,
}

/// One paged instance record rejected by schema-driven decoding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedRecord {
    /// Zero-based logical-record ordinal in the paged instance stream.
    pub ordinal: u64,
    /// Deterministic structural or schema error.
    pub detail: String,
}

/// Complete schema-driven result for one paged instance stream.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DecodeOutcome {
    /// Successfully decoded records in serialized order.
    pub records: Vec<DecodedRecord>,
    /// Records whose page boundary was valid but whose value block was not.
    pub rejected: Vec<RejectedRecord>,
}

/// Decode every instance record through one caller-owned decode session.
pub fn decode_detailed<'a>(
    ctx: &DecodeContext<'a>,
    protein: View<'a>,
    instance: View<'a>,
) -> Result<DecodeOutcome, CodecError> {
    let mut catalog = SchemaCatalog::load(ctx, protein)?.unwrap_or_default();
    let frames = framing::record_frames(instance.window())?;
    decode_frames(ctx, &mut catalog, &frames)
}

/// Decode framed records against one parsed schema catalog.
pub fn decode_frames(
    ctx: &DecodeContext<'_>,
    catalog: &mut SchemaCatalog,
    frames: &[framing::RecordFrame],
) -> Result<DecodeOutcome, CodecError> {
    let mut outcome = DecodeOutcome::default();
    for (ordinal, frame) in frames.iter().enumerate() {
        let ordinal = cadmpeg_core::decode::u64_from_index(ordinal);
        match decode_record(ctx, frame.bytes(), catalog, ordinal, frame.logical_offset()) {
            Ok(Some(record)) => {
                outcome.records.push(record);
            }
            Ok(None) => {
                outcome.rejected.push(RejectedRecord {
                    ordinal,
                    detail: "Protein instance record header is malformed".to_owned(),
                });
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                outcome.rejected.push(RejectedRecord {
                    ordinal,
                    detail: error.to_string(),
                });
            }
        }
    }
    Ok(outcome)
}

/// Whether a member name selects a Protein schema document.
#[must_use]
pub fn is_schema_entry(name: &str) -> bool {
    (name.starts_with("Schemas/") || name.contains("/Schemas/")) && name.ends_with("Schema.xml")
}

/// Builds a valid identity key from a Protein asset GUID, preserving ASCII
/// casing and percent-encoding any reserved separator or whitespace so odd
/// GUIDs never abort document decoding.
#[must_use]
pub fn guid_identity_key(guid: &str) -> cadmpeg_ir::ids::IdentityKey {
    if guid.is_empty() {
        return cadmpeg_ir::identity_key!("empty");
    }
    cadmpeg_ir::ids::IdentityKey::try_new(guid).unwrap_or_else(|_| {
        cadmpeg_ir::identity_key!("g")
            .with_tail(&cadmpeg_ir::ids::IdentityKeyTail::percent_encode(guid))
    })
}

fn parse_schema_document(
    ctx: &DecodeContext<'_>,
    name: &str,
    bytes: &[u8],
    schemas: &mut HashMap<String, Schema>,
) -> Result<(), CodecError> {
    let xml = std::str::from_utf8(bytes).map_err(|error| {
        CodecError::malformed(format_args!("Protein schema {name} is not UTF-8: {error}"))
    })?;
    let document = ctx
        .parse_xml(xml, "Protein schema XML tree")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "Protein schema {name} is malformed XML: {error}"
            ))
        })?;
    let root = document.root_element();
    let uid = root
        .children()
        .find(|node| node.has_tag_name("UID"))
        .and_then(|node| node.attribute("val"))
        .ok_or_else(|| CodecError::malformed(format_args!("Protein schema {name} has no UID")))?;
    let mut schema = Schema::default();
    for node in root.children().filter(roxmltree::Node::is_element) {
        if node.has_tag_name("Base") {
            if let Some(value) = node.attribute("val") {
                schema.base = Some(value.to_owned());
            }
            continue;
        }
        if node.has_tag_name("PropertyAlias") {
            continue;
        }
        if node.attribute("readonly") == Some("true")
            || node.attribute("definitionIteratorData") == Some("true")
        {
            continue;
        }
        let Some(id) = node.attribute("id") else {
            continue;
        };
        let Some(property) = schema_property(node) else {
            schema
                .unsupported
                .push(format!("{} {id}", node.tag_name().name()));
            continue;
        };
        if schema.properties.contains_key(id) {
            return Err(CodecError::malformed(format_args!(
                "Protein schema {uid} declares property {id} more than once"
            )));
        }
        schema.properties.insert(id.to_owned(), property);
    }
    if schemas.contains_key(uid) {
        return Err(CodecError::malformed(format_args!(
            "Protein archive defines schema {uid} more than once"
        )));
    }
    schemas.insert(uid.to_owned(), schema);
    Ok(())
}

fn schema_property(node: roxmltree::Node<'_, '_>) -> Option<Property> {
    let multiple = node.attribute("allowmultiplevalues") == Some("true");
    let connectable = node.attribute("allowconnectedassets").is_some();
    let carrier = match node.tag_name().name() {
        "Reference" => return Some(Property::Reference { multiple }),
        "TextureURI" => {
            return Some(Property::Value {
                layout: ValueLayout::TextureUri,
                connectable,
            });
        }
        "Boolean" => ValueCarrier::Boolean,
        "Integer" | "Choice" => ValueCarrier::Integer,
        "Float" if node.attribute("unit").is_some() => ValueCarrier::UnitFloat,
        "Float" => ValueCarrier::Float,
        "Distance" => ValueCarrier::Distance,
        "String" | "Uuid" | "URL" => ValueCarrier::String,
        "Color" => ValueCarrier::Color,
        _ => return None,
    };
    Some(Property::Value {
        layout: if multiple {
            ValueLayout::Multiple(carrier)
        } else {
            ValueLayout::Single(carrier)
        },
        connectable,
    })
}

fn decode_record(
    ctx: &DecodeContext<'_>,
    record: &[u8],
    catalog: &mut SchemaCatalog,
    ordinal: u64,
    logical_offset: usize,
) -> Result<Option<DecodedRecord>, CodecError> {
    decode_record_with_selection(
        ctx,
        record,
        catalog,
        ordinal,
        logical_offset,
        instance_property_serializes,
    )
}

fn decode_record_with_selection(
    ctx: &DecodeContext<'_>,
    record: &[u8],
    catalog: &mut SchemaCatalog,
    ordinal: u64,
    logical_offset: usize,
    serializes: impl Fn(&str) -> bool,
) -> Result<Option<DecodedRecord>, CodecError> {
    if !record.starts_with(RECORD_MARKER) {
        return Ok(None);
    }
    let mut at = RECORD_MARKER.len();
    let Some(schema) = take_lp_utf8_capped(record, &mut at, 1_048_576) else {
        return Ok(None);
    };
    let Some(guid) = take_lp_utf8_capped(record, &mut at, 1_048_576) else {
        return Ok(None);
    };
    let Some(base) = take_lp_utf8_capped(record, &mut at, 1_048_576) else {
        return Ok(None);
    };
    // The fourth header string is `AssetLibID`, the first member of
    // `CommonSchema` in serialization order. It is carried in the record header
    // rather than in the value block, so `instance_property_serializes` drops
    // the member there.
    let Some(asset_lib_id) = take_lp_utf8_capped(record, &mut at, 1_048_576) else {
        return Ok(None);
    };
    let properties = catalog.properties_for(ctx, &schema)?;
    let properties = read_properties(record, at, (&schema, &guid), properties, serializes)
        .map_err(|error| catalog.name_unsupported(&schema, error))?;
    Ok(Some(DecodedRecord {
        ordinal,
        logical_offset,
        schema,
        guid,
        base,
        asset_lib_id,
        properties,
    }))
}

/// Reads the value block of a record, which starts at `at` and ends with the
/// record.
fn read_properties(
    record: &[u8],
    mut at: usize,
    (schema, guid): (&str, &str),
    properties: &BTreeMap<String, Property>,
    serializes: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, DecodedProperty>, CodecError> {
    let mut values = BTreeMap::new();
    for (id, property) in properties {
        if !serializes(id) {
            continue;
        }
        let property_at = at;
        let value_offset = if matches!(
            property,
            Property::Value {
                layout: ValueLayout::Single(ValueCarrier::UnitFloat | ValueCarrier::Distance),
                ..
            }
        ) {
            property_at.checked_add(4).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "Protein {schema} instance {guid} property {id} offset overflows usize"
                ))
            })?
        } else {
            property_at
        };
        let value_error = |error: CodecError, at: usize| {
            if matches!(&error, CodecError::ResourceLimit(_)) {
                return error;
            }
            CodecError::malformed(format_args!(
                "Protein {schema} instance {guid} property {id} at {property_at}..{at}/{}: {error}",
                record.len()
            ))
        };
        let connection_error = |error: CodecError, at: usize| {
            if matches!(&error, CodecError::ResourceLimit(_)) {
                return error;
            }
            CodecError::malformed(format_args!(
                "Protein {schema} instance {guid} property {id} connection at {at}/{}: {error}",
                record.len()
            ))
        };
        let content = match property {
            Property::Reference { multiple } => {
                let count = (*multiple)
                    .then(|| read_count(record, &mut at, id))
                    .transpose()
                    .map_err(|error| value_error(error, at))?;
                let targets = read_connections(record, &mut at)
                    .map_err(|error| connection_error(error, at))?;
                match count {
                    Some(count) => match std::num::NonZeroUsize::new(count) {
                        Some(count) => PropertyContent::MultipleReferences { count, targets },
                        None => PropertyContent::Value {
                            value: PropertyValue::Multiple(RepeatedValues::default()),
                            connections: targets,
                        },
                    },
                    None => PropertyContent::Reference(targets),
                }
            }
            Property::Value {
                layout,
                connectable,
            } => {
                let value = read_property(record, &mut at, *layout, id)
                    .map_err(|error| value_error(error, at))?;
                let connections = (*connectable)
                    .then(|| read_connections(record, &mut at))
                    .transpose()
                    .map_err(|error| connection_error(error, at))?
                    .unwrap_or_default();
                PropertyContent::Value { value, connections }
            }
        };
        values.insert(
            id.clone(),
            DecodedProperty {
                value_offset,
                content,
            },
        );
    }
    if at != record.len() {
        return Err(CodecError::malformed(format_args!(
            "Protein {schema} instance {guid} consumed {at} of {} record bytes",
            record.len()
        )));
    }
    Ok(values)
}

fn instance_property_serializes(id: &str) -> bool {
    !matches!(id, "AssetLibID" | "texture_MapChannel_ID_Advanced")
}

fn read_property(
    bytes: &[u8],
    at: &mut usize,
    layout: ValueLayout,
    id: &str,
) -> Result<PropertyValue, CodecError> {
    match layout {
        ValueLayout::Single(carrier) => read_value(bytes, at, carrier, id),
        // TextureURI owns its kind byte and optional count; the schema's
        // multiple-value declaration does not add another count prefix.
        ValueLayout::TextureUri => read_texture_uri(bytes, at, id),
        ValueLayout::Multiple(carrier) => {
            let count = read_count(bytes, at, id)?;
            let mut values = Vec::new();
            for _ in 0..count {
                values.push(read_value(bytes, at, carrier, id)?);
            }
            Ok(PropertyValue::Multiple(
                values.try_into().map_err(CodecError::malformed)?,
            ))
        }
    }
}

fn read_texture_uri(bytes: &[u8], at: &mut usize, id: &str) -> Result<PropertyValue, CodecError> {
    let malformed = || CodecError::malformed(format_args!("Protein property {id} is truncated"));
    let [kind] = take::<1>(bytes, at).ok_or_else(malformed)?;
    if kind == 1 {
        return Ok(PropertyValue::TextureUri(vec![take_lp_utf8_capped(
            bytes, at, 1_048_576,
        )
        .ok_or_else(malformed)?]));
    }
    if kind != 0 {
        return Err(CodecError::malformed(format_args!(
            "Protein TextureURI property {id} has invalid kind {kind}"
        )));
    }
    let count = read_count(bytes, at, id)?;
    let mut paths = Vec::new();
    for _ in 0..count {
        paths.push(take_lp_utf8_capped(bytes, at, 1_048_576).ok_or_else(malformed)?);
    }
    Ok(PropertyValue::TextureUri(paths))
}

fn read_count(bytes: &[u8], at: &mut usize, id: &str) -> Result<usize, CodecError> {
    let count = usize::try_from(read_u32_le(bytes, at).ok_or_else(|| {
        CodecError::malformed(format_args!("Protein property {id} is truncated"))
    })?)
    .map_err(|_| CodecError::Malformed("Protein value count exceeds usize".into()))?;
    if cadmpeg_core::decode::u64_from_index(count) > MAX_RECOVERY_VALUES {
        return Err(CodecError::malformed(format_args!(
            "Protein property {id} declares {count} values; at most {MAX_RECOVERY_VALUES} are decoded"
        )));
    }
    Ok(count)
}

fn read_u32_le(bytes: &[u8], at: &mut usize) -> Option<u32> {
    let value = View::u32_le_at(bytes, *at)?;
    *at = (*at).checked_add(4)?;
    Some(value)
}

fn read_f64_le(bytes: &[u8], at: &mut usize) -> Option<f64> {
    let value = View::f64_le_at(bytes, *at)?;
    *at = (*at).checked_add(8)?;
    Some(value)
}

fn read_value(
    bytes: &[u8],
    at: &mut usize,
    carrier: ValueCarrier,
    id: &str,
) -> Result<PropertyValue, CodecError> {
    let malformed = || CodecError::malformed(format_args!("Protein property {id} is truncated"));
    Ok(match carrier {
        ValueCarrier::Boolean => {
            let [flag] = take::<1>(bytes, at).ok_or_else(malformed)?;
            PropertyValue::Boolean(flag != 0)
        }
        ValueCarrier::Integer => {
            PropertyValue::Integer(read_u32_le(bytes, at).ok_or_else(malformed)?)
        }
        ValueCarrier::Float => PropertyValue::Float(finite_value(
            read_f64_le(bytes, at).ok_or_else(malformed)?,
            id,
        )?),
        ValueCarrier::UnitFloat => PropertyValue::UnitFloat {
            unit: read_u32_le(bytes, at).ok_or_else(malformed)?,
            value: finite_value(read_f64_le(bytes, at).ok_or_else(malformed)?, id)?,
        },
        ValueCarrier::Distance => PropertyValue::Distance {
            unit: read_u32_le(bytes, at).ok_or_else(malformed)?,
            value: finite_value(read_f64_le(bytes, at).ok_or_else(malformed)?, id)?,
        },
        ValueCarrier::String => {
            PropertyValue::String(take_lp_utf8_capped(bytes, at, 1_048_576).ok_or_else(malformed)?)
        }
        ValueCarrier::Color => {
            let mut rgba = [FiniteReal::ZERO; 4];
            for value in &mut rgba {
                *value = finite_value(read_f64_le(bytes, at).ok_or_else(malformed)?, id)?;
            }
            PropertyValue::Color(rgba)
        }
    })
}

fn finite_value(value: f64, id: &str) -> Result<FiniteReal, CodecError> {
    FiniteReal::new(value)
        .ok_or_else(|| CodecError::malformed(format_args!("Protein property {id} is not finite")))
}

fn read_connections(bytes: &[u8], at: &mut usize) -> Result<Vec<String>, CodecError> {
    let Some([present]) = take::<1>(bytes, at) else {
        return Err(CodecError::Malformed(
            "Protein property connection flag is truncated".into(),
        ));
    };
    if present == 0 {
        return Ok(Vec::new());
    }
    if present != 1 {
        return Err(CodecError::malformed(format_args!(
            "Protein property has invalid connection flag {present}"
        )));
    }
    let [kind] = take::<1>(bytes, at).ok_or_else(|| {
        CodecError::Malformed("Protein property connection kind is truncated".into())
    })?;
    if kind != 1 {
        return Err(CodecError::malformed(format_args!(
            "Protein property has invalid connection kind {kind}"
        )));
    }
    let count = read_count(bytes, at, "connection")?;
    let mut connections = Vec::new();
    for _ in 0..count {
        connections.push(take_lp_utf8_capped(bytes, at, 1_048_576).ok_or_else(|| {
            CodecError::Malformed("Protein property connection GUID is truncated".into())
        })?);
    }
    Ok(connections)
}

fn take<const N: usize>(bytes: &[u8], at: &mut usize) -> Option<[u8; N]> {
    cadmpeg_core::bytes::take_at(bytes, at, N)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use cadmpeg_test_support::bytes::push_lp;

    use std::io::{Cursor, Read, Write};

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;

    use super::{
        framing, FiniteReal, RepeatedValues, ValueCarrier, CONTINUATION_MARKER, PAGE_SIZE,
        RECORD_MARKER, STREAM_HEADER_LEN, TERMINAL_MARKER,
    };
    use crate::property::{PropertyContent, PropertyValue};

    fn decode_fixture(protein: &[u8], instance: &[u8]) -> Result<super::DecodeOutcome, CodecError> {
        let mut bytes = protein.to_vec();
        bytes.extend_from_slice(instance);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())?;
        let protein_view = root.child(0, protein.len()).expect("fixture Protein range");
        let instance_view = root
            .child(protein.len(), bytes.len())
            .expect("fixture instance range");
        super::decode_detailed(&ctx, protein_view, instance_view)
    }

    fn with_service_context<T>(
        bytes: &[u8],
        use_context: impl FnOnce(&DecodeContext<'_>) -> T,
    ) -> T {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())
            .expect("build the decode context");
        use_context(&ctx)
    }

    #[test]
    fn schema_expansion_refuses_before_xml_materialization() {
        let xml = br#"<Schema><UID val="Simple"/><String id="comment"/></Schema>"#;
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file(
                "Schemas/SimpleSchema.xml",
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .expect("schema entry starts");
        writer.write_all(xml).expect("schema XML writes");
        let protein = writer.finish().expect("archive finishes").into_inner();
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_decompressed_bytes_per_expand =
            cadmpeg_core::decode::u64_from_index(xml.len()) - 1;
        let (ctx, root) = DecodeContext::from_root_bytes(&protein, &arena, &policy)
            .expect("ZIP fits input limit");
        assert!(matches!(
            super::SchemaCatalog::load(&ctx, root),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::DecompressedBytes
        ));
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&protein, &arena, &DecodePolicy::service())
                .expect("ZIP fits service input limit");
        assert!(super::SchemaCatalog::load(&ctx, root)
            .expect("load the schema catalog")
            .is_some());
    }

    #[test]
    fn schema_past_the_zstd_window_allowance_is_unsupported_without_a_refusal() {
        use cadmpeg_test_support::zip_fixture::{self, RawEntry};
        let xml = br#"<Schema><UID val="Simple"/><String id="comment"/></Schema>"#;
        let protein = zip_fixture::archive(&[RawEntry::compressed(
            "Schemas/SimpleSchema.xml",
            zip_fixture::ZSTD,
            &zip_fixture::zstd_streamed_frame(27, xml),
            xml,
        )]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&protein, &arena, &DecodePolicy::service())
                .expect("ZIP fits service input limit");
        let error = super::SchemaCatalog::load(&ctx, root)
            .err()
            .expect("the schema cannot be read");
        assert!(
            matches!(&error, CodecError::NotImplemented(message) if message.ends_with("per-expansion allowance")),
            "{error:?}"
        );
        assert_eq!(ctx.resource_refusal(), None);
        assert!(ctx.finish_session().is_ok());
    }

    #[test]
    fn decode_refuses_inheritance_past_the_depth_limit() {
        fn archive_with_depth(depth: usize) -> Vec<u8> {
            let entries = (0..depth)
                .map(|index| {
                    let name = format!("Schemas/Schema{index}/Schema.xml");
                    let base = index
                        .checked_sub(1)
                        .map_or_else(String::new, |base| format!("<Base val=\"Schema{base}\"/>"));
                    let xml = format!("<Schema><UID val=\"Schema{index}\"/>{base}</Schema>");
                    (name, xml)
                })
                .collect::<Vec<_>>();
            let borrowed = entries
                .iter()
                .map(|(name, xml)| (name.as_str(), xml.as_str()))
                .collect::<Vec<_>>();
            schema_archive(&borrowed)
        }

        fn stream_for_schema(name: &str) -> Vec<u8> {
            let mut record = Vec::new();
            for value in [name, "guid", "base", ""] {
                push_lp(&mut record, value);
            }
            paged_stream(&[&record])
        }

        let normal = decode_fixture(&archive_with_depth(1), &stream_for_schema("Schema0"))
            .expect("one schema fits the service policy");
        assert_eq!(normal.records.len(), 1, "{:?}", normal.rejected);
        assert!(matches!(
            decode_fixture(&archive_with_depth(257), &stream_for_schema("Schema256")),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::RecursionDepth
        ));
    }

    #[test]
    fn unused_schema_with_absent_base_does_not_reject_selected_record() {
        let mut record = Vec::new();
        for value in ["Good", "guid", "base", ""] {
            push_lp(&mut record, value);
        }
        let stream = paged_stream(&[&record]);
        let frames = framing::record_frames(&stream).expect("fixture framing is valid");
        let mut catalog = super::SchemaCatalog {
            schemas: std::collections::HashMap::from([
                ("Good".into(), super::Schema::default()),
                (
                    "Unused".into(),
                    super::Schema {
                        base: Some("Absent".into()),
                        ..super::Schema::default()
                    },
                ),
            ]),
            ..super::SchemaCatalog::default()
        };
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&stream, &arena, &DecodePolicy::service())
            .expect("stream fits service input limit");
        let outcome = super::decode_frames(&ctx, &mut catalog, &frames)
            .expect("unused schema is not resolved");
        assert_eq!(outcome.records.len(), 1);
        assert!(outcome.rejected.is_empty());
    }

    #[test]
    fn a_rejected_record_names_the_unsupported_properties_of_its_schema() {
        let protein = schema_archive(&[
            (
                "Schemas/BaseSchema.xml",
                r#"<Schema><UID val="Base"/><Matrix id="a_frame"/></Schema>"#,
            ),
            (
                "Schemas/ChildSchema.xml",
                r#"<Schema><UID val="Child"/><Base val="Base"/><String id="b_name"/></Schema>"#,
            ),
        ]);
        let record = |values: &[&str]| {
            let mut record = Vec::new();
            for value in ["Child", "guid", "base", ""].iter().chain(values) {
                push_lp(&mut record, value);
            }
            record
        };
        let stream = paged_stream(&[&record(&["name"]), &record(&["frame", "name"])]);
        let outcome = decode_fixture(&protein, &stream).expect("the fixture decodes");
        assert_eq!(outcome.records.len(), 1);
        assert_eq!(outcome.rejected.len(), 1);
        assert!(outcome.rejected[0].detail.contains("Matrix a_frame"));
    }

    #[test]
    fn schema_archive_size_ceiling_is_unsupported() {
        let mut bytes = schema_archive(&[(
            "Schemas/SimpleSchema.xml",
            "<Schema><UID val=\"Simple\"/></Schema>",
        )]);
        let size = u32::try_from(super::MAX_SCHEMA_BYTES + 1)
            .expect("local ceiling fits ZIP32")
            .to_le_bytes();
        let central = bytes
            .windows(4)
            .position(|bytes| bytes == b"PK\x01\x02")
            .expect("central header");
        bytes[central + 24..central + 28].copy_from_slice(&size);
        bytes[22..26].copy_from_slice(&size);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).expect("root");
        let error = super::SchemaCatalog::load(&ctx, root)
            .err()
            .expect("local size ceiling");
        assert!(matches!(error, CodecError::NotImplemented(_)), "{error:?}");
    }

    #[test]
    fn a_record_past_the_value_cap_is_rejected_and_decoding_continues() {
        let mut catalog = super::SchemaCatalog {
            schemas: std::collections::HashMap::new(),
            properties: std::collections::HashMap::from([(
                "Simple".into(),
                std::collections::BTreeMap::from([(
                    "values".into(),
                    super::Property::Value {
                        layout: super::ValueLayout::Multiple(ValueCarrier::Integer),
                        connectable: false,
                    },
                )]),
            )]),
            inherited_entries: 0,
        };
        let mut over = Vec::new();
        let mut within = Vec::new();
        for value in ["Simple", "guid", "base", ""] {
            push_lp(&mut over, value);
            push_lp(&mut within, value);
        }
        over.extend_from_slice(&1_025_u32.to_le_bytes());
        over.extend(std::iter::repeat_n(0_u8, 1_025 * 4));
        within.extend_from_slice(&1_u32.to_le_bytes());
        within.extend_from_slice(&7_u32.to_le_bytes());
        let stream = paged_stream(&[&over, &within]);
        let frames = framing::record_frames(&stream).expect("fixture framing is valid");
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&stream, &arena, &DecodePolicy::service())
            .expect("build the decode context");
        let outcome = super::decode_frames(&ctx, &mut catalog, &frames)
            .expect("a capped record is rejected, not refused");
        assert_eq!(outcome.records.len(), 1);
        assert_eq!(outcome.rejected.len(), 1);
        assert_eq!(outcome.rejected[0].ordinal, 0);
        assert!(outcome.rejected[0].detail.contains("at most 1024"));
    }

    #[test]
    fn inherited_property_cap_rejects_one_record_and_decoding_continues() {
        let wide = (0..=super::MAX_INHERITED_PROPERTIES / 2)
            .map(|index| {
                (
                    format!("p{index}"),
                    super::Property::Reference { multiple: false },
                )
            })
            .collect();
        let mut catalog = super::SchemaCatalog {
            schemas: std::collections::HashMap::from([
                (
                    "Wide".into(),
                    super::Schema {
                        properties: wide,
                        ..super::Schema::default()
                    },
                ),
                (
                    "Child".into(),
                    super::Schema {
                        base: Some("Wide".into()),
                        ..super::Schema::default()
                    },
                ),
                ("Small".into(), super::Schema::default()),
            ]),
            ..super::SchemaCatalog::default()
        };
        let mut child = Vec::new();
        let mut small = Vec::new();
        for value in ["Child", "guid", "base", ""] {
            push_lp(&mut child, value);
        }
        for value in ["Small", "guid", "base", ""] {
            push_lp(&mut small, value);
        }
        let stream = paged_stream(&[&child, &small, &child]);
        let frames = framing::record_frames(&stream).expect("fixture framing is valid");
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&stream, &arena, &DecodePolicy::service())
            .expect("build the decode context");
        let outcome = super::decode_frames(&ctx, &mut catalog, &frames)
            .expect("a capped closure rejects its records, not the decode");
        assert_eq!(outcome.records.len(), 1);
        assert_eq!(outcome.records[0].schema, "Small");
        assert_eq!(
            outcome
                .rejected
                .iter()
                .map(|rejected| rejected.ordinal)
                .collect::<Vec<_>>(),
            [0, 2]
        );
        assert!(outcome.rejected.iter().all(|rejected| rejected
            .detail
            .contains("262144-entry inherited property cap")));
        assert!(catalog.properties.contains_key("Wide"));
        assert!(!catalog.properties.contains_key("Child"));
        assert_eq!(
            catalog.inherited_entries,
            super::MAX_INHERITED_PROPERTIES / 2 + 1
        );
    }

    #[test]
    fn multiple_references_keep_one_connection_block_including_zero_values() {
        let protein = schema_archive(&[(
            "Schemas/ReferencesSchema.xml",
            r#"<Schema><UID val="References"/><Reference id="targets" allowmultiplevalues="true"/></Schema>"#,
        )]);
        for count in [0_u32, 2] {
            let mut record = Vec::new();
            for value in ["References", "asset-guid", "Reference", ""] {
                push_lp(&mut record, value);
            }
            record.extend_from_slice(&count.to_le_bytes());
            push_connections(&mut record, &["target"]);
            let outcome = decode_fixture(&protein, &paged_stream(&[&record])).unwrap();
            assert!(outcome.rejected.is_empty(), "{:?}", outcome.rejected);
            let records = outcome.records;
            assert_eq!(records.len(), 1);
            assert_eq!(
                records[0].properties["targets"].value().is_none(),
                count != 0
            );
            assert_eq!(
                records[0].properties["targets"].content,
                match std::num::NonZeroUsize::new(cadmpeg_core::decode::index_from_u32(count)) {
                    Some(count) => PropertyContent::MultipleReferences {
                        count,
                        targets: vec!["target".into()],
                    },
                    None => PropertyContent::Value {
                        value: PropertyValue::Multiple(RepeatedValues::default()),
                        connections: vec!["target".into()],
                    },
                }
            );
        }
    }

    #[test]
    fn schema_driven_record_uses_inheritance_and_serialized_property_ids() {
        let protein = schema_archive(&[
            (
                "Schemas/CommonSchema.xml",
                r#"<Schema>
                    <UID val="CommonSchema"/>
                    <String id="AssetLibID" val=""/>
                    <Uuid id="ExchangeGUID" val=""/>
                    <Color id="a_color" allowconnectedassets="single"/>
                    <Boolean id="ignored_readonly" readonly="true"/>
                    <Integer id="revision" public="false" val="1"/>
                </Schema>"#,
            ),
            (
                "Asset/Schemas/TextureSchema.xml",
                r#"<Schema>
                    <UID val="TextureSchema"/>
                    <Base val="CommonSchema"/>
                    <PropertyAlias id="renamed_color" property="a_color"/>
                    <Distance id="b_distance"/>
                    <TextureURI id="c_uri" allowmultiplevalues="true"/>
                    <Float id="d_unit_float" unit="unitless"/>
                    <Reference id="e_reference"/>
                    <Float id="f_profile" allowmultiplevalues="true"/>
                    <String id="swatch" public="false" val=""/>
                    <Integer id="ignored_definition" definitionIteratorData="true"/>
                    <String id="metadata_still_serializes" metadata="true"/>
                </Schema>"#,
            ),
        ]);
        let mut values = Vec::new();
        push_lp(&mut values, "");
        for value in [0.1_f64, 0.2, 0.3, 1.0] {
            values.extend_from_slice(&value.to_le_bytes());
        }
        push_connections(&mut values, &["first-guid", "second-guid"]);
        values.extend_from_slice(&0x2016_u32.to_le_bytes());
        values.extend_from_slice(&2.5_f64.to_le_bytes());
        values.push(0);
        values.extend_from_slice(&2u32.to_le_bytes());
        push_lp(&mut values, "cloud/resource/one");
        push_lp(&mut values, "cloud/resource/two");
        values.extend_from_slice(&0x200e_u32.to_le_bytes());
        values.extend_from_slice(&4.5_f64.to_le_bytes());
        push_connections(&mut values, &["reference-guid"]);
        values.extend_from_slice(&2u32.to_le_bytes());
        values.extend_from_slice(&0.25_f64.to_le_bytes());
        values.extend_from_slice(&0.75_f64.to_le_bytes());
        push_lp(&mut values, "Comments");
        values.extend_from_slice(&1u32.to_le_bytes());
        push_lp(&mut values, "Swatch-Torus");

        let mut record = Vec::new();
        for value in ["TextureSchema", "asset-guid", "Texture", ""] {
            push_lp(&mut record, value);
        }
        record.extend_from_slice(&values);

        let outcome =
            decode_fixture(&protein, &paged_stream(&[&record])).expect("schema record decodes");
        assert!(outcome.rejected.is_empty());
        let records = outcome.records;
        assert_eq!(records.len(), 1);
        let properties = &records[0].properties;
        assert_eq!(
            properties["a_color"].value().unwrap().clone(),
            PropertyValue::Color(
                [0.1, 0.2, 0.3, 1.0].map(|value| FiniteReal::new(value).expect("finite"))
            )
        );
        assert_eq!(
            properties["a_color"].connections(),
            ["first-guid", "second-guid"]
        );
        assert!(properties["a_color"].value_offset > RECORD_MARKER.len());
        assert_eq!(
            properties["b_distance"].value().unwrap().clone(),
            PropertyValue::Distance {
                unit: 0x2016,
                value: FiniteReal::new(2.5).expect("finite"),
            }
        );
        assert_eq!(
            properties["c_uri"].value().unwrap().clone(),
            PropertyValue::TextureUri(vec![
                "cloud/resource/one".into(),
                "cloud/resource/two".into(),
            ])
        );
        assert_eq!(
            properties["d_unit_float"].value().unwrap().clone(),
            PropertyValue::UnitFloat {
                unit: 0x200e,
                value: FiniteReal::new(4.5).expect("finite")
            }
        );
        assert_eq!(
            properties["e_reference"].connections(),
            vec!["reference-guid"]
        );
        assert_eq!(
            properties["f_profile"].value().unwrap().clone(),
            PropertyValue::Multiple(
                vec![
                    PropertyValue::Float(FiniteReal::new(0.25).expect("finite")),
                    PropertyValue::Float(FiniteReal::new(0.75).expect("finite"))
                ]
                .try_into()
                .expect("same carrier")
            )
        );
        assert_eq!(
            properties["metadata_still_serializes"]
                .value()
                .unwrap()
                .clone(),
            PropertyValue::String("Comments".into())
        );
        // `public="false"` does not suppress serialization.
        assert_eq!(
            properties["revision"].value().unwrap().clone(),
            PropertyValue::Integer(1)
        );
        assert_eq!(
            properties["swatch"].value().unwrap().clone(),
            PropertyValue::String("Swatch-Torus".into())
        );
        assert_eq!(
            properties["ExchangeGUID"].value().unwrap().clone(),
            PropertyValue::String(String::new())
        );
        assert!(!properties.contains_key("AssetLibID"));
        assert!(!properties.contains_key("renamed_color"));
        assert!(!properties.contains_key("ignored_readonly"));
        assert!(!properties.contains_key("ignored_definition"));
    }

    #[test]
    fn detailed_decode_accounts_for_a_rejected_record_and_continues() {
        let protein = schema_archive(&[(
            "Schemas/SimpleSchema.xml",
            r#"<Schema><UID val="SimpleSchema"/><String id="comment"/></Schema>"#,
        )]);
        let record = |guid: &str| {
            let mut bytes = Vec::new();
            for value in ["SimpleSchema", guid, "Simple", ""] {
                push_lp(&mut bytes, value);
            }
            push_lp(&mut bytes, "x".repeat(160));
            bytes
        };
        let first = record("first-guid");
        let malformed = vec![0xff; 160];
        let third = record("third-guid");
        let instance = paged_stream(&[&first, &malformed, &third]);

        let outcome = decode_fixture(&protein, &instance).expect("framed records decode");
        assert_eq!(
            outcome
                .records
                .iter()
                .map(|record| (record.ordinal, record.guid.as_str()))
                .collect::<Vec<_>>(),
            [(0, "first-guid"), (2, "third-guid")]
        );
        assert_eq!(outcome.rejected.len(), 1);
        assert_eq!(outcome.rejected[0].ordinal, 1);
        assert!(!outcome.rejected[0].detail.is_empty());
    }

    #[test]
    fn compatibility_texture_decode_selects_advanced_id_omission() {
        let protein = schema_archive(&[(
            "Schemas/BitmapSchema.xml",
            r#"<Schema>
                <UID val="BitmapSchema"/>
                <String id="AssetLibID" val=""/>
                <Integer id="texture_MapChannel" val="1"/>
                <Integer id="texture_MapChannel_ID_Advanced" val="1"/>
                <Integer id="texture_MapChannel_UVWSource_Advanced" val="0"/>
                <String id="swatch" public="false" val=""/>
            </Schema>"#,
        )]);
        let mut record = Vec::new();
        let padded_name = "Bitmap".repeat(32);
        for value in ["BitmapSchema", "asset-guid", &padded_name, ""] {
            push_lp(&mut record, value);
        }
        push_lp(&mut record, "");
        record.extend_from_slice(&1u32.to_le_bytes());
        record.extend_from_slice(&0u32.to_le_bytes());
        let outcome =
            decode_fixture(&protein, &paged_stream(&[&record])).expect("texture record decodes");
        assert!(outcome.rejected.is_empty());
        let records = outcome.records;
        assert_eq!(records.len(), 1);
        let properties = &records[0].properties;
        assert!(!properties.contains_key("texture_MapChannel_ID_Advanced"));
        assert_eq!(
            properties["texture_MapChannel"].value().unwrap().clone(),
            PropertyValue::Integer(1)
        );
        assert_eq!(
            properties["texture_MapChannel_UVWSource_Advanced"]
                .value()
                .unwrap()
                .clone(),
            PropertyValue::Integer(0)
        );
        assert_eq!(
            properties["swatch"].value().unwrap().clone(),
            PropertyValue::String(String::new())
        );
    }

    #[test]
    fn a_record_spanning_several_pages_ends_at_its_terminal_page() {
        let long = "x".repeat(400);
        let mut first = Vec::new();
        for value in ["S", "guid-one", &long, ""] {
            push_lp(&mut first, value);
        }
        let short = "y".repeat(140);
        let mut second = Vec::new();
        for value in ["S", "guid-two", &short, ""] {
            push_lp(&mut second, value);
        }
        let stream = paged_stream(&[&first, &second]);
        let frames = framing::record_frames(&stream).expect("stream is paged");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].logical_offset(), 0);
        assert_eq!(frames[0].bytes(), [RECORD_MARKER, &first].concat());
        assert_eq!(frames[1].logical_offset(), frames[0].bytes().len());
        assert_eq!(frames[1].bytes(), [RECORD_MARKER, &second].concat());
        assert!(stream.len() > 16 + 3 * PAGE_SIZE, "record one spans pages");

        assert!(framing::record_frames(&[]).is_err());
        let mut truncated = stream.clone();
        truncated.truncate(16 + PAGE_SIZE + 1);
        assert!(framing::record_frames(&truncated).is_err());
    }

    #[test]
    fn standalone_terminal_page_carries_one_short_record() {
        let mut record = Vec::new();
        for value in ["S", "guid", "base", "library"] {
            push_lp(&mut record, value);
        }
        let mut stream = u32::try_from(PAGE_SIZE)
            .expect("test page size fits u32")
            .to_le_bytes()
            .to_vec();
        stream.resize(STREAM_HEADER_LEN, 0);
        stream.extend_from_slice(TERMINAL_MARKER);
        stream.extend_from_slice(
            &u16::try_from(record.len())
                .expect("test record fits u16")
                .to_le_bytes(),
        );
        stream.extend_from_slice(&[1, 0]);
        stream.extend_from_slice(&record);
        stream.resize(STREAM_HEADER_LEN + PAGE_SIZE, 0);

        let frames = framing::record_frames(&stream).expect("standalone terminal page");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].logical_offset(), 0);
        assert_eq!(frames[0].bytes(), [RECORD_MARKER, &record].concat());
    }

    #[test]
    fn a_nonzero_high_page_size_word_still_frames_the_stream() {
        let mut record = Vec::new();
        for value in ["S", "guid", "base", "library"] {
            push_lp(&mut record, value);
        }
        let mut stream = paged_stream(&[&record]);
        stream[2..4].copy_from_slice(&0x4559_u16.to_le_bytes());
        let frames =
            framing::record_frames(&stream).expect("the high header word does not gate framing");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].bytes(), [RECORD_MARKER, &record].concat());

        stream[0..2].copy_from_slice(&0x0087_u16.to_le_bytes());
        assert!(framing::record_frames(&stream).is_err());
    }

    fn paged_stream(records: &[&[u8]]) -> Vec<u8> {
        const BODY: usize = PAGE_SIZE - 8;
        let mut out = u32::try_from(PAGE_SIZE)
            .expect("test page size fits u32")
            .to_le_bytes()
            .to_vec();
        out.resize(STREAM_HEADER_LEN, 0);
        let mut page = |header: [u8; 8], body: &[u8]| {
            out.extend_from_slice(&header);
            out.extend_from_slice(body);
            out.resize(out.len() + BODY - body.len(), 0);
        };
        let opening = |marker: &[u8]| {
            let mut header = [0_u8; 8];
            header[4..8].copy_from_slice(marker);
            header
        };
        for record in records {
            if record.len() < BODY {
                let mut header = [0_u8; 8];
                header[..4].copy_from_slice(TERMINAL_MARKER);
                header[4..6].copy_from_slice(
                    &u16::try_from(record.len())
                        .expect("test record fits u16")
                        .to_le_bytes(),
                );
                page(header, record);
                continue;
            }
            let (head, rest) = record.split_at(BODY);
            page(opening(RECORD_MARKER), head);
            let mut chunks = rest.chunks(BODY).peekable();
            while let Some(chunk) = chunks.next() {
                if chunks.peek().is_some() {
                    page(opening(CONTINUATION_MARKER), chunk);
                } else {
                    let mut header = [0_u8; 8];
                    header[0..4].copy_from_slice(TERMINAL_MARKER);
                    header[4..6].copy_from_slice(
                        &u16::try_from(chunk.len())
                            .expect("test chunk fits u16")
                            .to_le_bytes(),
                    );
                    page(header, chunk);
                }
            }
        }
        out
    }

    fn schema_archive(entries: &[(&str, &str)]) -> Vec<u8> {
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .system(zip::System::Unix);
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in entries {
            archive.start_file(name, options).expect("start schema");
            archive.write_all(xml.as_bytes()).expect("write schema");
        }
        archive.finish().expect("finish schemas").into_inner()
    }

    /// Rewrites the compression method of the named stored entry, in its local
    /// header and its central-directory record, to one no `zip` build decodes.
    fn mark_entry_method_unsupported(archive: &mut [u8], name: &str) {
        const UNSUPPORTED_METHOD: [u8; 2] = 0xfffe_u16.to_le_bytes();
        let mut patched = 0;
        for (signature, method_at, name_len_at, name_at) in
            [(b"PK\x03\x04", 8, 26, 30), (b"PK\x01\x02", 10, 28, 46)]
        {
            let mut offset = 0;
            while offset + name_at <= archive.len() {
                if &archive[offset..offset + 4] == signature {
                    let name_len = usize::from(u16::from_le_bytes([
                        archive[offset + name_len_at],
                        archive[offset + name_len_at + 1],
                    ]));
                    let name_range = offset + name_at..offset + name_at + name_len;
                    if archive.get(name_range) == Some(name.as_bytes()) {
                        archive[offset + method_at..offset + method_at + 2]
                            .copy_from_slice(&UNSUPPORTED_METHOD);
                        patched += 1;
                    }
                }
                offset += 1;
            }
        }
        assert_eq!(patched, 2, "one local header and one central record");
    }

    #[test]
    fn an_undecodable_non_schema_member_does_not_hide_the_schemas() {
        const SCHEMA: &str = r#"<Schema><UID val="Simple"/><String id="comment"/></Schema>"#;
        let mut protein = schema_archive(&[
            ("payload.bin", "opaque"),
            ("Schemas/SimpleSchema.xml", SCHEMA),
        ]);
        mark_entry_method_unsupported(&mut protein, "payload.bin");

        // The control: the name resolves, and reading the patched member refuses.
        // Since zip 9.2, `by_name` succeeds for an unsupported method and the
        // decompressor is what returns the error.
        let mut archive = zip::ZipArchive::new(Cursor::new(protein.as_slice())).expect("archive");
        let mut member = archive
            .by_name("payload.bin")
            .expect("the name is readable without decoding the member");
        let mut body = Vec::new();
        assert!(member.read_to_end(&mut body).is_err());
        drop(member);
        drop(archive);

        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&protein, &arena, &DecodePolicy::service())
                .expect("ZIP fits service input limit");
        let catalog = super::SchemaCatalog::load(&ctx, root)
            .expect("the schema entry is readable")
            .expect("the archive has a schema");
        assert!(catalog.schemas.contains_key("Simple"));
    }

    fn push_connections(bytes: &mut Vec<u8>, values: &[&str]) {
        bytes.extend_from_slice(&[1, 1]);
        bytes.extend_from_slice(
            &u32::try_from(values.len())
                .expect("test count fits u32")
                .to_le_bytes(),
        );
        for value in values {
            push_lp(bytes, value);
        }
    }

    #[test]
    fn duplicate_local_protein_properties_are_rejected() {
        let xml = br#"<Schema><UID val="Simple"/><Float id="value"/><String id="value"/></Schema>"#;
        with_service_context(xml, |ctx| {
            let error = super::parse_schema_document(
                ctx,
                "schema",
                xml,
                &mut std::collections::HashMap::new(),
            )
            .expect_err("local ids must be unique");
            assert!(
                matches!(error, CodecError::Malformed(message) if message == "Protein schema Simple declares property value more than once")
            );
        });
    }

    #[test]
    fn detailed_decode_rejects_invalid_page_framing() {
        let protein = schema_archive(&[(
            "Schemas/SimpleSchema.xml",
            r#"<Schema><UID val="SimpleSchema"/><String id="comment"/></Schema>"#,
        )]);
        let error = decode_fixture(&protein, &[0; 16])
            .expect_err("a header without any complete page is malformed");
        assert!(matches!(error, CodecError::Malformed(message)
            if message == "Protein page stream is shorter than its header and one page"));
    }

    #[test]
    fn load_indexed_isolated_keeps_healthy_schemas_after_a_corrupt_entry() {
        let protein = schema_archive(&[
            ("Schemas/BadSchema.xml", r#"<Schema><UID val="Bad"#),
            (
                "Schemas/GoodSchema.xml",
                r#"<Schema><UID val="GoodSchema"/><String id="comment"/></Schema>"#,
            ),
        ]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&protein, &arena, &DecodePolicy::service())
                .expect("ZIP fits service input limit");
        let archive = cadmpeg_container::ArchiveSnapshot::new(&ctx, root).expect("archive");
        let outcome = super::SchemaCatalog::load_indexed_isolated(&ctx, &archive, |name| {
            archive
                .open(&ctx, name)
                .map(cadmpeg_core::decode::View::window)
        })
        .expect("isolated load");
        assert_eq!(outcome.errors.len(), 1);
        assert_eq!(outcome.errors[0].0, "Schemas/BadSchema.xml");
        let catalog = outcome.catalog.expect("healthy schema kept");
        assert!(catalog.schemas.contains_key("GoodSchema"));
    }
}
