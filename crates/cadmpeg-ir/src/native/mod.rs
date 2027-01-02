// SPDX-License-Identifier: Apache-2.0
//! Source-format namespaces retained outside the format-neutral model.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use crate::json_text::{replay, Nesting, MAX_NATIVE_NESTING_DEPTH};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::num::NonZeroUsize;

use crate::ids::FormatId;
use crate::report::check::{Check, Finding, RuleName};
use crate::report::Severity;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::text::{CodecId, NonBlankString};
use cadmpeg_core::CodecError;
#[cfg(feature = "schema")]
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{de::DeserializeOwned, Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

pub mod bytes;
mod canon;
#[doc(hidden)]
pub mod catalogue;
mod compare;
mod copy;
pub(crate) mod pretty;
/// Native enum classification for privacy projection.
#[doc(hidden)]
pub mod privacy;
/// Retained source records without a typed IR interpretation.
pub mod unknown;
pub mod writer;

/// The `native_ref` that names the native record `id`, or `None` where `id`
/// does not have the form of an id and so names no record.
#[must_use]
pub fn native_record_id(id: impl Into<String>) -> Option<crate::ids::Identity> {
    crate::ids::Identity::new(id).ok()
}

#[cfg(test)]
pub(crate) fn test_ctx() -> DecodeContext<'static> {
    let arena = Box::leak(Box::new(cadmpeg_core::decode::DecodeArena::new()));
    DecodeContext::from_root_bytes(&[], arena, &cadmpeg_core::decode::DecodePolicy::service())
        .expect("empty test input fits the service policy")
        .0
}

/// Rewrites every negative zero inside `value` as zero: a document holds one
/// zero in every float, a native record's included (§2.5).
fn hold_one_zero(value: &mut Value) {
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(items) => pending.extend(items.iter_mut()),
            Value::Object(entries) => pending.extend(entries.values_mut()),
            Value::Number(number)
                if number
                    .as_f64()
                    .is_some_and(|number| number == 0.0 && number.is_sign_negative()) =>
            {
                *value = Value::from(0.0);
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
}

/// One non-empty native arena reported as an exporter loss.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LossCount {
    /// Source-format namespace this arena belongs to.
    pub format: String,
    /// Arena name within that namespace.
    pub kind: String,
    /// Number of records in the arena.
    pub count: NonZeroUsize,
}

/// Conversion failure between codec-owned typed records and generic records.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NativeConvertError {
    /// The decode context refused a native record: a session limit, or a
    /// tree it could not parse.
    #[error(transparent)]
    Resource(#[from] cadmpeg_core::CodecError),
    /// A serialized typed record has no string `id` field.
    #[error("native record is missing a string id")]
    MissingId,
    /// A native identity does not follow the entity identity grammar.
    #[error("native record has an invalid identity: {0}")]
    InvalidIdentity(#[from] crate::ids::IdentityError),
    /// A typed record did not serialize as a JSON object.
    #[error("native record did not serialize as an object")]
    NonObject,
    /// A caller-owned field nests deeper than a native record may hold.
    #[error(
        "native record {id}: field {field} nests deeper than {} containers",
        MAX_NATIVE_NESTING_DEPTH
    )]
    FieldNestsTooDeep {
        /// Identity the refused field was offered under.
        id: crate::ids::Identity,
        /// Name of the refused field.
        field: String,
    },
    /// A typed record holds a NaN or infinite number, which a stored record
    /// cannot state.
    #[error("native record field {field} holds a non-finite number")]
    NonFiniteNumber {
        /// Member path of the refused number: keys joined by `.`, sequence
        /// elements written `[index]`.
        field: String,
    },
    /// JSON conversion failed.
    #[error("native record conversion failed: {0}")]
    Serde(#[from] serde_json::Error),
    /// Canonical conversion refused an input member without a JSON parse error.
    #[error("native record conversion failed: {0}")]
    ConversionMessage(String),
    /// A stored record does not satisfy its codec-owned reader.
    #[error("native record {id}: {source}")]
    ReadRecord {
        /// Identity of the refused stored record.
        id: crate::ids::Identity,
        /// Codec-owned field admission error.
        #[source]
        source: serde_json::Error,
    },
    /// A producer's record cannot enter a native arena.
    #[error("native input record at ordinal {ordinal}: {source}")]
    WriteRecord {
        /// Zero-based position in the producer's input iterator.
        ordinal: usize,
        /// Record conversion error before an identity is necessarily available.
        #[source]
        source: Box<NativeConvertError>,
    },
    /// An arena name holds no character that is not white space.
    #[error("native arena name {0:?} is blank")]
    BlankArena(String),
    /// A named arena contains a refused record.
    #[error("native arena {arena}: {source}")]
    Arena {
        /// Owning arena name.
        arena: String,
        /// Located record conversion error.
        #[source]
        source: Box<NativeConvertError>,
    },
    /// A typed child record references no record in its owning arena.
    #[error("native record has an invalid owner: {0}")]
    InvalidOwner(String),
    /// A native collection violates its codec-owned admission contract.
    #[error("native collection is invalid: {0}")]
    InvalidCollection(String),
    /// A source-independent unknown record has no retained source counterpart.
    #[error("native unknown record has no retained source record: {0}")]
    MissingRetainedSourceRecord(String),
    /// A native namespace is named by text that is not a codec id (§2.2).
    #[error("native namespace {0:?} is not a codec id")]
    NamespaceNotCodecId(String),
}

#[doc(hidden)]
pub fn namespace_codec(format: &str) -> Result<CodecId, NativeConvertError> {
    CodecId::new(format).ok_or_else(|| NativeConvertError::NamespaceNotCodecId(format.to_owned()))
}

impl From<NativeConvertError> for cadmpeg_core::CodecError {
    fn from(error: NativeConvertError) -> Self {
        if let Some(limit) = error.resource_limit() {
            Self::ResourceLimit(limit)
        } else {
            Self::Malformed(error.to_string())
        }
    }
}

impl NativeConvertError {
    /// The finding of a codec whose own namespace this error refuses.
    /// `summary` names what the codec read, and the finding names the record
    /// that the error names.
    ///
    /// # Errors
    ///
    /// The resource limit that refused a read: it says nothing about the
    /// records.
    pub fn into_finding(
        self,
        rule: RuleName,
        summary: &str,
    ) -> Result<Finding, cadmpeg_core::CodecError> {
        if let Some(limit) = self.resource_limit() {
            return Err(cadmpeg_core::CodecError::ResourceLimit(limit));
        }
        let mut finding = Finding::new(
            Check::NativeLinks,
            rule,
            Severity::Error,
            format!("{summary}: {self}"),
        );
        finding.entity = self.record().map(|id| id.as_str().to_owned());
        Ok(finding)
    }

    /// The stored record that this error refuses, where it names one.
    fn record(&self) -> Option<&crate::ids::Identity> {
        match self {
            Self::ReadRecord { id, .. } | Self::FieldNestsTooDeep { id, .. } => Some(id),
            Self::WriteRecord { source, .. } | Self::Arena { source, .. } => source.record(),
            _ => None,
        }
    }

    pub(crate) fn resource_limit(&self) -> Option<cadmpeg_core::decode::ResourceLimit> {
        match self {
            Self::Resource(cadmpeg_core::CodecError::ResourceLimit(limit)) => Some(*limit),
            Self::WriteRecord { source, .. } | Self::Arena { source, .. } => {
                source.resource_limit()
            }
            _ => None,
        }
    }
}

/// Validates a codec's own native namespace, turning a load or validation
/// [`NativeConvertError`] into one `NativeLinks` finding while keeping resource
/// limits as errors.
///
/// # Errors
///
/// Returns [`cadmpeg_core::CodecError::ResourceLimit`] when `validate` hits a
/// resource limit.
pub fn validate_own_native(
    namespace: Option<&NativeNamespace>,
    rule: RuleName,
    summary: &str,
    validate: impl FnOnce(&NativeNamespace) -> Result<Vec<Finding>, NativeConvertError>,
) -> Result<Vec<Finding>, cadmpeg_core::CodecError> {
    let Some(namespace) = namespace else {
        return Ok(Vec::new());
    };
    match validate(namespace) {
        Ok(findings) => Ok(findings),
        Err(error) => Ok(vec![error.into_finding(rule, summary)?]),
    }
}

/// Schema descriptor for a native record's identity and open field map.
#[derive(Serialize)]
#[cfg(feature = "schema")]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename = "NativeRecord")]
struct RecordShape<'a> {
    /// Globally unique record identity.
    id: crate::ids::Identity,
    /// Codec-owned record fields.
    #[serde(flatten)]
    fields: &'a Map<String, Value>,
}

/// One native record field a producer states without nesting it.
///
/// A record assembled from these cannot reach [`MAX_NATIVE_NESTING_DEPTH`], so
/// [`NativeRecord::from_identity`] admits them with nothing to measure and
/// nothing to refuse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeField {
    /// A JSON string.
    Text(String),
    /// A JSON array of strings.
    TextList(Vec<String>),
}

