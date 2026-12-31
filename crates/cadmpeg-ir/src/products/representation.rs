// SPDX-License-Identifier: Apache-2.0
//! Named contents an occurrence can show in place of its prototype's full
//! content (CADIR v11 §8.1).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Occurrence, ProductDefinition};
use crate::design::ids::FeatureId;
use crate::design::nested_override::RepresentationRef;
use crate::design::selection::OccurrencePath;
use crate::ids::{BodyId, OccurrenceId};
use crate::provenance::ExternalDocument;

/// A named content of a definition. Its name is unique in the definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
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
}

/// What a representation shows.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum RepresentationContent {
    /// The listed records of the definition, and nothing else of it.
    Listed(ListedContent),
    /// A rule over the instances inside the definition.
    Members(MemberRule),
    /// An alternate document that stands for the definition.
    Document(ExternalDocument),
}

/// The records of a definition that a representation shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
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

/// A rule over the instances inside a definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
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
#[derive(cadmpeg_derive::Identities)]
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
#[derive(cadmpeg_derive::Identities)]
pub enum MemberAction {
    /// The representation includes the instance as its own state states it.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Include,
    /// The representation excludes the instance and everything under it.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Exclude,
    /// The instance shows its prototype's representation of this name.
    Substitute(NonBlankString),
    /// The instance shows as these other occurrences of the definition, which
    /// are suppressed in their base state.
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
#[derive(cadmpeg_derive::Identities)]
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
cadmpeg_core::named_optional_field!(deserialize_unlisted, MemberAction, "unlisted");

/// The `Listed` content that `occurrence` selects on `prototype`, falling
/// back to `prototype.default_representation`. Returns `None` for `Full`,
/// `Members`, `Document`, unstated content, or an unknown name.
#[must_use]
pub fn selected_listed_content<'a>(
    prototype: &'a ProductDefinition,
    occurrence: &Occurrence,
) -> Option<&'a ListedContent> {
    let shown = occurrence
        .representation
        .as_ref()
        .or(prototype.default_representation.as_ref())?;
    let RepresentationRef::Named(name) = shown else {
        return None;
    };
    let representation = prototype
        .representations
        .as_deref()?
        .iter()
        .find(|entry| entry.name == *name)?;
    match &representation.content {
        Some(RepresentationContent::Listed(listed)) => Some(listed),
        Some(RepresentationContent::Members(_) | RepresentationContent::Document(_)) | None => None,
    }
}
