// SPDX-License-Identifier: Apache-2.0
//! The components that an operand group of a feature names.

use serde::{Deserialize, Serialize};

use super::limit_face::DesignOccurrencePlace;
use crate::records::mesh::DesignRelaxedGuidText;

/// The component of a feature and the other component that one of its operand
/// groups selects in, at the pick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignProfilePlaces {
    /// The operand group.
    pub group_record_index: u32,
    /// The component that the feature works in.
    pub own: DesignOccurrencePlace,
    /// The component that holds the selection.
    pub source: DesignOccurrencePlace,
}

/// The component of a feature and the other component in which one of its
/// inputs selects a body or an entity of a body, at the pick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignInputPlaces {
    /// The selection record of the input, or for a paste the Design entity
    /// suffix of the source body.
    pub input: u32,
    /// Body context of the component that the second locator names.
    pub context_id: DesignRelaxedGuidText,
    /// Whether the selection stores the body context of a third component.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub selects_elsewhere: bool,
    /// The two components. The group is the record that stores the locators.
    pub places: DesignProfilePlaces,
}
