// SPDX-License-Identifier: Apache-2.0
//! Helpers of the writers.

use cadmpeg_core::convert::f32_from_f64;
use cadmpeg_core::CodecError;

/// The little-endian `f32` bytes of a coordinate.
///
/// # Errors
///
/// Refuses a value past the `f32` range.
pub fn single(value: f64) -> Result<[u8; 4], CodecError> {
    f32_from_f64(value)
        .map(f32::to_le_bytes)
        .ok_or_else(|| CodecError::InvalidInput("a coordinate exceeds the f32 range".to_owned()))
}

/// `total` as a `u32` count.
///
/// # Errors
///
/// Refuses a value past the `u32` range.
pub fn count(total: usize) -> Result<u32, CodecError> {
    u32::try_from(total)
        .map_err(|_| CodecError::NotImplemented("the mesh exceeds the u32 range".to_owned()))
}

/// `name` on one line, or a name from the place `fallback` in the file.
#[must_use]
pub fn one_line(name: Option<&String>, fallback: usize) -> String {
    let name: String = name
        .map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    if name.is_empty() {
        format!("mesh{}", fallback + 1)
    } else {
        name
    }
}
