// SPDX-License-Identifier: Apache-2.0
//! Sparse document-wide provenance and exactness annotations.

use std::collections::BTreeMap;
use std::fmt::Display;
use std::sync::Arc;

use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_core::CodecError;

use crate::provenance::{AnnotationProvenance, Exactness, StreamName};

mod key;
mod named;
mod sparse;
pub use key::{AnnotationKey, AnnotationTarget, Qualifier};
#[doc(hidden)]
pub use named::{delta_records_map, deltas, design_and_process_records_set, Removed};
pub use sparse::{PreparedAnnotationDelta, SparseAnnotationTransaction};

/// Document-wide provenance and exactness tables keyed by annotation key.
///
/// The key of a top-level entity is its globally unique entity id. The key
/// of a record inside the delta of an evaluation or a process state is the
/// id of that evaluation or process state, one space, and the record's id.
/// Validation reports a key whose qualifier names no evaluation or process
/// state with a delta, or whose record that delta does not hold, as it
/// reports a key that names no entity.
///
/// An entity absent from `exactness` is byte-exact.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Annotations {
    /// Source location for each annotated entity.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "BTreeMap<String, AnnotationProvenance>")
    )]
    pub provenance: BTreeMap<AnnotationKey, AnnotationProvenance>,
    /// Non-byte-exact entity or field annotations.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    #[cfg_attr(feature = "schema", schemars(with = "BTreeMap<String, ExactnessNote>"))]
    exactness: BTreeMap<AnnotationKey, ExactnessNote>,
}

/// Candidate annotation tables held until a transaction commits or is discarded.
#[derive(Debug)]
pub struct AnnotationTransaction {
    builder: AnnotationBuilder<TransactionStorage>,
}

impl AnnotationTransaction {
    /// Read the candidate annotation tables.
    pub fn annotations(&self) -> &Annotations {
        self.builder.annotations()
    }

    /// Apply mutations to the candidate tables. A failed mutation discards them.
    pub fn update<T, E: From<CodecError>>(
        mut self,
        apply: impl FnOnce(&mut Annotations) -> Result<T, E>,
    ) -> Result<(T, Self), E> {
        apply(&mut self.builder.state.annotations).map(|value| (value, self))
    }

    /// Transfer the candidate tables to the document.
    pub fn into_retained(self) -> Annotations {
        self.builder.into_retained().build()
    }
}

/// Two source annotation identities would become one identity.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("annotation identity collision at {id}")]
pub struct AnnotationIdentityCollision {
    /// The identity that would replace an existing annotation.
    pub id: String,
}

impl From<AnnotationIdentityCollision> for cadmpeg_core::CodecError {
    fn from(error: AnnotationIdentityCollision) -> Self {
        Self::Malformed(error.to_string())
    }
}

/// Failure to admit field exactness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AnnotationFieldError {
    /// A field name is empty.
    #[error("{0}")]
    Invalid(&'static str),
    /// The budget or allocator refused admission.
    #[error("decode resource limit: {0:?}")]
    Resource(ResourceLimit),
}

impl From<ResourceLimit> for AnnotationFieldError {
    fn from(limit: ResourceLimit) -> Self {
        Self::Resource(limit)
    }
}

impl From<CodecError> for AnnotationFieldError {
    fn from(error: CodecError) -> Self {
        match error {
            CodecError::ResourceLimit(limit) => Self::Resource(limit),
            _ => Self::Invalid("cannot format annotation identity"),
        }
    }
}

impl From<AnnotationFieldError> for CodecError {
    fn from(error: AnnotationFieldError) -> Self {
        match error {
            AnnotationFieldError::Invalid(message) => Self::malformed(message),
            AnnotationFieldError::Resource(limit) => limit.into(),
        }
    }
}

/// Non-empty serde field path keying an exactness override.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FieldName(std::borrow::Cow<'static, str>);

#[cfg(feature = "schema")]
impl JsonSchema for FieldName {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "FieldName".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        // The map schema generator uses key patterns to constrain property names.
        schemars::json_schema!({"type": "string", "minLength": 1, "pattern": "[\\s\\S]"})
    }
}

/// The empty string does not name a serialized field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("an exactness field name cannot be empty")]
pub struct EmptyFieldName;

