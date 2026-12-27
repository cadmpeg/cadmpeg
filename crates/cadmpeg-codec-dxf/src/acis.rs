// SPDX-License-Identifier: Apache-2.0
//! Bounded helpers for inspecting embedded ACIS SAT and binary SAB payloads.

/// Error returned when a hex-encoded binary chunk is malformed or overflows
/// the caller's byte cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HexError {
    OddLength,
    InvalidDigit,
    #[cfg(test)]
    CapExceeded,
}

/// Decodes one DXF inline ACIS SAT line (group codes `1` and `3`).
///
/// `AutoCAD` encodes printable ASCII characters in `0x21..=0x7E` as `0x9F - b`
/// and writes `'A'` (`0x41`) as the two-byte sequence `"^ "` (`0x5E 0x20`).
pub(crate) fn decode_obfuscated_sat_line(raw: &str, out: &mut Vec<u8>) {
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'^' && i + 1 < bytes.len() && bytes[i + 1] == b' ' {
            out.push(b'A');
            i += 2;
        } else if (0x21..=0x7E).contains(&b) {
            out.push(0x9F - b);
            i += 1;
        } else {
            out.push(b);
            i += 1;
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
    let mut i = 0;
    while i < bytes.len() && out.len() < max_bytes {
        let hi = hex_nibble(bytes[i]).ok_or(HexError::InvalidDigit)?;
        let lo = hex_nibble(bytes[i + 1]).ok_or(HexError::InvalidDigit)?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    if total > max_bytes && out.len() == max_bytes {
        return Ok(total);
    }
    Ok(total)
}

/// Decodes all bytes from an ASCII hex string into `out`, failing when adding
/// them would exceed `max_bytes`.
#[cfg(test)]
pub(crate) fn decode_hex_exact(
    hex: &str,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> Result<usize, HexError> {
    let total = hex_decoded_len(hex)?;
    if out.len().saturating_add(total) > max_bytes {
        return Err(HexError::CapExceeded);
    }
    decode_hex_prefix(hex, out, max_bytes)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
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