impl NativeField {
    fn into_value(self) -> Value {
        match self {
            Self::Text(text) => Value::String(text),
            Self::TextList(items) => Value::Array(items.into_iter().map(Value::String).collect()),
        }
    }
}

/// One source-native record with a stable identity and codec-owned fields.
///
/// Every field is at most [`MAX_NATIVE_NESTING_DEPTH`] containers deep: the
/// four ways to build one are [`NativeRecord::new`], which measures the
/// caller's map, `Deserialize`, which calls it, [`NativeNamespace::set_arena`],
/// whose serializer counts the containers it enters, and
/// [`NativeRecord::from_identity`], whose fields cannot nest. Readers of a
/// stored record therefore descend a bounded value and measure nothing.
///
/// The record holds its canonical compact JSON text — `id` first, then the
/// codec-owned fields by key — and not a parsed [`Value`] tree. A `Value`
/// tree spends a separately allocated map node, key string and enum cell on
/// every member at every depth, an order of magnitude more than the text.
/// Decoded files retain hundreds of thousands of native records with nested
/// arrays, so a reader parses the members it needs on demand.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeRecord {
    id: crate::ids::Identity,
    text: Box<str>,
    depth: usize,
}

impl NativeRecord {
    const DEPTH_BITS: u32 = (MAX_NATIVE_NESTING_DEPTH + 2).ilog2() + 1;
    const TWO_DEPTH_BITS: u32 = 2 * Self::DEPTH_BITS;
    const DEPTH_MASK: usize = (1 << Self::DEPTH_BITS) - 1;

    fn stored(id: crate::ids::Identity, text: Box<str>, depth: usize, nesting: Nesting) -> Self {
        let depth = if nesting.levels <= Self::DEPTH_MASK {
            depth
                | (nesting.containers << Self::DEPTH_BITS)
                | (nesting.levels << Self::TWO_DEPTH_BITS)
        } else {
            depth
        };
        Self { id, text, depth }
    }

    pub(crate) fn nesting(&self) -> Nesting {
        let levels = self.depth >> Self::TWO_DEPTH_BITS;
        if levels == 0 {
            return crate::json_text::pretty::compact_nesting(&self.full_text());
        }
        Nesting {
            containers: (self.depth >> Self::DEPTH_BITS) & Self::DEPTH_MASK,
            levels,
        }
    }

    /// Build a record from a stable identity and an arbitrary field map.
    ///
    /// Any `id` member of `fields` is dropped in favour of `id`.
    /// The identity is checked before this call; document validation checks uniqueness.
    /// A field nested past [`MAX_NATIVE_NESTING_DEPTH`] is refused by name:
    /// the map is the caller's own, so nothing about it is bounded until it
    /// is measured here.
    pub fn new(
        id: crate::ids::Identity,
        mut fields: Map<String, Value>,
    ) -> Result<Self, NativeConvertError> {
        fields.remove("id");
        let mut nesting = Nesting {
            containers: 1,
            levels: 2,
        };
        for (field, value) in &fields {
            if !nesting.field(value) {
                return Err(NativeConvertError::FieldNestsTooDeep {
                    id,
                    field: field.clone(),
                });
            }
        }
        fields.values_mut().for_each(hold_one_zero);
        let text = render(&id, &fields);
        Ok(Self::stored(id, text, nesting.containers, nesting))
    }

    /// Build a record from an admitted identity and fields that do not nest.
    ///
    /// A `NativeField` states its own shape, so this path has nothing to
    /// measure and no failing branch. An `id` entry is dropped in favour of
    /// `id`, and a repeated name keeps the last entry.
    pub fn from_identity(
        id: impl Into<crate::ids::Identity>,
        fields: impl IntoIterator<Item = (String, NativeField)>,
    ) -> Self {
        let id = id.into();
        let mut stored = Map::new();
        let mut has_list = false;
        for (name, value) in fields {
            if name != "id" {
                has_list |= matches!(value, NativeField::TextList(_));
                stored.insert(name, value.into_value());
            }
        }
        let text = render(&id, &stored);
        let mut nesting = Nesting {
            containers: 1,
            levels: 2,
        };
        for value in stored.values().filter_map(Value::as_array) {
            nesting.containers = 2;
            if !value.is_empty() {
                nesting.levels = 3;
                break;
            }
        }
        Self::stored(id, text, if has_list { 2 } else { 1 }, nesting)
    }

