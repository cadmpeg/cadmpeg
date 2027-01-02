// SPDX-License-Identifier: Apache-2.0
//! Structured names: how the design produced an entity.
//!
//! An entity's record id persists only while the source's kernel keeps the
//! entity. A name survives a rebuild by another application. A structured
//! name states meaning and a discriminator among entities of equal meaning;
//! the source's own allocations live only in [`NameEntry::native`].

use std::collections::{BTreeMap, BTreeSet};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use cadmpeg_core::text::{is_codec_id, NonBlankString};
pub use cadmpeg_core::text::{CodecId, StaticCodecId};
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, Serializer};

use super::ids::ContainerId;
use super::refs::EntityRef;
use crate::design::ids::FeatureId;
use crate::design::ids::{SketchEntityId, SpatialSketchEntityId};
use crate::ids::{BodyId, FaceId};

/// A text `codec:name` (§2.7): a codec id, `:`, and a name that holds a
/// character that is not white space. Build a compile-time name with
/// [`crate::codec_name!`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String")]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
pub struct CodecName(String);

one_zero_wrapper!(CodecName);

/// A static `codec:name` whose form was admitted during const evaluation:
/// a codec id, `:`, and a name that starts with an ASCII character that is
/// not white space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaticCodecName(&'static str);

impl StaticCodecName {
    /// Admit a static `codec:name`, returning `None` for text of another
    /// form.
    #[must_use]
    pub const fn new(text: &'static str) -> Option<Self> {
        let bytes = text.as_bytes();
        let mut colon = 0;
        while colon < bytes.len() && bytes[colon] != b':' {
            colon += 1;
        }
        if colon == 0 || colon + 1 >= bytes.len() {
            return None;
        }
        let (codec, _) = bytes.split_at(colon);
        if is_codec_id(codec) && bytes[colon + 1].is_ascii_graphic() {
            Some(Self(text))
        } else {
            None
        }
    }
}

impl CodecName {
    /// The text `codec:name`, or `None` where `name` holds only white
    /// space.
    #[must_use]
    pub fn new(codec: &CodecId, name: &str) -> Option<Self> {
        name.chars()
            .any(|character| !character.is_whitespace())
            .then(|| Self(format!("{codec}:{name}")))
    }

    /// Construct a name from a static proof.
    #[must_use]
    pub fn from_static(name: StaticCodecName) -> Self {
        Self(name.0.to_owned())
    }

    /// The text `codec:name`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for CodecName {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.split_once(':')
            .and_then(|(codec, name)| Self::new(&CodecId::new(codec)?, name))
            .ok_or("not of the form codec:name")
    }
}

impl Serialize for CodecName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl std::fmt::Display for CodecName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Lookup by the plain string the name spells. `Ord` and `Hash` are derived
/// over the same `String`.
impl std::borrow::Borrow<str> for CodecName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for CodecName {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "CodecName".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let pattern = format!(
            r"^[a-z0-9]+:[\s\S]*[^{}]",
            cadmpeg_core::text::UNICODE_WHITESPACE_CLASS
        );
        schemars::json_schema!({
            "description": "A codec id, `:`, and a name that holds a character that is not white space.",
            "type": "string",
            "pattern": pattern
        })
    }
}

/// Build a checked [`CodecName`] from a constant.
///
/// ```compile_fail
/// let _ = cadmpeg_ir::codec_name!("thickness");
/// ```
#[macro_export]
macro_rules! codec_name {
    ($name:expr) => {{
        const STATIC_CODEC_NAME: $crate::design::names::StaticCodecName =
            match $crate::design::names::StaticCodecName::new($name) {
                Some(name) => name,
                None => panic!("a codec name is a codec id, `:`, and a name"),
            };
        $crate::design::names::CodecName::from_static(STATIC_CODEC_NAME)
    }};
}

/// A byte string, written in RFC 4648 base64.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String")]
#[derive(cadmpeg_derive::OneZero)]
pub struct Base64Bytes(pub Vec<u8>);

impl Serialize for Base64Bytes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(&self.0))
    }
}

impl TryFrom<String> for Base64Bytes {
    type Error = &'static str;