/// A static field path that is not empty. [`field_name!`](crate::field_name)
/// builds one.
#[doc(hidden)]
#[derive(Debug, Clone, Copy)]
pub struct StaticFieldName(&'static str);

impl StaticFieldName {
    /// Admit a static field path, returning `None` for the empty string.
    #[must_use]
    pub const fn new(name: &'static str) -> Option<Self> {
        if name.is_empty() {
            None
        } else {
            Some(Self(name))
        }
    }
}

impl FieldName {
    /// The field path that `proof` admits.
    #[doc(hidden)]
    #[must_use]
    pub const fn from_proof(proof: StaticFieldName) -> Self {
        Self(std::borrow::Cow::Borrowed(proof.0))
    }

    /// Returns the field path.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An exactness field path from a literal, checked when the crate builds.
///
/// ```
/// let name = cadmpeg_ir::field_name!("definition.nominal");
/// assert_eq!(name.as_str(), "definition.nominal");
/// ```
///
/// ```compile_fail
/// # fn main() {
/// let _ = cadmpeg_ir::field_name!("");
/// # }
/// ```
#[macro_export]
macro_rules! field_name {
    ($name:literal) => {
        const {
            match $crate::annotations::StaticFieldName::new($name) {
                Some(proof) => $crate::annotations::FieldName::from_proof(proof),
                None => panic!("an exactness field name cannot be empty"),
            }
        }
    };
}

impl TryFrom<String> for FieldName {
    type Error = EmptyFieldName;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        if name.is_empty() {
            return Err(EmptyFieldName);
        }
        Ok(Self(std::borrow::Cow::Owned(name)))
    }
}

impl From<FieldName> for String {
    fn from(name: FieldName) -> Self {
        name.0.into_owned()
    }
}

impl std::borrow::Borrow<str> for FieldName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl Display for FieldName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Exactness of an entity that is not byte-exact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum Inexactness {
    /// Computed deterministically from byte-exact inputs.
    Derived,
    /// Filled in from context or convention rather than an explicit source field.
    Inferred,
    /// Origin or trustworthiness could not be established.
    Unknown,
}

impl From<Inexactness> for Exactness {
    fn from(exactness: Inexactness) -> Self {
        match exactness {
            Inexactness::Derived => Self::Derived,
            Inexactness::Inferred => Self::Inferred,
            Inexactness::Unknown => Self::Unknown,
        }
    }
}

/// Byte-exact is the absent entity exactness, not an entity annotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("byte-exact is the implicit entity exactness")]
pub struct ByteExactEntity;

impl TryFrom<Exactness> for Inexactness {
    type Error = ByteExactEntity;

    fn try_from(exactness: Exactness) -> Result<Self, Self::Error> {
        match exactness {
            Exactness::ByteExact => Err(ByteExactEntity),
            Exactness::Derived => Ok(Self::Derived),
            Exactness::Inferred => Ok(Self::Inferred),
            Exactness::Unknown => Ok(Self::Unknown),
        }
    }
}

/// Field exactness overrides, at least one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonEmptyMap(BTreeMap<FieldName, Exactness>);

#[cfg(feature = "schema")]
impl JsonSchema for NonEmptyMap {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "NonEmptyMap".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let mut schema = BTreeMap::<FieldName, Exactness>::json_schema(generator);
        schema.insert(
            "description".into(),
            "Field exactness overrides, at least one.".into(),
        );
        schema.insert("minProperties".into(), 1.into());
        schema
    }
}

/// A field override table carries at least one entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("an exactness note without an entity exactness needs a field override")]
pub struct EmptyFieldMap;

impl NonEmptyMap {
    /// Returns the field overrides.
    #[must_use]
    pub const fn get(&self) -> &BTreeMap<FieldName, Exactness> {
        &self.0
    }
}

impl TryFrom<BTreeMap<FieldName, Exactness>> for NonEmptyMap {
    type Error = EmptyFieldMap;

    fn try_from(fields: BTreeMap<FieldName, Exactness>) -> Result<Self, Self::Error> {
        if fields.is_empty() {
            return Err(EmptyFieldMap);
        }
        Ok(Self(fields))
    }
}

impl From<NonEmptyMap> for BTreeMap<FieldName, Exactness> {
    fn from(fields: NonEmptyMap) -> Self {
        fields.0
    }
}

impl<'de> Deserialize<'de> for NonEmptyMap {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        Self::try_from(cadmpeg_core::distinct_keys::btree_map(deserializer)?)
            .map_err(serde::de::Error::custom)
    }
}

/// Exactness for an entity and sparse overrides for its serialized fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExactnessNote {
    /// The entity itself is not byte-exact; listed fields override it.
    Entity {
        /// Exactness of the entity except where overridden by `fields`.
        entity: Inexactness,
        /// Exactness overrides keyed by serde field path.
        #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
        fields: BTreeMap<FieldName, Exactness>,
    },
    /// The entity is byte-exact apart from the listed fields.
    Fields {
        /// Exactness overrides keyed by serde field path.
        fields: NonEmptyMap,
    },
}

impl ExactnessNote {
    /// Exactness of the entity except where a field override exists.
    #[must_use]
    pub fn entity(&self) -> Exactness {
        match self {
            Self::Entity { entity, .. } => (*entity).into(),
            Self::Fields { .. } => Exactness::ByteExact,
        }
    }

    /// Explicit field exactness notes.
    #[must_use]
    pub const fn fields(&self) -> &BTreeMap<FieldName, Exactness> {
        match self {
            Self::Entity { fields, .. } => fields,
            Self::Fields { fields } => fields.get(),
        }
    }

    fn fields_mut(&mut self) -> &mut BTreeMap<FieldName, Exactness> {
        match self {
            Self::Entity { fields, .. } => fields,
            Self::Fields { fields } => &mut fields.0,
        }
    }
}

/// Shared ownership of an admitted source stream name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StreamHandle(Arc<StreamName>);

impl StreamHandle {
    /// Share one admitted stream name.
    ///
    /// ```compile_fail
    /// let _ = cadmpeg_ir::annotations::StreamHandle::new("");
    /// ```
    pub fn new(stream: StreamName) -> Self {
        Self(Arc::new(stream))
    }

    /// The shared stream name.
    #[must_use]
    pub fn name(&self) -> &StreamName {
        &self.0
    }
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for () {}
    impl Sealed for super::TransactionStorage {}
}

/// Update policy for one annotation builder.
pub trait AnnotationStorage: sealed::Sealed {
    /// Whether a failed update discards temporary annotation values.
    const SCOPED: bool;
}

impl AnnotationStorage for () {
    const SCOPED: bool = false;
}

/// A transaction builder: a failed update discards its candidate tables.
#[derive(Debug)]
pub struct TransactionStorage;

impl AnnotationStorage for TransactionStorage {
    const SCOPED: bool = true;
}

