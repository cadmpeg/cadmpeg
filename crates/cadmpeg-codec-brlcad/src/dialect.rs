// SPDX-License-Identifier: Apache-2.0
//! BRL-CAD v4 and v5 source identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{BRLCAD_V4, BRLCAD_V5};

/// Admitted BRL-CAD database format dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrlcadDialect {
    /// BRL-CAD v5 big-endian 8-byte-aligned object database (`.g`).
    V5,
    /// BRL-CAD v4 128-byte granule database (`.g`).
    V4,
}

impl BrlcadDialect {
    pub(crate) const fn id(self) -> DialectId {
        match self {
            Self::V5 => BRLCAD_V5,
            Self::V4 => BRLCAD_V4,
        }
    }
}

/// Classifies a verified BRL-CAD database with declared header facts.
pub(crate) fn layers(
    dialect: BrlcadDialect,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = DialectMatch::admitted(dialect.id());
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