    /// Admits canonical RFC 4648 base64: the text that encoding its bytes
    /// writes.
    fn try_from(text: String) -> Result<Self, Self::Error> {
        STANDARD
            .decode(&text)
            .ok()
            .filter(|bytes| STANDARD.encode(bytes) == text)
            .map(Self)
            .ok_or("not canonical RFC 4648 base64")
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for Base64Bytes {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Base64Bytes".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A byte string, written in RFC 4648 base64.",
            "type": "string",
            "contentEncoding": "base64"
        })
    }
}

/// For each key of `claims`, the value that all its claims state; `None` where
/// two of them differ.
fn agreed<K: Ord, V: PartialEq>(
    claims: impl IntoIterator<Item = (K, V)>,
) -> BTreeMap<K, Option<V>> {
    let mut agreed = BTreeMap::<K, Option<V>>::new();
    for (key, value) in claims {
        match agreed.entry(key) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(Some(value));
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                slot.get_mut().take_if(|held| *held != value);
            }
        }
    }
    agreed
}

/// The names of the entities of one state, keyed by entity.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct NameTable(
    #[serde(with = "cadmpeg_core::distinct_keys::pairs")]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "BTreeSet<(EntityRef, NameEntry)>")
    )]
    BTreeMap<EntityRef, NameEntry>,
);

impl Serialize for NameTable {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        crate::arena_records::serialize_pairs(&self.0, serializer)
    }
}

one_zero_wrapper!(NameTable);

impl NameTable {
    /// The entries, in entity order.
    #[must_use]
    pub const fn entries(&self) -> &BTreeMap<EntityRef, NameEntry> {
        &self.0
    }

    /// Consume the table, retaining its ordered entries without cloning names.
    #[must_use]
    pub fn into_entries(self) -> BTreeMap<EntityRef, NameEntry> {
        self.0
    }

    /// Names each body that the claims of exactly one feature produced by
    /// that feature. A body that two features claim gets no name, and a name
    /// that is there stays. Returns the bodies that it named.
    pub fn name_produced_bodies(
        &mut self,
        claims: impl IntoIterator<Item = (BodyId, FeatureId)>,
    ) -> Vec<BodyId> {
        let mut named = Vec::new();
        for (body, feature) in agreed(claims) {
            let Some(feature) = feature else { continue };
            let entity = EntityRef::Body(body.clone());
            if self.name_unnamed(entity, TopoName::made_body(feature, None)) {
                named.push(body);
            }
        }
        named
    }

    /// Gives each face the name that all its claims state. A face with two
    /// different claims gets no name, and a name that is there stays. Returns
    /// the number of faces whose claims differ.
    pub fn name_claimed_faces(
        &mut self,
        claims: impl IntoIterator<Item = (FaceId, TopoName)>,
    ) -> usize {
        let mut differing = 0_usize;
        for (face, name) in agreed(claims) {
            match name {
                Some(name) => {
                    self.name_unnamed(EntityRef::Face(face), name);
                }
                None => differing += 1,
            }
        }
        differing
    }

    /// Gives `entity` the name `name` where it has none. Whether it did.
    fn name_unnamed(&mut self, entity: EntityRef, name: TopoName) -> bool {
        let entry = self.0.entry(entity).or_insert_with(NameEntry::new);
        let unnamed = entry.name.is_none();
        if unnamed {
            entry.name = Some(name);
        }
        unnamed
    }

    pub(crate) fn entries_mut(&mut self) -> &mut BTreeMap<EntityRef, NameEntry> {
        &mut self.0
    }
}

impl From<BTreeMap<EntityRef, NameEntry>> for NameTable {
    fn from(entries: BTreeMap<EntityRef, NameEntry>) -> Self {
        Self(entries)
    }
}

/// The names of one entity. An entry holds at least one of `name` and
/// `native`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct NameEntry {
    /// The structured name. `None` where no feature of the document produced
    /// the entity, or where the source name names no feature.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<TopoName>,
    /// The source's own name in full.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native"
    )]
    pub native: Option<NativeName>,
}

/// The source's own name for an entity or a state, tagged with its codec.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct NativeName {
    /// The codec whose source states the name.
    pub codec: CodecId,
    /// The name as the source stores it.
    pub value: NativeNameValue,
}

