// SPDX-License-Identifier: Apache-2.0
//! Source-format namespaces retained outside the format-neutral model.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::num::NonZeroUsize;

use crate::codec::FormatId;
use crate::report::check::{Check, Finding, RuleName};
use crate::report::Severity;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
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
/// Native enum classification for privacy projection.
#[doc(hidden)]
pub mod privacy;
pub(crate) mod replay;
pub(crate) mod view;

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

/// Deepest container chain one native record field may hold.
///
/// Every descent of a stored field recurses: a typed or value read of the
/// stored text lifts the parser's limit, [`replay::emit`] starts one parse
/// per container, and `canon::CanonText` enters one frame per container.
/// The bound is therefore stated where a field enters the record, so every
/// reader of a constructed record is already inside it.
/// It bounds stored text in memory and is deeper than any field a CADIR
/// document holds, so every such field is read back. A document holds a
/// native record at its fifth level, and the decode wrapper gives up a record
/// that passes the document's 128 levels (§2.5).
// resource-cap: MAX_NATIVE_NESTING_DEPTH = 1
const MAX_NATIVE_NESTING_DEPTH: usize = 256;

/// The text every refusal of [`MAX_NATIVE_NESTING_DEPTH`] carries.
///
/// The write path, the replay path and the constructor all answer to one
/// number, so they say the same thing when they refuse.
fn nests_too_deep_message() -> String {
    format!("native value nests deeper than {MAX_NATIVE_NESTING_DEPTH} containers")
}

/// Maximum container depth and value depth of a JSON record.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Nesting {
    pub(crate) containers: usize,
    pub(crate) levels: usize,
}

