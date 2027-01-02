// SPDX-License-Identifier: Apache-2.0
//! Bounded content detection for DIN 66301 `VDA-FS` 1.0 and 2.0 ASCII files.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_ir::codec::Confidence;

// resource-cap: MAX_PREFIX_DETECT_BYTES = 1
const MAX_PREFIX_DETECT_BYTES: usize = 16_384;

// resource-cap: MAX_PREFIX_DETECT_LINES = 1
const MAX_PREFIX_DETECT_LINES: usize = 256;

// resource-cap: MAX_WHOLE_DETECT_BYTES = 2
const MAX_WHOLE_DETECT_BYTES: usize = 262_144;

// resource-cap: MAX_WHOLE_DETECT_LINES = 2
const MAX_WHOLE_DETECT_LINES: usize = 4_096;

// resource-cap: MAX_DETECT_HEADER_SKIP = 1
const MAX_DETECT_HEADER_SKIP: usize = 4_096;

const VDA_GEOMETRY_KEYWORDS: &[&str] = &[
    "POINT", "PSET", "MDI", "CIRCLE", "CURVE", "SURF", "CONS", "FACE", "TOP",
];

const VDA_AUX_KEYWORDS: &[&str] = &["GROUP", "SET", "TMAT", "TLIST", "TRANS", "COPY", "TEXT"];

pub(crate) fn detect(bytes: &[u8]) -> Confidence {
    scan(bytes, MAX_PREFIX_DETECT_BYTES, MAX_PREFIX_DETECT_LINES)
}

pub(crate) fn detect_whole(bytes: &[u8]) -> Confidence {
    scan(bytes, MAX_WHOLE_DETECT_BYTES, MAX_WHOLE_DETECT_LINES)
}

fn scan(bytes: &[u8], max_bytes: usize, max_lines: usize) -> Confidence {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if bytes.is_empty() {
        return Confidence::No;
    }

    let window = bytes.get(..bytes.len().min(max_bytes)).unwrap_or(bytes);
    if has_binary_control_bytes(window) {
        return Confidence::No;
    }

    let Ok(text) = std::str::from_utf8(window) else {
        // Allow ISO-8859-1 / Latin-1 characters in German comments/headers if
        // ASCII framing holds, while still rejecting binary streams.
        return scan_ascii_lossy(window, max_lines);
    };

    scan_str(text, bytes.len() > window.len(), max_lines)
}

fn scan_ascii_lossy(window: &[u8], max_lines: usize) -> Confidence {
    let lossy = String::from_utf8_lossy(window);
    scan_str(&lossy, false, max_lines)
}

fn has_binary_control_bytes(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .any(|&b| b == 0 || (b < 0x20 && !matches!(b, b'\t' | b'\r' | b'\n' | 0x0C)))
}

fn looks_like_foreign_prefix(first_nonempty: &str) -> bool {
    let trimmed = first_nonempty.trim_start();
    let upper = trimmed.to_ascii_uppercase();
    upper.starts_with("ISO-10303-21")
        || upper.starts_with("DBREP_DRAWABLESHAPE")
        || upper.starts_with("CASCADE")
        || upper.starts_with("<?XML")
        || upper.starts_with("<XML")
        || upper.starts_with("<!DOCTYPE")
        || upper.starts_with(".HEADER")
        || upper.starts_with("(DWF ")
        || upper.starts_with("(W2D ")
        || upper.starts_with(";; HSF ")
        || upper.starts_with("SOLID ")
        || upper.starts_with("MODULE ")
        || upper.starts_with("FUNCTION ")
        || upper.starts_with("INCLUDE ")
        || upper.starts_with("USE ")
        || trimmed.starts_with('{')
        || trimmed.starts_with('[')
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
}

