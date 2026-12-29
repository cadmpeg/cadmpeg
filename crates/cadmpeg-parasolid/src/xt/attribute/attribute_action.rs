// SPDX-License-Identifier: Apache-2.0
//! The seven serialized event-action codes of a type-80 declaration.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[wire(
    repr = u8,
    start = 0,
    method = code,
    error = "action_codes must contain codes 0 through 6"
)]
/// The seven serialized event-action codes of a type-80 declaration.
pub enum AttributeAction {
    /// Serialized code 0.
    Code0,
    /// Serialized code 1.
    Code1,
    /// Serialized code 2.
    Code2,
    /// Serialized code 3.
    Code3,
    /// Serialized code 4.
    Code4,
    /// Serialized code 5.
    Code5,
    /// Serialized code 6.
    Code6,
}