impl Nesting {
    fn field(&mut self, value: &Value) -> bool {
        let mut pending = Vec::new();
        push_container(&mut pending, value, 2);
        while let Some((value, depth)) = pending.pop() {
            if depth > MAX_NATIVE_NESTING_DEPTH + 1 {
                return false;
            }
            self.containers = self.containers.max(depth);
            let nonempty = match value {
                Value::Array(items) => {
                    for item in items {
                        push_container(&mut pending, item, depth + 1);
                    }
                    !items.is_empty()
                }
                Value::Object(entries) => {
                    for entry in entries.values() {
                        push_container(&mut pending, entry, depth + 1);
                    }
                    !entries.is_empty()
                }
                _ => false,
            };
            self.levels = self.levels.max(depth + usize::from(nonempty));
        }
        true
    }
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

/// Records `value` at `depth` when it is a container.
fn push_container<'a>(pending: &mut Vec<(&'a Value, usize)>, value: &'a Value, depth: usize) {
    if matches!(value, Value::Array(_) | Value::Object(_)) {
        pending.push((value, depth));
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

/// The codec id that names the native namespace `format`.
pub(crate) fn namespace_codec(format: &str) -> Result<CodecId, NativeConvertError> {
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
    /// `summary` names what the codec read.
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
        Ok(Finding {
            check: Check::NativeLinks,
            rule,
            severity: Severity::Error,
            message: format!("{summary}: {self}"),
            entity: None,
            related: Vec::new(),
        })
    }

    fn resource_limit(&self) -> Option<cadmpeg_core::decode::ResourceLimit> {
        match self {
            Self::Resource(cadmpeg_core::CodecError::ResourceLimit(limit)) => Some(*limit),
            Self::WriteRecord { source, .. } | Self::Arena { source, .. } => {
                source.resource_limit()
            }
            _ => None,
        }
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
    /// This field as the value a record stores.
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
    /// Globally unique record identity, serialized as the leading `id` member.
    id: crate::ids::Identity,
    /// Canonical compact JSON object text of the codec-owned fields in key
    /// order. The leading `id` member is left out when it is the identity
    /// written without escapes, which [`Self::full_text`] writes back; an
    /// identity that needs escapes stays in the text as stored.
    text: Box<str>,
    /// The read depth and two measured depths fit in one word even on
    /// 32-bit targets. Preformatted records supply their own read depth.
    depth: usize,
}

impl NativeRecord {
    const DEPTH_BITS: u32 = (MAX_NATIVE_NESTING_DEPTH + 2).ilog2() + 1;
    const DEPTH_MASK: usize = (1 << Self::DEPTH_BITS) - 1;

    fn stored(id: crate::ids::Identity, text: Box<str>, depth: usize, nesting: Nesting) -> Self {
        // Only preformatted text outside its declared bound can exceed
        // the cache. Keep its original read depth and walk it on demand.
        let depth = if nesting.levels <= Self::DEPTH_MASK {
            depth
                | (nesting.containers << Self::DEPTH_BITS)
                | (nesting.levels << (2 * Self::DEPTH_BITS))
        } else {
            depth
        };
        Self { id, text, depth }
    }

    pub(crate) fn nesting(&self) -> Nesting {
        let levels = self.depth >> (2 * Self::DEPTH_BITS);
        if levels == 0 {
            return crate::hash::compact_nesting(&self.full_text());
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
        Self::stored(id, text, 1 + usize::from(has_list), nesting)
    }

    /// Build a record by serializing one codec-owned typed record.
    ///
    /// The canonical serializer admits what the plain value serializer does
    /// not: a NaN or infinite number is refused by its member path, object
    /// keys must be distinct, and a `RawValue` payload is read through
    /// one-container replay rather than a recursion-limited parse.
    #[cfg(test)]
    pub(crate) fn from_typed<T: Serialize>(record: &T) -> Result<Self, NativeConvertError> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::default();
        // Format-boundary fixtures admit the record root and every allowed field container.
        policy.limits.max_recursion_depth = u64_from_index(MAX_NATIVE_NESTING_DEPTH + 1);
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)?;
        Self::from_typed_for_decode(&ctx, record)
    }

    /// Build a record the decoded document keeps, retaining its text.
    fn from_typed_for_decode<T: Serialize>(
        ctx: &DecodeContext<'_>,
        record: &T,
    ) -> Result<Self, NativeConvertError> {
        let record = Self::canonical(ctx, record)?;
        ctx.retain_bytes(u64_from_index(record.text_len()), "serialize native record")?;
        Ok(record)
    }

    /// Build a record under the caller's depth account without retaining it.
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
            if out.capacity() > 64 * 1024 {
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

    /// Length of the canonical record text [`Self::full_text`] writes.
    pub(crate) fn text_len(&self) -> usize {
        match self.text.strip_prefix('{') {
            Some(fields) if !self.text.starts_with(ID_MEMBER) => {
                ID_MEMBER.len()
                    + self.id.as_str().len()
                    + 2
                    + usize::from(fields != "}")
                    + fields.len()
            }
            _ => self.text.len(),
        }
    }

    /// The parts of [`Self::full_text`] without a copy: the identity where
    /// the stored text leaves out the `id` member, and the stored text after
    /// its opening brace; otherwise no identity and the whole stored text.
    pub(crate) fn format_parts(&self) -> (Option<&str>, &str) {
        match self.text.strip_prefix('{') {
            Some(fields) if !self.text.starts_with(ID_MEMBER) => (Some(self.id.as_str()), fields),
            _ => (None, &self.text),
        }
    }

    /// The canonical compact JSON object text: `id` first, then the
    /// codec-owned fields in key order.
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

    /// Rewrite native identity fields through their typed owner's field walk.
    pub fn rewrite_fields<T, F>(
        &self,
        ctx: &DecodeContext<'_>,
        map: F,
    ) -> Result<Map<String, Value>, NativeConvertError>
    where
        T: crate::schema::rewrite::typed::RewriteIdentities,
        F: FnMut(&str) -> Result<String, cadmpeg_core::CodecError>,
    {
        let mut fields = self.fields()?;
        fields.insert("id".to_owned(), Value::String(self.id.as_str().to_owned()));
        let mut value = Value::Object(fields);
        let mut identities = crate::schema::rewrite::typed::IdentityMap::new(map);
        T::rewrite_native_value(ctx, &mut value, &mut identities)?;
        identities.finish()?;
        let Value::Object(mut fields) = value else {
            return Err(
                cadmpeg_core::CodecError::malformed("native record must be an object").into(),
            );
        };
        fields.remove("id");
        Ok(fields)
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

    /// Cheap text check before parsing `self.text` for `name`: canonical
    /// compact JSON renders any unescaped ASCII key literally as `"name":`.
    fn may_hold_field(&self, name: &str) -> bool {
        let plain_ascii = name
            .bytes()
            .all(|byte| (0x20..=0x7e).contains(&byte) && byte != b'"' && byte != b'\\');
        if !plain_ascii {
            return true;
        }
        if name.len() <= 64 {
            let mut needle = [0_u8; 67];
            needle[0] = b'"';
            needle[1..=name.len()].copy_from_slice(name.as_bytes());
            needle[name.len() + 1] = b'"';
            needle[name.len() + 2] = b':';
            if let Ok(needle) = std::str::from_utf8(&needle[..name.len() + 3]) {
                return self.text.contains(needle);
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
        if depth == 0 || depth > MAX_NATIVE_NESTING_DEPTH + 1 {
            return Err(NativeConvertError::NonObject);
        }
        check_depth(ctx, depth)?;
        ctx.retain_bytes(u64_from_index(json.len()), "serialize native record")?;
        let nesting = crate::hash::compact_nesting(&json);
        if let Some(end) = plain_id_end(&id, &json) {
            json = fields_text(&json, end);
        }
        Ok(Self::stored(id, json.into_boxed_str(), depth, nesting))
    }

    /// Deserialize the codec-owned record straight from its stored text.
    ///
    /// The read holds one frame of the caller's depth account per container
    /// level of the stored text, the record's own object included. A refused
    /// field states the message without the text position the parser appends.
    fn to_typed<T: DeserializeOwned>(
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

/// Enter and release `depth` nesting frames on `ctx` without heap allocation
/// for common shallow records.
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
            let mut frames = Vec::with_capacity(depth);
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
    if !needs_escape(text) {
        out.push('"');
        out.push_str(text);
        out.push('"');
        return;
    }
    push_json_str_escaped(out, text);
}

#[cold]
#[inline(never)]
fn push_json_str_escaped(out: &mut String, text: &str) {
    out.push('"');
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
                out.push_str(&text[start..i]);
                let hi = b >> 4;
                let lo = b & 0x0f;
                let hex = |n: u8| char::from(if n < 10 { b'0' + n } else { b'a' + (n - 10) });
                out.push_str("\\u00");
                out.push(hex(hi));
                out.push(hex(lo));
                start = i + 1;
                continue;
            }
            _ => continue,
        };
        out.push_str(&text[start..i]);
        out.push_str(esc);
        start = i + 1;
    }
    out.push_str(&text[start..]);
    out.push('"');
}

/// Names `arena` in the error of a record read, except a resource limit.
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

/// Adds an arena name to a semantic typed-record refusal.
fn read_record<T: DeserializeOwned>(
    ctx: &DecodeContext<'_>,
    arena: &str,
    record: &NativeRecord,
) -> Result<T, NativeConvertError> {
    in_arena(arena, record.to_typed(ctx))
}

impl Serialize for NativeRecord {
    /// Writes the record member for member through `serializer`, so it honours
    /// the caller's formatting: `to_string_pretty` must indent a native record
    /// the same way it indents every other document entity. It writes the
    /// constructors' order: `id` first, then the codec-owned fields by key.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        replay::transcode(&self.full_text(), serializer)
    }
}

/// The leading `id` member of a canonical record text, up to its value.
const ID_MEMBER: &str = "{\"id\":";

/// Whether JSON writes `text` with escapes.
fn needs_escape(text: &str) -> bool {
    text.bytes().any(|b| b < 0x20 || b == b'"' || b == b'\\')
}

/// The byte offset in canonical record text `json` just past its leading
/// `id` member, when that member is `id` written without escapes.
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
    matches!(rest.as_bytes().first(), Some(b',' | b'}')).then(|| json.len() - rest.len())
}

