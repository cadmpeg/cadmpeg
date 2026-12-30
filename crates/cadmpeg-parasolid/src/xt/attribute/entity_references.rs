// SPDX-License-Identifier: Apache-2.0
//! The bounded trailing reference collection of an Entity 51 record.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use serde::{Deserialize, Serialize};

const LEADING_REFERENCE_COUNT: u32 = 5;
// resource-cap: MAX_TRAILING_REFERENCE_COUNT = 1
const MAX_TRAILING_REFERENCE_COUNT: usize = 32;
const TRAILING_REFERENCE_END: u32 = 37;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
/// A position in the complete type-81 reference lane.
pub struct FieldPosition(u32);

impl FieldPosition {
    /// Return the position in the complete type-81 reference lane.
    pub fn reference_ordinal(self) -> u32 {
        self.0
    }
    /// Return the zero-based declared-field position.
    pub fn field_ordinal(self) -> u32 {
        if self.0 >= LEADING_REFERENCE_COUNT {
            self.0.abs_diff(LEADING_REFERENCE_COUNT)
        } else {
            0
        }
    }
}

impl From<FieldPosition> for u32 {
    fn from(position: FieldPosition) -> Self {
        position.0
    }
}

impl TryFrom<u32> for FieldPosition {
    type Error = &'static str;

    fn try_from(reference_ordinal: u32) -> Result<Self, Self::Error> {
        if !(LEADING_REFERENCE_COUNT..TRAILING_REFERENCE_END).contains(&reference_ordinal) {
            return Err("reference_ordinal must address a trailing field in slots 5 through 36");
        }
        Ok(Self(reference_ordinal))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// The bounded trailing reference collection of a type-81 record.
pub struct EntityReferences {
    values: Vec<u32>,
    count: u32,
}

impl EntityReferences {
    /// Build the collection from its trailing reference values.
    pub fn new(values: Vec<u32>) -> Result<Self, &'static str> {
        let refused = "trailing_references: must contain at most 32 references";
        if values.len() > MAX_TRAILING_REFERENCE_COUNT {
            return Err(refused);
        }
        let count = u32::try_from(values.len()).map_err(|_| refused)?;
        Ok(Self { values, count })
    }
    /// Iterate the field position and reference value pairs.
    pub fn fields(&self) -> impl Iterator<Item = (FieldPosition, &u32)> {
        self.values
            .iter()
            .zip(LEADING_REFERENCE_COUNT..TRAILING_REFERENCE_END)
            .map(|(value, ordinal)| (FieldPosition(ordinal), value))
    }
    /// Return the trailing reference count.
    pub fn count(&self) -> u32 {
        self.count
    }
    /// Borrow the trailing reference values in order.
    pub fn values(&self) -> &[u32] {
        &self.values
    }
    /// Consume the collection into its trailing reference values.
    pub fn into_values(self) -> Vec<u32> {
        self.values
    }
}
