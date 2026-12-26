// SPDX-License-Identifier: Apache-2.0
//! PRC and 3D PDF source identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{PRC_PDF_3D, PRC_STREAM};

/// Admitted PRC container dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrcDialect {
    /// Standalone ISO 14739-1 PRC binary stream.
    Stream,
    /// PDF container carrying one or more embedded PRC streams.
    Pdf3d,
}

impl PrcDialect {
    pub(crate) const fn id(self) -> DialectId {
        match self {
            Self::Stream => PRC_STREAM,
            Self::Pdf3d => PRC_PDF_3D,
        }
    }
}

/// Classifies a verified PRC stream or 3D PDF container with declared header
/// facts.
pub(crate) fn layers(
    dialect: PrcDialect,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = DialectMatch::admitted(dialect.id());
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