/// Canonical record text `json` without its leading `id` member, which ends
/// at byte `end`.
fn fields_text(json: &str, end: usize) -> String {
    let rest = &json[end..];
    let rest = rest.strip_prefix(',').unwrap_or(rest);
    let mut text = String::with_capacity(1 + rest.len());
    text.push('{');
    text.push_str(rest);
    text
}

/// Stored text of one record: its fields by key, after an `id` member only
/// when the identity needs escapes.
/// JSON values render into strings without a fallible serializer or writer.
fn render(id: &crate::ids::Identity, fields: &Map<String, Value>) -> Box<str> {
    let mut json = String::with_capacity(64 + fields.len() * 24);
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
    finish_arena(ctx, Vec::new(), records)
}

/// Serialize the remaining records after an admitted prefix.
fn finish_arena<T: Serialize, E: From<NativeConvertError>>(
    ctx: &DecodeContext<'_>,
    mut converted: Vec<NativeRecord>,
    records: impl IntoIterator<Item = Result<T, E>>,
) -> Result<Vec<NativeRecord>, E> {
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
    // A stable sort keeps equal identities in input order.
    converted.sort_by(|left, right| left.id().cmp(right.id()));
    Ok(converted)
}

/// The arena key `name` spells, refused when it is blank.
fn arena_name(name: &str) -> Result<NonBlankString, NativeConvertError> {
    NonBlankString::new(name).ok_or_else(|| NativeConvertError::BlankArena(name.to_owned()))
}

