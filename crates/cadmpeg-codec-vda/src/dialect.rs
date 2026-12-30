// SPDX-License-Identifier: Apache-2.0
//! DIN 66301 `VDA-FS` source dialect classification.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{VDA_V1, VDA_V2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VdaDialect {
    V1,
    V2,
}

impl VdaDialect {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::V1 => "1.0",
            Self::V2 => "2.0",
        }
    }

    pub(crate) fn layers(
        self,
        declared: impl IntoIterator<Item = (NonBlankString, String)>,
    ) -> DialectLayers {
        let id = match self {
            Self::V1 => VDA_V1,
            Self::V2 => VDA_V2,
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
