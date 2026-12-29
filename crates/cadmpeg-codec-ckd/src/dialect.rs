// SPDX-License-Identifier: Apache-2.0
//! Kubotek `KeyCreator` / CADKEY (`.ckd`) source identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{CKD_BINARY, CKD_CFB};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CkdDialect {
    Cfb,
    Binary,
}

impl CkdDialect {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Cfb => "ckd:cfb",
            Self::Binary => "ckd:binary",
        }
    }

    pub(crate) fn layers(
        self,
        declared: impl IntoIterator<Item = (NonBlankString, String)>,
    ) -> DialectLayers {
        let mut matched = match self {
            Self::Cfb => DialectMatch::admitted(CKD_CFB),
            Self::Binary => DialectMatch::admitted(CKD_BINARY),
        };
        for (key, value) in declared {
            if !value.is_empty() {
                matched = matched.with_declared_entry(key, &value);
            }
        }
        DialectLayers::of(matched)
    }
}
