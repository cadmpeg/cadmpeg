// SPDX-License-Identifier: Apache-2.0
//! ZW3D header family classification and dialect identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{ZW3D_VX_LEGACY, ZW3D_Z3, ZW3D_Z3_VARIANT};

/// Recognized outer preamble family for ZW3D and legacy VX CAD/CAM files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Zw3dFamily {
    /// Standard 768-byte asterisk-padded `Z3` preamble.
    Z3,
    /// `Z3******` prefix container with variant preamble length or padding.
    Z3Variant,
    /// Legacy 768-byte asterisk-padded `VX` preamble.
    VxLegacy,
}

impl Zw3dFamily {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Z3 => "z3-768",
            Self::Z3Variant => "z3-variant",
            Self::VxLegacy => "vx-768",
        }
    }

    pub(crate) const fn magic_tag(self) -> &'static str {
        match self {
            Self::Z3 | Self::Z3Variant => "Z3",
            Self::VxLegacy => "VX",
        }
    }

    pub(crate) const fn dialect_id(self) -> DialectId {
        match self {
            Self::Z3 => ZW3D_Z3,
            Self::Z3Variant => ZW3D_Z3_VARIANT,
            Self::VxLegacy => ZW3D_VX_LEGACY,
        }
    }
}

pub(crate) fn layers(
    family: Zw3dFamily,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = DialectMatch::admitted(family.dialect_id());
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
