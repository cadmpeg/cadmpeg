// SPDX-License-Identifier: Apache-2.0
//! The source document of an older derive operation.

use serde::{Deserialize, Serialize};

use crate::records::identity::NativeRecordId;

cadmpeg_core::named_optional_field!(deserialize_source_asset, String, "source_asset");
cadmpeg_core::named_optional_field!(deserialize_source_version_urn, String, "source_version_urn");
cadmpeg_core::named_optional_field!(
    deserialize_source_body,
    DesignDerivedSourceBody,
    "source_body"
);

/// The source body that a derive operation names for one of its scopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignDerivedSourceBody {
    /// The body record in its document.
    pub(crate) record_index: u64,
    /// Whether that document is the source document of the operation. A body
    /// can belong to another document that the source document inserts.
    pub(crate) in_source_document: bool,
}

/// One derived base scope of a derive operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignDerivedContextScope {
    pub(crate) scope_record_index: u32,
    /// The source body, absent where the record names none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_body"
    )]
    pub(crate) source_body: Option<DesignDerivedSourceBody>,
}

/// A `DerivedContext` record: one derive operation, its source document, and
/// its derived base scopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Wire")]
pub(crate) struct DesignDerivedContext {
    pub(crate) id: String,
    pub(crate) byte_offset: u64,
    pub(crate) record_index: u32,
    pub(crate) ordinal: u32,
    /// The display name of the source document with its version.
    pub(crate) source_name: String,
    /// The GUID of the source document's Design asset, absent where the
    /// record stores the zero GUID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) source_asset: Option<String>,
    /// The cloud file of the source document at the version that the
    /// operation read.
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

/// The GUID that a record stores where it names no document.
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
            || wire.source_asset.as_deref() == Some(ZERO_GUID)
            || [&wire.source_asset, &wire.source_version_urn]
                .into_iter()
                .flatten()
                .any(|text| text.trim().is_empty())
        {
            return Err("derived context names no source document".into());
        }
        if distinct.len() != wire.scopes.len()
            || distinct.contains(&0)
            || distinct.contains(&wire.record_index)
            || wire
                .scopes
                .iter()
                .filter_map(|scope| scope.source_body)
                .any(|body| body.record_index == 0)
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
