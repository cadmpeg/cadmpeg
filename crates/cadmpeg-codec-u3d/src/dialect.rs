// SPDX-License-Identifier: Apache-2.0
//! U3D and 3D PDF source identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{U3D_PDF_3D, U3D_STREAM};

/// Admitted U3D container dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum U3dDialect {
    /// Standalone ECMA-363 Universal 3D binary stream.
    Stream,
    /// PDF container carrying one or more embedded U3D streams.
    Pdf3d,
}

impl U3dDialect {
    pub(crate) const fn id(self) -> DialectId {
        match self {
            Self::Stream => U3D_STREAM,
            Self::Pdf3d => U3D_PDF_3D,
        }
    }
}

/// Classifies a verified U3D stream or 3D PDF container with declared header
/// facts.
pub(crate) fn layers(
    dialect: U3dDialect,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = DialectMatch::admitted(dialect.id());
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
