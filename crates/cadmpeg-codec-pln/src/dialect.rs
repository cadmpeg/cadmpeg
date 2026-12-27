// SPDX-License-Identifier: Apache-2.0
//! Graphisoft `ArchiCAD` `.pln` / `.pla` container generation and dialect identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{PLN_LEGACY, PLN_ROF_FDB_V2};

/// Recognized container generation of a Graphisoft `ArchiCAD` project or archive file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlnGeneration {
    /// Modern `ROF FDB ` v2 block container (`ArchiCAD` 17+, PRONOM `fmt/1913`).
    RofFdbV2,
    /// Legacy `MM`/`mm`/`WW` `ArchiCAD` container (`ArchiCAD` 6–9, PRONOM `fmt/1955`).
    Legacy,
}

impl PlnGeneration {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::RofFdbV2 => "rof-fdb-v2",
            Self::Legacy => "legacy",
        }
    }

    pub(crate) const fn dialect_id(self) -> DialectId {
        match self {
            Self::RofFdbV2 => PLN_ROF_FDB_V2,
            Self::Legacy => PLN_LEGACY,
        }
    }
}

pub(crate) fn layers(
    generation: PlnGeneration,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = DialectMatch::admitted(generation.dialect_id());
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
