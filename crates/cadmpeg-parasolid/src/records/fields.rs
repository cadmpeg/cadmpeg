// SPDX-License-Identifier: Apache-2.0
//! Field encodings shared by partition and Deltas node instances.

/// The big-endian bytes of the null real.
pub(crate) const NULL_REAL: [u8; 8] = [0xc2, 0xbc, 0x92, 0x8f, 0x99, 0x6e, 0x00, 0x00];
