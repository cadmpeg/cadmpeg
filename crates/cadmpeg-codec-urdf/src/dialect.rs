// SPDX-License-Identifier: Apache-2.0
//! The identity of a URDF model.

pub(crate) mod registry_ids;

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};

/// The version that a model can state changes no element that is read.
pub(crate) fn layers() -> DialectLayers {
    DialectLayers::of(DialectMatch::admitted(registry_ids::URDF_XML))
}