/// Incrementally constructs provenance and exactness with owned storage.
#[derive(Debug, Default, Clone)]
pub struct AnnotationBuilder<Storage = ()> {
    state: AnnotationState,
    storage: std::marker::PhantomData<Storage>,
}

impl AnnotationBuilder {
    /// Create an empty retained annotation builder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Continue building retained annotation tables.
    pub fn resume(annotations: Annotations) -> Self {
        Self {
            state: AnnotationState::resume(annotations),
            storage: std::marker::PhantomData,
        }
    }

    /// Finish a builder whose storage is retained.
    pub fn build(self) -> Annotations {
        self.state.build()
    }
}

impl<Storage: AnnotationStorage> AnnotationBuilder<Storage> {
    fn update<E: From<CodecError>>(
        &mut self,
        apply: impl FnOnce(&mut AnnotationState) -> Result<(), E>,
    ) -> Result<(), E> {
        let result = apply(&mut self.state);
        if Storage::SCOPED && result.is_err() {
            self.state.annotations = Annotations::default();
        }
        result
    }

    /// Borrow the annotation tables held by this builder.
    pub fn annotations(&self) -> &Annotations {
        self.state.annotations()
    }

    /// Copy the tables into a transaction builder.
    pub fn copy_transaction(&self) -> AnnotationBuilder<TransactionStorage> {
        AnnotationBuilder {
            state: AnnotationState::resume(self.state.annotations.clone()),
            storage: std::marker::PhantomData,
        }
    }

    /// Record provenance and exactness within this builder's storage policy.
    pub fn annotate(
        &mut self,
        key: impl Into<AnnotationKey>,
        stream: impl Display,
        offset: impl Into<Option<u64>>,
        tag: &str,
        exactness: Exactness,
    ) -> Result<(), CodecError> {
        self.update(|state| state.annotate(key.into(), stream, offset.into(), tag, exactness))
    }

    /// Record provenance.
    pub fn note(
        &mut self,
        key: impl Into<AnnotationKey>,
        stream: &StreamHandle,
        offset: impl Into<Option<u64>>,
        tag: Option<&str>,
    ) {
        self.state
            .insert_provenance(key.into(), stream, offset.into(), tag);
    }

    /// Record the provenance notes of `batches`, as [`Self::note`] would
    /// record them one at a time in increasing ordinal order. Exactness is
    /// unchanged; see [`Annotations::extend_provenance_last_wins`].
    pub fn note_batches(
        &mut self,
        batches: impl IntoIterator<Item = ProvenanceBatch>,
    ) -> &mut Self {
        self.state.annotations.extend_provenance_last_wins(batches);
        self
    }

    /// Set entity exactness.
    pub fn exactness(&mut self, key: impl Into<AnnotationKey>, exactness: Exactness) -> &mut Self {
        self.state.insert_exactness(key.into(), exactness);
        self
    }

    /// Mark a field as derived.
    pub fn derived(
        &mut self,
        key: impl Into<AnnotationKey>,
        field: &str,
    ) -> Result<&mut Self, AnnotationFieldError> {
        self.field_exactness(key, field, Exactness::Derived)
    }

    /// Mark the field `field` of `key` derived.
    pub fn derived_field(&mut self, key: impl Into<AnnotationKey>, field: FieldName) -> &mut Self {
        self.state
            .set_field_exactness(key.into(), field, Exactness::Derived);
        self
    }

    /// Set field exactness.
    pub fn field_exactness<'f>(
        &mut self,
        key: impl Into<AnnotationKey>,
        field: impl Into<std::borrow::Cow<'f, str>>,
        exactness: Exactness,
    ) -> Result<&mut Self, AnnotationFieldError> {
        self.update(|state| {
            state
                .insert_field_exactness(key.into(), field.into(), exactness)
                .map(|_| ())
        })?;
        Ok(self)
    }

    /// Retain the exactness entries whose owner [`AnnotationKey::owner`]
    /// `keep` selects, in increasing key order.
    pub fn retain_exactness(&mut self, mut keep: impl FnMut(&str) -> bool) -> &mut Self {
        self.state
            .annotations
            .exactness
            .retain(|key, _| keep(key.owner()));
        self
    }

    /// Remove annotations for an entity.
    pub fn remove_entity(&mut self, id: &str) {
        self.state.annotations.remove_record(id);
    }
}

impl AnnotationBuilder<TransactionStorage> {
    /// Transfer a transaction's tables to a retained builder.
    pub fn into_retained(self) -> AnnotationBuilder {
        AnnotationBuilder::resume(self.state.annotations)
    }
}

#[derive(Debug, Default, Clone)]
struct AnnotationState {
    annotations: Annotations,
}

impl AnnotationState {
    fn resume(annotations: Annotations) -> Self {
        Self { annotations }
    }

    #[must_use]
    fn annotations(&self) -> &Annotations {
        &self.annotations
    }

    fn annotate(
        &mut self,
        key: AnnotationKey,
        stream: impl Display,
        offset: Option<u64>,
        tag: &str,
        exactness: Exactness,
    ) -> Result<(), CodecError> {
        let stream = format!("{stream}");
        let stream = StreamName::try_from(stream)
            .map_err(|_| CodecError::malformed("annotation stream name is empty"))?;
        let stream = StreamHandle(Arc::new(stream));
        self.insert_exactness(key.clone(), exactness);
        self.insert_provenance(key, &stream, offset, Some(tag));
        Ok(())
    }