impl crate::document::records::RecordWeight for NativeRecord {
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

/// Serializes one arena, weighted by record size where its text is large.
fn native_records<R, S>(arena: &[R], serializer: S) -> Result<S::Ok, S::Error>
where
    R: std::borrow::Borrow<NativeRecord>
        + Serialize
        + Sync
        + crate::document::records::RecordWeight,
    S: serde::Serializer,
{
    let heavy = arena.len() >= 4
        && arena.len() < 256
        && arena
            .iter()
            .map(|record| record.borrow().text.len())
            .sum::<usize>()
            >= NATIVE_HEAVY_ARENA_BYTES;
    if heavy {
        crate::document::records::heavy_records(&arena, serializer)
    } else {
        crate::document::records::records(&arena, serializer)
    }
}

/// Source-format arena collection.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct NativeNamespace {
    /// Record arenas keyed by stable arena name.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    arenas: BTreeMap<NonBlankString, Vec<NativeRecord>>,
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

    /// Serialize independent records on workers and admit their resource
    /// operations in input order. Serialization must be repeatable.
    pub fn set_arena_par<T: Serialize + Sync>(
        &mut self,
        ctx: &DecodeContext<'_>,
        name: impl AsRef<str>,
        records: &[T],
    ) -> Result<(), NativeConvertError> {
        self.set_arena_on(ctx, name.as_ref(), records, cadmpeg_core::parallelism())
    }

    fn set_arena_on<T: Serialize + Sync>(
        &mut self,
        ctx: &DecodeContext<'_>,
        name: &str,
        records: &[T],
        workers: usize,
    ) -> Result<(), NativeConvertError> {
        let workers = workers.min(records.len());
        if workers < 2 || cfg!(target_arch = "wasm32") {
            return self.set_arena(ctx, name, records);
        }
        let name = arena_name(name)?;
        let checkpoint = ctx.checkpoint();
        let mut converted = Vec::with_capacity(records.len());
        cadmpeg_core::parallelism::stream(
            records.len(),
            workers,
            cadmpeg_core::parallelism::Window {
                items: 2 * workers,
                weight: 32 << 20,
            },
            |at| {
                let arena = cadmpeg_core::decode::DecodeArena::new();
                let local = checkpoint.resume(&arena);
                let record = NativeRecord::from_typed_for_decode(&local, &records[at]).ok()?;
                Some((record, local.take_trace()))
            },
            |result| result.as_ref().map_or(0, |(record, _)| record.text_len()),
            |_, result| {
                let Some((record, trace)) = result else {
                    return false;
                };
                if !ctx.accept_trace(&trace) {
                    return false;
                }
                converted.push(record);
                true
            },
        );
        let remaining = &records[converted.len()..];
        self.finish_typed_arena(ctx, name, converted, remaining.iter())
    }

    /// [`Self::set_arena`] of `records`, with chunks of `chunk` records
    /// serialized on forks of `ctx` ([`DecodeContext::map_ordered`]), so
    /// charges and refusals are those of serializing them in order. Each chunk
    /// is sorted stably by identity; a stable sort of the chunks joined in
    /// order gives the order a stable sort of all records gives. A refused
    /// record is reported at its ordinal among all `records`.
    pub fn set_arena_forked<T: Serialize + Sync>(
        &mut self,
        ctx: &DecodeContext<'_>,
        name: &str,
        records: &[T],
        chunk: usize,
    ) -> Result<(), NativeConvertError> {
        let chunks = records.chunks(chunk).collect::<Vec<_>>();
        let converted = ctx.map_ordered(&chunks, |ctx, chunk| {
            arena_from(ctx, chunk.iter().map(Ok::<_, NativeConvertError>))
        });
        let mut arena = Vec::with_capacity(records.len());
        for (index, converted) in converted.into_iter().enumerate() {
            let source = match converted {
                Ok(converted) => {
                    arena.extend(converted);
                    continue;
                }
                Err(source) if source.resource_limit().is_some() => return Err(source),
                Err(NativeConvertError::WriteRecord { ordinal, source }) => {
                    NativeConvertError::WriteRecord {
                        ordinal: index * chunk + ordinal,
                        source,
                    }
                }
                Err(source) => source,
            };
            return Err(NativeConvertError::Arena {
                arena: name.to_owned(),
                source: Box::new(source),
            });
        }
        self.set_arena_records(name, arena)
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
        self.finish_typed_arena(ctx, arena_name(name.as_ref())?, Vec::new(), records)
    }

