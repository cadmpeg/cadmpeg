// SPDX-License-Identifier: Apache-2.0
//! Autodesk `DWF` and `DWFx` source identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{DWF_DWFX, DWF_LEGACY, DWF_V6};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DwfDialect {
    Legacy,
    V6,
    Dwfx,
}

impl DwfDialect {
    pub(crate) fn layers(
        self,
        declared: impl IntoIterator<Item = (NonBlankString, String)>,
    ) -> DialectLayers {
        let id = match self {
            Self::Legacy => DWF_LEGACY,
            Self::V6 => DWF_V6,
            Self::Dwfx => DWF_DWFX,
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