    fn insert_provenance(
        &mut self,
        key: AnnotationKey,
        stream: &StreamHandle,
        offset: Option<u64>,
        tag: Option<&str>,
    ) {
        let provenance =
            AnnotationProvenance::annotation(stream.0.clone(), offset, tag.map(str::to_owned));
        self.annotations.provenance.insert(key, provenance);
    }

    fn insert_exactness(&mut self, key: AnnotationKey, exactness: Exactness) -> &mut Self {
        if let Some(note) = self.annotations.exactness.get_mut(&key) {
            let mut remove = exactness == Exactness::ByteExact;
            if remove {
                for value in note.fields().values() {
                    if *value != exactness {
                        remove = false;
                        break;
                    }
                }
            }
            if remove {
                self.annotations.exactness.remove(&key);
            } else {
                note.fields_mut().retain(|_, value| *value != exactness);
                let fields = std::mem::take(note.fields_mut());
                *note = match Inexactness::try_from(exactness) {
                    Ok(entity) => ExactnessNote::Entity { entity, fields },
                    Err(_) => ExactnessNote::Fields {
                        fields: NonEmptyMap(fields),
                    },
                };
            }
        } else if let Ok(entity) = Inexactness::try_from(exactness) {
            self.annotations.exactness.insert(
                key,
                ExactnessNote::Entity {
                    entity,
                    fields: BTreeMap::new(),
                },
            );
        }
        self
    }

    fn insert_field_exactness(
        &mut self,
        key: AnnotationKey,
        field: std::borrow::Cow<'_, str>,
        exactness: Exactness,
    ) -> Result<&mut Self, AnnotationFieldError> {
        if field.is_empty() {
            return Err(AnnotationFieldError::Invalid(
                "an exactness field name cannot be empty",
            ));
        }
        let field = FieldName(std::borrow::Cow::Owned(field.into_owned()));
        self.set_field_exactness(key, field, exactness);
        Ok(self)
    }

    fn set_field_exactness(&mut self, key: AnnotationKey, field: FieldName, exactness: Exactness) {
        if exactness == Exactness::ByteExact {
            if let Some(note) = self.annotations.exactness.get_mut(&key) {
                match note {
                    ExactnessNote::Entity { fields, .. } => {
                        fields.insert(field, exactness);
                    }
                    ExactnessNote::Fields { fields } => {
                        fields.0.remove(&field);
                    }
                }
                if matches!(note, ExactnessNote::Fields { fields } if fields.0.is_empty()) {
                    self.annotations.exactness.remove(&key);
                }
            }
        } else {
            match self.annotations.exactness.entry(key) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(ExactnessNote::Fields {
                        fields: NonEmptyMap(BTreeMap::from([(field, exactness)])),
                    });
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    entry.get_mut().fields_mut().insert(field, exactness);
                }
            }
        }
    }

    fn build(self) -> Annotations {
        self.annotations
    }
}

impl Annotations {
    /// Copy the annotation tables into a transaction.
    pub fn copy_transaction(&self) -> AnnotationTransaction {
        AnnotationTransaction {
            builder: AnnotationBuilder {
                state: AnnotationState::resume(self.clone()),
                storage: std::marker::PhantomData,
            },
        }
    }

    /// Retain the provenance entries whose owner [`AnnotationKey::owner`]
    /// `keep` selects, in increasing key order.
    pub fn retain_provenance(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.provenance.retain(|key, _| keep(key.owner()));
    }

    /// Retain the provenance and exactness entries whose owner
    /// [`AnnotationKey::owner`] `keep` selects.
    pub fn retain_entities(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.provenance.retain(|key, _| keep(key.owner()));
        self.exactness.retain(|key, _| keep(key.owner()));
    }

    /// The annotations of each entity that `keep` selects, keyed as the
    /// record of that id in the delta of `qualifier` (§3.2).
    #[must_use]
    pub fn in_delta(&self, qualifier: &impl Qualifier, mut keep: impl FnMut(&str) -> bool) -> Self {
        let mut out = Self::default();
        let mut moved = |key: &AnnotationKey| match key.target() {
            AnnotationTarget::Entity(id) if keep(id) => {
                Some(AnnotationKey::qualified(qualifier.as_qualifier(), id))
            }
            _ => None,
        };
        for (key, provenance) in &self.provenance {
            if let Some(key) = moved(key) {
                out.provenance.insert(key, provenance.clone());
            }
        }
        for (key, note) in &self.exactness {
            if let Some(key) = moved(key) {
                out.exactness.insert(key, note.clone());
            }
        }
        out
    }

