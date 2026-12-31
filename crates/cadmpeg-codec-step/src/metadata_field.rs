// SPDX-License-Identifier: Apache-2.0
//! The `key=value;...` text that carries metadata in a STEP string, with `%XX`
//! for a byte that would end a field.

use std::collections::BTreeMap;

use cadmpeg_core::text::hex_byte;

/// `raw` with each `%`, `;`, `=`, apostrophe and line break escaped, and each
/// character of `also`, which are ASCII.
pub(crate) fn escape_field(raw: &str, also: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(raw.len());
    for character in raw.chars() {
        match u8::try_from(character) {
            Ok(byte) if b"%;='\n\r".contains(&byte) || also.as_bytes().contains(&byte) => {
                out.push('%');
                out.push(char::from(HEX[usize::from(byte >> 4)]));
                out.push(char::from(HEX[usize::from(byte & 0x0f)]));
            }
            _ => out.push(character),
        }
    }
    out
}

/// `raw` with each `%XX` replaced by its byte. A `%` that two hexadecimal
/// digits do not follow stays as text.
pub(crate) fn unescape_field(raw: &str) -> String {
    let mut bytes = Vec::with_capacity(raw.len());
    let mut rest = raw.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let escaped = (first == b'%')
            .then(|| tail.split_first_chunk())
            .flatten()
            .and_then(|(&pair, after)| Some((hex_byte(pair)?, after)));
        let (byte, after) = escaped.unwrap_or((first, tail));
        bytes.push(byte);
        rest = after;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The fields of a metadata text, with their values unescaped.
pub(crate) fn parse_fields(raw: &str) -> BTreeMap<String, String> {
    raw.split(';')
        .filter_map(|field| field.split_once('='))
        .map(|(key, value)| (key.trim().to_owned(), unescape_field(value)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{escape_field, unescape_field};

    #[test]
    fn a_field_keeps_a_character_outside_ascii() {
        assert_eq!(escape_field("é;é", ""), "é%3Bé");
    }

    #[test]
    fn a_field_escape_takes_digits_and_no_sign() {
        assert_eq!(unescape_field("%+5%3b%C3%A9%"), "%+5;é%");
    }
}
