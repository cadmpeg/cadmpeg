// SPDX-License-Identifier: Apache-2.0
//! `SolveSpace` `.slvs` format revision classification and dialect identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::SLVS_REV_A;

/// Recognized `SolveSpace` `.slvs` file revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlvsRevision {
    /// `SolveSpaceREVa` text serialization format.
    RevA,
}

impl SlvsRevision {
    pub(crate) const fn tag(self) -> &'static str {
        match self {
            Self::RevA => "a",
        }
    }

    pub(crate) const fn header_label(self) -> &'static str {
        match self {
            Self::RevA => "SolveSpaceREVa",
        }
    }
}

pub(crate) fn layers(
    revision: SlvsRevision,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let id = match revision {
        SlvsRevision::RevA => SLVS_REV_A,
    };
    let mut matched = DialectMatch::admitted(id);
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
