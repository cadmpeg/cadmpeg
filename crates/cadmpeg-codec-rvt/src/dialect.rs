// SPDX-License-Identifier: Apache-2.0
//! Autodesk Revit source identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{RVT_FAMILY, RVT_PROJECT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocumentKind {
    Project,
    Family,
}

impl DocumentKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Family => "family",
        }
    }
}

pub(crate) fn layers(
    kind: DocumentKind,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let dialect_id = match kind {
        DocumentKind::Project => RVT_PROJECT,
        DocumentKind::Family => RVT_FAMILY,
    };
    let mut matched = DialectMatch::admitted(dialect_id);
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
