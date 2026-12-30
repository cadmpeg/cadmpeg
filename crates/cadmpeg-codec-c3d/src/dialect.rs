// SPDX-License-Identifier: Apache-2.0
//! C3D Labs geometric modeling kernel (`.c3d`) dialect classification.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{C3D_ASCII, C3D_BINARY, C3D_UNKNOWN, C3D_ZIP};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum C3dDialect {
    Binary,
    Ascii,
    Zip,
    Unknown,
}

impl C3dDialect {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Binary => "c3d:binary",
            Self::Ascii => "c3d:ascii",
            Self::Zip => "c3d:zip",
            Self::Unknown => "c3d:unknown",
        }
    }

    pub(crate) fn layers(
        self,
        declared: impl IntoIterator<Item = (NonBlankString, String)>,
    ) -> DialectLayers {
        let mut matched = match self {
            Self::Binary => DialectMatch::admitted(C3D_BINARY),
            Self::Ascii => DialectMatch::admitted(C3D_ASCII),
            Self::Zip => DialectMatch::admitted(C3D_ZIP),
            Self::Unknown => DialectMatch::refused(C3D_UNKNOWN),
        };
        for (key, value) in declared {
            if !value.is_empty() {
                matched = matched.with_declared_entry(key, &value);
            }
        }
        DialectLayers::of(matched)
    }
}