impl NativeName {
    /// A text name of `codec`.
    #[must_use]
    pub fn text(codec: CodecId, name: NonBlankString) -> Self {
        Self {
            codec,
            value: NativeNameValue::Text(name),
        }
    }
}

/// The stored form of a native name.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub enum NativeNameValue {
    /// A text name.
    Text(NonBlankString),
    /// A name of integers.
    Integers(Vec<i64>),
    /// A name of bytes.
    Bytes(Base64Bytes),
}

/// The coordinates of one instance of a pattern.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct InstanceIndex(pub Vec<i32>);

/// A structured name: the meaning of an entity and a discriminator among
/// entities of equal meaning. Equality is structural; a name contains no
/// coordinate and no source allocation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "TopoNameWire"))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields,
    from = "TopoNameWire"
)]
#[derive(cadmpeg_derive::Identities)]
pub enum TopoName {
    /// An entity that a feature generates.
    Generated {
        /// The kind of the entity.
        kind: NameKind,
        /// The feature that produced the entity.
        feature: FeatureId,
        /// The entity's role in the feature. `None` where the source names
        /// the producing feature and no role.
        #[serde(skip_serializing_if = "Option::is_none")]
        role: Option<GenerationRole>,
        /// The entity that generated this one.
        #[serde(skip_serializing_if = "Option::is_none")]
        generator: Option<Generator>,
        /// The source's own discriminator among entities of equal meaning,
        /// stated only where the source stores one.
        #[serde(skip_serializing_if = "Option::is_none")]
        index: Option<u32>,
    },
    /// A copy that a feature made, by its instance coordinates.
    Instance {
        /// The feature that made the copy.
        feature: FeatureId,
        /// The copy's instance coordinates.
        instance: InstanceIndex,
        /// The name of the entity copied.
        of: Box<TopoName>,
    },
    /// A fillet or chamfer face.
    Blend {
        /// The blend feature.
        feature: FeatureId,
        /// The faces the blend joins, only where the source stores them as
        /// the name.
        between: Vec<TopoName>,
        /// The source's own discriminator among entities of equal meaning.
        #[serde(skip_serializing_if = "Option::is_none")]
        index: Option<u32>,
    },
    /// An edge, by the faces beside it and the faces at its ends.
    Bounded {
        /// The faces beside the edge.
        faces: BTreeSet<TopoName>,
        /// The faces at the edge's ends, where the source records them.
        ends: BTreeSet<TopoName>,
        /// The source's own discriminator among entities of equal meaning.
        #[serde(skip_serializing_if = "Option::is_none")]
        index: Option<u32>,
    },
    /// A vertex, by the faces that meet at it.
    Meeting {
        /// The faces that meet at the vertex.
        faces: BTreeSet<TopoName>,
        /// The source's own discriminator among entities of equal meaning.
        #[serde(skip_serializing_if = "Option::is_none")]
        index: Option<u32>,
    },
    /// An entity that a feature modified.
    Modified {
        /// The feature that modified the entity.
        feature: FeatureId,
        /// The name of the entity before the modification.
        from: Box<TopoName>,
    },
    /// A piece of a split entity.
    Split {
        /// The feature that split the entity, where the source stores it.
        #[serde(skip_serializing_if = "Option::is_none")]
        feature: Option<FeatureId>,
        /// The name of the entity that was split.
        from: Box<TopoName>,
        /// The piece, where the source states one.
        #[serde(skip_serializing_if = "Option::is_none")]
        piece: Option<u32>,
        /// The semantic side of the oriented splitter, where one is stated.
        /// Distinct from `piece`, the source's own discriminator.
        #[serde(skip_serializing_if = "Option::is_none")]
        side: Option<SplitSide>,
    },
    /// An entity merged from others of one kind.
    Merged {
        /// The feature that merged the entities, where the source stores it.
        #[serde(skip_serializing_if = "Option::is_none")]
        feature: Option<FeatureId>,
        /// The names of the merged entities.
        from: BTreeSet<TopoName>,
    },
    /// A body whose identity is its container.
    Root {
        /// The container.
        container: ContainerId,
    },
}

