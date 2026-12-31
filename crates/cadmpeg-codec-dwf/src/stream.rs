// SPDX-License-Identifier: Apache-2.0
//! Bounded header and stream parsing for legacy `DWF`, embedded `W2D`, and
//! embedded `W3D` (HOOPS Stream Format `;; HSF V...`) streams.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// Exact length in bytes of the `(DWF VMM.mm)` / `(W2D VMM.mm)` ASCII header.
pub(crate) const DWF_HEADER_LEN: usize = 12;

const DWF_PREFIX: &[u8] = b"(DWF V";
const W2D_PREFIX: &[u8] = b"(W2D V";
const HSF_PREFIX: &[u8] = b";; HSF V";

// resource-cap: MAX_HSF_HEADER_LINE_BYTES = 1
const MAX_HSF_HEADER_LINE_BYTES: usize = 128;

// resource-cap: MAX_LEGACY_SCAN_BYTES = 1
const MAX_LEGACY_SCAN_BYTES: usize = 64 * 1024;

// resource-cap: MAX_LEGACY_OPCODES = 4
const MAX_LEGACY_OPCODES: usize = 2048;

// resource-cap: MAX_LEGACY_PAREN_DEPTH = 4
const MAX_LEGACY_PAREN_DEPTH: usize = 32;

/// Parsed 12-byte `(DWF VMM.mm)` ASCII version header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DwfHeaderVersion {
    pub(crate) major: u8,
    pub(crate) minor: u8,
}

impl DwfHeaderVersion {
    /// Returns `true` for pre-v6 legacy DWF streams (`major < 6`, typically `00.xx`).
    pub(crate) const fn is_legacy(self) -> bool {
        self.major < 6
    }

    /// Formats the canonical `MM.mm` version token (for example `"00.55"` or `"06.00"`).
    pub(crate) fn version_string(self) -> String {
        format!("{:02}.{:02}", self.major, self.minor)
    }
}

/// Parsed 12-byte W2D stream header (`(W2D VMM.mm)` or `(DWF VMM.mm)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct W2dHeader {
    pub(crate) kind: &'static str,
    pub(crate) version: DwfHeaderVersion,
}

impl W2dHeader {
    pub(crate) fn label(&self) -> String {
        format!("{} {}", self.kind, self.version.version_string())
    }
}

/// Parsed HOOPS Stream Format header line (`;; HSF V<major>.<minor>`) inside a `.w3d` stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HsfHeader {
    pub(crate) version: String,
}

/// Encoding transition observed while scanning a legacy `(DWF V00.xx)` stream.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyStreamEncoding {
    #[default]
    Ascii,
    Binary,
    Zlib,
}

/// Metadata extracted from a bounded scan of a legacy `(DWF V00.xx)` stream.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct LegacyDwfInfo {
    pub(crate) author: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) subject: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) creator: Option<String>,
    pub(crate) created: Option<String>,
    pub(crate) modified: Option<String>,
    pub(crate) source_filename: Option<String>,
    pub(crate) units: Option<String>,
    pub(crate) opcode_count: u64,
    pub(crate) encoding: LegacyStreamEncoding,
    pub(crate) has_geometry_opcodes: bool,
    pub(crate) has_end_of_dwf: bool,
}

/// Parses a leading 12-byte `(DWF VMM.mm)` ASCII header.
pub(crate) fn parse_dwf_header(bytes: &[u8]) -> Option<DwfHeaderVersion> {
    parse_versioned_header(bytes, DWF_PREFIX)
}

/// Parses a leading 12-byte `(W2D VMM.mm)` or `(DWF VMM.mm)` W2D stream header.
pub(crate) fn parse_w2d_header(bytes: &[u8]) -> Option<W2dHeader> {
    if let Some(version) = parse_versioned_header(bytes, W2D_PREFIX) {
        return Some(W2dHeader {
            kind: "W2D",
            version,
        });
    }
    parse_versioned_header(bytes, DWF_PREFIX).map(|version| W2dHeader {
        kind: "DWF",
        version,
    })
}

/// Returns `true` when `bytes` starts with a valid `(W2D VMM.mm)` or `(DWF VMM.mm)` header.
pub(crate) fn looks_like_w2d_prefix(bytes: &[u8]) -> bool {
    parse_w2d_header(bytes).is_some()
}

/// Parses a leading HOOPS Stream Format comment line `;; HSF V<major>.<minor>`
/// from a `.w3d` stream.
pub(crate) fn parse_w3d_hsf_header(bytes: &[u8]) -> Option<HsfHeader> {
    let rest = bytes.strip_prefix(HSF_PREFIX)?;
    let limit = rest.len().min(MAX_HSF_HEADER_LINE_BYTES);
    let line = &rest[..limit];
    let line_end = line
        .iter()
        .position(|&byte| byte == b'\n' || byte == b'\r')
        .unwrap_or(line.len());
    let head = &line[..line_end];

    let major_len = head.iter().take_while(|byte| byte.is_ascii_digit()).count();
    if major_len == 0 || major_len > 4 {
        return None;
    }
    if head.get(major_len) != Some(&b'.') {
        return None;
    }
    let dot_end = major_len.checked_add(1)?;
    let after_dot = head.get(dot_end..)?;
    let minor_len = after_dot
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if minor_len == 0 || minor_len > 4 {
        return None;
    }
    let version_end = dot_end.checked_add(minor_len)?;
    if let Some(&trail) = head.get(version_end) {
        if !matches!(trail, b' ' | b'\t' | b';' | b'(' | b'/') {
            return None;
        }
    }
    let version = std::str::from_utf8(head.get(..version_end)?).ok()?;
    Some(HsfHeader {
        version: version.to_owned(),
    })
}

