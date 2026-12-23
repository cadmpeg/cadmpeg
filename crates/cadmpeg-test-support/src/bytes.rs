// SPDX-License-Identifier: Apache-2.0
//! Little-endian integer writes into a hand-built byte fixture.
//!
//! Every fixture builder that lays out a binary container writes the same
//! widths at an absolute offset. They are declared once here.

/// Write a little-endian `u16` at `offset`.
pub fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

/// Write a little-endian `u32` at `offset`.
pub fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

/// Write a little-endian `u64` at `offset`.
pub fn put_u64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

/// Append `value` after its byte length as a little-endian `u32`.
///
/// # Panics
///
/// Panics if the length does not fit `u32`.
pub fn push_lp(out: &mut Vec<u8>, value: impl AsRef<[u8]>) {
    let value = value.as_ref();
    let length = u32::try_from(value.len()).expect("fixture value fits u32");
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(value);
}

/// ULEB128 bytes of `value`.
///
/// # Panics
///
/// Never: a seven-bit group fits a byte.
#[must_use]
pub fn uleb(mut value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let group = u8::try_from(value & 0x7f).expect("seven bits fit a byte");
        value >>= 7;
        if value == 0 {
            bytes.push(group);
            return bytes;
        }
        bytes.push(group | 0x80);
    }
}
