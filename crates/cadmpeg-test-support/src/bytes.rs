// SPDX-License-Identifier: Apache-2.0
//! Writes of little-endian integers, length-prefixed values, UTF-16 strings
//! and ULEB128 numbers into a hand-built byte fixture.
//!
//! Fixture builders that lay out a binary format share these encodings. They
//! are declared once here.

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

/// Append a length-prefixed UTF-16 string: a little-endian `u32` code-unit
/// count, then the little-endian units.
pub fn push_lp_utf16(out: &mut Vec<u8>, text: &str) {
    let units = text.encode_utf16().collect::<Vec<_>>();
    out.extend_from_slice(
        &u32::try_from(units.len())
            .expect("test UTF-16 unit count")
            .to_le_bytes(),
    );
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}