    /// Replace each id that a key of either table holds by `map` of that id,
    /// calling `map` once per id in increasing order. A collision leaves both
    /// tables unchanged.
    pub fn map_ids(
        &mut self,
        mut map: impl FnMut(&str) -> Result<String, cadmpeg_core::CodecError>,
    ) -> Result<Result<(), AnnotationIdentityCollision>, cadmpeg_core::CodecError> {
        use std::cmp::Ordering;
        use std::collections::{HashMap, HashSet};

        use crate::identity_hash::FastBuildHasher;

        let mut ids = self
            .provenance
            .keys()
            .chain(self.exactness.keys())
            .flat_map(AnnotationKey::ids)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        let mut mapped = HashMap::with_capacity_and_hasher(ids.len(), FastBuildHasher::default());
        for id in ids {
            mapped.insert(id, map(id)?);
        }
        let mut provenance_targets = Vec::with_capacity(self.provenance.len());
        let mut exactness_targets = Vec::with_capacity(self.exactness.len());
        let mut targets = HashSet::with_capacity_and_hasher(
            self.provenance.len().max(self.exactness.len()),
            FastBuildHasher::default(),
        );
        let mut provenance = self.provenance.keys().peekable();
        let mut exactness = self.exactness.keys().peekable();
        loop {
            let (key, in_provenance, in_exactness) = match (provenance.peek(), exactness.peek()) {
                (None, None) => break,
                (Some(left), None) => (*left, true, false),
                (None, Some(right)) => (*right, false, true),
                (Some(left), Some(right)) => match left.cmp(right) {
                    Ordering::Less => (*left, true, false),
                    Ordering::Greater => (*right, false, true),
                    Ordering::Equal => (*left, true, true),
                },
            };
            if in_provenance {
                provenance.next();
            }
            if in_exactness {
                exactness.next();
            }
            let target = key.map(|id| mapped[id].as_str());
            if !targets.insert(target.clone()) {
                return Ok(Err(AnnotationIdentityCollision {
                    id: target.to_string(),
                }));
            }
            if in_provenance {
                provenance_targets.push(target.clone());
            }
            if in_exactness {
                exactness_targets.push(target);
            }
        }
        self.provenance = std::mem::take(&mut self.provenance)
            .into_values()
            .zip(provenance_targets)
            .map(|(provenance, target)| (target, provenance))
            .collect();
        self.exactness = std::mem::take(&mut self.exactness)
            .into_values()
            .zip(exactness_targets)
            .map(|(exactness, target)| (target, exactness))
            .collect();
        Ok(Ok(()))
    }

    /// Annotate `to` as the entity `from` is annotated, replacing the
    /// annotations of `to`.
    pub fn copy_entity(&mut self, from: &impl AsRef<crate::ids::Identity>, to: AnnotationKey) {
        self.copy_annotations(from.as_ref().as_str(), to);
    }

    pub(crate) fn copy_annotations(&mut self, from: &str, to: AnnotationKey) {
        match self.provenance.get(from).cloned() {
            Some(provenance) => self.provenance.insert(to.clone(), provenance),
            None => self.provenance.remove(&to),
        };
        match self.exactness.get(from).cloned() {
            Some(note) => self.exactness.insert(to, note),
            None => self.exactness.remove(&to),
        };
    }

    /// Sparse non-byte-exact annotations by annotation key.
    pub fn exactness(&self) -> &BTreeMap<AnnotationKey, ExactnessNote> {
        &self.exactness
    }

    /// Return the number of distinct source streams named by provenance.
    #[must_use]
    pub fn stream_count(&self) -> usize {
        self.provenance
            .values()
            .map(AnnotationProvenance::stream)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    }

    /// Append disjoint tables.
    pub fn append(&mut self, mut other: Self) -> Result<(), AnnotationIdentityCollision> {
        for id in other.provenance.keys().chain(other.exactness.keys()) {
            if self.provenance.contains_key(id) || self.exactness.contains_key(id) {
                return Err(AnnotationIdentityCollision { id: id.to_string() });
            }
        }
        merge_disjoint(&mut self.provenance, &mut other.provenance);
        merge_disjoint(&mut self.exactness, &mut other.exactness);
        Ok(())
    }

    /// Insert the provenance notes of `batches`, leaving the table as
    /// successive [`BTreeMap::insert`] calls in increasing ordinal order
    /// leave it: a note replaces any provenance its key already has, and of
    /// the notes of one key the one with the greatest ordinal stays, the
    /// last one given among equal ordinals.
    ///
    /// Exactness is unchanged. The notes are sorted by key and ordinal and
    /// the table is built from the sorted run in one pass, so batches that
    /// workers sorted with [`ProvenanceBatch::sort`] merge in linear time.
    pub fn extend_provenance_last_wins(
        &mut self,
        batches: impl IntoIterator<Item = ProvenanceBatch>,
    ) {
        let mut batches = batches.into_iter();
        let Some(ProvenanceBatch { mut entries }) = batches.next() else {
            return;
        };
        for mut batch in batches {
            entries.append(&mut batch.entries);
        }
        if entries.is_empty() {
            return;
        }
        entries.sort_by(ProvenanceEntry::order);
        entries.dedup_by(|later, kept| {
            let same = later.key == kept.key;
            if same {
                std::mem::swap(later, kept);
            }
            same
        });
        let notes = entries
            .into_iter()
            .map(|entry| (entry.key, entry.provenance));
        if self.provenance.is_empty() {
            self.provenance = notes.collect();
            return;
        }
        let rebuild = notes
            .len()
            .checked_mul(MERGE_REBUILD_RATIO)
            .is_some_and(|scaled| scaled >= self.provenance.len());
        if !rebuild {
            self.provenance.extend(notes);
            return;
        }
        let mut earlier = std::mem::take(&mut self.provenance).into_iter().peekable();
        let mut notes = notes.peekable();
        self.provenance = std::iter::from_fn(|| match (earlier.peek(), notes.peek()) {
            (Some((old, _)), Some((new, _))) => match old.cmp(new) {
                std::cmp::Ordering::Less => earlier.next(),
                std::cmp::Ordering::Equal => {
                    earlier.next();
                    notes.next()
                }
                std::cmp::Ordering::Greater => notes.next(),
            },
            (Some(_), None) => earlier.next(),
            (None, _) => notes.next(),
        })
        .collect();
    }
}

/// Provenance notes gathered apart from the tables, each with the ordinal
/// of its emission, for one bulk insertion with
/// [`Annotations::extend_provenance_last_wins`].
///
/// Workers each fill and sort a batch of their own; the ordinals keep the
/// emission order across batches.
#[derive(Debug, Default)]
pub struct ProvenanceBatch {
    entries: Vec<ProvenanceEntry>,
}