impl TopoName {
    /// The name of a body that `feature` makes, `index` in the order of its
    /// bodies.
    pub const fn made_body(feature: FeatureId, index: Option<u32>) -> Self {
        Self::Generated {
            kind: NameKind::Body,
            feature,
            role: Some(GenerationRole::Body),
            generator: None,
            index,
        }
    }

    /// The edge between `faces`, with the faces at its `ends`, without an
    /// index. Two faces that the source cannot tell apart are one member.
    #[must_use]
    pub fn between(faces: impl IntoIterator<Item = Self>, ends: BTreeSet<Self>) -> Self {
        Self::Bounded {
            faces: faces.into_iter().collect(),
            ends,
            index: None,
        }
    }

    /// The vertex where `faces` meet, without an index.
    #[must_use]
    pub fn meeting(faces: impl IntoIterator<Item = Self>) -> Self {
        Self::Meeting {
            faces: faces.into_iter().collect(),
            index: None,
        }
    }

    /// The edge between the two `faces`, with the faces at its `ends`. Two
    /// faces of one name bound no edge.
    #[must_use]
    pub fn edge_of_two(faces: [Self; 2], ends: BTreeSet<Self>) -> Option<Self> {
        (faces[0] != faces[1]).then(|| Self::between(faces, ends))
    }

    /// The vertex where `faces` meet, where at least `least` of them differ.
    #[must_use]
    pub fn meeting_of(faces: impl IntoIterator<Item = Self>, least: usize) -> Option<Self> {
        let faces = faces.into_iter().collect::<BTreeSet<_>>();
        (faces.len() >= least).then(|| Self::meeting(faces))
    }

    /// This name and every name nested in it, this name first.
    pub fn nested(&self) -> impl Iterator<Item = &Self> {
        let mut next = Some(self);
        let mut open = Vec::new();
        std::iter::from_fn(move || {
            let name = next.take().or_else(|| open.pop())?;
            match name {
                Self::Generated {
                    generator: Some(Generator::Entity(inner)),
                    ..
                }
                | Self::Instance { of: inner, .. }
                | Self::Modified { from: inner, .. }
                | Self::Split { from: inner, .. } => next = Some(&**inner),
                Self::Blend { between, .. } => open.extend(between.iter().rev()),
                Self::Bounded { faces, ends, .. } => {
                    open.extend(ends.iter().rev());
                    open.extend(faces.iter().rev());
                }
                Self::Meeting { faces: parts, .. } | Self::Merged { from: parts, .. } => {
                    open.extend(parts.iter().rev());
                }
                Self::Generated { .. } | Self::Root { .. } => {}
            }
            Some(name)
        })
    }

    /// The feature that makes the entity, where the name states one.
    #[must_use]
    pub const fn feature(&self) -> Option<&FeatureId> {
        match self {
            Self::Generated { feature, .. }
            | Self::Instance { feature, .. }
            | Self::Blend { feature, .. }
            | Self::Modified { feature, .. } => Some(feature),
            Self::Split { feature, .. } | Self::Merged { feature, .. } => feature.as_ref(),
            Self::Bounded { .. } | Self::Meeting { .. } | Self::Root { .. } => None,
        }
    }

    /// Every feature that this name and the names nested in it state.
    pub fn features(&self) -> impl Iterator<Item = &FeatureId> {
        self.nested().filter_map(Self::feature)
    }

    /// The kinds the name derives (§5.7): one kind, or several where the
    /// members of a `Merged` name disagree, or none for a `Merged` name of no
    /// members.
    #[must_use]
    pub fn kinds(&self) -> BTreeSet<NameKind> {
        self.stated_kinds().collect()
    }

    /// The one kind the name derives. `None` where it derives none or several.
    #[must_use]
    pub fn kind(&self) -> Option<NameKind> {
        let mut kinds = self.stated_kinds();
        kinds
            .next()
            .filter(|first| kinds.all(|kind| kind == *first))
    }

