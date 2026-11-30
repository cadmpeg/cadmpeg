// SPDX-License-Identifier: Apache-2.0
//! Named contents an occurrence can show in place of its prototype's full
//! content (CADIR v11 §8.1).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::ExternalDocument;
use crate::design::selection::OccurrencePath;
use crate::features::FeatureId;
use crate::ids::{BodyId, OccurrenceId};

/// A named content of a definition. Its name is unique in the definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Representation {
    /// The representation's name, by which an occurrence names it.
    pub name: NonBlankString,
    /// What the representation shows. `None` means the document does not
    /// state it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_content"
    )]
    pub content: Option<RepresentationContent>,
    /// `Some(true)` for the one the source shows by default. `None` means
    /// the source does not mark this representation as the default.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_default"
    )]
    pub default: Option<bool>,
    /// Format-native object supplying this representation.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<String>,
}

/// What a representation shows.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RepresentationContent {
    /// The listed records of the definition, and nothing else of it.
    Listed(ListedContent),
    /// A rule over the instances inside the definition.
    Members(MemberRule),
    /// An alternate document that stands for the definition.
    Document(ExternalDocument),
}

/// The records of a definition that a representation shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ListedContent {
    /// Bodies the definition owns, in the current geometry or in a stored
    /// state.
    pub bodies: Vec<BodyId>,
    /// Datum and curve features of the definition's scope. Empty where
    /// `design` is out of scope (§2.1).
    pub features: Vec<FeatureId>,
    /// Occurrences the definition owns.
    pub occurrences: Vec<OccurrenceId>,
}

/// The content of its prototype that an occurrence shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum RepresentationRef {
    /// The prototype's full content.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Full,
    /// The prototype's representation of this name.
    Named(NonBlankString),
}

/// A rule over the instances inside a definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MemberRule {
    /// The action applied to an instance no member names; `None` does not
    /// state it. Not `Substitute` or `ReplaceBy`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unlisted"
    )]
    pub unlisted: Option<MemberAction>,
    /// The instances the rule names.
    pub members: Vec<RepresentationMember>,
}

/// One instance a member rule names, and what the rule does with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RepresentationMember {
    /// The instance, by its path from the definition.
    pub path: OccurrencePath,
    /// What the representation does with it.
    pub action: MemberAction,
}

/// What a representation does with an instance.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum MemberAction {
    /// The representation includes the instance.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Include,
    /// The representation excludes the instance.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Exclude,
    /// The instance shows its prototype's representation of this name.
    Substitute(NonBlankString),
    /// The instance shows as these other occurrences of the definition.
    ReplaceBy(Vec<OccurrencePath>),
    /// The instance shows at a reduced level of detail.
    Detail(RepresentationDetail),
    /// An action whose stored code is not read.
    Native(NonBlankString),
}

/// A reduced level of detail of an instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RepresentationDetail {
    /// Its complete geometry.
    Geometry,
    /// Display data only.
    Graphics,
    /// Light-weight display data.
    LightGraphics,
    /// A symbol.
    Symbol,
    /// Its bounding box.
    BoundingBox,
    /// Its default envelope.
    Envelope,
}

cadmpeg_core::named_optional_field!(deserialize_content, RepresentationContent, "content");
cadmpeg_core::named_optional_field!(deserialize_default, bool, "default");
cadmpeg_core::named_optional_field!(deserialize_native_ref, String, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_unlisted, MemberAction, "unlisted");