#[derive(Debug)]
struct ProvenanceEntry {
    key: AnnotationKey,
    ordinal: u64,
    provenance: AnnotationProvenance,
}

impl ProvenanceEntry {
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.key
            .cmp(&other.key)
            .then(self.ordinal.cmp(&other.ordinal))
    }
}

impl ProvenanceBatch {
    /// An empty batch.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty batch with room for `capacity` notes.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: Vec::with_capacity(capacity),
        }
    }

    /// Note the provenance of `key` at emission `ordinal`, as
    /// [`AnnotationBuilder::note`] notes it.
    pub fn note(
        &mut self,
        ordinal: u64,
        key: impl Into<AnnotationKey>,
        stream: &StreamHandle,
        offset: impl Into<Option<u64>>,
        tag: Option<&str>,
    ) -> &mut Self {
        self.entries.push(ProvenanceEntry {
            key: key.into(),
            ordinal,
            provenance: AnnotationProvenance::annotation(
                stream.0.clone(),
                offset.into(),
                tag.map(str::to_owned),
            ),
        });
        self
    }

    /// The number of notes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the batch holds no note.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Sort the notes by key, then ordinal, keeping the order of equal
    /// notes. Sorting is optional; it moves the work off the merging thread.
    pub fn sort(&mut self) -> &mut Self {
        self.entries.sort_by(ProvenanceEntry::order);
        self
    }
}

pub(crate) fn merge_disjoint<K: Ord, V>(target: &mut BTreeMap<K, V>, other: &mut BTreeMap<K, V>) {
    if other
        .len()
        .checked_mul(MERGE_REBUILD_RATIO)
        .is_some_and(|scaled| scaled < target.len())
    {
        target.extend(std::mem::take(other));
    } else {
        target.append(other);
    }
}

const MERGE_REBUILD_RATIO: usize = 8;

#[cfg(test)]
mod tests {

    use cadmpeg_core::serde_erase::json;

    mod delta_keys;
    mod identity_merges;
    mod provenance;
    mod retention;

    use std::collections::BTreeMap;

    use super::{
        AnnotationBuilder, Annotations, ExactnessNote, FieldName, Inexactness, ProvenanceBatch,
        StreamHandle,
    };
    use crate::provenance::Exactness;

    /// Notes `(ordinal, key, stream, offset, tag)` in emission order.
    type Note = (u64, &'static str, usize, u64, Option<&'static str>);

    fn seeded(streams: &[StreamHandle]) -> AnnotationBuilder {
        let mut builder = AnnotationBuilder::new();
        builder.note("b", &streams[0], 1, Some("seed"));
        builder.note("d", &streams[0], 2, None);
        builder.exactness("b", Exactness::Inferred);
        builder
            .derived("d", "geometry")
            .expect("nonempty exactness field");
        builder
    }

    fn sequential(builder: &mut AnnotationBuilder, streams: &[StreamHandle], notes: &[Note]) {
        let mut ordered = notes.to_vec();
        ordered.sort_by_key(|note| note.0);
        for (_, key, stream, offset, tag) in ordered {
            builder.note(key, &streams[stream], offset, tag);
        }
    }

    fn batched(
        streams: &[StreamHandle],
        notes: &[Note],
        split: usize,
        sort: bool,
    ) -> Vec<ProvenanceBatch> {
        notes
            .chunks(split)
            .map(|chunk| {
                let mut batch = ProvenanceBatch::with_capacity(chunk.len());
                for &(ordinal, key, stream, offset, tag) in chunk {
                    batch.note(ordinal, key, &streams[stream], offset, tag);
                }
                if sort {
                    batch.sort();
                }
                batch
            })
            .collect()
    }

    #[test]
    fn bulk_provenance_keeps_the_last_note_of_each_key_as_extend_does() {
        let streams = [
            StreamHandle::new(crate::stream_name!("first")),
            StreamHandle::new(crate::stream_name!("second")),
        ];
        let notes: [Note; 9] = [
            (0, "c", 0, 10, Some("one")),
            (1, "a", 0, 11, None),
            (2, "c", 1, 12, Some("two")),
            (3, "b", 1, 13, Some("over seed")),
            (4, "e", 0, 14, None),
            (5, "a", 1, 15, Some("last a")),
            (6, "c", 0, 16, None),
            (7, "f", 1, 17, Some("f")),
            (8, "e", 1, 18, Some("last e")),
        ];
        let mut expected = seeded(&streams);
        sequential(&mut expected, &streams, &notes);
        let expected = expected.build();
        assert_eq!(expected.provenance["c"].offset, Some(16));
        assert_eq!(expected.provenance["c"].tag, None);
        assert_eq!(expected.provenance["b"].tag.as_deref(), Some("over seed"));

        let mut extended = seeded(&streams).build();
        for batch in notes.chunks(4) {
            let mut local = AnnotationBuilder::new();
            sequential(&mut local, &streams, batch);
            extended.provenance.extend(local.build().provenance);
        }
        assert_eq!(extended, expected);

        for split in [1, 2, 4, notes.len()] {
            for sort in [false, true] {
                let mut bulk = seeded(&streams);
                bulk.note_batches(batched(&streams, &notes, split, sort));
                assert_eq!(bulk.build(), expected, "split {split} sort {sort}");
            }
        }
        let mut reversed = notes;
        reversed.reverse();
        let mut bulk = seeded(&streams);
        bulk.note_batches(batched(&streams, &reversed, 3, true));
        assert_eq!(bulk.build(), expected);

        let mut empty = Annotations::default();
        empty.extend_provenance_last_wins(batched(&streams, &notes, 2, true));
        let mut fresh = AnnotationBuilder::new();
        sequential(&mut fresh, &streams, &notes);
        assert_eq!(empty, fresh.build());
    }