/// IGES Fixed ASCII lines are 80 columns with section tag `S`, `G`, `D`, `P`,
/// or `T` in column 73 (0-based index 72) followed by a 7-character numeric
/// sequence field.
pub(crate) fn looks_like_iges_card(raw_line: &str) -> bool {
    let bytes = raw_line.as_bytes();
    if bytes.len() < 73 || bytes.len() > 81 {
        return false;
    }
    let Some(&tag) = bytes.get(72) else {
        return false;
    };
    if !matches!(tag, b'S' | b'G' | b'D' | b'P' | b'T') {
        return false;
    }
    let Some(seq) = bytes.get(73..bytes.len().min(80)) else {
        return false;
    };
    !seq.is_empty()
        && seq.iter().all(|&b| b.is_ascii_digit() || b == b' ')
        && seq.iter().any(u8::is_ascii_digit)
}

/// Strip the optional DIN 66301 columns 73..80 sequence number field when
/// columns 73..end contain only ASCII digits and spaces.
pub(crate) fn strip_sequence_field(raw_line: &str) -> &str {
    let bytes = raw_line.as_bytes();
    if bytes.len() >= 73
        && bytes.len() <= 80
        && bytes
            .get(72..)
            .is_some_and(|tail| tail.iter().all(|&b| b.is_ascii_digit() || b == b' '))
    {
        // Column 72 is guaranteed ASCII because bytes[72..] are all ASCII.
        raw_line.get(..72).unwrap_or(raw_line)
    } else {
        raw_line
    }
}

pub(crate) fn strip_vda_comment(line: &str) -> &str {
    line.find("$$")
        .and_then(|idx| line.get(..idx))
        .unwrap_or(line)
}

pub(crate) fn is_vda_ident(token: &str) -> bool {
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    token.len() <= 64 && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '$'))
}

fn scan_str(text: &str, truncated: bool, max_lines: usize) -> Confidence {
    let mut saw_first = false;
    let mut saw_header = false;
    let mut header_truncated_by_window = false;
    let mut header_skip_remaining: usize = 0;
    let mut geom_entities: usize = 0;
    let mut total_entities: usize = 0;
    let mut saw_end = false;
    let mut saw_dxf_zero = false;
    let mut saw_semicolon_statement = false;
    let mut non_vda_leading_lines: usize = 0;
    let mut iges_card_lines: usize = 0;

    for (line_idx, raw_line) in text.lines().take(max_lines).enumerate() {
        let raw_line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if looks_like_iges_card(raw_line) {
            let Some(next) = iges_card_lines.checked_add(1) else {
                return Confidence::No;
            };
            iges_card_lines = next;
            if iges_card_lines >= 2 || line_idx == 0 {
                return Confidence::No;
            }
        }

        if let Some(next) = header_skip_remaining.checked_sub(1) {
            header_skip_remaining = next;
            continue;
        }

        let data = strip_vda_comment(strip_sequence_field(raw_line)).trim();
        if data.is_empty() {
            continue;
        }

        if !saw_first {
            saw_first = true;
            if looks_like_foreign_prefix(data) {
                return Confidence::No;
            }
            if data == "0" {
                saw_dxf_zero = true;
                continue;
            }
        } else if saw_dxf_zero {
            if data.eq_ignore_ascii_case("SECTION") {
                return Confidence::No;
            }
            saw_dxf_zero = false;
        }

        if data.ends_with(';') {
            saw_semicolon_statement = true;
            if !saw_header && total_entities == 0 {
                return Confidence::No;
            }
        }

        let upper = data.to_ascii_uppercase();
        if upper == "END" || upper.starts_with("END ") || upper == "END/" {
            saw_end = true;
            break;
        }
        if upper == "ENDSET"
            || upper.starts_with("BEGINSET/")
            || upper.starts_with("BEGINSET /")
            || upper == "BEGINSET"
        {
            if let Some(next) = total_entities.checked_add(1) {
                total_entities = next;
            }
            continue;
        }

        if let Some((lhs, rhs)) = data.split_once('=') {
            let lhs = lhs.trim();
            let rhs = rhs.trim();
            if is_vda_ident(lhs) {
                if let Some((kw, rest)) = split_keyword_slash(rhs) {
                    if kw.eq_ignore_ascii_case("HEADER") {
                        let count_str = rest.trim();
                        if let Ok(count) = count_str.parse::<usize>() {
                            if count <= MAX_DETECT_HEADER_SKIP {
                                saw_header = true;
                                header_skip_remaining = count;
                                continue;
                            }
                        }
                    } else if VDA_GEOMETRY_KEYWORDS
                        .iter()
                        .any(|candidate| kw.eq_ignore_ascii_case(candidate))
                    {
                        if !rest.contains(';') && !rest.contains('{') && !rest.contains('}') {
                            if let Some(next) = geom_entities.checked_add(1) {
                                geom_entities = next;
                            }
                            if let Some(next) = total_entities.checked_add(1) {
                                total_entities = next;
                            }
                            continue;
                        }
                    } else if VDA_AUX_KEYWORDS
                        .iter()
                        .any(|candidate| kw.eq_ignore_ascii_case(candidate))
                        && !rest.contains(';')
                        && !rest.contains('{')
                        && !rest.contains('}')
                    {
                        if let Some(next) = total_entities.checked_add(1) {
                            total_entities = next;
                        }
                        continue;
                    }
                } else if rhs.eq_ignore_ascii_case("BEGINSET") || rhs.eq_ignore_ascii_case("ENDSET")
                {
                    if let Some(next) = total_entities.checked_add(1) {
                        total_entities = next;
                    }
                    continue;
                }
            }
        }

        if !saw_header && total_entities == 0 {
            let Some(next) = non_vda_leading_lines.checked_add(1) else {
                return Confidence::No;
            };
            non_vda_leading_lines = next;
            if non_vda_leading_lines >= 4 {
                return Confidence::No;
            }
        }
    }

    if saw_header && header_skip_remaining > 0 && truncated {
        header_truncated_by_window = true;
    }

    if saw_semicolon_statement && !saw_header {
        return Confidence::No;
    }

    if saw_header && (total_entities >= 1 || saw_end || header_truncated_by_window) {
        return Confidence::High;
    }
    if geom_entities >= 2 && (saw_end || total_entities >= 2) {
        return Confidence::High;
    }
    if saw_header || (geom_entities >= 1 && saw_end) {
        return Confidence::Medium;
    }

    Confidence::No
}