    #[cfg(test)]
    pub(crate) fn from_typed<T: Serialize>(record: &T) -> Result<Self, NativeConvertError> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::default();
        policy.limits.max_recursion_depth = u64_from_index(MAX_NATIVE_NESTING_DEPTH + 1);
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)?;
        Self::from_typed_for_decode(&ctx, record)
    }

    fn from_typed_for_decode<T: Serialize>(
        ctx: &DecodeContext<'_>,
        record: &T,
    ) -> Result<Self, NativeConvertError> {
        let record = Self::canonical(ctx, record)?;
        ctx.retain_bytes(u64_from_index(record.text_len()), "serialize native record")?;
        Ok(record)
    }

    fn canonical<T: Serialize>(
        ctx: &DecodeContext<'_>,
        record: &T,
    ) -> Result<Self, NativeConvertError> {
        Self::canonical_erased(ctx, &|adapter| record.serialize(adapter))
    }

    fn canonical_erased(
        ctx: &DecodeContext<'_>,
        write: &dyn Fn(
            cadmpeg_core::serde_erase::SerAdapter<'_>,
        ) -> Result<(), cadmpeg_core::serde_erase::SerError>,
    ) -> Result<Self, NativeConvertError> {
        use std::cell::RefCell;
        thread_local! {
            static CANON_SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        }
        let mut fallback = Vec::new();
        CANON_SCRATCH.with(|scratch| {
            let mut borrowed = scratch.try_borrow_mut();
            let out: &mut Vec<u8> = match &mut borrowed {
                Ok(guard) => {
                    guard.clear();
                    guard
                }
                Err(_) => &mut fallback,
            };
            let mut nesting = Nesting::default();
            let serialized = cadmpeg_core::serde_erase::serialize_with(
                canon::CanonText::for_record_tracking(ctx, out, &mut nesting),
                write,
            )
            .map_err(|error| error.into_native(ctx))?;
            let canon::Written::Object(members) = serialized else {
                return Err(NativeConvertError::NonObject);
            };
            let (id, json) = members.into_record(out)?;
            let text = match plain_id_end(&id, json) {
                Some(end) => fields_text(json, end).into_boxed_str(),
                None => json.into(),
            };
            if out.capacity() > const { 64 * 1024 } {
                *out = Vec::new();
            }
            Ok(Self::stored(id, text, nesting.containers, nesting))
        })
    }

    pub(crate) fn digest_unknown(&self, ctx: &DecodeContext<'_>) -> Result<Self, CodecError> {
        let fields = self.fields()?;
        for key in fields.keys() {
            if key != "links" {
                return Err(CodecError::malformed(format_args!(
                    "native unknown {} has unexpected field {key}",
                    self.id
                )));
            }
        }

        let links = match fields.get("links") {
            None => &[][..],
            Some(Value::Array(links)) => links.as_slice(),
            Some(_) => {
                return Err(CodecError::malformed(format_args!(
                    "native unknown {} links is not a sequence",
                    self.id
                )))
            }
        };
        for value in links {
            let Value::String(link) = value else {
                return Err(CodecError::malformed(format_args!(
                    "native unknown {} link is not text",
                    self.id
                )));
            };

            if !crate::ids::is_valid_identity(link) {
                return Err(CodecError::malformed(format_args!(
                    "native unknown {} has invalid link {link}",
                    self.id
                )));
            }
        }
        Self::canonical(
            ctx,
            &DigestUnknown {
                id: self.id.as_str(),
                links,
            },
        )
        .map_err(CodecError::from)
    }

    /// Globally unique record identity.
    #[must_use]
    pub fn id(&self) -> &str {
        self.id.as_str()
    }

    /// Borrow the admitted identity without cloning.
    #[must_use]
    #[inline]
    pub fn identity(&self) -> &crate::ids::Identity {
        &self.id
    }

    /// Borrow or reconstruct the canonical compact JSON text of this record
    /// without a `serde_json` parse/serialize round-trip.
    #[must_use]
    pub fn canonical_json_view(&self) -> Cow<'_, str> {
        self.full_text()
    }

    /// Borrow the stored fields-only compact JSON object (`"{...}"` without
    /// the leading `"id"` member) when the record is stored in compact
    /// fields-only form.
    #[must_use]
    #[inline]
    pub fn stored_fields_json(&self) -> Option<&str> {
        (!self.text.starts_with(ID_MEMBER)).then_some(&self.text)
    }

    /// Return a copy of this record with its identity replaced by `id`,
    /// preserving all other fields, depth, and nesting verbatim while
    /// enforcing the same depth and retained-byte admission as
    /// [`Self::from_canonical_identity`].
    pub fn with_rescoped_id(
        &self,
        ctx: &DecodeContext<'_>,
        id: crate::ids::Identity,
    ) -> Result<Self, NativeConvertError> {
        let depth = self.depth & Self::DEPTH_MASK;
        if depth == 0 || depth > const { MAX_NATIVE_NESTING_DEPTH + 1 } {
            return Err(NativeConvertError::NonObject);
        }
        if !self.text.starts_with(ID_MEMBER) && !needs_escape(id.as_str()) {
            check_depth(ctx, depth)?;
            let full_len = full_len_for_plain_id(id.as_str(), &self.text);
            ctx.retain_bytes(u64_from_index(full_len), "serialize native record")?;
            return Ok(Self::stored(id, self.text.clone(), depth, self.nesting()));
        }
        let cap = self
            .text_len()
            .checked_add(id.as_str().len())
            .and_then(|n| n.checked_add(16))
            .unwrap_or(self.text_len());
        let mut json = String::with_capacity(cap);
        let fields_tail = self.fields_tail();
        json.push_str(ID_MEMBER);
        push_json_str(&mut json, id.as_str());
        if fields_tail != "}" {
            json.push(',');
        }
        json.push_str(fields_tail);
        Self::from_canonical_identity(ctx, id, json, depth)
    }

    /// Return a record with `id` and rescoped fields-only compact JSON
    /// (`"{...}"` without the leading `"id"` member) produced by renaming
    /// string values inside `self.stored_fields_json()`.
    ///
    /// String-value replacement preserves JSON container depth and nesting, so
    /// this reuses `self.nesting` and `self.depth` directly while enforcing
    /// identical depth and retained-byte admission.
    pub fn with_rescoped_fields(
        &self,
        ctx: &DecodeContext<'_>,
        id: crate::ids::Identity,
        fields_json: String,
    ) -> Result<Self, NativeConvertError> {
        let depth = self.depth & Self::DEPTH_MASK;
        if depth == 0 || depth > const { MAX_NATIVE_NESTING_DEPTH + 1 } {
            return Err(NativeConvertError::NonObject);
        }
        if !needs_escape(id.as_str()) {
            check_depth(ctx, depth)?;
            let full_len = full_len_for_plain_id(id.as_str(), &fields_json);
            ctx.retain_bytes(u64_from_index(full_len), "serialize native record")?;
            return Ok(Self::stored(
                id,
                fields_json.into_boxed_str(),
                depth,
                self.nesting(),
            ));
        }
        let fields_tail = fields_json.strip_prefix('{').unwrap_or("}");
        let cap = ID_MEMBER
            .len()
            .checked_add(id.as_str().len())
            .and_then(|n| n.checked_add(fields_json.len()))
            .and_then(|n| n.checked_add(16))
            .unwrap_or(fields_json.len());
        let mut json = String::with_capacity(cap);
        json.push_str(ID_MEMBER);
        push_json_str(&mut json, id.as_str());
        if fields_tail != "}" {
            json.push(',');
        }
        json.push_str(fields_tail);
        Self::from_canonical_identity(ctx, id, json, depth)
    }

    pub(crate) fn replace_id_same_fields(
        mut self,
        id: crate::ids::Identity,
    ) -> Result<Self, NativeConvertError> {
        let depth = self.depth & Self::DEPTH_MASK;
        if depth == 0 || depth > const { MAX_NATIVE_NESTING_DEPTH + 1 } {
            return Err(NativeConvertError::NonObject);
        }
        if !self.text.starts_with(ID_MEMBER) && !needs_escape(id.as_str()) {
            self.id = id;
            return Ok(self);
        }
        let fields_tail = self.fields_tail();
        let cap = ID_MEMBER
            .len()
            .checked_add(id.as_str().len())
            .and_then(|n| n.checked_add(fields_tail.len()))
            .and_then(|n| n.checked_add(16))
            .unwrap_or(fields_tail.len());
        let mut json = String::with_capacity(cap);
        json.push_str(ID_MEMBER);
        push_json_str(&mut json, id.as_str());
        if fields_tail != "}" {
            json.push(',');
        }
        json.push_str(fields_tail);
        Ok(Self::stored(
            id,
            json.into_boxed_str(),
            depth,
            self.nesting(),
        ))
    }

    pub(crate) fn fields_tail(&self) -> &str {
        if let Some(fields) = self.text.strip_prefix('{') {
            if !self.text.starts_with(ID_MEMBER) {
                return fields;
            }
            if let Some(rest) = self.text.strip_prefix(ID_MEMBER) {
                let bytes = rest.as_bytes();
                if bytes.first() == Some(&b'"') {
                    let mut scan = crate::bounds::Scan::default();
                    let after_start = scan.skip_string(bytes, 0);
                    if !scan.string {
                        let after = &rest[after_start..];
                        return after.strip_prefix(',').unwrap_or(after);
                    }
                }
            }
        }
        "}"
    }

    pub(crate) fn text_len(&self) -> usize {
        match self.text.strip_prefix('{') {
            Some(fields) if !self.text.starts_with(ID_MEMBER) => ID_MEMBER
                .len()
                .checked_add(self.id.as_str().len())
                .and_then(|n| n.checked_add(2))
                .and_then(|n| n.checked_add(usize::from(fields != "}")))
                .and_then(|n| n.checked_add(fields.len()))
                .unwrap_or(self.text.len()),
            _ => self.text.len(),
        }
    }

    pub(crate) fn format_parts(&self) -> (Option<&str>, &str) {
        match self.text.strip_prefix('{') {
            Some(fields) if !self.text.starts_with(ID_MEMBER) => (Some(self.id.as_str()), fields),
            _ => (None, &self.text),
        }
    }

    pub(crate) fn full_text(&self) -> Cow<'_, str> {
        match self.text.strip_prefix('{') {
            Some(fields) if !self.text.starts_with(ID_MEMBER) => {
                let mut text = String::with_capacity(self.text_len());
                text.push_str(ID_MEMBER);
                text.push('"');
                text.push_str(self.id.as_str());
                text.push('"');
                if fields != "}" {
                    text.push(',');
                }
                text.push_str(fields);
                Cow::Owned(text)
            }
            _ => Cow::Borrowed(&self.text),
        }
    }

    /// Parse the codec-owned fields, excluding `id`.
    ///
    /// Each call builds a new [`Value`] tree from the stored text. Read one
    /// member with [`field`](Self::field).
    /// Invalid stored text returns a conversion error naming this record.
    pub fn fields(&self) -> Result<Map<String, Value>, NativeConvertError> {
        let value = replay::value(&self.text).map_err(|source| NativeConvertError::ReadRecord {
            id: self.id.clone(),
            source,
        })?;
        let Value::Object(mut fields) = value else {
            return Err(NativeConvertError::NonObject);
        };
        fields.remove("id");
        Ok(fields)
    }

    /// Copy codec-owned fields under the caller's depth account.
    pub fn copy_fields(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Map<String, Value>, NativeConvertError> {
        Ok(copy::fields(ctx, &self.fields()?)?)
    }

    /// Parse one codec-owned field.
    ///
    /// Only the named member is built; the other members are scanned past.
    /// `id` is not a codec-owned field and is never answered here.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<Value> {
        if name == "id" || !self.may_hold_field(name) {
            return None;
        }
        replay::value(replay::member(&self.text, name)?).ok()
    }

    fn may_hold_field(&self, name: &str) -> bool {
        let plain_ascii = name
            .bytes()
            .all(|byte| (0x20..=0x7e).contains(&byte) && byte != b'"' && byte != b'\\');
        if !plain_ascii {
            return true;
        }
        if name.len() <= 64 {
            if let (Some(quote2), Some(colon), Some(end)) = (
                name.len().checked_add(1),
                name.len().checked_add(2),
                name.len().checked_add(3),
            ) {
                let mut needle = [0_u8; 67];
                needle[0] = b'"';
                needle[1..=name.len()].copy_from_slice(name.as_bytes());
                needle[quote2] = b'"';
                needle[colon] = b':';
                if let Ok(needle) = std::str::from_utf8(&needle[..end]) {
                    return self.text.contains(needle);
                }
            }
        }
        self.text.contains(name)
    }

    /// Build a canonical record directly from pre-formatted canonical compact
    /// JSON text (`{"id":...}` with `id` first, remaining keys sorted, and a
    /// float zero written `0.0`, never `-0.0`, per §2.5) of
    /// known container nesting `depth` (`>= 1`, `<= MAX_NATIVE_NESTING_DEPTH + 1`).
    ///
    /// Enforces identity validation, caller depth admission, and retained-byte
    /// admission identically to [`Self::from_typed_for_decode`].
    #[inline]
    pub fn from_canonical_flat(
        ctx: &DecodeContext<'_>,
        id: &str,
        json: String,
        depth: usize,
    ) -> Result<Self, NativeConvertError> {
        let id =
            crate::ids::Identity::try_from_str(id).map_err(NativeConvertError::InvalidIdentity)?;
        Self::from_canonical_identity(ctx, id, json, depth)
    }

    /// [`Self::from_canonical_flat`] for an identity the caller already
    /// holds: the record shares its text instead of copying it.
    #[inline]
    pub fn from_canonical_identity(
        ctx: &DecodeContext<'_>,
        id: crate::ids::Identity,
        mut json: String,
        depth: usize,
    ) -> Result<Self, NativeConvertError> {
        if depth == 0 || depth > const { MAX_NATIVE_NESTING_DEPTH + 1 } {
            return Err(NativeConvertError::NonObject);
        }
        check_depth(ctx, depth)?;
        ctx.retain_bytes(u64_from_index(json.len()), "serialize native record")?;
        let nesting = crate::json_text::pretty::compact_nesting(&json);
        if let Some(end) = plain_id_end(&id, &json) {
            json = fields_text(&json, end);
        }
        Ok(Self::stored(id, json.into_boxed_str(), depth, nesting))
    }

    pub(crate) fn to_typed<T: DeserializeOwned>(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<T, NativeConvertError> {
        self.to_typed_fast(ctx, |_| None)
    }

    /// Try a caller-provided fast parser on the canonical JSON text, falling
    /// back to `serde_json` when it returns `None`. The writer bounded each
    /// field's nesting, so the parser's recursion limit is lifted.
    fn to_typed_fast<T: DeserializeOwned>(
        &self,
        ctx: &DecodeContext<'_>,
        fast: impl FnOnce(&str) -> Option<T>,
    ) -> Result<T, NativeConvertError> {
        check_depth(ctx, self.depth & Self::DEPTH_MASK)?;
        let text = self.full_text();
        let value = match fast(&text) {
            Some(value) => value,
            None => cadmpeg_core::serde_erase::from_json_str(&text).map_err(|source| {
                NativeConvertError::ReadRecord {
                    id: self.id.clone(),
                    source,
                }
            })?,
        };
        privacy::observe::<T>(self.id(), &text);
        Ok(value)
    }

    /// Compare a typed serialization against this record's stored text
    /// without parsing its payload.
    /// Finite-number, distinct-key, depth and caller resource admission still apply.
    pub fn matches_typed_for_decode<T: Serialize + ?Sized>(
        &self,
        ctx: &DecodeContext<'_>,
        expected: &T,
    ) -> Result<bool, NativeConvertError> {
        compare::matches(ctx, self, expected)
    }
}

