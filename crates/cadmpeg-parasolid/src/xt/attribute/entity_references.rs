// SPDX-License-Identifier: Apache-2.0
//! The bounded trailing reference collection of an Entity 51 record.

use serde::{Deserialize, Serialize};

const LEADING_REFERENCE_COUNT: u32 = 5;
// resource-cap: MAX_TRAILING_REFERENCE_COUNT = 1
const MAX_TRAILING_REFERENCE_COUNT: usize = 32;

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
        self.0 - LEADING_REFERENCE_COUNT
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
        let end = LEADING_REFERENCE_COUNT + 32;
        if !(LEADING_REFERENCE_COUNT..end).contains(&reference_ordinal) {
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
            .zip(LEADING_REFERENCE_COUNT..37)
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

#[cfg(test)]
mod tests {
    use super::{EntityReferences, FieldPosition};

    #[test]
    fn field_positions_cover_only_the_bounded_trailing_lane() {
        for reference in [5, 36] {
            let position = FieldPosition::try_from(reference).unwrap();
            let wire = reference.to_string();
            assert_eq!(position.field_ordinal(), reference - 5);
            assert_eq!(serde_json::to_string(&position).unwrap(), wire);
            assert_eq!(
                serde_json::from_str::<FieldPosition>(&wire).unwrap(),
                position
            );
        }
        for reference in [0, 4, 37, u32::MAX] {
            assert!(FieldPosition::try_from(reference).is_err());
            assert!(serde_json::from_str::<FieldPosition>(&reference.to_string()).is_err());
        }
        let references = EntityReferences::new(vec![10; 32]).unwrap();
        let positions = references
            .fields()
            .map(|(position, _)| position.reference_ordinal());
        assert!(positions.eq(5..=36));
    }

    #[test]
    fn a_record_holds_no_through_32_trailing_references() {
        for count in [0, 1, 32] {
            let references = EntityReferences::new(vec![10; count]).unwrap();
            assert_eq!(references.values().len(), count);
        }
        assert!(EntityReferences::new(vec![10; 33]).is_err());
    }
}
