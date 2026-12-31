// SPDX-License-Identifier: Apache-2.0
//! Closed control fields of a GROUP record.

use serde::{Deserialize, Serialize};

/// Linked-reference status byte of a GROUP node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[wire(repr = u8, start = 0, error = "linked_reference_status: must be 0 or 1")]
pub enum GroupReferenceStatus {
    /// Status byte zero.
    Form0,
    /// Status byte one.
    Form1,
}