#[derive(Serialize)]
struct DigestUnknown<'a> {
    id: &'a str,
    links: &'a [Value],
}

#[inline]
fn check_depth(ctx: &DecodeContext<'_>, depth: usize) -> Result<(), NativeConvertError> {
    match depth {
        0 => Ok(()),
        1 => {
            let _g1 = ctx.enter_nested(canon::WORK)?;
            Ok(())
        }
        2 => {
            let _g1 = ctx.enter_nested(canon::WORK)?;
            let _g2 = ctx.enter_nested(canon::WORK)?;
            Ok(())
        }
        3 => {
            let _g1 = ctx.enter_nested(canon::WORK)?;
            let _g2 = ctx.enter_nested(canon::WORK)?;
            let _g3 = ctx.enter_nested(canon::WORK)?;
            Ok(())
        }
        4 => {
            let _g1 = ctx.enter_nested(canon::WORK)?;
            let _g2 = ctx.enter_nested(canon::WORK)?;
            let _g3 = ctx.enter_nested(canon::WORK)?;
            let _g4 = ctx.enter_nested(canon::WORK)?;
            Ok(())
        }
        _ => {
            let mut frames = Vec::new();
            frames.try_reserve_exact(depth).map_err(|_| {
                cadmpeg_core::CodecError::malformed("native nesting guard allocation failed")
            })?;
            for _ in 0..depth {
                frames.push(ctx.enter_nested(canon::WORK)?);
            }
            Ok(())
        }
    }
}

/// Append `text` as a quoted JSON string literal to `out`.
#[inline]
pub fn push_json_str(out: &mut String, text: &str) {
    out.push('"');
    push_json_str_body(out, text);
    out.push('"');
}

pub(super) fn push_json_str_body(out: &mut String, text: &str) {
    if !needs_escape(text) {
        out.push_str(text);
        return;
    }
    push_json_str_escaped_body(out, text);
}

#[cold]
#[inline(never)]
fn push_json_str_escaped_body(out: &mut String, text: &str) {
    let bytes = text.as_bytes();
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let esc = match b {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            0x08 => "\\b",
            0x0c => "\\f",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0x00..=0x1f => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                out.push_str(&text[start..i]);
                let hi = b >> 4;
                let lo = b & 0x0f;
                out.push_str("\\u00");
                out.push(char::from(HEX[usize::from(hi)]));
                out.push(char::from(HEX[usize::from(lo)]));
                start = i.checked_add(1).unwrap_or(text.len());
                continue;
            }
            _ => continue,
        };
        out.push_str(&text[start..i]);
        out.push_str(esc);
        start = i.checked_add(1).unwrap_or(text.len());
    }
    out.push_str(&text[start..]);
}

fn in_arena<T>(arena: &str, read: Result<T, NativeConvertError>) -> Result<T, NativeConvertError> {
    read.map_err(|source| {
        if source.resource_limit().is_some() {
            return source;
        }
        NativeConvertError::Arena {
            arena: arena.to_owned(),
            source: Box::new(source),
        }
    })
}

fn read_record<T: DeserializeOwned>(
    ctx: &DecodeContext<'_>,
    arena: &str,
    record: &NativeRecord,
) -> Result<T, NativeConvertError> {
    in_arena(arena, record.to_typed(ctx))
}

impl Serialize for NativeRecord {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        replay::transcode(&self.full_text(), serializer)
    }
}

const ID_MEMBER: &str = "{\"id\":";

fn needs_escape(text: &str) -> bool {
    text.bytes().any(|b| b < 0x20 || b == b'"' || b == b'\\')
}

#[inline]
fn full_len_for_plain_id(id: &str, fields_json: &str) -> usize {
    let extra = if fields_json == "{}" {
        1
    } else {
        fields_json.len()
    };
    ID_MEMBER
        .len()
        .checked_add(id.len())
        .and_then(|n| n.checked_add(2))
        .and_then(|n| n.checked_add(extra))
        .unwrap_or(fields_json.len())
}

fn plain_id_end(id: &crate::ids::Identity, json: &str) -> Option<usize> {
    let id = id.as_str();
    if needs_escape(id) {
        return None;
    }
    let rest = json
        .strip_prefix(ID_MEMBER)?
        .strip_prefix('"')?
        .strip_prefix(id)?
        .strip_prefix('"')?;
    matches!(rest.as_bytes().first(), Some(b',' | b'}'))
        .then(|| json.len().checked_sub(rest.len()))
        .flatten()
}

fn fields_text(json: &str, end: usize) -> String {
    let rest = &json[end..];
    let rest = rest.strip_prefix(',').unwrap_or(rest);
    let mut text = String::with_capacity(1_usize.checked_add(rest.len()).unwrap_or(rest.len()));
    text.push('{');
    text.push_str(rest);
    text
}

fn render(id: &crate::ids::Identity, fields: &Map<String, Value>) -> Box<str> {
    let cap = fields
        .len()
        .checked_mul(24)
        .and_then(|n| n.checked_add(64))
        .unwrap_or(64);
    let mut json = String::with_capacity(cap);
    json.push('{');
    let mut separate = needs_escape(id.as_str());
    if separate {
        json.push_str(&ID_MEMBER[1..]);
        push_json_str(&mut json, id.as_str());
    }
    let mut scratch = Vec::new();
    for (key, value) in fields {
        if separate {
            json.push(',');
        }
        separate = true;
        push_json_str(&mut json, key);
        json.push(':');
        match value {
            Value::Null => json.push_str("null"),
            Value::Bool(true) => json.push_str("true"),
            Value::Bool(false) => json.push_str("false"),
            Value::String(text) => push_json_str(&mut json, text),
            _ => {
                scratch.clear();
                if serde_json::to_writer(&mut scratch, value).is_ok() {
                    if let Ok(text) = std::str::from_utf8(&scratch) {
                        json.push_str(text);
                        continue;
                    }
                }
                json.push_str(&value.to_string());
            }
        }
    }
    json.push('}');
    json.into_boxed_str()
}

impl<'de> Deserialize<'de> for NativeRecord {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut fields = cadmpeg_core::distinct_keys::json_object(deserializer)?;
        let Some(Value::String(id)) = fields.remove("id") else {
            return Err(<D::Error as serde::de::Error>::custom(
                NativeConvertError::MissingId,
            ));
        };
        Self::new(
            crate::ids::Identity::new(id).map_err(serde::de::Error::custom)?,
            fields,
        )
        .map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for NativeRecord {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "NativeRecord".into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        concat!(module_path!(), "::NativeRecord").into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        RecordShape::json_schema(generator)
    }
}