/// Returns `true` when `bytes` starts with a valid `;; HSF V<major>.<minor>` header.
pub(crate) fn looks_like_w3d_prefix(bytes: &[u8]) -> bool {
    parse_w3d_hsf_header(bytes).is_some()
}

/// Performs a bounded scan of leading ASCII parenthesized opcodes in a legacy
/// `(DWF V00.xx)` stream to extract document metadata and stream flags.
pub(crate) fn parse_legacy_dwf_stream(bytes: &[u8]) -> Option<LegacyDwfInfo> {
    let header = parse_dwf_header(bytes)?;
    if !header.is_legacy() {
        return None;
    }

    let scan_end = bytes.len().min(MAX_LEGACY_SCAN_BYTES);
    let mut pos = DWF_HEADER_LEN;
    let mut info = LegacyDwfInfo::default();

    for _ in 0..MAX_LEGACY_OPCODES {
        while pos < scan_end && bytes[pos].is_ascii_whitespace() {
            let Some(next) = pos.checked_add(1) else {
                return Some(info);
            };
            pos = next;
        }
        if pos >= scan_end {
            break;
        }
        let byte = bytes[pos];
        if byte != b'(' {
            info.encoding = LegacyStreamEncoding::Binary;
            break;
        }
        let Some((opcode_end, content)) = read_parenthesized_opcode(bytes, pos, scan_end) else {
            break;
        };
        pos = opcode_end;
        info.opcode_count = info
            .opcode_count
            .checked_add(1)
            .unwrap_or(info.opcode_count);
        record_legacy_opcode(content, &mut info);
        if info.encoding == LegacyStreamEncoding::Zlib || info.has_end_of_dwf {
            break;
        }
    }

    Some(info)
}

fn parse_versioned_header(bytes: &[u8], prefix: &[u8]) -> Option<DwfHeaderVersion> {
    if bytes.len() < DWF_HEADER_LEN || !bytes.starts_with(prefix) {
        return None;
    }
    if bytes[8] != b'.' || bytes[11] != b')' {
        return None;
    }
    let major = parse_two_digits(bytes[6], bytes[7])?;
    let minor = parse_two_digits(bytes[9], bytes[10])?;
    Some(DwfHeaderVersion { major, minor })
}

fn parse_two_digits(tens: u8, ones: u8) -> Option<u8> {
    if !tens.is_ascii_digit() || !ones.is_ascii_digit() {
        return None;
    }
    let t = tens.checked_sub(b'0')?;
    let o = ones.checked_sub(b'0')?;
    t.checked_mul(10)?.checked_add(o)
}

fn read_parenthesized_opcode(bytes: &[u8], start: usize, limit: usize) -> Option<(usize, &[u8])> {
    if start >= limit || bytes[start] != b'(' {
        return None;
    }
    let inner_start = start.checked_add(1)?;
    let mut pos = inner_start;
    let mut depth: usize = 1;
    let mut quote: Option<u8> = None;
    let mut escaped = false;

    while pos < limit {
        let byte = bytes[pos];
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == q {
                quote = None;
            }
        } else {
            match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'(' => {
                    depth = depth.checked_add(1)?;
                    if depth > MAX_LEGACY_PAREN_DEPTH {
                        return None;
                    }
                }
                b')' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        let inner = bytes.get(inner_start..pos)?;
                        return Some((pos.checked_add(1)?, inner));
                    }
                }
                _ => {}
            }
        }
        pos = pos.checked_add(1)?;
    }
    None
}

fn set_opcode_string(slot: &mut Option<String>, rest: &str) {
    if slot.is_none() {
        *slot = parse_opcode_string(rest);
    }
}

