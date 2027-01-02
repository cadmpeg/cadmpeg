// SPDX-License-Identifier: Apache-2.0
//! Bounded helpers for inspecting embedded ACIS SAT and binary SAB payloads.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

/// Error returned when a hex-encoded binary chunk is malformed or overflows
/// the caller's byte cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HexError {
    OddLength,
    InvalidDigit,
    CapExceeded,
}

/// Decodes one DXF inline ACIS SAT line (group codes `1` and `3`).
///
/// `AutoCAD` encodes printable ASCII characters in `0x21..=0x7E` as `0x9F - b`
/// and writes `'A'` (`0x41`) as the two-byte sequence `"^ "` (`0x5E 0x20`).
pub(crate) fn decode_obfuscated_sat_line(raw: &str, out: &mut Vec<u8>) {
    let mut rest = raw.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        if let Some(after_escape) = rest.strip_prefix(b"^ ") {
            out.push(b'A');
            rest = after_escape;
        } else if (0x21..=0x7E).contains(&b) {
            if let Some(decoded) = 0x9F_u8.checked_sub(b) {
                out.push(decoded);
            }
            rest = tail;
        } else {
            out.push(b);
            rest = tail;
        }
    }
}

/// Extracts the leading ACIS SAT version header line (for example `"700 0 1 0"`
/// or `"20800 13 2 0"`) if `decoded_line` begins with ASCII digits.
pub(crate) fn extract_sat_header_version(decoded_line: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(decoded_line).ok()?.trim();
    if text.is_empty() || text.len() > 64 {
        return None;
    }
    let first = text.split_ascii_whitespace().next()?;
    if first.is_empty() || !first.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(text.to_owned())
}

/// Returns true if `bytes` opens with an ACIS or ASM binary stream signature.
pub(crate) fn is_binary_acis_header(bytes: &[u8]) -> bool {
    bytes.starts_with(b"ACIS BinaryFile") || bytes.starts_with(b"ASM BinaryFile")
}

/// Returns the byte length represented by an ASCII hex string chunk without
/// allocating, rejecting odd lengths and non-hex characters.
pub(crate) fn hex_decoded_len(hex: &str) -> Result<usize, HexError> {
    let trimmed = hex.trim();
    if !trimmed.len().is_multiple_of(2) {
        return Err(HexError::OddLength);
    }
    if !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(HexError::InvalidDigit);
    }
    Ok(trimmed.len() / 2)
}

/// Decodes up to `max_bytes` from an ASCII hex string into `out`.
pub(crate) fn decode_hex_prefix(
    hex: &str,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> Result<usize, HexError> {
    let trimmed = hex.trim();
    let total = hex_decoded_len(trimmed)?;
    let bytes = trimmed.as_bytes();
    for pair in bytes.chunks_exact(2) {
        if out.len() >= max_bytes {
            break;
        }
        let [hi_b, lo_b] = *pair else {
            break;
        };
        let hi = hex_nibble(hi_b).ok_or(HexError::InvalidDigit)?;
        let lo = hex_nibble(lo_b).ok_or(HexError::InvalidDigit)?;
        out.push((hi << 4) | lo);
    }
    if total > max_bytes && out.len() == max_bytes {
        return Ok(total);
    }
    Ok(total)
}

/// Decodes all bytes from an ASCII hex string into `out`, failing when adding
/// them would exceed `max_bytes`.
pub(crate) fn decode_hex_exact(
    hex: &str,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> Result<usize, HexError> {
    let total = hex_decoded_len(hex)?;
    let next = out.len().checked_add(total).ok_or(HexError::CapExceeded)?;
    if next > max_bytes {
        return Err(HexError::CapExceeded);
    }
    decode_hex_prefix(hex, out, max_bytes)
}

/// Normalizes a hexadecimal DXF handle string (group codes `5`, `320`, `350`)
/// into a `u64` for case- and zero-padding-insensitive binding.
pub(crate) fn parse_hex_handle(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    u64::from_str_radix(trimmed, 16).ok().filter(|&h| h != 0)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => b.checked_sub(b'0'),
        b'a'..=b'f' => match b.checked_sub(b'a') {
            Some(v) => v.checked_add(10),
            None => None,
        },
        b'A'..=b'F' => match b.checked_sub(b'A') {
            Some(v) => v.checked_add(10),
            None => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_obfuscated_sat_lines_including_a_escape() {
        let mut out = Vec::new();
        decode_obfuscated_sat_line("hoo o n o", &mut out);
        assert_eq!(out, b"700 0 1 0");
        assert_eq!(
            extract_sat_header_version(&out).as_deref(),
            Some("700 0 1 0")
        );

        out.clear();
        decode_obfuscated_sat_line("^ \\VL", &mut out);
        assert_eq!(out, b"ACIS");

        out.clear();
        decode_obfuscated_sat_line("=0;& {rn |", &mut out);
        assert_eq!(out, b"body $-1 #");
    }

    #[test]
    fn validates_hex_and_binary_acis_headers() {
        let mut buf = Vec::new();
        let len = decode_hex_exact("414349532042696E61727946696C65", &mut buf, 64).unwrap();
        assert_eq!(len, 15);
        assert!(is_binary_acis_header(&buf));
        assert!(is_binary_acis_header(b"ASM BinaryFile4"));
        assert!(!is_binary_acis_header(b"700 0 1 0"));
        assert_eq!(
            decode_hex_exact("abc", &mut buf, 64),
            Err(HexError::OddLength)
        );
        assert_eq!(
            decode_hex_exact("zz", &mut buf, 64),
            Err(HexError::InvalidDigit)
        );
        assert_eq!(
            decode_hex_exact("00112233", &mut buf, 16),
            Err(HexError::CapExceeded)
        );
    }
}
