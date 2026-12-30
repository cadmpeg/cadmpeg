// SPDX-License-Identifier: Apache-2.0
//! The source document of a derive operation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::is_guid_hyphenated;
use serde::{Deserialize, Serialize};

use crate::records::identity::NativeRecordId;

cadmpeg_core::named_optional_field!(deserialize_source_asset, String, "source_asset");
cadmpeg_core::named_optional_field!(deserialize_source_version_urn, String, "source_version_urn");
cadmpeg_core::named_optional_field!(
    deserialize_matches_source_identity,
    bool,
    "matches_source_identity"
);
cadmpeg_core::named_optional_field!(
    deserialize_other_identity,
    DesignDerivedIdentity,
    "other_identity"
);

/// How a `DerivedContext` record stores the document that it names, by the
/// version of its base type `ExternalDerived`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DerivedContextForm {
    /// A source element that is a cross-document reference.
    Urn,
    /// A source element with a source occurrence identity.
    Key,
    /// No source element: the asset GUID and the name.
    Name,
}

impl DerivedContextForm {
    /// `None` for a base type version whose form is not known.
    pub fn new(version: u32) -> Option<Self> {
        match version {
            1 => Some(Self::Urn),
            2 => Some(Self::Key),
            3 => Some(Self::Name),
            _ => None,
        }
    }
}

cadmpeg_core::named_optional_field!(deserialize_version_urn, String, "version_urn");

/// The kind of a source element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignDerivedSourceKind {
    Body,
    Sketch,
    Occurrence,
    Component,
    Joint,
}

/// The source identity that an element stores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DesignDerivedIdentity {
    /// A source occurrence identity.
    Occurrence(u64),
    /// A segment, an asset GUID, and the URN of a cloud file with its version,
    /// which is absent where the element stores none.
    File {
        segment: u32,
        asset: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_version_urn"
        )]
        version_urn: Option<String>,
    },
}

/// A source element that a derive operation names for one of its scopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDerivedSource {
    pub kind: DesignDerivedSourceKind,
    /// The record of the element in its document.
    pub record_index: u64,
    /// Whether the source identity of the element equals that of the root
    /// component element: its source occurrence identity, or its segment, asset
    /// GUID, and cloud file, which an element can leave out. Absent where the
    /// record has no root component element, where an identity is zero, and
    /// where the asset GUID and the cloud file disagree.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_matches_source_identity"
    )]
    pub matches_source_identity: Option<bool>,
    /// The stored identity, except where it equals that of the root component
    /// element.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_other_identity"
    )]
    pub other_identity: Option<DesignDerivedIdentity>,
}

/// A source element that a derive operation lists beside those of its scopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDerivedListed {
    pub source: DesignDerivedSource,
    /// The record of this document that the list pairs with the element.
    pub local_record_index: u32,
}

/// One derived base scope of a derive operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDerivedContextScope {
    pub scope_record_index: u32,
    /// The source elements, `None` for each null reference. Empty where the
    /// record has no source run for the scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Option<DesignDerivedSource>>,
}

/// A `DerivedContext` or `ExternalDerived` record: one derive operation, its
/// source document, and its scopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Wire")]
pub struct DesignDerivedContext {
    pub id: String,
    /// Whether this is an `ExternalDerived` record, of a version from `0` to `3`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub external_derived: bool,
    /// Whether a `DerivedContext` record names no scope and the Body container
    /// of its owner record is read and lists no body.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub empty_body_container: bool,
    pub byte_offset: u64,
    pub record_index: u32,
    pub ordinal: u32,
    /// The display name of the document with its version.
    pub source_name: String,
    /// The asset GUID of the document, absent where the record stores the zero
    /// GUID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_asset: Option<String>,
    /// The cloud file of the document with its version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_version_urn: Option<String>,
    /// The derived base scopes, in stored order.
    pub scopes: Vec<DesignDerivedContextScope>,
    /// The scopes that insert the derived components, in stored order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub component_scopes: Vec<u32>,
    /// The occurrences of the source that these scopes insert, by stored entry.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub component_sources: Vec<Vec<DesignDerivedSource>>,
    /// The components and the joints of the source that the record lists.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub listed_sources: Vec<DesignDerivedListed>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wire {
    pub id: String,
    #[serde(default)]
    pub external_derived: bool,
    #[serde(default)]
    pub empty_body_container: bool,
    pub byte_offset: u64,
    pub record_index: u32,
    pub ordinal: u32,
    pub source_name: String,
    #[serde(default, deserialize_with = "deserialize_source_asset")]
    pub source_asset: Option<String>,
    #[serde(default, deserialize_with = "deserialize_source_version_urn")]
    pub source_version_urn: Option<String>,
    pub scopes: Vec<DesignDerivedContextScope>,
    #[serde(default)]
    pub component_scopes: Vec<u32>,
    #[serde(default)]
    pub component_sources: Vec<Vec<DesignDerivedSource>>,
    #[serde(default)]
    pub listed_sources: Vec<DesignDerivedListed>,
}

