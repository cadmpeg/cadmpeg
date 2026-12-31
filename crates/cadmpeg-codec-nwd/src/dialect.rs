// SPDX-License-Identifier: Apache-2.0
//! Autodesk Navisworks (`.nwd`, `.nwc`) source identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{NWD_NWC, NWD_NWD, NWD_UNKNOWN};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NwdDialect {
    Nwd,
    Nwc,
    Unknown,
}

impl NwdDialect {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Nwd => "nwd:nwd",
            Self::Nwc => "nwd:nwc",
            Self::Unknown => "nwd:unknown",
        }
    }

    pub(crate) fn layers(
        self,
        declared: impl IntoIterator<Item = (NonBlankString, String)>,
    ) -> DialectLayers {
        let mut matched = match self {
            Self::Nwd => DialectMatch::admitted(NWD_NWD),
            Self::Nwc => DialectMatch::admitted(NWD_NWC),
            Self::Unknown => DialectMatch::residual(NWD_UNKNOWN),
        };
        for (key, value) in declared {
            if !value.is_empty() {
                matched = matched.with_declared_entry(key, &value);
            }
        }
        DialectLayers::of(matched)
    }
}
