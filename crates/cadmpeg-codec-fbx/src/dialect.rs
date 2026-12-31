// SPDX-License-Identifier: Apache-2.0
//! Autodesk FBX source dialect classification.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{FBX_ASCII, FBX_BINARY_7100, FBX_BINARY_7500};

/// Recognized Autodesk FBX physical dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FbxDialect {
    /// FBX binary format with 32-bit node offsets (`version < 7500`, e.g. 7100–7400).
    Binary7100,
    /// FBX binary format with 64-bit node offsets (`version >= 7500`).
    Binary7500,
    /// FBX ASCII text node-tree format.
    Ascii,
}

impl FbxDialect {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Binary7100 => "binary-32",
            Self::Binary7500 => "binary-64",
            Self::Ascii => "ascii",
        }
    }

    pub(crate) const fn is_binary(self) -> bool {
        matches!(self, Self::Binary7100 | Self::Binary7500)
    }

    pub(crate) fn layers(
        self,
        declared: impl IntoIterator<Item = (NonBlankString, String)>,
    ) -> DialectLayers {
        let id = match self {
            Self::Binary7100 => FBX_BINARY_7100,
            Self::Binary7500 => FBX_BINARY_7500,
            Self::Ascii => FBX_ASCII,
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
