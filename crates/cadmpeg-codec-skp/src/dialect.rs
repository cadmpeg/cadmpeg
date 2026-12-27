// SPDX-License-Identifier: Apache-2.0
//! `SketchUp` source identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{SKP_CLASSIC, SKP_VFF};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkpDialect {
    Classic,
    Vff,
}

impl SkpDialect {
    pub(crate) const fn format_label(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Vff => "vff",
        }
    }

    const fn id(self) -> cadmpeg_core::dialect::DialectId {
        match self {
            Self::Classic => SKP_CLASSIC,
            Self::Vff => SKP_VFF,
        }
    }
}

pub(crate) fn layers(
    dialect: SkpDialect,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = DialectMatch::admitted(dialect.id());
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