    fn stated_kinds(&self) -> impl Iterator<Item = NameKind> + '_ {
        let mut next = Some(self);
        let mut open = Vec::new();
        std::iter::from_fn(move || loop {
            match next.take().or_else(|| open.pop())? {
                Self::Generated { kind, .. } => return Some(*kind),
                Self::Blend { .. } => return Some(NameKind::Face),
                Self::Bounded { .. } => return Some(NameKind::Edge),
                Self::Meeting { .. } => return Some(NameKind::Vertex),
                Self::Root { .. } => return Some(NameKind::Body),
                Self::Instance { of: inner, .. }
                | Self::Modified { from: inner, .. }
                | Self::Split { from: inner, .. } => next = Some(&**inner),
                Self::Merged { from, .. } => open.extend(from.iter().rev()),
            }
        })
    }
}

/// The wire form of [`TopoName`].
#[derive(cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum TopoNameWire {
    /// An entity that a feature generates.
    Generated {
        /// The kind of the entity.
        kind: NameKind,
        /// The feature that produced the entity.
        feature: FeatureId,
        /// The entity's role in the feature. `None` where the source names
        /// the producing feature and no role.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_role"
        )]
        role: Option<GenerationRole>,
        /// The entity that generated this one.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_generator"
        )]
        generator: Option<Generator>,
        /// The source's own discriminator among entities of equal meaning,
        /// stated only where the source stores one.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_index"
        )]
        index: Option<u32>,
    },
    /// A copy that a feature made, by its instance coordinates.
    Instance {
        /// The feature that made the copy.
        feature: FeatureId,
        /// The copy's instance coordinates.
        instance: InstanceIndex,
        /// The name of the entity copied.
        of: Box<TopoName>,
    },
    /// A fillet or chamfer face.
    Blend {
        /// The blend feature.
        feature: FeatureId,
        /// The faces the blend joins, only where the source stores them as
        /// the name.
        between: Vec<TopoName>,
        /// The source's own discriminator among entities of equal meaning.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_index"
        )]
        index: Option<u32>,
    },
    /// An edge, by the faces beside it and the faces at its ends.
    Bounded {
        /// The faces beside the edge.
        #[serde(with = "cadmpeg_core::distinct_keys::set")]
        #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<TopoName>"))]
        faces: BTreeSet<TopoName>,
        /// The faces at the edge's ends, where the source records them.
        #[serde(with = "cadmpeg_core::distinct_keys::set")]
        #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<TopoName>"))]
        ends: BTreeSet<TopoName>,
        /// The source's own discriminator among entities of equal meaning.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_index"
        )]
        index: Option<u32>,
    },
    /// A vertex, by the faces that meet at it.
    Meeting {
        /// The faces that meet at the vertex.
        #[serde(with = "cadmpeg_core::distinct_keys::set")]
        #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<TopoName>"))]
        faces: BTreeSet<TopoName>,
        /// The source's own discriminator among entities of equal meaning.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_index"
        )]
        index: Option<u32>,
    },
    /// An entity that a feature modified.
    Modified {
        /// The feature that modified the entity.
        feature: FeatureId,
        /// The name of the entity before the modification.
        from: Box<TopoName>,
    },
    /// A piece of a split entity.
    Split(SplitName),
    /// An entity merged from others of one kind.
    Merged(MergedName),
    /// A body whose identity is its container.
    Root {
        /// The container.
        container: ContainerId,
    },
}

/// The fields of [`TopoName::Split`] on the wire.
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct SplitName {
    /// The feature that split the entity, where the source stores it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_feature"
    )]
    feature: Option<FeatureId>,
    /// The name of the entity that was split.
    from: Box<TopoName>,
    /// The piece, where the source states one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_piece"
    )]
    piece: Option<u32>,
    /// The semantic side of the oriented splitter, where one is stated.
    /// Distinct from `piece`, the source's own discriminator.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_side"
    )]
    side: Option<SplitSide>,
}

/// The fields of [`TopoName::Merged`] on the wire.
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct MergedName {
    /// The feature that merged the entities, where the source stores it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_feature"
    )]
    feature: Option<FeatureId>,
    /// The names of the merged entities.
    #[serde(with = "cadmpeg_core::distinct_keys::set")]
    #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<TopoName>"))]
    from: BTreeSet<TopoName>,
}

