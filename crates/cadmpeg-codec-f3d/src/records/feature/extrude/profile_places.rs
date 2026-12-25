// SPDX-License-Identifier: Apache-2.0
//! The components that the profile group of an Extrude names.

use serde::{Deserialize, Serialize};

use super::limit_face::DesignOccurrencePlace;

/// The component of an Extrude and the other component that holds the Sketch of
/// its profile, at the pick of the profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignProfilePlaces {
    /// The profile group.
    pub(crate) group_record_index: u32,
    /// The component that the Extrude works in.
    pub(crate) own: DesignOccurrencePlace,
    /// The component that holds the Sketch.
    pub(crate) source: DesignOccurrencePlace,
}
