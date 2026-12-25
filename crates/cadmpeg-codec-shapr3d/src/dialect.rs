// SPDX-License-Identifier: Apache-2.0
//! `Shapr3D` source identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::SHAPR3D_WORKSPACE;

/// Classifies a verified `Shapr3D` workspace archive with optional declared
/// header or schema facts.
pub(crate) fn layers(
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = DialectMatch::admitted(SHAPR3D_WORKSPACE);
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
