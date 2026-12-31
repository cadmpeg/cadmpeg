// SPDX-License-Identifier: Apache-2.0
//! Closed CADIR fragments and stable finding signatures.

use crate::attributes::AttributeJson;
use crate::design::names::CodecId;
use crate::hash::finite_json::{
    admission::CanonicalAdmission, write_json, CanonicalJsonError, JsonFloats,
};
use crate::scalar::FiniteReal;
use crate::{report::check::Finding, CadIr};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub mod signature;
pub use signature::{NumberBand, Signature, Stage};
mod privacy;
#[doc(hidden)]
pub mod selection;

/// The document consumed by fragment mappers.
pub type Document = CadIr;

/// Caller context retained without interpretation.
///
/// Start with [`CutOptions::default`] and assign the fields to change.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct CutOptions {
    /// Application data for the consented bundle.
    pub context: Map<String, Value>,
    /// Maximum arena rows admitted before projection.
    pub max_rows: usize,
    /// Maximum compact document bytes admitted before projection.
    pub max_serialized_bytes: usize,
}

impl Default for CutOptions {
    fn default() -> Self {
        Self {
            context: Map::new(),
            max_rows: 1_000_000,
            max_serialized_bytes: 64 * 1024 * 1024,
        }
    }
}

/// One retained arena's size and purpose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ManifestEntry {
    /// Dotted arena address.
    pub arena: NonBlankString,
    /// Retained rows.
    pub rows: u64,
    /// Compact JSON array size in bytes.
    pub serialized_bytes: u64,
    /// One-line arena description.
    pub description: String,
}

/// A fragment and its reproduction contract.
#[derive(Debug, Clone, PartialEq, cadmpeg_derive::New)]
#[non_exhaustive]
pub struct Bundle {
    /// A normal CADIR document with its fragment flag set.
    pub document: Document,
    /// Finding identity before reduction.
    pub signature: Signature,
    /// Stripped root identities.
    pub roots: Vec<String>,
    /// Opaque caller data.
    pub context: Map<String, Value>,
    /// Consent-screen inventory.
    pub manifest: Vec<ManifestEntry>,
    /// Reason this bounded cut requires more context to reproduce.
    pub incomplete_reason: Option<String>,
}

/// Reproduction metadata stored beside a CADIR document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BundleMetadata {
    /// Normalized finding contract.
    pub signature: Signature,
    /// Stripped root identities.
    pub roots: Vec<String>,
    /// Opaque application data.
    pub context: AttributeJson,
    /// Consent-screen inventory.
    pub manifest: Vec<ManifestEntry>,
    /// Reason this cut exceeds its resource bound or requires global context.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_incomplete_reason"
    )]
    pub incomplete_reason: Option<NonBlankString>,
}

fn typed_json(value: &Value) -> AttributeJson {
    match value {
        Value::Null => AttributeJson::Null,
        Value::Bool(value) => AttributeJson::Boolean(*value),
        Value::Number(number) => number
            .as_i64()
            .map(AttributeJson::Integer)
            .or_else(|| number.as_u64().map(AttributeJson::Unsigned))
            .or_else(|| {
                number
                    .as_f64()
                    .and_then(FiniteReal::new)
                    .map(AttributeJson::Float)
            })
            .unwrap_or(AttributeJson::Null),
        Value::String(text) => AttributeJson::String(text.clone()),
        Value::Array(items) => AttributeJson::Array(items.iter().map(typed_json).collect()),
        Value::Object(members) => AttributeJson::Object(
            members
                .iter()
                .map(|(key, member)| (key.clone(), typed_json(member)))
                .collect(),
        ),
    }
}

