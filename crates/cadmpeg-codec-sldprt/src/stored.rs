// SPDX-License-Identifier: Apache-2.0
//! Numbers as the records store them: f64 values, lengths in metres.

/// The millimetres in a stored metre.
pub(crate) const NATIVE_TO_IR: f64 = 1000.0;
/// The factor from the millimetres of the model to stored metres.
pub(crate) const IR_TO_NATIVE: f64 = 0.001;
