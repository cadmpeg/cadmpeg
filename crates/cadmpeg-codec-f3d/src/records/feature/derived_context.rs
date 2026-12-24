// SPDX-License-Identifier: Apache-2.0
//! The document that an older derive operation names.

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
pub(crate) enum DerivedContextForm {
    /// A source element that is a cross-document reference.
    Urn,
    /// A source element with a source occurrence identity.
    Key,
    /// No source element: the asset GUID and the name.
    Name,
}

impl DerivedContextForm {
    /// `None` for a base type version whose form is not known.
    pub(crate) fn new(version: u32) -> Option<Self> {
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
pub(crate) enum DesignDerivedSourceKind {
    Body,
    Sketch,
}

/// The source identity that an element stores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DesignDerivedIdentity {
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
pub(crate) struct DesignDerivedSource {
    pub(crate) kind: DesignDerivedSourceKind,
    /// The record of the element in its document.
    pub(crate) record_index: u64,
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
    pub(crate) matches_source_identity: Option<bool>,
    /// The stored identity, except where it equals that of the root component
    /// element.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_other_identity"
    )]
    pub(crate) other_identity: Option<DesignDerivedIdentity>,
}

/// One derived base scope of a derive operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignDerivedContextScope {
    pub(crate) scope_record_index: u32,
    /// The source elements, `None` for each null reference. Empty where the
    /// record has no source run for the scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) sources: Vec<Option<DesignDerivedSource>>,
}

/// A `DerivedContext` record: one derive operation, the document that it
/// names, and its derived base scopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Wire")]
pub(crate) struct DesignDerivedContext {
    pub(crate) id: String,
    pub(crate) byte_offset: u64,
    pub(crate) record_index: u32,
    pub(crate) ordinal: u32,
    /// The display name of the document with its version.
    pub(crate) source_name: String,
    /// The asset GUID of the document, absent where the record stores the zero
    /// GUID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) source_asset: Option<String>,
    /// The cloud file of the document with its version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) source_version_urn: Option<String>,
    /// The scopes, in stored order.
    pub(crate) scopes: Vec<DesignDerivedContextScope>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Wire {
    pub(crate) id: String,
    pub(crate) byte_offset: u64,
    pub(crate) record_index: u32,
    pub(crate) ordinal: u32,
    pub(crate) source_name: String,
    #[serde(default, deserialize_with = "deserialize_source_asset")]
    pub(crate) source_asset: Option<String>,
    #[serde(default, deserialize_with = "deserialize_source_version_urn")]
    pub(crate) source_version_urn: Option<String>,
    pub(crate) scopes: Vec<DesignDerivedContextScope>,
}

/// The GUID that a record stores in the place of an asset GUID that it does
/// not state.
pub(crate) const ZERO_GUID: &str = "00000000-0000-0000-0000-000000000000";

impl TryFrom<Wire> for DesignDerivedContext {
    type Error = String;

    fn try_from(wire: Wire) -> Result<Self, Self::Error> {
        NativeRecordId::try_f3d_new(wire.id.clone(), "design-derived-context", wire.byte_offset)?;
        let mut distinct = wire
            .scopes
            .iter()
            .map(|scope| scope.scope_record_index)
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
        if distinct.len() != wire.scopes.len()
            || distinct.contains(&0)
            || distinct.contains(&wire.record_index)
            || wire
                .scopes
                .iter()
                .flat_map(|scope| scope.sources.iter().flatten())
                .any(|source| {
                    source.record_index == 0
                        || source.matches_source_identity == Some(true)
                            && source.other_identity.is_some()
                })
        {
            return Err("derived context has an invalid scope run".into());
        }
        Ok(Self {
            id: wire.id,
            byte_offset: wire.byte_offset,
            record_index: wire.record_index,
            ordinal: wire.ordinal,
            source_name: wire.source_name,
            source_asset: wire.source_asset,
            source_version_urn: wire.source_version_urn,
            scopes: wire.scopes,
        })
    }
}

#[cfg(test)]
mod tests;