fn split_keyword_slash(rhs: &str) -> Option<(&str, &str)> {
    let (kw, rest) = rhs.split_once('/')?;
    let kw = kw.trim();
    if kw.is_empty() || !kw.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Some((kw, rest))
}

#[cfg(test)]
mod tests {
    use super::{detect, detect_whole};
    use cadmpeg_ir::codec::Confidence;

    #[test]
    fn detects_vda_v1_and_v2_and_rejects_foreign_formats() {
        let vda =
            b"H1      = HEADER / 2                                                    00000010\n\
VDA-FS 2.0 TEST FILE                                                    00000020\n\
AUTHOR = TEST                                                           00000030\n\
P1      = POINT / 0.0, 0.0, 0.0                                         00000040\n\
END                                                                     00000050\n";
        assert_eq!(detect(vda), Confidence::High);
        assert_eq!(detect_whole(vda), Confidence::High);

        // IGES Fixed ASCII must be rejected
        let iges =
            b"                                                                        S      1\n\
1H,,1H;,4Htest,8Htest.igs,4Hnone,4Hnone,32,38,6,308,15,,1.0,2,2HMM,1,   G      1\n";
        assert_eq!(detect(iges), Confidence::No);

        // STEP Part 21 must be rejected
        assert_eq!(
            detect(b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n"),
            Confidence::No
        );

        // DXF must be rejected
        assert_eq!(
            detect(b"  0\nSECTION\n  2\nHEADER\n  0\nENDSEC\n  0\nEOF\n"),
            Confidence::No
        );

        // IDF must be rejected
        assert_eq!(
            detect(b".HEADER\nBOARD_FILE 3.0 \"ECAD\" 2024/01/01.00:00:00 1\n.END_HEADER\n"),
            Confidence::No
        );

        // OpenSCAD must be rejected
        assert_eq!(
            detect(b"module box() { cube([10, 10, 10]); }\nPOINT = 10;\nx = POINT / 2;\n"),
            Confidence::No
        );

        // Binary / empty must be rejected
        assert_eq!(detect(b""), Confidence::No);
        assert_eq!(detect(b"\x00\x01\x02\x03"), Confidence::No);
    }
}