/// Serialize codec-owned typed records into one arena in canonical record order.
///
/// The arena is returned rather than stored, so a caller that only needs the
/// canonical records never has to read them back out of a namespace. Each
/// record is converted before the next is read, and a record the source could
/// not state stops the walk with that record's own error. Equal identities can
/// occur before document validation, so ordering preserves their input order.
pub fn arena_from<T, E, I>(ctx: &DecodeContext<'_>, records: I) -> Result<Vec<NativeRecord>, E>
where
    T: Serialize,
    E: From<NativeConvertError>,
    I: IntoIterator<Item = Result<T, E>>,
{
    let mut converted = Vec::new();
    for record in records {
        let ordinal = converted.len();
        let record = record?;
        let record = match NativeRecord::from_typed_for_decode(ctx, &record) {
            Ok(record) => record,
            Err(source) if source.resource_limit().is_some() => return Err(E::from(source)),
            Err(source) => {
                return Err(E::from(NativeConvertError::WriteRecord {
                    ordinal,
                    source: Box::new(source),
                }));
            }
        };
        converted.push(record);
    }
    converted.sort_by(|left, right| left.id().cmp(right.id()));
    Ok(converted)
}

fn arena_name(name: &str) -> Result<NonBlankString, NativeConvertError> {
    NonBlankString::new(name).ok_or_else(|| NativeConvertError::BlankArena(name.to_owned()))
}

fn stopped_arena(name: &NonBlankString, source: NativeConvertError) -> NativeConvertError {
    if source.resource_limit().is_some() {
        return source;
    }
    NativeConvertError::Arena {
        arena: name.as_str().to_owned(),
        source: Box::new(source),
    }
}

impl crate::arena_records::RecordWeight for NativeRecord {
    const HEAVY: bool = false;
}

const NATIVE_HEAVY_ARENA_BYTES: usize = 256 * 1024;

struct ParallelNativeArena<'a>(&'a [NativeRecord]);

impl Serialize for ParallelNativeArena<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        native_records(self.0, serializer)
    }
}

struct ParallelNativeRefArena<'a>(&'a [&'a NativeRecord]);

impl Serialize for ParallelNativeRefArena<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        native_records(self.0, serializer)
    }
}

fn native_records<R, S>(arena: &[R], serializer: S) -> Result<S::Ok, S::Error>
where
    R: std::borrow::Borrow<NativeRecord> + Serialize + Sync + crate::arena_records::RecordWeight,
    S: serde::Serializer,
{
    let heavy = arena.len() >= 4
        && arena.len() < 256
        && arena
            .iter()
            .try_fold(0_usize, |acc, record| {
                acc.checked_add(record.borrow().text.len())
            })
            .is_none_or(|total| total >= NATIVE_HEAVY_ARENA_BYTES);
    crate::arena_records::records_by_weight(&arena, serializer, heavy)
}

/// Source-format arena collection.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct NativeNamespace {
    /// Record arenas keyed by stable arena name.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub(crate) arenas: BTreeMap<NonBlankString, Vec<NativeRecord>>,
}

impl Serialize for NativeNamespace {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(
            self.arenas
                .iter()
                .map(|(name, records)| (name, ParallelNativeArena(records))),
        )
    }
}

pub(crate) fn sort_records(records: &mut [NativeRecord]) {
    if !records.windows(2).all(|pair| pair[0].id() <= pair[1].id()) {
        records.sort_by(|left, right| left.id().cmp(right.id()));
    }
}

impl NativeNamespace {
    /// Admit codec-owned aggregate state from this raw namespace.
    pub fn admit<'a, T>(&'a self) -> Result<T, NativeConvertError>
    where
        T: TryFrom<&'a Self, Error = NativeConvertError>,
    {
        T::try_from(self)
    }

    /// Return the record arenas keyed by stable arena name.
    #[must_use]
    pub fn arenas(&self) -> &BTreeMap<NonBlankString, Vec<NativeRecord>> {
        &self.arenas
    }

    /// Return the record arenas for modification.
    pub fn arenas_mut(&mut self) -> &mut BTreeMap<NonBlankString, Vec<NativeRecord>> {
        &mut self.arenas
    }

    /// Replace an arena by serializing codec-owned typed records.
    pub fn set_arena<T: Serialize>(
        &mut self,
        ctx: &DecodeContext<'_>,
        name: impl AsRef<str>,
        records: &[T],
    ) -> Result<(), NativeConvertError> {
        self.set_arena_from(ctx, name, records.iter())
    }

    /// [`Self::set_arena`] of `records` under `schedule`, with chunks of
    /// `chunk` records serialized on forks of `ctx`
    /// ([`DecodeContext::try_map_ordered_with`]), so charges, refusals and the
    /// record that a refusal names are those of serializing them in order.
    /// Serialization must be repeatable. Few or large records take a chunk of
    /// 1, many short ones some hundred.
    pub fn set_arena_forked<T: Serialize + Sync>(
        &mut self,
        ctx: &DecodeContext<'_>,
        schedule: Schedule,
        name: &str,
        records: &[T],
        chunk: usize,
    ) -> Result<(), NativeConvertError> {
        if schedule.runs_serially() || records.len() <= chunk {
            return self.set_arena(ctx, name, records);
        }
        let name = arena_name(name)?;
        let chunks = records.chunks(chunk).enumerate().collect::<Vec<_>>();
        let converted = ctx
            .try_map_ordered_with(schedule, &chunks, |ctx, (at, records)| {
                arena_from(ctx, records.iter().map(Ok::<_, NativeConvertError>)).map_err(|error| {
                    match error {
                        NativeConvertError::WriteRecord { ordinal, source } => {
                            NativeConvertError::WriteRecord {
                                ordinal: at
                                    .checked_mul(chunk)
                                    .and_then(|base| base.checked_add(ordinal))
                                    .unwrap_or(ordinal),
                                source,
                            }
                        }
                        error => error,
                    }
                })
            })
            .map_err(|source| stopped_arena(&name, source))?;
        let mut arena = Vec::new();
        drop(arena.try_reserve_exact(records.len()));
        arena.extend(converted.into_iter().flatten());
        sort_records(&mut arena);
        self.arenas.insert(name, arena);
        Ok(())
    }

    /// Replace an arena by serializing codec-owned typed records one at a time.
    ///
    /// Codecs whose typed records must be reshaped before storage should build
    /// the reshaped record inside the iterator rather than collecting a full
    /// second copy of the population first.
    pub fn set_arena_from<T: Serialize, I: IntoIterator<Item = T>>(
        &mut self,
        ctx: &DecodeContext<'_>,
        name: impl AsRef<str>,
        records: I,
    ) -> Result<(), NativeConvertError> {
        let name = arena_name(name.as_ref())?;
        let converted = arena_from(ctx, records.into_iter().map(Ok::<T, NativeConvertError>))
            .map_err(|source| stopped_arena(&name, source))?;
        self.arenas.insert(name, converted);
        Ok(())
    }

    /// Replace an arena with records built from pre-formatted canonical JSON
    /// text, wrapping non-resource errors with arena and input ordinal context.
    pub fn set_canonical_arena<I>(
        &mut self,
        ctx: &DecodeContext<'_>,
        name: impl AsRef<str>,
        records: I,
    ) -> Result<(), NativeConvertError>
    where
        I: IntoIterator<Item = Result<(crate::ids::Identity, String, usize), NativeConvertError>>,
    {
        let arena = name.as_ref();
        let name = arena_name(arena)?;
        let mut stored = Vec::new();
        for (ordinal, item) in records.into_iter().enumerate() {
            let record = item.and_then(|(id, json, depth)| {
                NativeRecord::from_canonical_identity(ctx, id, json, depth)
            });
            match record {
                Ok(record) => stored.push(record),
                Err(source) if source.resource_limit().is_some() => {
                    return Err(source);
                }
                Err(source) => {
                    return Err(NativeConvertError::Arena {
                        arena: arena.to_owned(),
                        source: Box::new(NativeConvertError::WriteRecord {
                            ordinal,
                            source: Box::new(source),
                        }),
                    });
                }
            }
        }
        sort_records(&mut stored);
        self.arenas.insert(name, stored);
        Ok(())
    }

    /// Replace an arena with pre-built canonical [`NativeRecord`]s, sorted in
    /// canonical identity order (preserving input order for equal identities).
    pub fn set_arena_records(
        &mut self,
        name: impl AsRef<str>,
        mut records: Vec<NativeRecord>,
    ) -> Result<(), NativeConvertError> {
        let name = arena_name(name.as_ref())?;
        sort_records(&mut records);
        self.arenas.insert(name, records);
        Ok(())
    }

    /// Admit an arena through a codec-owned collection constructor.
    pub fn arena_as_collection<T, C>(&self, name: &str) -> Result<C, NativeConvertError>
    where
        T: DeserializeOwned,
        C: TryFrom<Vec<T>, Error = NativeConvertError>,
    {
        C::try_from(self.arena_as(name)?)
    }

    /// Admits a typed collection under the caller's decode session limits.
    pub fn arena_as_collection_for_decode<T, C>(
        &self,
        ctx: &DecodeContext<'_>,
        name: &str,
    ) -> Result<C, NativeConvertError>
    where
        T: DeserializeOwned,
        C: TryFrom<Vec<T>, Error = NativeConvertError>,
    {
        C::try_from(self.arena_as_for_decode(ctx, name)?)
    }

    /// Deserialize an arena into codec-owned typed records.
    pub fn arena_as<T: DeserializeOwned>(&self, name: &str) -> Result<Vec<T>, NativeConvertError> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)?;
        self.arena_as_for_decode(&ctx, name)
    }

    /// Deserialize one arena with admission before each retained typed copy.
    pub fn arena_as_for_decode<T: DeserializeOwned>(
        &self,
        ctx: &DecodeContext<'_>,
        name: &str,
    ) -> Result<Vec<T>, NativeConvertError> {
        let mut typed = Vec::new();
        if let Some((arena, records)) = self.arenas.get_key_value(name) {
            for record in records {
                typed.push(read_record(ctx, arena.as_str(), record)?);
            }
        }
        Ok(typed)
    }

    /// Deserialize independent records on workers. Admission and errors
    /// follow arena order. Deserialization must be repeatable.
    pub fn arena_as_for_decode_par<T: DeserializeOwned + Send>(
        &self,
        ctx: &DecodeContext<'_>,
        name: &str,
    ) -> Result<Vec<T>, NativeConvertError> {
        self.arena_as_on(ctx, name, cadmpeg_core::parallelism())
    }

    fn arena_as_on<T: DeserializeOwned + Send>(
        &self,
        ctx: &DecodeContext<'_>,
        name: &str,
        workers: usize,
    ) -> Result<Vec<T>, NativeConvertError> {
        const ROWS: usize = 64;
        const BYTES: usize = 256 << 10;
        let Some(records) = self.arenas.get(name) else {
            return Ok(Vec::new());
        };
        if workers <= 1
            || records.len() < const { 2 * ROWS }
            || cfg!(target_arch = "wasm32")
            || privacy::capturing()
        {
            return self.arena_as_for_decode(ctx, name);
        }

        let chunks = cadmpeg_core::parallelism::weighted_runs(
            records.iter().map(NativeRecord::text_len),
            ROWS,
            BYTES,
        );
        let checkpoint = ctx.checkpoint();
        let workers = workers.min(chunks.len());
        let mut typed = Vec::new();
        cadmpeg_core::parallelism::stream(
            chunks.len(),
            workers,
            cadmpeg_core::parallelism::Window {
                items: workers.checked_mul(2).unwrap_or(workers),
                weight: 32 << 20,
            },
            |at| {
                let rows = &records[chunks[at].clone()];
                let bytes = rows
                    .iter()
                    .try_fold(0_usize, |acc, row| acc.checked_add(row.text_len()))?;
                let arena = cadmpeg_core::decode::DecodeArena::new();
                let local = checkpoint.resume(&arena);
                let values = rows
                    .iter()
                    .map(|row| row.to_typed::<T>(&local))
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                let weight = bytes.checked_add(std::mem::size_of_val(values.as_slice()))?;
                Some((values, local.take_trace(), weight))
            },
            |result| result.as_ref().map_or(0, |(_, _, weight)| *weight),
            |_, result| {
                let Some((values, trace, _)) = result else {
                    return false;
                };
                if !ctx.accept_trace(&trace) {
                    return false;
                }
                typed.extend(values);
                true
            },
        );
        for record in &records[typed.len()..] {
            typed.push(read_record(ctx, name, record)?);
        }
        Ok(typed)
    }

    /// Deserialize an arena into codec-owned typed records one at a time.
    ///
    /// A record is parsed only when the iterator is advanced onto it, so a
    /// caller that consumes and releases each one — reshaping an arena, or
    /// reducing it for hashing — never holds the typed population alongside
    /// whatever it produces from it.
    pub fn arena_iter_as<'a, T: DeserializeOwned + 'a>(
        &'a self,
        name: &str,
    ) -> impl Iterator<Item = Result<T, NativeConvertError>> + 'a {
        self.arenas
            .get_key_value(name)
            .into_iter()
            .flat_map(|(name, records)| {
                records.iter().map(move |record| {
                    let arena = cadmpeg_core::decode::DecodeArena::new();
                    let policy = cadmpeg_core::decode::DecodePolicy::default();
                    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)?;
                    read_record(&ctx, name.as_str(), record)
                })
            })
    }

    /// Reads typed records lazily under the caller's decode session limits.
    pub fn arena_iter_as_for_decode<'a, T: DeserializeOwned + 'a>(
        &'a self,
        ctx: &'a DecodeContext<'_>,
        name: &str,
    ) -> impl Iterator<Item = Result<T, NativeConvertError>> + 'a {
        self.arena_iter_as_for_decode_fast(ctx, name, |_| None)
    }

    /// Reads typed records lazily under the caller's decode session limits,
    /// trying `fast` on each record's canonical JSON text before falling back
    /// to `serde_json`.
    pub fn arena_iter_as_for_decode_fast<'a, T, F>(
        &'a self,
        ctx: &'a DecodeContext<'_>,
        name: &str,
        fast: F,
    ) -> impl Iterator<Item = Result<T, NativeConvertError>> + 'a
    where
        T: DeserializeOwned + 'a,
        F: Fn(&str) -> Option<T> + Copy + 'a,
    {
        self.arenas
            .get_key_value(name)
            .into_iter()
            .flat_map(move |(arena, records)| {
                records
                    .iter()
                    .map(move |record| in_arena(arena.as_str(), record.to_typed_fast(ctx, fast)))
            })
    }
}

