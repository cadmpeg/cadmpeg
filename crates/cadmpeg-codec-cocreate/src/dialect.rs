// SPDX-License-Identifier: Apache-2.0
//! PTC Creo Elements/Direct (`CoCreate` / `OneSpace Designer`) source identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{COCREATE_BDL, COCREATE_PKG, COCREATE_SDAC, COCREATE_SDPC};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CoCreateDialect {
    Pkg,
    Bdl,
    Sdpc,
    Sdac,
}

impl CoCreateDialect {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Pkg => "pkg",
            Self::Bdl => "bdl",
            Self::Sdpc => "sdpc",
            Self::Sdac => "sdac",
        }
    }

    pub(crate) fn layers(
        self,
        declared: impl IntoIterator<Item = (NonBlankString, String)>,
    ) -> DialectLayers {
        let id = match self {
            Self::Pkg => COCREATE_PKG,
            Self::Bdl => COCREATE_BDL,
            Self::Sdpc => COCREATE_SDPC,
            Self::Sdac => COCREATE_SDAC,
        };
        let mut matched = DialectMatch::admitted(id);
        for (key, value) in declared {
            if !value.is_empty() {
                matched = matched.with_declared_entry(key, &value);
            }
        }
        DialectLayers::of(matched)
    }
}
