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
#[must_use]
pub fn uleb(mut value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let group = value.to_le_bytes()[0] & 0x7f;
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

/// Writes the fields that `text` spells over `bytes`, from offset 0.
///
/// Words are separated by white space. `@N` continues at offset `N`. `xx` is one
/// byte in hexadecimal and `xx*N` is that byte `N` times. `u16:V`, `u32:V`,
/// `u64:V`, `i16:V`, `i32:V`, `i64:V`, `f32:V` and `f64:V` are numbers in
/// little-endian order, `u16be:V` and `u32be:V` in big-endian order. An integer
/// `V` can start with `0x`.
///
/// # Panics
///
/// Panics on a word that it does not know and on a write past the end.
pub fn set_fields(bytes: &mut [u8], text: &str) {
    let mut at = 0;
    for word in text.split_whitespace() {
        if let Some(offset) = word.strip_prefix('@') {
            at = offset.parse().expect(word);
        } else {
            let field = field(word);
            bytes[at..at + field.len()].copy_from_slice(&field);
            at += field.len();
        }
    }
}

/// Appends the fields that `text` spells, as [`set_fields`] reads them. `@N`
/// has no meaning here.
///
/// # Panics
///
/// Panics on a word that it does not know.
pub fn push_fields(out: &mut Vec<u8>, text: &str) {
    for word in text.split_whitespace() {
        out.extend(field(word));
    }
}

/// The bytes of one word of [`set_fields`].
fn field(word: &str) -> Vec<u8> {
    let Some((kind, value)) = word.split_once(':') else {
        let (byte, count) = word.split_once('*').unwrap_or((word, "1"));
        assert_eq!(byte.len(), 2, "{word}");
        return std::iter::repeat_n(
            u8::from_str_radix(byte, 16).expect(word),
            count.parse().expect(word),
        )
        .collect();
    };
    let integer = || {
        let (sign, digits) = value
            .strip_prefix('-')
            .map_or((1, value), |digits| (-1, digits));
        let (digits, radix) = digits
            .strip_prefix("0x")
            .map_or((digits, 10), |digits| (digits, 16));
        sign * i128::from_str_radix(digits, radix).expect(word)
    };
    match kind {
        "u16" => u16::try_from(integer()).expect(word).to_le_bytes().into(),
        "u32" => u32::try_from(integer()).expect(word).to_le_bytes().into(),
        "u64" => u64::try_from(integer()).expect(word).to_le_bytes().into(),
        "i16" => i16::try_from(integer()).expect(word).to_le_bytes().into(),
        "i32" => i32::try_from(integer()).expect(word).to_le_bytes().into(),
        "i64" => i64::try_from(integer()).expect(word).to_le_bytes().into(),
        "u16be" => u16::try_from(integer()).expect(word).to_be_bytes().into(),
        "u32be" => u32::try_from(integer()).expect(word).to_be_bytes().into(),
        "f32" => value.parse::<f32>().expect(word).to_le_bytes().into(),
        "f64" => value.parse::<f64>().expect(word).to_le_bytes().into(),
        _ => panic!("unknown field {word}"),
    }
}
