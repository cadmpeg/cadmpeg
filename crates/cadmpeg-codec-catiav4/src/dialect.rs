// SPDX-License-Identifier: Apache-2.0
//! CATIA V4 format classification and dialect identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::CATIAV4_MODEL;

/// Recognized CATIA V4 container forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CatiaV4Kind {
    /// 80-byte-framed `.model` binary container (`CATIA   ` at offset `0x50`).
    Model,
}

impl CatiaV4Kind {
    pub(crate) const fn dialect_id(self) -> DialectId {
        match self {
            Self::Model => CATIAV4_MODEL,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Model => "model-80b-framed",
        }
    }
}

pub(crate) fn layers(
    kind: CatiaV4Kind,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = DialectMatch::admitted(kind.dialect_id());
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
