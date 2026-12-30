// SPDX-License-Identifier: Apache-2.0
//! Bentley `MicroStation` DGN source identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{DGN_V7, DGN_V8};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DgnVersion {
    V7,
    V8,
}

impl DgnVersion {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::V7 => "v7",
            Self::V8 => "v8",
        }
    }
}

pub(crate) fn layers(
    version: DgnVersion,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let dialect_id = match version {
        DgnVersion::V7 => DGN_V7,
        DgnVersion::V8 => DGN_V8,
    };
    let mut matched = DialectMatch::admitted(dialect_id);
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