fn plain_json(value: &AttributeJson) -> Value {
    match value {
        AttributeJson::Null => Value::Null,
        AttributeJson::Boolean(value) => Value::Bool(*value),
        AttributeJson::Integer(value) => Value::from(*value),
        AttributeJson::Unsigned(value) => Value::from(*value),
        AttributeJson::Float(value) => Value::from(value.get()),
        AttributeJson::String(text) => Value::String(text.clone()),
        AttributeJson::Array(items) => Value::Array(items.iter().map(plain_json).collect()),
        AttributeJson::Object(members) => Value::Object(
            members
                .iter()
                .map(|(key, member)| (key.clone(), plain_json(member)))
                .collect(),
        ),
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleWire {
    document: Document,
    metadata: BundleMetadata,
}

impl Serialize for Bundle {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        BundleWire {
            document: self.document.clone(),
            metadata: BundleMetadata {
                signature: self.signature.clone(),
                roots: self.roots.clone(),
                context: typed_json(&Value::Object(self.context.clone())),
                manifest: self.manifest.clone(),
                incomplete_reason: self.incomplete_reason.clone().and_then(NonBlankString::new),
            },
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Bundle {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_admitted(
            deserializer,
            |BundleWire { document, metadata }| {
                if !document.fragment {
                    return Err("bundle requires fragment=true");
                }
                Ok(Self {
                    document,
                    signature: metadata.signature,
                    roots: metadata.roots,
                    context: match plain_json(&metadata.context) {
                        Value::Object(context) => context,
                        _ => return Err("bundle context is an object"),
                    },
                    manifest: metadata.manifest,
                    incomplete_reason: metadata.incomplete_reason.map(NonBlankString::into_string),
                })
            },
        )
    }
}

fn finding_codec(document: &Document) -> CodecId {
    document.source.as_ref().map_or_else(
        || crate::codec_id!("cadir"),
        |source| source.classification().codec(),
    )
}

/// A row address within a document projection.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Row {
    /// Neutral or native arena JSON pointer.
    pub arena: String,
    /// Position within the array.
    pub index: usize,
}

/// Index every neutral and native arena row.
pub fn rows(value: &Value) -> Vec<Row> {
    let mut rows = Vec::new();
    for home in crate::document::ArenaHome::ALL {
        if let Some(arenas) = value[home.as_str()].as_object() {
            for (name, arena) in arenas {
                add_rows(&mut rows, &format!("/{home}/{name}"), arena);
            }
        }
    }
    if let Some(native) = value["native"].as_object() {
        for (codec, namespace) in native {
            if let Some(namespace) = namespace.as_object() {
                for (name, arena) in namespace {
                    add_rows(&mut rows, &format!("/native/{codec}/{name}"), arena);
                }
            }
        }
    }
    rows
}

fn add_rows(rows: &mut Vec<Row>, arena: &str, value: &Value) {
    if let Some(values) = value.as_array() {
        rows.extend((0..values.len()).map(|index| Row {
            arena: arena.to_owned(),
            index,
        }));
    }
}

/// Read a projected row.
pub fn record<'a>(value: &'a Value, row: &Row) -> &'a Value {
    &value.pointer(&row.arena).unwrap_or(&Value::Null)[row.index]
}

/// Shared graph edges indexed by row position.
pub fn edges(value: &Value, rows: &[Row]) -> Vec<Vec<usize>> {
    let mut ids: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        if let Some(id) = record(value, row)["id"].as_str() {
            ids.entry(id).or_default().push(index);
        }
    }
    let schema = crate::give_up::restate::Schema::cadir();
    rows.iter()
        .map(|row| {
            let mut targets = Vec::new();
            let entity = record(value, row);
            if let (Some(schema), Some((home, field))) = (
                schema,
                row.arena
                    .strip_prefix('/')
                    .and_then(|rest| rest.split_once('/'))
                    .filter(|(home, _)| *home != "native"),
            ) {
                for (_, target) in schema.references(home, field, entity, &|id| {
                    ids.get_key_value(id)
                        .filter(|(_, found)| !found.is_empty())
                        .map(|(&key, _)| key)
                }) {
                    if let Some(found) = ids.get(target.as_str()) {
                        targets.extend_from_slice(found);
                    }
                }
            } else {
                crate::reference_walk::visit_edges(
                    entity,
                    "",
                    true,
                    &|id| ids.get(id).cloned().unwrap_or_default(),
                    &mut |_, target| {
                        targets.push(target);
                        true
                    },
                );
            }
            targets
        })
        .collect()
}

/// Retain a set of rows while preserving arena order.
pub fn retain(value: &mut Value, rows: &[Row], keep: &BTreeSet<usize>) {
    let mut arenas: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let retained = arenas.entry(&row.arena).or_default();
        if keep.contains(&index) {
            retained.insert(row.index);
        }
    }
    for (arena, retained) in arenas {
        if let Some(values) = value.pointer_mut(arena).and_then(Value::as_array_mut) {
            let mut index = 0;
            values.retain(|_| {
                let keep = retained.contains(&index);
                index += 1;
                keep
            });
        }
    }
}

/// Measure a bounded serialized document before validation.
pub fn projection_size(document: &Document, options: &CutOptions) -> Result<usize, CodecError> {
    Ok(project(document, options)?.len())
}

fn project(document: &Document, options: &CutOptions) -> Result<Vec<u8>, CodecError> {
    let mut count = document.entity_count();
    for namespace in document.native.0.values() {
        for arena in namespace.arenas().values() {
            count = count
                .checked_add(arena.len())
                .ok_or_else(|| CodecError::InvalidInput("fragment row count overflow".into()))?;
        }
    }
    if count > options.max_rows {
        return Err(CodecError::InvalidInput(
            "fragment row limit exceeded".into(),
        ));
    }
    compact_json(document, options.max_serialized_bytes)
}

