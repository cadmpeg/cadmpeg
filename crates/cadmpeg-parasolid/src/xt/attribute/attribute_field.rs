// SPDX-License-Identifier: Apache-2.0
//! Declared storage families of type-80 attribute fields.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[wire(
    repr = u8,
    start = 0,
    method = code,
    error = "field_codes must contain declared attribute storage codes 0 through 10"
)]
/// The declared storage family of a type-80 attribute field.
pub enum AttributeField {
    /// The field stores no value.
    Ignored,
    /// The field stores an integer.
    Integer,
    /// The field stores a real.
    Real,
    /// The field stores a character string.
    Character,
    /// The field stores a point.
    Point,
    /// The field stores a vector.
    Vector,
    /// The field stores a direction.
    Direction,
    /// The field stores an axis.
    Axis,
    /// The field stores a tag.
    Tag,
    /// The field stores a pointer.
    Pointer,
    /// The field stores a Unicode string.
    Unicode,
}