    fn finish_typed_arena<T: Serialize>(
        &mut self,
        ctx: &DecodeContext<'_>,
        name: NonBlankString,
        prefix: Vec<NativeRecord>,
        records: impl IntoIterator<Item = T>,
    ) -> Result<(), NativeConvertError> {
        let converted = match finish_arena(
            ctx,
            prefix,
            records.into_iter().map(Ok::<T, NativeConvertError>),
        ) {
            Ok(converted) => converted,
            Err(source) if source.resource_limit().is_some() => return Err(source),
            Err(source) => {
                return Err(NativeConvertError::Arena {
                    arena: name.into_string(),
                    source: Box::new(source),
                });
            }
        };

        self.arenas.insert(name, converted);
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
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)?;
        self.arena_as_collection_for_decode(&ctx, name)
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
            || records.len() < 2 * ROWS
            || cfg!(target_arch = "wasm32")
            || privacy::capturing()
        {
            return self.arena_as_for_decode(ctx, name);
        }

        let mut chunks = Vec::new();
        let mut start = 0;
        let mut bytes = 0;
        for (at, record) in records.iter().enumerate() {
            let size = record.text_len();
            if at > start && (at - start == ROWS || bytes + size > BYTES) {
                chunks.push((&records[start..at], bytes));
                start = at;
                bytes = 0;
            }
            bytes += size;
        }
        chunks.push((&records[start..], bytes));
        let checkpoint = ctx.checkpoint();
        let workers = workers.min(chunks.len());
        let mut typed = Vec::new();
        cadmpeg_core::parallelism::stream(
            chunks.len(),
            workers,
            cadmpeg_core::parallelism::Window {
                items: 2 * workers,
                weight: 32 << 20,
            },
            |at| {
                let (rows, bytes) = chunks[at];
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
        self.arenas
            .get_key_value(name)
            .into_iter()
            .flat_map(move |(arena, records)| {
                records
                    .iter()
                    .map(move |record| read_record(ctx, arena.as_str(), record))
            })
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

/// Source-format native records borrowed in canonical identity order.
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

    /// Whether every namespace arena is in increasing order of id.
    pub(crate) fn is_finalized(&self) -> bool {
        self.0.values().all(|namespace| {
            namespace
                .arenas
                .values()
                .all(|records| records.windows(2).all(|pair| pair[0].id() <= pair[1].id()))
        })
    }

    /// Borrow every namespace arena in canonical identity order.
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

    /// The first arena, as `<codec>.<arena>`, whose records do not state
    /// their ids in strictly increasing order.
    pub(crate) fn unordered_arena(&self) -> Option<String> {
        self.0.iter().find_map(|(format, namespace)| {
            namespace.arenas.iter().find_map(|(arena, records)| {
                (!records.windows(2).all(|pair| pair[0].id() < pair[1].id()))
                    .then(|| format!("{format}.{arena}"))
            })
        })
    }

    /// States one record of each id in each sorted namespace arena whose
    /// copies hold one value, and returns each id whose copies differ, whose
    /// copies `differing` keeps.
    pub(crate) fn repeated_ids(
        &mut self,
        differing: crate::document::DifferingCopies,
    ) -> Vec<crate::document::RepeatedId> {
        let mut repeated = Vec::new();
        for (format, namespace) in &mut self.0 {
            for (arena, records) in &mut namespace.arenas {
                crate::document::drop_repeated_copies(
                    records,
                    NativeRecord::id,
                    &crate::give_up::Arena::Native {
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

    /// The id of the record at `index` of `codec`'s arena `arena`.
    pub(crate) fn id_at(&self, codec: &str, arena: &str, index: usize) -> Option<String> {
        let records = self.0.get(codec)?.arenas.get(arena)?;
        records.get(index).map(|record| record.id().to_owned())
    }

    /// The canonical JSON text of the records of `id` in `codec`'s arena
    /// `arena`, or `None` where the arena holds none.
    pub(crate) fn record_text(&self, codec: &str, arena: &str, id: &str) -> Option<String> {
        let records = self.0.get(codec)?.arenas.get(arena)?;
        let start = records.partition_point(|record| record.id() < id);
        let copies: Vec<&NativeRecord> = records[start..]
            .iter()
            .take_while(|record| record.id() == id)
            .collect();
        (!copies.is_empty()).then(|| crate::give_up::record_text(&copies))
    }

    /// Removes every record of `id` from `codec`'s arena `arena`, which is in
    /// identity order, returning the number removed.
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
        records.drain(start..start + count);
        count
    }

    /// Counts each namespace record in `references`.
    pub(crate) fn hold_ids(&self, references: &mut crate::give_up::References) {
        for record in self
            .0
            .values()
            .flat_map(|namespace| namespace.arenas.values().flatten())
        {
            references.hold(record.id());
        }
    }

    /// Adds the names each namespace record holds to `references`, other
    /// than the `unknowns` stubs, whose links are a set (§3.3).
    pub(crate) fn add_holders(&self, references: &mut crate::give_up::References) {
        for (codec, namespace) in &self.0 {
            for (arena, records) in &namespace.arenas {
                if arena.as_str() == "unknowns" {
                    continue;
                }
                let arena = crate::give_up::Arena::Native {
                    codec: codec.as_str().to_owned(),
                    arena: arena.as_str().to_owned(),
                };
                for record in records {
                    references.add(&arena, record.id(), record);
                }
            }
        }
    }

    /// The records of `id` in the native arena `arena`, which is in identity
    /// order.
    fn records(&self, arena: &crate::give_up::Arena, id: &str) -> &[NativeRecord] {
        let crate::give_up::Arena::Native { codec, arena } = arena else {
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
        &records[start..start + length]
    }

    /// The holder the records of `id` in the native arena `arena` are, where
    /// they name an id of `gone`.
    pub(crate) fn holder(
        &self,
        arena: &crate::give_up::Arena,
        id: &str,
        gone: &std::collections::BTreeSet<String>,
    ) -> Option<crate::give_up::Holder> {
        let names: Vec<(String, String)> = self
            .records(arena, id)
            .iter()
            .filter_map(|record| {
                crate::give_up::Holder::of(arena, id, record, |text| {
                    gone.get(text).map(String::as_str)
                })
            })
            .flat_map(|holder| holder.names)
            .collect();
        (!names.is_empty()).then(|| crate::give_up::Holder {
            arena: arena.clone(),
            id: id.to_owned(),
            names,
        })
    }

    /// Removes every record of the native arena `arena` whose id is in
    /// `ids`, returning the number removed of each id.
    pub(crate) fn remove_ids(
        &mut self,
        arena: &crate::give_up::Arena,
        ids: &std::collections::BTreeSet<String>,
    ) -> BTreeMap<String, usize> {
        let mut removed = BTreeMap::new();
        let crate::give_up::Arena::Native { codec, arena } = arena else {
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
                *removed.entry(record.id().to_owned()).or_insert(0) += 1;
                false
            } else {
                true
            }
        });
        removed
    }

    /// Sort every arena into canonical identity order.
    pub(crate) fn finalize(&mut self) {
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
        ];
        let run = |workers, depth, bytes, input: &[Value]| {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::default();
            policy.limits.max_recursion_depth = depth;
            policy.limits.max_retained_bytes = bytes;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let mut ns = NativeNamespace::default();
            let result = ns.set_arena_on(&ctx, "items", input, workers);
            (
                ns,
                result.map_err(|e| e.to_string()),
                ctx.resource_refusal(),
                ctx.retained_bytes_available(),
            )
        };
        for (depth, bytes) in [(256, 4096), (2, 4096), (256, 60)] {
            let serial = run(1, depth, bytes, &values);
            assert_eq!(serial, run(4, depth, bytes, &values));
            assert_eq!(serial.2.is_some(), depth == 2 || bytes == 60);
        }
        let mut ns = NativeNamespace::default();
        ns.set_arena_par(&test_ctx(), "items", &values).unwrap();
        let records = &ns.arenas()["items"];
        assert_eq!(
            records[0].field("nested"),
            Some(values[1]["nested"].clone())
        );
        for record in records {
            assert_eq!(
                record.nesting(),
                crate::hash::compact_nesting(&record.full_text())
            );
        }
        values[1] = Value::Null;
        let serial = run(1, 256, 4096, &values);
        assert!(serial.1.is_err() && serial.2.is_none());
        assert_eq!(serial, run(4, 256, 4096, &values));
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
                    crate::document::records::heavy_records_for_test(self.records, s, self.workers)
                } else {
                    crate::document::records::records_with_standard_for_test(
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
}
