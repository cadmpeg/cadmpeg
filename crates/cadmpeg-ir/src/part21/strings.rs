// SPDX-License-Identifier: Apache-2.0
//! ISO 10303-21 string escape decoding and canonical encoding.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// How an octet above the ASCII range that stands in a string without an escape
/// reads. The edition of the exchange text fixes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectText {
    /// One ISO 8859-1 character for each octet, as salvage: the first two
    /// editions admit no such octet.
    Latin1,
    /// UTF-8, from the third edition.
    Utf8,
}

/// A malformed or unsupported string escape.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message} at string byte {offset}")]
pub struct StringError {
    offset: usize,
    message: String,
}

impl StringError {
    /// A string that a rule outside its escapes refuses.
    #[must_use]
    pub fn new(offset: usize, message: &str) -> Self {
        Self {
            offset,
            message: message.into(),
        }
    }
}

/// The text of the stored octets between the apostrophes of a string token.
///
/// # Errors
///
/// An escape is malformed or states no character, or direct text is not in the
/// stated encoding.
pub fn decode(input: &[u8], direct_text: DirectText) -> Result<String, StringError> {
    let mut output = String::new();
    decode_chars(input, direct_text, |character| output.push(character))?;
    Ok(output)
}

fn decode_chars(
    input: &[u8],
    direct_text: DirectText,
    mut emit: impl FnMut(char),
) -> Result<(), StringError> {
    let mut at = 0_usize;
    let mut page = b'A';
    while at < input.len() {
        let rest = &input[at..];
        match rest[0] {
            b'\'' if rest.get(1) == Some(&b'\'') => {
                emit('\'');
                at = advance_by(at, 2_usize)?;
            }
            b'\\' if matches!(rest.get(1), Some(b'N' | b'F')) && rest.get(2) == Some(&b'\\') => {
                at = advance_by(at, 3_usize)?;
            }
            b'\\' if rest.get(1) == Some(&b'\\') => {
                emit('\\');
                at = advance_by(at, 2_usize)?;
            }
            b'\\' if rest.get(1) == Some(&b'P') => {
                let Some(&next_page) = rest.get(2).filter(|byte| matches!(byte, b'A'..=b'I'))
                else {
                    return error(at, "invalid page-selection escape");
                };
                if rest.get(3) != Some(&b'\\') {
                    return error(at, "invalid page-selection escape");
                }
                page = next_page;
                at = advance_by(at, 4_usize)?;
            }
            b'\\' if rest.get(1) == Some(&b'S') => {
                if rest.get(2) != Some(&b'\\') {
                    return error(at, "invalid S escape");
                }
                let Some(&code) = rest.get(3) else {
                    return error(at, "truncated S escape");
                };
                emit(decode_page_byte(page, code | 0x80, at)?);
                at = advance_by(at, 4_usize)?;
            }
            b'\\' if rest.get(1) == Some(&b'X') => match rest.get(2) {
                Some(b'\\') => {
                    let byte_offset = advance_by(at, 3_usize)?;
                    let byte = hex_byte(input, byte_offset)?;
                    emit(char::from(byte));
                    at = advance_by(at, 5_usize)?;
                }
                Some(b'2') if rest.get(3) == Some(&b'\\') => {
                    let wide_start = advance_by(at, 4_usize)?;
                    at = decode_wide(input, wide_start, 4, &mut emit)?;
                }
                Some(b'4') if rest.get(3) == Some(&b'\\') => {
                    let wide_start = advance_by(at, 4_usize)?;
                    at = decode_wide(input, wide_start, 8, &mut emit)?;
                }
                _ => return error(at, "invalid X escape"),
            },
            b'\'' => return error(at, "unpaired apostrophe"),
            byte if byte.is_ascii_control() => at = advance_by(at, 1_usize)?,
            b'\\' => return error(at, "unknown reverse-solidus escape"),
            _ => {
                let start = at;
                while let Some(&byte) = input.get(at) {
                    if matches!(byte, b'\'' | b'\\') || byte.is_ascii_control() {
                        break;
                    }
                    at = advance_by(at, 1_usize)?;
                }
                let direct = &input[start..at];
                match direct_text {
                    DirectText::Utf8 => {
                        let text = match std::str::from_utf8(direct) {
                            Ok(text) => text,
                            Err(err) => {
                                let offset = advance_by(start, err.valid_up_to())?;
                                return error(offset, "invalid UTF-8 direct string bytes");
                            }
                        };
                        for character in text.chars() {
                            emit(character);
                        }
                    }
                    DirectText::Latin1 => {
                        for byte in direct {
                            emit(char::from(*byte));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn advance_by(at: usize, delta: usize) -> Result<usize, StringError> {
    at.checked_add(delta)
        .ok_or_else(|| StringError::new(at, "string offset overflow"))
}

fn decode_page_byte(page: u8, byte: u8, offset: usize) -> Result<char, StringError> {
    let part = page
        .checked_sub(b'A')
        .and_then(|delta| delta.checked_add(1_u8))
        .ok_or_else(|| StringError::new(offset, "invalid page-selection escape"))?;
    if byte < 0xa0 || part == 1 {
        return Ok(char::from(byte));
    }
    if part == 9 {
        return Ok(match byte {
            0xd0 => '\u{011e}',
            0xdd => '\u{0130}',
            0xde => '\u{015e}',
            0xf0 => '\u{011f}',
            0xfd => '\u{0131}',
            0xfe => '\u{015f}',
            _ => char::from(byte),
        });
    }
    let label = format!("iso-8859-{part}");
    let encoding =
        encoding_rs::Encoding::for_label(label.as_bytes()).ok_or_else(|| StringError {
            offset,
            message: format!("ISO 8859 part {part} is unavailable"),
        })?;
    let bytes = [byte];
    let (decoded, had_errors) = encoding.decode_without_bom_handling(&bytes);
    if had_errors {
        return error(
            offset,
            "S escape is undefined in the selected ISO 8859 part",
        );
    }
    decoded.chars().next().ok_or_else(|| StringError {
        offset,
        message: "S escape decoded to no character".into(),
    })
}

/// Encode text as bytes suitable between Part 21 apostrophe delimiters.
#[must_use]
pub fn encode(input: &str) -> String {
    let mut output = String::new();
    for character in input.chars() {
        match character {
            '\'' => output.push_str("''"),
            '\\' => output.push_str("\\\\"),
            '\u{20}'..='\u{7e}' => output.push(character),
            character if u32::from(character) <= 0xffff => {
                output.push_str("\\X2\\");
                push_hex_digits(&mut output, &u32::from(character).to_be_bytes()[2..]);
                output.push_str("\\X0\\");
            }
            character => {
                output.push_str("\\X4\\");
                push_hex_digits(&mut output, &u32::from(character).to_be_bytes());
                output.push_str("\\X0\\");
            }
        }
    }
    output
}

fn push_hex_digits(output: &mut String, bytes: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for byte in bytes {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 0xF)]));
    }
}

fn decode_wide(
    input: &[u8],
    start: usize,
    width: usize,
    emit: &mut impl FnMut(char),
) -> Result<usize, StringError> {
    let Some(relative_end) = input
        .get(start..)
        .and_then(|slice| slice.windows(4).position(|bytes| bytes == b"\\X0\\"))
    else {
        return error(start, "unterminated wide escape");
    };
    let end = advance_by(start, relative_end)?;
    if !relative_end.is_multiple_of(width) {
        return error(start, "wide escape has incomplete code unit");
    }
    let mut high_surrogate = None;
    for offset in (start..end).step_by(width) {
        let unit_end = advance_by(offset, width)?;
        let Some(slice) = input.get(offset..unit_end) else {
            return error(offset, "wide escape has incomplete code unit");
        };
        let raw = std::str::from_utf8(slice)
            .ok()
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .ok_or_else(|| StringError {
                offset,
                message: "wide escape contains non-hexadecimal digits".into(),
            })?;
        if width == 4 {
            let Ok(unit) = u16::try_from(raw) else {
                return error(offset, "wide escape contains non-hexadecimal digits");
            };
            match unit {
                0xd800..=0xdbff => {
                    if high_surrogate.replace(unit).is_some() {
                        return error(start, "wide escape contains an isolated surrogate");
                    }
                }
                0xdc00..=0xdfff => {
                    let Some(high) = high_surrogate.take() else {
                        return error(start, "wide escape contains an isolated surrogate");
                    };
                    let high_bits = u32::from(high)
                        .checked_sub(0xd800_u32)
                        .and_then(|value| value.checked_shl(10_u32));
                    let low_bits = u32::from(unit).checked_sub(0xdc00_u32);
                    let scalar = high_bits
                        .zip(low_bits)
                        .and_then(|(h, l)| 0x10000_u32.checked_add(h)?.checked_add(l))
                        .ok_or_else(|| {
                            StringError::new(start, "wide escape contains an isolated surrogate")
                        })?;
                    let Some(character) = char::from_u32(scalar) else {
                        return error(start, "wide escape contains an isolated surrogate");
                    };
                    emit(character);
                }
                _ => {
                    if high_surrogate.is_some() {
                        return error(start, "wide escape contains an isolated surrogate");
                    }
                    let Some(character) = char::from_u32(u32::from(unit)) else {
                        return error(start, "wide escape contains an isolated surrogate");
                    };
                    emit(character);
                }
            }
        } else {
            let character = char::from_u32(raw).ok_or_else(|| StringError {
                offset: start,
                message: "wide escape contains an invalid Unicode scalar".into(),
            })?;
            emit(character);
        }
    }
    if high_surrogate.is_some() {
        return error(start, "wide escape contains an isolated surrogate");
    }
    advance_by(end, 4_usize)
}

fn hex_byte(input: &[u8], offset: usize) -> Result<u8, StringError> {
    let Some(bytes) = offset
        .checked_add(2_usize)
        .and_then(|end| input.get(offset..end))
    else {
        return error(offset, "truncated byte escape");
    };
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        .ok_or_else(|| StringError {
            offset,
            message: "byte escape contains non-hexadecimal digits".into(),
        })
}

fn error<T>(offset: usize, message: &str) -> Result<T, StringError> {
    Err(StringError::new(offset, message))
}

#[cfg(test)]
mod tests;