/// The GUID that a record stores in the place of an asset GUID that it does
/// not state.
pub const ZERO_GUID: &str = "00000000-0000-0000-0000-000000000000";

impl TryFrom<Wire> for DesignDerivedContext {
    type Error = String;

    fn try_from(wire: Wire) -> Result<Self, Self::Error> {
        use DesignDerivedSourceKind::{Body, Component, Joint, Occurrence, Sketch};

        NativeRecordId::try_f3d_new(wire.id.clone(), "design-derived-context", wire.byte_offset)?;
        let mut distinct = wire
            .scopes
            .iter()
            .map(|scope| scope.scope_record_index)
            .chain(wire.component_scopes.iter().copied())
            .collect::<Vec<_>>();
        distinct.sort_unstable();
        distinct.dedup();
        if wire.record_index == 0
            || wire.source_name.trim().is_empty()
            || wire
                .source_asset
                .as_deref()
                .is_some_and(|asset| asset == ZERO_GUID || !is_guid_hyphenated(asset))
            || wire
                .source_version_urn
                .as_deref()
                .is_some_and(|urn| urn.trim().is_empty())
        {
            return Err("derived context names no document".into());
        }
        let mut sources = wire
            .scopes
            .iter()
            .flat_map(|scope| scope.sources.iter().flatten());
        let compares_a_file = |source: &DesignDerivedSource| {
            source.matches_source_identity.is_some()
                && (wire.source_version_urn.is_some()
                    || matches!(
                        source.other_identity,
                        Some(DesignDerivedIdentity::File { .. })
                    ))
        };
        if wire.source_asset.is_none() && sources.any(compares_a_file) {
            return Err("derived context compares a source element without its asset".into());
        }
        let off = |source: &DesignDerivedSource, kinds: &[DesignDerivedSourceKind]| {
            source.record_index == 0
                || !kinds.contains(&source.kind)
                || source.matches_source_identity == Some(true) && source.other_identity.is_some()
        };
        let mut scoped = wire
            .scopes
            .iter()
            .flat_map(|scope| scope.sources.iter().flatten());
        if wire.scopes.len().checked_add(wire.component_scopes.len()) != Some(distinct.len())
            || distinct.contains(&0)
            || distinct.contains(&wire.record_index)
            || wire.component_scopes.is_empty() != wire.component_sources.is_empty()
            || wire.component_sources.iter().any(Vec::is_empty)
            || scoped.any(|source| off(source, &[Body, Sketch]))
            || wire
                .component_sources
                .iter()
                .flatten()
                .any(|source| off(source, &[Occurrence]))
            || wire
                .listed_sources
                .iter()
                .any(|row| row.local_record_index == 0 || off(&row.source, &[Component, Joint]))
        {
            return Err("derived context has an invalid scope run".into());
        }
        if wire.empty_body_container && (wire.external_derived || !distinct.is_empty()) {
            return Err("derived context with a scope states an empty Body container".into());
        }
        Ok(Self {
            id: wire.id,
            external_derived: wire.external_derived,
            empty_body_container: wire.empty_body_container,
            byte_offset: wire.byte_offset,
            record_index: wire.record_index,
            ordinal: wire.ordinal,
            source_name: wire.source_name,
            source_asset: wire.source_asset,
            source_version_urn: wire.source_version_urn,
            scopes: wire.scopes,
            component_scopes: wire.component_scopes,
            component_sources: wire.component_sources,
            listed_sources: wire.listed_sources,
        })
    }
}

#[cfg(test)]
mod tests;
