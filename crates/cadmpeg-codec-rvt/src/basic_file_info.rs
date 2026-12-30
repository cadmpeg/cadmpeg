// SPDX-License-Identifier: Apache-2.0
//! Bounded parser for the Revit `BasicFileInfo` CFB stream.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{utf16le_lossy, ParseError, View};

// resource-cap: MAX_BASIC_FILE_INFO_BYTES = 2
pub(crate) const MAX_BASIC_FILE_INFO_BYTES: u64 = 256 * 1024;

// resource-cap: MAX_BASIC_FILE_INFO_LINES = 2
const MAX_BASIC_FILE_INFO_LINES: usize = 256;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct BasicFileInfo {
    pub(crate) record_version: u32,
    pub(crate) format_year: Option<String>,
    pub(crate) build: Option<String>,
    pub(crate) worksharing: Option<String>,
    pub(crate) locale: Option<String>,
    pub(crate) unique_document_guid: Option<String>,
    pub(crate) unique_document_increments: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) client_app_name: Option<String>,
    pub(crate) last_save_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BasicFileInfoError {
    Truncated,
    Malformed(&'static str),
}

impl From<ParseError> for BasicFileInfoError {
    fn from(_: ParseError) -> Self {
        Self::Truncated
    }
}

pub(crate) fn parse(view: View<'_>) -> Result<BasicFileInfo, BasicFileInfoError> {
    if view.window().len() < 4 {
        return Err(BasicFileInfoError::Truncated);
    }
    let mut cursor = view;
    let record_version = cursor.req_u32_le()?;
    let mut info = BasicFileInfo {
        record_version,
        ..BasicFileInfo::default()
    };

    let binary_text_start = parse_binary_header(cursor, &mut info);
    let text_start = binary_text_start.or_else(|| find_text_section_start(view.window()));

    if let Some(start) = text_start {
        if let Some(abs_start) = view.start().checked_add(start) {
            if let Some(text_view) = view.child(abs_start, view.end()) {
                parse_text_section(text_view, &mut info);
            }
        }
    }

    if info.format_year.is_none() {
        if let Some(build) = &info.build {
            info.format_year = extract_year_from_build(build);
        }
    }

    let has_any_field = info.format_year.is_some()
        || info.build.is_some()
        || info.worksharing.is_some()
        || info.locale.is_some()
        || info.unique_document_guid.is_some()
        || info.last_save_path.is_some();

    if !has_any_field {
        return Err(BasicFileInfoError::Malformed(
            "BasicFileInfo contains neither a recognized binary header nor UTF-16LE key-value lines",
        ));
    }
    Ok(info)
}

fn parse_binary_header(mut cursor: View<'_>, info: &mut BasicFileInfo) -> Option<usize> {
    let version = info.record_version;
    if !matches!(version, 10 | 13 | 14) {
        return None;
    }
    let workshared = cursor.u8()?;
    let central_flag = cursor.u8()?;
    let _username = read_len_utf16(&mut cursor)?;
    let _central_path = read_len_utf16(&mut cursor)?;

    let (format_year, build) = if version >= 13 {
        let format = read_len_utf16(&mut cursor)?;
        let build = read_len_utf16(&mut cursor)?;
        (non_empty(format), non_empty(build))
    } else {
        let revit_build = read_len_utf16(&mut cursor)?;
        let year = extract_year_from_build(&revit_build);
        (year, non_empty(revit_build))
    };

    let last_save_path = read_len_utf16(&mut cursor)?;
    let _open_workset_default = cursor.u32_le()?;
    let _project_spark = cursor.u8()?;
    let _central_id = read_len_utf16(&mut cursor)?;
    let locale = read_len_utf16(&mut cursor)?;
    let _all_local_saved = cursor.u8()?;
    let _reload_version = cursor.u32_le()?;
    let _reload_guid = read_len_utf16(&mut cursor)?;
    let doc_guid = read_len_utf16(&mut cursor)?;
    let doc_inc = read_len_utf16(&mut cursor)?;
    let _model_id = read_len_utf16(&mut cursor)?;

    let mut author = None;
    let mut client_app = None;
    if version >= 13 {
        let _single_user_cloud = cursor.u8()?;
        author = non_empty(read_len_utf16(&mut cursor)?);
    }
    if version >= 14 {
        client_app = non_empty(read_len_utf16(&mut cursor)?);
    }

    if cursor.unread().starts_with(b"\r\n") {
        cursor.skip(2)?;
    }

    info.format_year = format_year;
    info.build = build;
    info.last_save_path = non_empty(last_save_path);
    info.locale = non_empty(locale);
    info.unique_document_guid = non_empty(doc_guid);
    info.unique_document_increments = non_empty(doc_inc);
    info.author = author;
    info.client_app_name = client_app;
    info.worksharing = Some(match (workshared, central_flag) {
        (0, _) => "Not enabled".to_owned(),
        (_, 1) => "Central".to_owned(),
        _ => "Local".to_owned(),
    });

    Some(cursor.read_len())
}

fn read_len_utf16(cursor: &mut View<'_>) -> Option<String> {
    let char_count = cursor.u32_le()?;
    let count = cursor.counted(u64::from(char_count), 2)?;
    let byte_len = count.get().checked_mul(2)?;
    let raw = cursor.take(byte_len)?;
    decode_utf16_le_exact(raw)
}

fn decode_utf16_le_exact(bytes: &[u8]) -> Option<String> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    Some(utf16le_lossy(bytes))
}