impl From<TopoNameWire> for TopoName {
    fn from(wire: TopoNameWire) -> Self {
        match wire {
            TopoNameWire::Generated {
                kind,
                feature,
                role,
                generator,
                index,
            } => Self::Generated {
                kind,
                feature,
                role,
                generator,
                index,
            },
            TopoNameWire::Instance {
                feature,
                instance,
                of,
            } => Self::Instance {
                feature,
                instance,
                of,
            },
            TopoNameWire::Blend {
                feature,
                between,
                index,
            } => Self::Blend {
                feature,
                between,
                index,
            },
            TopoNameWire::Bounded { faces, ends, index } => Self::Bounded { faces, ends, index },
            TopoNameWire::Meeting { faces, index } => Self::Meeting { faces, index },
            TopoNameWire::Modified { feature, from } => Self::Modified { feature, from },
            TopoNameWire::Split(SplitName {
                feature,
                from,
                piece,
                side,
            }) => Self::Split {
                feature,
                from,
                piece,
                side,
            },
            TopoNameWire::Merged(MergedName { feature, from }) => Self::Merged { feature, from },
            TopoNameWire::Root { container } => Self::Root { container },
        }
    }
}

/// The kind of a named entity. `Surface` and `Curve` names identify carriers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum NameKind {
    /// A body.
    Body,
    /// A surface carrier.
    Surface,
    /// A face.
    Face,
    /// A curve carrier.
    Curve,
    /// An edge.
    Edge,
    /// A vertex.
    Vertex,
}

/// Which side of an oriented splitter a split piece lies on.
///
/// The side is semantic. It is distinct from the source piece number
/// [`TopoName::Split`] stores in `piece`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum SplitSide {
    /// The positive side of an oriented splitting plane or face normal.
    Positive,
    /// The negative side of an oriented splitting plane or face normal.
    Negative,
    /// The inside of a closed splitting loop.
    Inside,
    /// The outside of a closed splitting loop.
    Outside,
    /// The left side of an open oriented splitting curve.
    Left,
    /// The right side of an open oriented splitting curve.
    Right,
}

/// The entity that generated a named entity.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum Generator {
    /// A sketch curve or a sketch point.
    SketchEntity(SketchEntityId),
    /// A path's spatial-sketch entity.
    SpatialSketchEntity(SpatialSketchEntityId),
    /// The entity that this one derives from, by its name.
    Entity(Box<TopoName>),
}

/// The role of a generated entity in the feature that produced it.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub enum GenerationRole {
    /// The cap of a swept solid at the end of the span against the sweep's
    /// direction.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Start,
    /// The cap of a swept solid along the sweep's direction.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    End,
    /// A face swept from a profile entity.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Side,
    /// An edge or face that a closed entity closes on.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Seam,
    /// The body.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Body,
    /// A face of a hole, by its place in the hole's shape.
    Hole(HoleFaceRole),
    /// A source role code whose meaning is not established, written
    /// `codec:code`.
    Other(CodecName),
}

/// The place of a face in a hole's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum HoleFaceRole {
    /// The bore's wall, a tapered bore's cone included.
    BoreWall,
    /// The bore's flat or drill-point bottom.
    Bottom,
    /// A counterbore's or spotface's wall.
    HeadWall,
    /// A counterbore's or spotface's floor.
    HeadFloor,
    /// A countersink's cone or a counterdrill's entry cone.
    HeadCone,
}

cadmpeg_core::named_optional_field!(deserialize_feature, FeatureId, "feature");
cadmpeg_core::named_optional_field!(deserialize_generator, Generator, "generator");
cadmpeg_core::named_optional_field!(deserialize_index, u32, "index");
cadmpeg_core::named_optional_field!(deserialize_name, TopoName, "name");
cadmpeg_core::named_optional_field!(deserialize_native, NativeName, "native");
cadmpeg_core::named_optional_field!(deserialize_piece, u32, "piece");
cadmpeg_core::named_optional_field!(deserialize_side, SplitSide, "side");
cadmpeg_core::named_optional_field!(deserialize_role, GenerationRole, "role");

#[cfg(test)]
mod tests;