    #[test]
    fn bulk_provenance_into_a_large_table_and_equal_ordinals_keep_the_later_note() {
        let streams = [
            StreamHandle::new(crate::stream_name!("first")),
            StreamHandle::new(crate::stream_name!("second")),
        ];
        let keys = (0..64)
            .map(|index| format!("k{index:02}"))
            .collect::<Vec<_>>();
        let mut expected = AnnotationBuilder::new();
        for key in &keys {
            expected.note(key, &streams[0], 0, None);
        }
        let mut bulk = AnnotationBuilder::resume(expected.annotations().clone());
        expected.note("k07", &streams[1], 1, Some("a"));
        expected.note("k07", &streams[1], 2, Some("b"));
        expected.note("k99", &streams[1], 3, None);
        let mut batch = ProvenanceBatch::new();
        batch
            .note(5, "k07", &streams[1], 1, Some("a"))
            .note(5, "k07", &streams[1], 2, Some("b"))
            .note(6, "k99", &streams[1], 3, None);
        assert_eq!(batch.len(), 3);
        assert!(!batch.is_empty());
        bulk.note_batches([ProvenanceBatch::new(), batch]);
        assert_eq!(bulk.build(), expected.build());
    }

    #[test]
    fn bulk_provenance_leaves_exactness_and_collision_checks_unchanged() {
        let streams = [StreamHandle::new(crate::stream_name!("first"))];
        let mut builder = seeded(&streams);
        let exactness = builder.annotations().exactness().clone();
        builder.note_batches(batched(
            &streams,
            &[(0, "b", 0, 5, None), (1, "z", 0, 6, None)],
            1,
            true,
        ));
        builder.note_batches(std::iter::empty());
        let mut tables = builder.build();
        assert_eq!(tables.exactness(), &exactness);
        assert_eq!(
            tables.exactness()["b"],
            ExactnessNote::Entity {
                entity: Inexactness::Inferred,
                fields: BTreeMap::new(),
            }
        );

        let mut other = AnnotationBuilder::new();
        other.note("z", &streams[0], 9, None);
        let error = tables
            .append(other.build())
            .expect_err("a bulk note keys the table like a single note");
        assert_eq!(error.id, "z");
        let mut exact_only = AnnotationBuilder::new();
        exact_only.exactness("d", Exactness::Derived);
        assert_eq!(
            tables
                .append(exact_only.build())
                .expect_err("exactness keys still collide")
                .id,
            "d"
        );
    }

    #[test]
    fn repeated_note_replaces_location_and_clears_the_previous_tag() {
        let mut builder = AnnotationBuilder::new();
        let first = StreamHandle::new(crate::stream_name!("first"));
        let second = StreamHandle::new(crate::stream_name!("second"));

        builder.note("entity", &first, 7, Some("stale"));
        builder.note("entity", &second, 11, None);

        let annotations = builder.build();
        let provenance = &annotations.provenance["entity"];
        assert_eq!(provenance.stream(), "second");
        assert_eq!(provenance.offset, Some(11));
        assert_eq!(provenance.tag, None);

        let wire = json::to_value(&annotations).expect("serialize annotations");
        let restored: Annotations = json::from_value(wire).expect("annotation wire round-trips");
        assert_eq!(restored, annotations);
    }