fn compact_json<T: Serialize + ?Sized>(value: &T, limit: usize) -> Result<Vec<u8>, CodecError> {
    let mut projection = CompactProjection {
        bytes: Vec::new(),
        limit,
        tokens: crate::hash::finite_json::JsonTokens::default(),
    };
    write_json(
        CanonicalAdmission::unlimited(),
        JsonFloats::SerdeJson,
        None,
        &mut projection,
        value,
    )
    .map_err(|error| match error {
        CanonicalJsonError::Serialize(error) => CodecError::malformed(error),
        error => CodecError::malformed(error),
    })?;
    Ok(projection.bytes)
}

/// Build the reference closure and required topology context of a finding.
pub fn cut(
    document: &Document,
    finding: &Finding,
    options: &CutOptions,
) -> Result<Bundle, CodecError> {
    let Some(selected) = selection::select(document, finding, options)? else {
        return Ok(Bundle::incomplete(
            document,
            finding,
            options,
            "required closure exceeds the cut resource bound",
        ));
    };
    cut_with_native(
        &selected,
        finding,
        options,
        &BTreeMap::new(),
        &BTreeMap::new(),
    )
}

/// Apply codec-owned string classification to a closed fragment.
#[doc(hidden)]
pub fn cut_with_native(
    document: &Document,
    finding: &Finding,
    options: &CutOptions,
    native_fields: &crate::native::privacy::NativeFields,
    native_text_replacements: &BTreeMap<String, String>,
) -> Result<Bundle, CodecError> {
    let projection = project(document, options)?;
    let mut value: Value = json::from_slice(&projection).map_err(CodecError::malformed)?;
    let roots: Vec<String> = finding
        .entity
        .iter()
        .chain(&finding.related)
        .cloned()
        .collect();
    if roots.is_empty() {
        return Ok(Bundle::incomplete(
            document,
            finding,
            options,
            "finding requires complete-document context",
        ));
    }
    value["fragment"] = Value::Bool(true);
    let signature = Signature::new(finding, finding_codec(document), Stage::Check);
    let (value, roots) = privacy::strip(
        value,
        roots,
        native_fields,
        native_text_replacements,
        document
            .source
            .as_ref()
            .map(crate::provenance::SourceMeta::format),
    )?;
    let mut document = Document::from_projection(value).map_err(CodecError::malformed)?;
    if finding.check != crate::report::check::Check::ArenaOrder {
        document.finalize();
    }
    let mut bundle = Bundle {
        roots,
        ..Bundle::new(document, signature, options.context.clone())
    };
    bundle.refresh_manifest()?;
    Ok(bundle)
}

impl Bundle {
    /// Return a bounded document with an explicit incomplete-cut reason.
    pub fn incomplete(
        document: &Document,
        finding: &Finding,
        options: &CutOptions,
        reason: &str,
    ) -> Self {
        let mut fragment = Document::empty();
        fragment.fragment = true;
        fragment.tolerances = document.tolerances;
        fragment.up_axis = document.up_axis;
        fragment.source = document
            .source
            .as_ref()
            .map(crate::provenance::SourceMeta::repro_header);
        Self {
            document: fragment,
            signature: Signature::new(finding, finding_codec(document), Stage::Check),
            roots: Vec::new(),
            context: options.context.clone(),
            manifest: Vec::new(),
            incomplete_reason: Some(reason.into()),
        }
    }

    /// Recalculate the inventory after row removal.
    pub fn refresh_manifest(&mut self) -> Result<(), CodecError> {
        let value = crate::hash::finite_json::to_json_value(&self.document)
            .map_err(CodecError::malformed)?;
        let arenas: BTreeSet<String> = rows(&value).into_iter().map(|row| row.arena).collect();
        self.manifest = arenas
            .into_iter()
            .map(|arena| {
                let values = value.pointer(&arena).unwrap_or(&Value::Null);
                let mut size = ByteCount(0);
                json::to_writer(&mut size, values).map_err(CodecError::malformed)?;
                Ok(ManifestEntry {
                    description: format!("{} records", arena.rsplit('/').next().unwrap_or("arena")),
                    arena: NonBlankString::new(arena.trim_start_matches('/').replace('/', "."))
                        .ok_or_else(|| CodecError::malformed("an arena address is blank"))?,
                    rows: u64_from_index(values.as_array().map_or(0, Vec::len)),
                    serialized_bytes: u64_from_index(size.0),
                })
            })
            .collect::<Result<_, CodecError>>()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

struct ByteCount(usize);
impl std::io::Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct CompactProjection {
    bytes: Vec<u8>,
    limit: usize,
    tokens: crate::hash::finite_json::JsonTokens,
}
impl std::io::Write for CompactProjection {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        for &byte in bytes {
            if !self.tokens.keeps(byte) {
                continue;
            }
            if self.bytes.len() == self.limit {
                return Err(std::io::Error::other("fragment byte limit exceeded"));
            }
            self.bytes.push(byte);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

cadmpeg_core::named_optional_field!(
    deserialize_incomplete_reason,
    NonBlankString,
    "incomplete_reason"
);