fn find_text_section_start(bytes: &[u8]) -> Option<usize> {
    const MARKERS: [&[u8]; 3] = [
        b"W\x00o\x00r\x00k\x00s\x00h\x00a\x00r\x00i\x00n\x00g\x00:\x00",
        b"F\x00o\x00r\x00m\x00a\x00t\x00:\x00",
        b"R\x00e\x00v\x00i\x00t\x00 \x00B\x00u\x00i\x00l\x00d\x00:\x00",
    ];
    MARKERS
        .iter()
        .filter_map(|marker| find_subslice(bytes, marker))
        .min()
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn parse_text_section(view: View<'_>, info: &mut BasicFileInfo) {
    let mut bytes = view.window();
    if let Some(stripped) = bytes.strip_suffix(b"\r\n") {
        bytes = stripped;
    }
    let mut lines_seen = 0_usize;
    let mut start = 0_usize;
    while start < bytes.len() && lines_seen < MAX_BASIC_FILE_INFO_LINES {
        let end = find_utf16_crlf(bytes, start).unwrap_or(bytes.len());
        let Some(line_bytes) = bytes.get(start..end) else {
            break;
        };
        if let Some((key, value)) = decode_kv_line(line_bytes) {
            apply_kv(key.trim(), value.trim(), info);
        }
        lines_seen = match lines_seen.checked_add(1) {
            Some(next) => next,
            None => break,
        };
        start = match end.checked_add(4) {
            Some(next) if next <= bytes.len() => next,
            _ => break,
        };
    }
}

fn find_utf16_crlf(bytes: &[u8], from: usize) -> Option<usize> {
    let tail = bytes.get(from..)?;
    let mut offset = 0_usize;
    while let Some(end) = offset.checked_add(4) {
        if end > tail.len() {
            break;
        }
        if tail.get(offset..end) == Some(b"\r\x00\n\x00".as_slice()) {
            return from.checked_add(offset);
        }
        offset = offset.checked_add(2)?;
    }
    None
}

fn decode_kv_line(line_bytes: &[u8]) -> Option<(String, String)> {
    const SEP: &[u8] = b":\x00";
    let colon = find_subslice(line_bytes, SEP)?;
    let key = decode_utf16_le_exact(line_bytes.get(..colon)?)?;
    let after_colon = colon.checked_add(SEP.len())?;
    let mut value_bytes = line_bytes.get(after_colon..)?;
    if let Some(rest) = value_bytes.strip_prefix(b" \x00") {
        value_bytes = rest;
    }
    let value = if key.trim() == "IsSingleUserCloudModel"
        && (value_bytes == b"False\x00" || value_bytes == b"True\x00" || value_bytes == b"True")
    {
        String::from_utf8_lossy(value_bytes.strip_suffix(b"\x00").unwrap_or(value_bytes))
            .into_owned()
    } else {
        decode_utf16_le_exact(value_bytes)?
    };
    Some((key, value))
}

fn apply_kv(key: &str, value: &str, info: &mut BasicFileInfo) {
    if value.is_empty() {
        return;
    }
    match key {
        "Format" if info.format_year.is_none() => {
            info.format_year = Some(value.to_owned());
        }
        "Build" | "Revit Build" if info.build.is_none() => {
            info.build = Some(value.to_owned());
        }
        "Worksharing" => {
            info.worksharing = Some(value.to_owned());
        }
        "Locale when saved" if info.locale.is_none() => {
            info.locale = Some(value.to_owned());
        }
        "Unique Document GUID" if info.unique_document_guid.is_none() => {
            info.unique_document_guid = Some(value.to_owned());
        }
        "Unique Document Increments" if info.unique_document_increments.is_none() => {
            info.unique_document_increments = Some(value.to_owned());
        }
        "Author" if info.author.is_none() => {
            info.author = Some(value.to_owned());
        }
        "ClientAppName" if info.client_app_name.is_none() => {
            info.client_app_name = Some(value.to_owned());
        }
        "Last Save Path" if info.last_save_path.is_none() => {
            info.last_save_path = Some(value.to_owned());
        }
        _ => {}
    }
}

fn extract_year_from_build(build: &str) -> Option<String> {
    for token in build.split(|ch: char| !ch.is_ascii_digit()) {
        if token.len() == 4 && (token.starts_with("20") || token.starts_with("19")) {
            return Some(token.to_owned());
        }
    }
    None
}

fn non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{build_basic_file_info_v10, build_basic_file_info_v14};

    #[test]
    fn parses_version_10_binary_and_text_fields() {
        let bytes = build_basic_file_info_v10(
            "Autodesk Revit 2018 (Build: 20180329_1100(x64))",
            "model.rvt",
            "ENU",
            "8349d7e1-b5a6-4b36-b656-3eddefd91b40",
            "43",
        );
        let parsed = parse(View::over_retained(&bytes)).expect("v10 parses");
        assert_eq!(parsed.record_version, 10);
        assert_eq!(parsed.format_year.as_deref(), Some("2018"));
        assert_eq!(
            parsed.build.as_deref(),
            Some("Autodesk Revit 2018 (Build: 20180329_1100(x64))")
        );
        assert_eq!(parsed.worksharing.as_deref(), Some("Not enabled"));
        assert_eq!(parsed.locale.as_deref(), Some("ENU"));
        assert_eq!(
            parsed.unique_document_guid.as_deref(),
            Some("8349d7e1-b5a6-4b36-b656-3eddefd91b40")
        );
        assert_eq!(parsed.unique_document_increments.as_deref(), Some("43"));
    }

    #[test]
    fn parses_version_14_binary_and_text_with_ascii_cloud_flag() {
        let bytes = build_basic_file_info_v14(
            "2023",
            "20220503_1030(x64)",
            "model.rvt",
            "ENU",
            "5062665a-0adc-4989-9c79-ce906cd5b5d7",
            "3",
            "Autodesk Revit",
            "RevitApplication",
        );
        let parsed = parse(View::over_retained(&bytes)).expect("v14 parses");
        assert_eq!(parsed.record_version, 14);
        assert_eq!(parsed.format_year.as_deref(), Some("2023"));
        assert_eq!(parsed.build.as_deref(), Some("20220503_1030(x64)"));
        assert_eq!(parsed.author.as_deref(), Some("Autodesk Revit"));
        assert_eq!(parsed.client_app_name.as_deref(), Some("RevitApplication"));
    }

    #[test]
    fn parses_future_version_via_utf16_text_fallback() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&99_u32.to_le_bytes());
        bytes.extend_from_slice(b"\x00\x00\r\n");
        for line in [
            "Worksharing: Central",
            "Format: 2026",
            "Build: 20250401_1515(x64)",
            "Locale when saved: DEU",
        ] {
            for unit in line.encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            bytes.extend_from_slice(b"\r\x00\n\x00");
        }
        let parsed = parse(View::over_retained(&bytes)).expect("fallback text parses");
        assert_eq!(parsed.record_version, 99);
        assert_eq!(parsed.format_year.as_deref(), Some("2026"));
        assert_eq!(parsed.build.as_deref(), Some("20250401_1515(x64)"));
        assert_eq!(parsed.worksharing.as_deref(), Some("Central"));
        assert_eq!(parsed.locale.as_deref(), Some("DEU"));
    }

    #[test]
    fn rejects_empty_or_unrecognized_basic_file_info() {
        assert_eq!(
            parse(View::over_retained(b"")),
            Err(BasicFileInfoError::Truncated)
        );
        assert!(matches!(
            parse(View::over_retained(&[0x01, 0x00, 0x00, 0x00, 0xff, 0xff])),
            Err(BasicFileInfoError::Malformed(_))
        ));
    }
}