pub(crate) struct SortedNative<'a>(
    BTreeMap<&'a CodecId, BTreeMap<&'a NonBlankString, Vec<&'a NativeRecord>>>,
);

impl Serialize for SortedNative<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        struct SortedNamespace<'a>(&'a BTreeMap<&'a NonBlankString, Vec<&'a NativeRecord>>);
        impl Serialize for SortedNamespace<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(Some(self.0.len()))?;
                for (name, records) in self.0 {
                    map.serialize_entry(name, &ParallelNativeRefArena(records))?;
                }
                map.end()
            }
        }
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (codec, arenas) in &self.0 {
            map.serialize_entry(codec, &SortedNamespace(arenas))?;
        }
        map.end()
    }
}

/// The right to read and write one format's native namespace.
///
/// [`Codec`](crate::codec::Codec) and [`Encoder`](crate::codec::write::Encoder)
/// mint the token of the backend they wrap and pass it to each backend method
/// that reads or writes a document.
///
/// ```compile_fail,E0624
/// use cadmpeg_ir::native::NativeToken;
/// let _ = NativeToken::new(cadmpeg_ir::format_id!("step"));
/// ```
///
/// ```compile_fail,E0451
/// use cadmpeg_ir::native::NativeToken;
/// let _ = NativeToken { format: cadmpeg_ir::format_id!("step") };
/// ```
///
/// The map of all namespaces is private to this crate.
///
/// ```compile_fail,E0616
/// let ir = cadmpeg_ir::CadIr::empty();
/// let _ = &ir.native.0;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeToken {
    format: FormatId,
}

impl NativeToken {
    pub(crate) const fn new(format: FormatId) -> Self {
        Self { format }
    }

    /// The format whose namespace this token opens.
    #[must_use]
    pub const fn format(self) -> FormatId {
        self.format
    }
}

/// Native records grouped by the codec id of their namespace.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct Native(
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub(crate)  BTreeMap<CodecId, NativeNamespace>,
);

impl Native {
    /// The namespace of the token's format.
    pub fn own(&self, token: NativeToken) -> Option<&NativeNamespace> {
        self.0.get(token.format.as_str())
    }

    /// The namespace of the token's format, created where it is absent.
    pub fn own_mut(&mut self, token: NativeToken) -> &mut NativeNamespace {
        self.0.entry(token.format.codec()).or_default()
    }

    /// The namespace of the token's format, where the document holds it.
    pub fn own_get_mut(&mut self, token: NativeToken) -> Option<&mut NativeNamespace> {
        self.0.get_mut(token.format.as_str())
    }

    /// Removes and returns the namespace of the token's format.
    pub fn own_remove(&mut self, token: NativeToken) -> Option<NativeNamespace> {
        self.0.remove(token.format.as_str())
    }

    /// Removes the namespace of the token's format when it holds no arenas.
    pub fn remove_if_empty(&mut self, token: NativeToken) {
        if self
            .own(token)
            .is_some_and(|namespace| namespace.arenas().is_empty())
        {
            self.own_remove(token);
        }
    }

    /// The namespace of any format, for code that is not a codec.
    #[doc(hidden)]
    pub fn namespace_any(&self, format: &str) -> Option<&NativeNamespace> {
        self.0.get(format)
    }

    /// The namespace of any format, created where it is absent, for code that
    /// is not a codec.
    #[doc(hidden)]
    pub fn namespace_any_mut(&mut self, format: CodecId) -> &mut NativeNamespace {
        self.0.entry(format).or_default()
    }

    /// Every namespace in order of codec id, for code that is not a codec.
    #[doc(hidden)]
    pub fn iter_any(&self) -> impl Iterator<Item = (&str, &NativeNamespace)> {
        self.0
            .iter()
            .map(|(codec, namespace)| (codec.as_str(), namespace))
    }

