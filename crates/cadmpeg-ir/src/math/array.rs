// SPDX-License-Identifier: Apache-2.0
//! Arithmetic on directions held as coordinate arrays.

/// The cross product from plain componentwise products, without the
/// cancellation recovery of [`Vector3::cross`](super::Vector3::cross).
#[inline]
#[must_use]
pub fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