    #[test]
    fn annotation_provenance_names_its_stream_and_refuses_the_deleted_index_table() {
        let mut builder = AnnotationBuilder::new();
        let stream = StreamHandle::new(crate::stream_name!("f3d:Breps.BlobParts/body.smbh"));
        builder.note("f3d:body#0", &stream, 42, Some("body"));
        let annotations = builder.build();

        let value = json::to_value(&annotations).unwrap();
        assert!(value.get("streams").is_none());
        assert_eq!(
            value["provenance"]["f3d:body#0"]["stream"],
            "f3d:Breps.BlobParts/body.smbh"
        );
        assert_eq!(json::from_value::<Annotations>(value).unwrap(), annotations);

        let error = json::from_value::<Annotations>(cadmpeg_core::json!({
            "streams": ["f3d:native"],
            "provenance": {
                "f3d:body#0": {"stream": "f3d:native", "offset": 42}
            }
        }))
        .unwrap_err()
        .to_string();
        assert!(error.contains("unknown field `streams`"), "{error}");

        let error = json::from_value::<Annotations>(cadmpeg_core::json!({
            "provenance": {
                "f3d:body#0": {"stream": "", "offset": 42}
            }
        }))
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("a source stream name cannot be empty"),
            "{error}"
        );
    }

    #[test]
    fn exactness_table_stays_sparse() {
        let mut builder = AnnotationBuilder::new();

        builder
            .derived("f3d:edge#0", "param_range")
            .expect("nonempty exactness field")
            .exactness("f3d:edge#0", Exactness::Inferred);
        builder
            .field_exactness("f3d:edge#0", "param_range", Exactness::ByteExact)
            .expect("nonempty exactness field");

        let expected_fields = BTreeMap::from([(
            FieldName::try_from("param_range".to_string()).expect("nonempty path"),
            Exactness::ByteExact,
        )]);
        assert_eq!(
            builder.state.annotations.exactness["f3d:edge#0"],
            ExactnessNote::Entity {
                entity: Inexactness::Inferred,
                fields: expected_fields,
            }
        );

        builder.exactness("f3d:edge#0", Exactness::ByteExact);
        assert!(builder.state.annotations.exactness.is_empty());
    }

    #[test]
    fn an_entity_note_refuses_byte_exact_and_a_field_note_refuses_an_empty_map() {
        let error = json::from_value::<ExactnessNote>(cadmpeg_core::json!({
            "kind": "entity", "entity": "byte_exact"
        }))
        .expect_err("byte-exact is the implicit entity exactness");
        assert!(error.to_string().contains("unknown variant"), "{error}");

        let error = json::from_value::<ExactnessNote>(cadmpeg_core::json!({
            "kind": "fields", "fields": {}
        }))
        .expect_err("a field note carries at least one override");
        assert!(
            error.to_string().contains("needs a field override"),
            "{error}"
        );
    }

    #[test]
    fn explicit_field_exactness_survives_an_equal_entity_note() {
        let wire = cadmpeg_core::json!({
            "kind": "entity", "entity": "derived",
            "fields": {"geometry": "derived"}
        });
        let note: ExactnessNote = json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(note).unwrap(), wire);

        for entity_first in [false, true] {
            let mut builder = AnnotationBuilder::new();
            if entity_first {
                builder.exactness("nx:model:surface#1", Exactness::Derived);
            }
            builder
                .derived("nx:model:surface#1", "geometry")
                .expect("nonempty exactness field");
            if !entity_first {
                builder.exactness("nx:model:surface#1", Exactness::Derived);
            }
            assert_eq!(
                json::to_value(&builder.state.annotations.exactness["nx:model:surface#1"]).unwrap(),
                if entity_first {
                    wire.clone()
                } else {
                    cadmpeg_core::json!({"kind": "entity", "entity": "derived", "fields": {}})
                }
            );
        }
    }

    #[test]
    fn exactness_field_admission_rejects_empty_keys_without_mutation() {
        let id = "test:model:point#0";
        let mut builder = AnnotationBuilder::new();
        builder.exactness(id, Exactness::Inferred);
        builder.derived(id, "position.x").expect("nonempty path");
        let before = json::to_value(&builder.state.annotations).expect("serialize annotations");
        for exactness in [
            Exactness::ByteExact,
            Exactness::Derived,
            Exactness::Inferred,
        ] {
            let error = builder
                .field_exactness(id, "", exactness)
                .expect_err("empty path");
            assert!(
                error.to_string().contains("field name cannot be empty"),
                "{error}"
            );
            assert_eq!(
                json::to_value(&builder.state.annotations).expect("serialize annotations"),
                before
            );
        }
        assert!(builder.derived(id, "").is_err());
        assert_eq!(
            json::to_value(&builder.state.annotations).expect("serialize annotations"),
            before
        );
        for wire in [
            cadmpeg_core::json!({"kind": "entity", "entity": "derived", "fields": {"": "derived"}}),
            cadmpeg_core::json!({"kind": "fields", "fields": {"": "derived"}}),
        ] {
            let error = json::from_value::<ExactnessNote>(wire).expect_err("empty field key");
            assert!(
                error.to_string().contains("field name cannot be empty"),
                "{error}"
            );
        }
        let wire = cadmpeg_core::json!({
            "kind": "entity", "entity": "derived",
            "fields": {"position.x": "byte_exact"}
        });
        let admitted: ExactnessNote = json::from_value(wire.clone()).expect("nonempty path");
        assert_eq!(json::to_value(admitted).expect("serialize note"), wire);
    }
    #[test]
    fn repeated_exactness_field_keys_are_refused_through_the_decode_sidecar() {
        let ir = crate::examples::unit_cube().expect("valid cube");
        let ir_json = ir.to_canonical_json().expect("serialize CADIR");
        let id = ir.geometry.points[0].id.as_str();
        for scope in ["entity", "fields"] {
            let mut builder = AnnotationBuilder::new();
            if scope == "entity" {
                builder.exactness(id, Exactness::Inferred);
            }
            builder.derived(id, "position").expect("nonempty field");
            let report = crate::report::decode::DecodeReport::unclassified(
                crate::codec_id!("test"),
                crate::report::decode::DecodeTransfer::at(
                    cadmpeg_core::decode::DecodeDepth::Design,
                    true,
                ),
                BTreeMap::new(),
                Vec::new(),
                Vec::new(),
                crate::report::decode::TransferLedger::default(),
            );
            let sidecar = crate::source_fidelity::DecodeSidecar::bind_sha256(
                crate::hash::digest::Sha256Digest::digest(ir_json.as_bytes()),
                report,
                crate::SourceFidelity::with_annotations(
                    builder.build(),
                    crate::hash::digest::Sha256Digest::digest(b"test source"),
                ),
            );
            let text = json::to_string(&sidecar).expect("serialize sidecar");
            assert_eq!(
                crate::source_fidelity::DecodeSidecar::read(&text)
                    .map(|(sidecar, _)| sidecar)
                    .unwrap(),
                sidecar
            );
            assert_eq!(text.matches(r#""position":"derived""#).count(), 1);
            let duplicate = text.replace(
                r#""position":"derived""#,
                r#""position":"derived","position":"unknown""#,
            );
            let error = crate::source_fidelity::DecodeSidecar::read(&duplicate)
                .map(|(sidecar, _)| sidecar)
                .expect_err("a repeated field key cannot replace its first value");
            assert!(
                error.to_string().contains("duplicate key position"),
                "{scope}: {error}"
            );
        }
    }
}

mod serialization;
