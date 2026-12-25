// SPDX-License-Identifier: Apache-2.0
//! The components that an operand group of a feature names.

use serde::{Deserialize, Serialize};

use super::limit_face::DesignOccurrencePlace;

/// The component of a feature and the other component that one of its operand
/// groups selects in, at the pick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignProfilePlaces {
    /// The operand group.
    pub(crate) group_record_index: u32,
    /// The component that the feature works in.
    pub(crate) own: DesignOccurrencePlace,
    /// The component that holds the selection.
    pub(crate) source: DesignOccurrencePlace,
}
