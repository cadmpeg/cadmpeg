// SPDX-License-Identifier: Apache-2.0
//! Agreement bands of the exact B-rep stream.

/// Agreement band of PVZ-42 for the equalities of §8.13, §8.17, and §8.20,
/// in metres. The stream states no tolerance (§8.21).
pub(crate) const ENDPOINT_TOLERANCE: f64 = 2.0e-5;
