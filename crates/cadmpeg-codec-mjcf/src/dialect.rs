// SPDX-License-Identifier: Apache-2.0
//! The identity of an MJCF model.

pub(crate) mod registry_ids;

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};

/// MJCF states no version.
pub(crate) fn layers() -> DialectLayers {
    DialectLayers::of(DialectMatch::admitted(registry_ids::MJCF_XML))
}