    /// Whether the document holds no namespace.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn is_finalized(&self) -> bool {
        self.0.values().all(|namespace| {
            namespace
                .arenas
                .values()
                .all(|records| records.windows(2).all(|pair| pair[0].id() <= pair[1].id()))
        })
    }

    pub(crate) fn sorted(&self) -> SortedNative<'_> {
        SortedNative(
            self.0
                .iter()
                .map(|(codec, namespace)| {
                    let arenas = namespace
                        .arenas
                        .iter()
                        .map(|(arena, records)| {
                            let mut refs: Vec<&NativeRecord> = records.iter().collect();
                            if !records.windows(2).all(|pair| pair[0].id() <= pair[1].id()) {
                                refs.sort_by(|left, right| left.id().cmp(right.id()));
                            }
                            (arena, refs)
                        })
                        .collect();
                    (codec, arenas)
                })
                .collect(),
        )
    }

    pub(crate) fn unordered_arena(&self) -> Option<String> {
        self.0.iter().find_map(|(format, namespace)| {
            namespace.arenas.iter().find_map(|(arena, records)| {
                (!records.windows(2).all(|pair| pair[0].id() < pair[1].id()))
                    .then(|| format!("{format}.{arena}"))
            })
        })
    }

    pub(crate) fn repeated_ids(
        &mut self,
        differing: crate::arenas::DifferingCopies,
    ) -> Vec<crate::arenas::RepeatedId> {
        let mut repeated = Vec::new();
        for (format, namespace) in &mut self.0 {
            for (arena, records) in &mut namespace.arenas {
                crate::arenas::drop_repeated_copies(
                    records,
                    NativeRecord::id,
                    &crate::arenas::Arena::Native {
                        codec: format.as_str().to_owned(),
                        arena: arena.as_str().to_owned(),
                    },
                    differing,
                    &mut repeated,
                );
            }
        }
        repeated
    }

    pub(crate) fn id_at(&self, codec: &str, arena: &str, index: usize) -> Option<String> {
        let records = self.0.get(codec)?.arenas.get(arena)?;
        records.get(index).map(|record| record.id().to_owned())
    }

    pub(crate) fn record_text(&self, codec: &str, arena: &str, id: &str) -> Option<String> {
        let records = self.0.get(codec)?.arenas.get(arena)?;
        let start = records.partition_point(|record| record.id() < id);
        let copies: Vec<&NativeRecord> = records[start..]
            .iter()
            .take_while(|record| record.id() == id)
            .collect();
        (!copies.is_empty()).then(|| crate::arenas::record_text(&copies))
    }

    pub(crate) fn remove_records(&mut self, codec: &str, arena: &str, id: &str) -> usize {
        let Some(records) = self
            .0
            .get_mut(codec)
            .and_then(|namespace| namespace.arenas.get_mut(arena))
        else {
            return 0;
        };
        let start = records.partition_point(|record| record.id() < id);
        let count = records[start..]
            .iter()
            .take_while(|record| record.id() == id)
            .count();
        let Some(end) = start.checked_add(count) else {
            return 0;
        };
        records.drain(start..end);
        count
    }

    fn records(&self, arena: &crate::arenas::Arena, id: &str) -> &[NativeRecord] {
        let crate::arenas::Arena::Native { codec, arena } = arena else {
            return &[];
        };
        let Some(records) = self
            .0
            .get(codec.as_str())
            .and_then(|namespace| namespace.arenas.get(arena.as_str()))
        else {
            return &[];
        };
        let start = records.partition_point(|record| record.id() < id);
        let length = records[start..]
            .iter()
            .take_while(|record| record.id() == id)
            .count();
        start
            .checked_add(length)
            .map_or(&[][..], |end| &records[start..end])
    }

    pub(crate) fn holder(
        &self,
        arena: &crate::arenas::Arena,
        id: &str,
        gone: &std::collections::BTreeSet<String>,
    ) -> Option<crate::arenas::Holder> {
        let names: Vec<(String, String)> = self
            .records(arena, id)
            .iter()
            .filter_map(|record| {
                crate::arenas::Holder::of(arena, id, record, |text| {
                    gone.get(text).map(String::as_str)
                })
            })
            .flat_map(|holder| holder.names)
            .collect();
        (!names.is_empty()).then(|| crate::arenas::Holder {
            arena: arena.clone(),
            id: id.to_owned(),
            names,
        })
    }

    pub(crate) fn remove_ids(
        &mut self,
        arena: &crate::arenas::Arena,
        ids: &std::collections::BTreeSet<String>,
    ) -> BTreeMap<String, usize> {
        let mut removed = BTreeMap::new();
        let crate::arenas::Arena::Native { codec, arena } = arena else {
            return removed;
        };
        let Some(records) = self
            .0
            .get_mut(codec.as_str())
            .and_then(|namespace| namespace.arenas.get_mut(arena.as_str()))
        else {
            return removed;
        };
        records.retain(|record| {
            if ids.contains(record.id()) {
                let entry = removed.entry(record.id().to_owned()).or_insert(0_usize);
                if let Some(next) = entry.checked_add(1) {
                    *entry = next;
                }
                false
            } else {
                true
            }
        });
        removed
    }

    #[doc(hidden)]
    pub fn finalize(&mut self) {
        for namespace in self.0.values_mut() {
            for records in namespace.arenas.values_mut() {
                sort_records(records);
            }
        }
    }

    /// Return one count for each non-empty native arena.
    pub fn loss_counts(&self) -> Vec<LossCount> {
        self.0
            .iter()
            .flat_map(|(format, namespace)| {
                namespace.arenas.iter().filter_map(move |(kind, records)| {
                    let count = NonZeroUsize::new(records.len())?;
                    Some(LossCount {
                        format: format.to_string(),
                        kind: kind.as_str().to_owned(),
                        count,
                    })
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod parallel_tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    #[test]
    fn native_arena_reads_keep_privacy_probes_on_the_collecting_thread() {
        #[derive(Deserialize)]
        enum Kind {
            Line,
        }
        #[derive(Deserialize)]
        struct Row {
            #[serde(rename = "kind")]
            _kind: Kind,
        }

        let rows: Vec<_> = (0..256)
            .map(|at| {
                cadmpeg_core::json!({
                    "id": format!("test:model:item#{at:04}"), "kind": "Line",
                })
            })
            .collect();
        let mut ns = NativeNamespace::default();
        ns.set_arena(&test_ctx(), "items", &rows).unwrap();
        let capture = |limit| {
            privacy::collect(limit, || {
                let values = ns.arena_as_on::<Row>(&test_ctx(), "items", 4)?;
                assert_eq!(values.len(), rows.len());
                Ok(())
            })
        };
        assert_eq!(capture(rows.len()).unwrap().len(), rows.len());
        assert!(capture(rows.len() - 1).is_err());
    }

    #[test]
    fn native_arena_reads_replay_depth_and_the_first_bad_row_in_order() {
        #[derive(Debug, Deserialize, PartialEq)]
        struct Row {
            id: String,
            number: u32,
        }

        let mut ns = NativeNamespace::default();
        let mut rows: Vec<_> = (0..260)
            .map(|at| {
                cadmpeg_core::json!({
                    "id": format!("test:model:item#{at:04}"), "number": at,
                })
            })
            .collect();
        rows[149]["nested"] = cadmpeg_core::json!([[[1]]]);
        let read = |ns: &NativeNamespace, workers, depth| {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::default();
            policy.limits.max_recursion_depth = depth;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let result = ns
                .arena_as_on::<Row>(&ctx, "items", workers)
                .map_err(|err| err.to_string());
            (
                result,
                ctx.resource_refusal(),
                ctx.nesting_headroom(),
                ctx.retained_bytes_available(),
            )
        };
        ns.set_arena(&test_ctx(), "items", &rows).unwrap();
        let serial = read(&ns, 1, 16);
        assert_eq!(serial.0.as_ref().unwrap()[149].number, 149);
        assert_eq!(serial, read(&ns, 4, 16));
        assert_eq!(
            serial.0.unwrap(),
            ns.arena_as_for_decode_par::<Row>(&test_ctx(), "items")
                .unwrap()
        );
        assert!(ns
            .arena_as_for_decode_par::<Row>(&test_ctx(), "absent")
            .unwrap()
            .is_empty());
        let refused = read(&ns, 1, 2);
        assert!(refused.1.is_some());
        assert_eq!(refused, read(&ns, 4, 2));
        rows[130]["number"] = Value::Null;
        ns.set_arena(&test_ctx(), "items", &rows).unwrap();
        let bad = read(&ns, 1, 2);
        assert!(bad.0.as_ref().unwrap_err().contains("0130"));
        assert!(bad.1.is_none());
        assert_eq!(bad, read(&ns, 4, 2));
    }

    #[test]
    fn native_arena_admits_in_order_before_replacing_records() {
        let mut values = vec![
            cadmpeg_core::json!({"id": "test:model:item#z", "nested": [[[]]]}),
            cadmpeg_core::json!({"id": "test:model:item#a", "nested": [{"x":1}]}),
            cadmpeg_core::json!({"id": "test:model:item#a", "nested": []}),
            cadmpeg_core::json!({"id": "test:model:item#m", "nested": 3}),
        ];
        let run = |workers, chunk, depth, bytes, input: &[Value]| {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::default();
            policy.limits.max_recursion_depth = depth;
            policy.limits.max_retained_bytes = bytes;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let mut ns = NativeNamespace::default();
            let schedule = Schedule::at_once(workers);
            let result = ns.set_arena_forked(&ctx, schedule, "items", input, chunk);
            (
                ns,
                result.map_err(|e| e.to_string()),
                ctx.resource_refusal(),
                ctx.retained_bytes_available(),
            )
        };
        for (depth, bytes) in [(256, 4096), (2, 4096), (256, 60)] {
            let serial = run(1, 1, depth, bytes, &values);
            for chunk in 1..=5 {
                assert_eq!(serial, run(4, chunk, depth, bytes, &values));
            }
            assert_eq!(serial.2.is_some(), depth == 2 || bytes == 60);
        }
        let (ns, stored, ..) = run(4, 1, 256, 4096, &values);
        assert_eq!(stored, Ok(()));
        let records = &ns.arenas()["items"];
        assert_eq!(
            records[0].field("nested"),
            Some(values[1]["nested"].clone())
        );
        for record in records {
            assert_eq!(
                record.nesting(),
                crate::json_text::pretty::compact_nesting(&record.full_text())
            );
        }
        values[3] = Value::Null;
        let serial = run(1, 1, 256, 4096, &values);
        assert!(serial.1.is_err() && serial.2.is_none());
        for chunk in 1..=5 {
            assert_eq!(serial, run(4, chunk, 256, 4096, &values));
        }
    }

    #[test]
    fn parallel_native_and_sorted_native_json_byte_identical_1t_vs_16t() {
        struct SerializationShim<'a> {
            records: &'a [NativeRecord],
            heavy: bool,
            workers: usize,
        }
        impl Serialize for SerializationShim<'_> {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                if self.heavy {
                    crate::arena_records::heavy_records_for_test(self.records, s, self.workers)
                } else {
                    crate::arena_records::records_with_standard_for_test(
                        self.records,
                        s,
                        self.workers,
                    )
                }
            }
        }

        let mut ns = NativeNamespace::default();
        let payload = "x".repeat(48 * 1024);
        let heavy_rows: Vec<_> = (0..8)
            .map(|idx| cadmpeg_core::json!({"id": format!("test:model:state#{idx:04}"), "payload": payload}))
            .collect();
        ns.set_arena(&test_ctx(), "states", &heavy_rows).unwrap();
        let small_rows: Vec<_> = (0..300)
            .map(|idx| cadmpeg_core::json!({"id": format!("test:model:item#{idx:04}"), "n": idx}))
            .collect();
        ns.set_arena(&test_ctx(), "items", &small_rows).unwrap();

        let ns_json = serde_json::to_string(&ns).unwrap();
        let states_1t = serde_json::to_string(&SerializationShim {
            records: &ns.arenas()["states"],
            heavy: true,
            workers: 1,
        })
        .unwrap();
        let states_16t = serde_json::to_string(&SerializationShim {
            records: &ns.arenas()["states"],
            heavy: true,
            workers: 16,
        })
        .unwrap();
        assert_eq!(states_1t, states_16t);

        let items_1t = serde_json::to_string(&SerializationShim {
            records: &ns.arenas()["items"],
            heavy: false,
            workers: 1,
        })
        .unwrap();
        let items_16t = serde_json::to_string(&SerializationShim {
            records: &ns.arenas()["items"],
            heavy: false,
            workers: 16,
        })
        .unwrap();
        assert_eq!(items_1t, items_16t);
        assert!(ns_json.contains(&states_1t) && ns_json.contains(&items_1t));

        let mut sorted = BTreeMap::new();
        let mut arena_map = BTreeMap::new();
        let states_name = NonBlankString::new("states".to_owned()).unwrap();
        let items_name = NonBlankString::new("items".to_owned()).unwrap();
        arena_map.insert(&states_name, ns.arenas()["states"].iter().collect());
        arena_map.insert(&items_name, ns.arenas()["items"].iter().collect());
        let codec_id = CodecId::new("test".to_owned()).unwrap();
        sorted.insert(&codec_id, arena_map);
        let sorted_json = serde_json::to_string(&SortedNative(sorted)).unwrap();
        let mut wrapped = BTreeMap::new();
        wrapped.insert(&codec_id, &ns);
        assert_eq!(sorted_json, serde_json::to_string(&wrapped).unwrap());
    }

    #[test]
    fn native_arena_serializes_once_without_cloning_and_refuses_retained_limit() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use cadmpeg_core::decode::ResourceDimension;
        use serde::ser::SerializeMap;

        struct PanicOnClone<'a> {
            id: &'static str,
            visits: &'a AtomicUsize,
        }

        impl Clone for PanicOnClone<'_> {
            fn clone(&self) -> Self {
                panic!("native record serialization must not clone inputs");
            }
        }

        impl Serialize for PanicOnClone<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.visits.fetch_add(1, Ordering::SeqCst);
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("id", self.id)?;
                map.serialize_entry("payload", "retained")?;
                map.end()
            }
        }

        let make_ctx = |max_retained_bytes| {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::service();
            policy.limits.max_retained_bytes = max_retained_bytes;
            (arena, policy)
        };
        let assert_refused = |err: NativeConvertError| {
            let CodecError::ResourceLimit(limit) = CodecError::from(err) else {
                panic!("expected ResourceLimit refusal");
            };
            assert_eq!(limit.dimension, ResourceDimension::RetainedBytes);
            assert_eq!(limit.operation, "serialize native record");
        };

        let sample_len =
            u64::try_from(br#"{"id":"test:native:record#00","payload":"retained"}"#.len())
                .expect("fixture length fits in u64");
        let ids = [
            "test:native:record#00",
            "test:native:record#01",
            "test:native:record#02",
            "test:native:record#03",
            "test:native:record#04",
        ];

        // 1. arena_from: single pass, no clone, refuses 1 byte short.
        let serial_visits: Vec<AtomicUsize> =
            ids[..3].iter().map(|_| AtomicUsize::new(0)).collect();
        let serial_records: Vec<PanicOnClone<'_>> = ids[..3]
            .iter()
            .zip(&serial_visits)
            .map(|(&id, visits)| PanicOnClone { id, visits })
            .collect();
        let total_3 = sample_len * 3;
        let (arena, policy) = make_ctx(total_3);
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let built =
            arena_from(&ctx, serial_records.iter().map(Ok::<_, NativeConvertError>)).unwrap();
        assert_eq!(built.len(), 3);
        assert!(serial_visits.iter().all(|v| v.load(Ordering::SeqCst) == 1));

        let (arena, policy) = make_ctx(total_3 - 1);
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        assert_refused(
            arena_from(&ctx, serial_records.iter().map(Ok::<_, NativeConvertError>)).unwrap_err(),
        );
        assert!(serial_visits.iter().all(|v| v.load(Ordering::SeqCst) == 2));

        // 2. NativeNamespace::set_arena: single pass, no clone, refuses 1 byte short.
        let set_visits: Vec<AtomicUsize> = ids[..3].iter().map(|_| AtomicUsize::new(0)).collect();
        let set_records: Vec<PanicOnClone<'_>> = ids[..3]
            .iter()
            .zip(&set_visits)
            .map(|(&id, visits)| PanicOnClone { id, visits })
            .collect();
        let (arena, policy) = make_ctx(total_3);
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut ns = NativeNamespace::default();
        ns.set_arena(&ctx, "items", &set_records).unwrap();
        assert_eq!(ns.arenas()["items"].len(), 3);
        assert!(set_visits.iter().all(|v| v.load(Ordering::SeqCst) == 1));

        let (arena, policy) = make_ctx(total_3 - 1);
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        assert_refused(ns.set_arena(&ctx, "items", &set_records).unwrap_err());
        assert!(set_visits.iter().all(|v| v.load(Ordering::SeqCst) == 2));

        // 3. NativeNamespace::set_arena_forked (multi-record chunked): single pass with room to
        //    spare, no clone, takes the exact limit, refuses 1 byte short.
        let forked_visits: Vec<AtomicUsize> = ids.iter().map(|_| AtomicUsize::new(0)).collect();
        let forked_records: Vec<PanicOnClone<'_>> = ids
            .iter()
            .zip(&forked_visits)
            .map(|(&id, visits)| PanicOnClone { id, visits })
            .collect();
        let (arena, policy) = make_ctx(DecodePolicy::service().limits.max_retained_bytes);
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut ns = NativeNamespace::default();
        ns.set_arena_forked(&ctx, Schedule::at_once(4), "items", &forked_records, 2)
            .unwrap();
        assert_eq!(ns.arenas()["items"].len(), 5);
        assert!(forked_visits.iter().all(|v| v.load(Ordering::SeqCst) == 1));

        // Forks that run at once share what the limit leaves. At the exact limit one of them can
        // be refused, and its records are then serialized again on the context itself.
        let total_5 = sample_len * 5;
        let (arena, policy) = make_ctx(total_5);
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut ns = NativeNamespace::default();
        ns.set_arena_forked(&ctx, Schedule::at_once(4), "items", &forked_records, 2)
            .unwrap();
        assert_eq!(ns.arenas()["items"].len(), 5);

        let (arena, policy) = make_ctx(total_5 - 1);
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        assert_refused(
            ns.set_arena_forked(&ctx, Schedule::at_once(4), "items", &forked_records, 2)
                .unwrap_err(),
        );
    }
}