fn record_legacy_opcode(content: &[u8], info: &mut LegacyDwfInfo) {
    let Ok(text) = std::str::from_utf8(content) else {
        return;
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let split_at = trimmed
        .find(|ch: char| ch.is_ascii_whitespace() || ch == '\'' || ch == '"' || ch == '(')
        .unwrap_or(trimmed.len());
    let name = &trimmed[..split_at];
    let rest = trimmed[split_at..].trim();

    match name.to_ascii_lowercase().as_str() {
        "author" => set_opcode_string(&mut info.author, rest),
        "title" => set_opcode_string(&mut info.title, rest),
        "subject" => set_opcode_string(&mut info.subject, rest),
        "description" => set_opcode_string(&mut info.description, rest),
        "creator" => set_opcode_string(&mut info.creator, rest),
        "created" => set_opcode_string(&mut info.created, rest),
        "modified" => set_opcode_string(&mut info.modified, rest),
        "sourcefilename" => set_opcode_string(&mut info.source_filename, rest),
        "units" => set_opcode_string(&mut info.units, rest),
        "zlib" | "lz" => info.encoding = LegacyStreamEncoding::Zlib,
        "endofdwf" => info.has_end_of_dwf = true,
        _ if is_legacy_geometry_opcode(name) => info.has_geometry_opcodes = true,
        _ => {}
    }
}

fn is_legacy_geometry_opcode(name: &str) -> bool {
    name.eq_ignore_ascii_case("Line")
        || name.eq_ignore_ascii_case("Polyline")
        || name.eq_ignore_ascii_case("Polygon")
        || name.eq_ignore_ascii_case("Polytriangle")
        || name.eq_ignore_ascii_case("Circle")
        || name.eq_ignore_ascii_case("Ellipse")
        || name.eq_ignore_ascii_case("Text")
        || name.eq_ignore_ascii_case("Contour")
        || name.eq_ignore_ascii_case("Gouraud")
        || name.eq_ignore_ascii_case("Image")
        || name.eq_ignore_ascii_case("Viewport")
        || name.eq_ignore_ascii_case("View")
        || name.eq_ignore_ascii_case("NamedView")
}

fn parse_opcode_string(rest: &str) -> Option<String> {
    let trimmed = rest.trim();
    if trimmed.is_empty() {
        return None;
    }
    let first = trimmed.as_bytes()[0];
    if first == b'\'' || first == b'"' {
        let quote = char::from(first);
        let mut out = String::new();
        let mut escaped = false;
        for ch in trimmed[1..].chars() {
            if escaped {
                out.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == quote {
                break;
            } else {
                out.push(ch);
            }
        }
        let cleaned = out.trim();
        return (!cleaned.is_empty()).then(|| cleaned.to_owned());
    }
    let token = trimmed.split_whitespace().next().unwrap_or("").trim();
    (!token.is_empty()).then(|| token.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{
        parse_dwf_header, parse_legacy_dwf_stream, parse_w2d_header, parse_w3d_hsf_header,
        DwfHeaderVersion, LegacyStreamEncoding,
    };

    #[test]
    fn parses_legacy_and_v6_dwf_headers() {
        assert_eq!(
            parse_dwf_header(b"(DWF V00.55)(Author 'Jane')"),
            Some(DwfHeaderVersion {
                major: 0,
                minor: 55
            })
        );
        assert!(parse_dwf_header(b"(DWF V00.55)")
            .expect("legacy")
            .is_legacy());
        assert_eq!(
            parse_dwf_header(b"(DWF V06.00)PK\x03\x04"),
            Some(DwfHeaderVersion { major: 6, minor: 0 })
        );
        assert!(!parse_dwf_header(b"(DWF V06.00)").expect("v6").is_legacy());

        assert_eq!(parse_dwf_header(b"(DWF V0.55)"), None);
        assert_eq!(parse_dwf_header(b"(DWF Vaa.bb)"), None);
        assert_eq!(parse_dwf_header(b"(W2D V06.00)"), None);
    }

    #[test]
    fn parses_w2d_and_w3d_hsf_headers() {
        let w2d = parse_w2d_header(b"(W2D V06.00)(Viewport ...)").expect("w2d");
        assert_eq!(w2d.label(), "W2D 06.00");

        let legacy_w2d = parse_w2d_header(b"(DWF V00.55)(Line 0,0 10,10)").expect("legacy w2d");
        assert_eq!(legacy_w2d.label(), "DWF 00.55");

        let hsf = parse_w3d_hsf_header(b";; HSF V10.00 \nZ").expect("hsf");
        assert_eq!(hsf.version, "10.00");

        let hsf_crlf = parse_w3d_hsf_header(b";; HSF V16.10\r\n").expect("hsf crlf");
        assert_eq!(hsf_crlf.version, "16.10");

        assert_eq!(parse_w3d_hsf_header(b";; HSF Vbad\n"), None);
        assert_eq!(parse_w3d_hsf_header(b"not hsf"), None);
    }

    #[test]
    fn scans_legacy_dwf_metadata_opcodes() {
        let stream = b"(DWF V00.55)\
            (Title 'Floor Plan')\
            (Author 'Ada Lovelace')\
            (Creator 'AutoCAD')\
            (Units 'millimeters' ((1 0 0 0)(0 1 0 0)(0 0 1 0)(0 0 0 1)))\
            (Polyline 2 0,0 100,100)\
            (EndOfDWF)";
        let info = parse_legacy_dwf_stream(stream).expect("legacy stream");
        assert_eq!(info.title.as_deref(), Some("Floor Plan"));
        assert_eq!(info.author.as_deref(), Some("Ada Lovelace"));
        assert_eq!(info.creator.as_deref(), Some("AutoCAD"));
        assert_eq!(info.units.as_deref(), Some("millimeters"));
        assert!(info.has_geometry_opcodes);
        assert!(info.has_end_of_dwf);
        assert_eq!(info.encoding, LegacyStreamEncoding::Ascii);
        assert_eq!(info.opcode_count, 6);
    }
}
