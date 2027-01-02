// SPDX-License-Identifier: Apache-2.0
//! Bounded parser for the Revit `BasicFileInfo` CFB stream across all
//! record versions (version 1 through 14+) and dual-alignment
//! UTF-16LE text recovery.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{utf16le_checked, ParseError, View};

// resource-cap: MAX_BASIC_FILE_INFO_BYTES = 2
pub(crate) const MAX_BASIC_FILE_INFO_BYTES: u64 = 256 * 1024;

// resource-cap: MAX_BASIC_FILE_INFO_LINES = 2
const MAX_BASIC_FILE_INFO_LINES: usize = 256;

// resource-cap: MAX_BASIC_FILE_INFO_STRING_UNITS = 2
const MAX_BASIC_FILE_INFO_STRING_UNITS: u32 = 16_384;

const MIN_RELEASE_YEAR: u32 = 2000;
// resource-cap: MAX_RELEASE_YEAR = 2
const MAX_RELEASE_YEAR: u32 = 2040;

const KNOWN_KEYS: &[&str] = &[
    "Worksharing",
    "Username",
    "Central Model Path",
    "Central File Path",
    "Format",
    "Build",
    "Revit Build",
    "Last Save Path",
    "Open Workset Default",
    "Project Spark File",
    "Revit LT File",
    "Central Model Identity",
    "Locale when saved",
    "All Local Changes Saved To Central",
    "Central model's version number corresponding to the last reload latest",
    "Central model's episode GUID corresponding to the last reload latest",
    "Unique Document GUID",
    "Unique Document Increments",
    "Model Identity",
    "IsSingleUserCloudModel",
    "Author",
    "ClientAppName",
];

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct BasicFileInfo {
    pub(crate) record_version: u32,
    pub(crate) format_year: Option<String>,
    pub(crate) release_year: Option<u32>,
    pub(crate) build: Option<String>,
    pub(crate) worksharing: Option<String>,
    pub(crate) username: Option<String>,
    pub(crate) central_model_path: Option<String>,
    pub(crate) central_model_identity: Option<String>,
    pub(crate) open_workset_default: Option<u32>,
    pub(crate) revit_lt_or_spark: Option<bool>,
    pub(crate) all_local_changes_saved: Option<bool>,
    pub(crate) central_reload_version: Option<u32>,
    pub(crate) central_reload_guid: Option<String>,
    pub(crate) locale: Option<String>,
    pub(crate) unique_document_guid: Option<String>,
    pub(crate) unique_document_increments: Option<String>,
    pub(crate) model_identity: Option<String>,
    pub(crate) is_single_user_cloud_model: Option<bool>,
    pub(crate) author: Option<String>,
    pub(crate) client_app_name: Option<String>,
    pub(crate) last_save_path: Option<String>,
    pub(crate) properties: Vec<(String, String)>,
    pub(crate) binary_header_parsed: bool,
    pub(crate) alignment_recovered: bool,
    pub(crate) bad_utf16: bool,
}

impl BasicFileInfo {
    /// Returns the worksharing role classified from `Worksharing`,
    /// `Central Model Path`, and cloud flags.
    pub(crate) fn worksharing_role(&self) -> WorksharingRole {
        if self.is_single_user_cloud_model == Some(true) {
            return WorksharingRole::SingleUserCloud;
        }
        let Some(ws) = self.worksharing.as_deref() else {
            return WorksharingRole::Unknown;
        };
        let lower = ws.to_ascii_lowercase();
        if lower == "not enabled" {
            WorksharingRole::Disabled
        } else if lower.contains("central") {
            WorksharingRole::Central
        } else if lower.contains("local") {
            WorksharingRole::Local
        } else if lower.contains("detach") {
            WorksharingRole::Detached
        } else {
            WorksharingRole::Other
        }
    }

    /// Returns the lowercase extension declared by `Last Save Path`, if any.
    #[cfg(test)]
    pub(crate) fn last_save_extension(&self) -> Option<&str> {
        let path = self.last_save_path.as_deref()?;
        let (_, ext) = path.rsplit_once('.')?;
        if ext.contains('\\') || ext.contains('/') || ext.is_empty() {
            return None;
        }
        Some(ext)
    }

    /// Returns `true` when `Author` or `ClientAppName` names an application
    /// other than Autodesk Revit.
    pub(crate) fn is_foreign_writer(&self) -> bool {
        if let Some(author) = self.author.as_deref() {
            if !author.is_empty() && !author.to_ascii_lowercase().contains("revit") {
                return true;
            }
        }
        if let Some(app) = self.client_app_name.as_deref() {
            if !app.is_empty() && !app.to_ascii_lowercase().contains("revit") {
                return true;
            }
        }
        false
    }
}

/// Coarse worksharing classification extracted from `BasicFileInfo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorksharingRole {
    Unknown,
    Disabled,
    Central,
    Local,
    Detached,
    SingleUserCloud,
    Other,
}

impl WorksharingRole {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Disabled => "not_enabled",
            Self::Central => "central",
            Self::Local => "local",
            Self::Detached => "detached",
            Self::SingleUserCloud => "single_user_cloud",
            Self::Other => "other",
        }
    }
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
    let raw = view.window();
    if raw.len() < 4 {
        return Err(BasicFileInfoError::Truncated);
    }
    let mut cursor = view;
    let record_version = cursor.req_u32_le()?;
    let mut info = BasicFileInfo {
        record_version,
        ..BasicFileInfo::default()
    };

    let binary_end = parse_binary_header(cursor, &mut info);
    if binary_end.is_some() {
        info.binary_header_parsed = true;
    }

    // Parse text lines cleanly after the binary header when available; also run
    // dual-alignment recovery whenever the binary header did not resolve cleanly
    // or a narrow boolean flips the UTF-16LE byte alignment mid-stream.
    if let Some(abs_end) = binary_end {
        if let Some(tail) = raw.get(abs_end..) {
            parse_text_slice(tail, &mut info);
            let (recovered_odd, odd_bad_utf16) = parse_kv_aligned(tail, 1);
            let known_after_primary = info
                .properties
                .iter()
                .filter(|(k, _)| KNOWN_KEYS.contains(&k.as_str()))
                .count();
            let odd_known = recovered_odd
                .iter()
                .filter(|(k, _)| KNOWN_KEYS.contains(&k.as_str()))
                .count();
            if odd_known > known_after_primary {
                info.alignment_recovered = true;
                info.bad_utf16 |= odd_bad_utf16;
                for (k, v) in recovered_odd {
                    merge_property(&mut info, &k, &v);
                }
            } else {
                for (k, v) in recovered_odd {
                    if KNOWN_KEYS.contains(&k.as_str())
                        && !info.properties.iter().any(|(ek, _)| ek == &k)
                    {
                        info.alignment_recovered = true;
                        info.bad_utf16 |= odd_bad_utf16;
                        merge_property(&mut info, &k, &v);
                    }
                }
            }
        }
    } else {
        let body = raw.get(4..).unwrap_or(&[]);
        let (even, even_bad_utf16) = parse_kv_aligned(body, 0);
        let (odd, odd_bad_utf16) = parse_kv_aligned(body, 1);
        let even_score = even
            .iter()
            .filter(|(k, _)| KNOWN_KEYS.contains(&k.as_str()))
            .count();
        let odd_score = odd
            .iter()
            .filter(|(k, _)| KNOWN_KEYS.contains(&k.as_str()))
            .count();
        let (primary, primary_bad, secondary, secondary_bad) = if odd_score > even_score {
            info.alignment_recovered = true;
            (odd, odd_bad_utf16, even, even_bad_utf16)
        } else {
            (even, even_bad_utf16, odd, odd_bad_utf16)
        };
        info.bad_utf16 |= primary_bad;
        for (k, v) in primary {
            merge_property(&mut info, &k, &v);
        }
        for (k, v) in secondary {
            if KNOWN_KEYS.contains(&k.as_str()) && !info.properties.iter().any(|(ek, _)| ek == &k) {
                info.alignment_recovered = true;
                info.bad_utf16 |= secondary_bad;
                merge_property(&mut info, &k, &v);
            }
        }
        // Fallback marker scan for text sections whose framing uses CRLF.
        if info.properties.is_empty() {
            if let Some(start) = find_text_section_start(raw) {
                if let Some(tail) = raw.get(start..) {
                    parse_text_slice(tail, &mut info);
                }
            }
        }
    }

    // Resolve release year with standalone 4-digit check and build-date fallback.
    if info.format_year.is_none() {
        if let Some(build) = info.build.as_deref() {
            if let Some(year) = extract_standalone_year(build).or_else(|| release_from_build(build))
            {
                info.format_year = Some(year.to_string());
                info.release_year = Some(year);
            }
        }
    } else if let Some(fy) = info.format_year.as_deref() {
        info.release_year = parse_release_year(fy)
            .or_else(|| extract_standalone_year(fy))
            .or_else(|| info.build.as_deref().and_then(release_from_build));
    }

    let has_any_field = info.format_year.is_some()
        || info.build.is_some()
        || info.worksharing.is_some()
        || info.locale.is_some()
        || info.unique_document_guid.is_some()
        || info.last_save_path.is_some()
        || info.central_model_identity.is_some();

    if !has_any_field {
        return Err(BasicFileInfoError::Malformed(
            "BasicFileInfo contains neither a recognized binary header nor UTF-16LE key-value lines",
        ));
    }
    Ok(info)
}

#[derive(Debug, Clone, Copy)]
enum BinaryLayout {
    /// Stops after `last_save_path` (versions 1 and 2 / 2008-2010).
    BuildAndPathOnly,
    /// Adds `open_workset_default` (`u32`) after `last_save_path` (version 3 / 2010-2012).
    WithOpenWorksetDefault,
    /// Stops after `locale` (version 6 / Revit 2013-2014).
    LocaleOnly,
    /// Includes local-save, reload metadata, document GUID, and document
    /// increments, without `model_id` (version 9 / Revit 2015-2016).
    CombinedWithoutModelId,
    /// Includes local-save, reload metadata, document GUID/increment, model id,
    /// single combined `Revit Build` string (version 10 / 2016-2018).
    CombinedWithDocIds,
    /// Version 13 (2019-2020): split `Format` + `Build`, cloud flag, `Author`.
    SplitWithAuthor,
    /// Version 14+ (2021+): adds `ClientAppName`.
    SplitWithClientApp,
}

fn candidate_layouts(version: u32) -> &'static [BinaryLayout] {
    match version {
        0..=2 => &[
            BinaryLayout::BuildAndPathOnly,
            BinaryLayout::WithOpenWorksetDefault,
            BinaryLayout::LocaleOnly,
        ],
        3..=5 => &[
            BinaryLayout::WithOpenWorksetDefault,
            BinaryLayout::BuildAndPathOnly,
            BinaryLayout::LocaleOnly,
        ],
        6 => &[
            BinaryLayout::LocaleOnly,
            BinaryLayout::CombinedWithoutModelId,
            BinaryLayout::WithOpenWorksetDefault,
        ],
        7..=9 => &[
            BinaryLayout::CombinedWithoutModelId,
            BinaryLayout::CombinedWithDocIds,
            BinaryLayout::LocaleOnly,
        ],
        10..=12 => &[
            BinaryLayout::CombinedWithDocIds,
            BinaryLayout::CombinedWithoutModelId,
            BinaryLayout::LocaleOnly,
        ],
        13 => &[
            BinaryLayout::SplitWithAuthor,
            BinaryLayout::SplitWithClientApp,
            BinaryLayout::CombinedWithDocIds,
        ],
        _ => &[
            BinaryLayout::SplitWithClientApp,
            BinaryLayout::SplitWithAuthor,
        ],
    }
}

fn parse_binary_header(cursor: View<'_>, info: &mut BasicFileInfo) -> Option<usize> {
    for &layout in candidate_layouts(info.record_version) {
        if let Some(end) = try_binary_layout(cursor, layout, info) {
            return Some(end);
        }
    }
    None
}

fn try_binary_layout(
    mut cursor: View<'_>,
    layout: BinaryLayout,
    info: &mut BasicFileInfo,
) -> Option<usize> {
    let workshared = cursor.u8()?;
    let central_flag = cursor.u8()?;
    let username = read_len_utf16(&mut cursor)?;
    let central_path = read_len_utf16(&mut cursor)?;

    let (format_year, build) = match layout {
        BinaryLayout::SplitWithAuthor | BinaryLayout::SplitWithClientApp => {
            let fmt = read_len_utf16(&mut cursor)?;
            let bld = read_len_utf16(&mut cursor)?;
            (non_empty(fmt), non_empty(bld))
        }
        BinaryLayout::BuildAndPathOnly
        | BinaryLayout::WithOpenWorksetDefault
        | BinaryLayout::LocaleOnly
        | BinaryLayout::CombinedWithoutModelId
        | BinaryLayout::CombinedWithDocIds => {
            let revit_build = read_len_utf16(&mut cursor)?;
            let year = extract_standalone_year(&revit_build)
                .or_else(|| release_from_build(&revit_build))
                .map(|y| y.to_string());
            (year, non_empty(revit_build))
        }
    };

    let last_save_path = read_len_utf16(&mut cursor)?;
    let mut open_workset_default = None;
    let mut revit_lt_or_spark = None;
    let mut central_id = None;
    let mut locale = None;
    let mut all_local_saved = None;
    let mut reload_version = None;
    let mut reload_guid = None;
    let mut doc_guid = None;
    let mut doc_inc = None;
    let mut model_id = None;
    let mut cloud = None;
    let mut author = None;
    let mut client_app = None;

    if !matches!(layout, BinaryLayout::BuildAndPathOnly) {
        open_workset_default = Some(cursor.u32_le()?);
    }
    if !matches!(
        layout,
        BinaryLayout::BuildAndPathOnly | BinaryLayout::WithOpenWorksetDefault
    ) {
        revit_lt_or_spark = Some(cursor.u8()? != 0);
        central_id = non_empty(read_len_utf16(&mut cursor)?);
        locale = non_empty(read_len_utf16(&mut cursor)?);
    }

    if !matches!(
        layout,
        BinaryLayout::BuildAndPathOnly
            | BinaryLayout::WithOpenWorksetDefault
            | BinaryLayout::LocaleOnly
    ) {
        all_local_saved = Some(cursor.u8()? != 0);
        reload_version = Some(cursor.u32_le()?);
        reload_guid = non_empty(read_len_utf16(&mut cursor)?);
        doc_guid = non_empty(read_len_utf16(&mut cursor)?);
        doc_inc = non_empty(read_len_utf16(&mut cursor)?);
        if !matches!(layout, BinaryLayout::CombinedWithoutModelId) {
            model_id = non_empty(read_len_utf16(&mut cursor)?);
        }
    }
    if matches!(
        layout,
        BinaryLayout::SplitWithAuthor | BinaryLayout::SplitWithClientApp
    ) {
        cloud = Some(cursor.u8()? != 0);
        author = non_empty(read_len_utf16(&mut cursor)?);
    }
    if matches!(layout, BinaryLayout::SplitWithClientApp) {
        client_app = non_empty(read_len_utf16(&mut cursor)?);
    }

    // Require the CRLF marker separating the binary prefix from the text block
    // so speculative layouts for unknown versions never silently accept garbage.
    if !cursor.unread().starts_with(b"\r\n") {
        return None;
    }
    cursor.skip(2)?;

    info.format_year = format_year;
    info.release_year = info
        .format_year
        .as_deref()
        .and_then(|s| parse_release_year(s).or_else(|| extract_standalone_year(s)));
    info.build = build;
    info.username = non_empty(username);
    info.central_model_path = non_empty(central_path);
    info.last_save_path = non_empty(last_save_path);
    info.open_workset_default = open_workset_default;
    info.revit_lt_or_spark = revit_lt_or_spark;
    info.central_model_identity = central_id;
    info.locale = locale;
    info.all_local_changes_saved = all_local_saved;
    info.central_reload_version = reload_version;
    info.central_reload_guid = reload_guid;
    info.unique_document_guid = doc_guid;
    info.unique_document_increments = doc_inc;
    info.model_identity = model_id;
    info.is_single_user_cloud_model = cloud;
    info.author = author;
    info.client_app_name = client_app;
    info.worksharing = Some(match (workshared, central_flag) {
        (0, _) => "Not enabled".to_owned(),
        (_, 1) => "Central".to_owned(),
        // Workshared Central files across releases 2015-2020 can store
        // byte 4 = 1 and byte 5 = 0; let the text section refine Central vs Local.
        _ => "Enabled".to_owned(),
    });

    Some(cursor.read_len())
}

fn read_len_utf16(cursor: &mut View<'_>) -> Option<String> {
    let char_count = cursor.u32_le()?;
    if char_count > MAX_BASIC_FILE_INFO_STRING_UNITS {
        return None;
    }
    let count = cursor.counted(u64::from(char_count), 2)?;
    let byte_len = count.get().checked_mul(2)?;
    let raw = cursor.take(byte_len)?;
    cadmpeg_core::decode::utf16le(raw)
}

fn find_text_section_start(bytes: &[u8]) -> Option<usize> {
    const MARKERS: [&[u8]; 3] = [
        b"W\x00o\x00r\x00k\x00s\x00h\x00a\x00r\x00i\x00n\x00g\x00:\x00",
        b"F\x00o\x00r\x00m\x00a\x00t\x00:\x00",
        b"R\x00e\x00v\x00i\x00t\x00 \x00B\x00u\x00i\x00l\x00d\x00:\x00",
    ];
    MARKERS
        .iter()
        .filter_map(|marker| memchr::memmem::find(bytes, marker))
        .min()
}

fn parse_text_slice(mut bytes: &[u8], info: &mut BasicFileInfo) {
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
            merge_property(info, key.trim(), value.trim());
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

fn parse_kv_aligned(bytes: &[u8], align: usize) -> (Vec<(String, String)>, bool) {
    let Some(body) = bytes.get(align..) else {
        return (Vec::new(), false);
    };
    let even_len = body.len() & !1;
    let (text, bad_utf16) = utf16le_checked(body.get(..even_len).unwrap_or_default());
    let mut out = Vec::new();
    for line in text.split(['\r', '\n', '\u{0a0d}']) {
        if out.len() >= MAX_BASIC_FILE_INFO_LINES {
            break;
        }
        let trimmed = line.trim_matches(is_padding);
        let Some((raw_key, raw_val)) = trimmed.split_once(':') else {
            continue;
        };
        let key = raw_key.trim();
        if !is_label(key) {
            continue;
        }
        let val_str = if raw_val.is_empty() {
            ""
        } else if let Some(rest) = raw_val.strip_prefix(' ') {
            rest
        } else {
            continue;
        };
        let value = clean_value(val_str);
        out.push((key.to_owned(), value));
    }
    (out, bad_utf16)
}

fn is_padding(c: char) -> bool {
    c == '\0' || c == char::REPLACEMENT_CHARACTER || c.is_whitespace()
}

fn is_label(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 96
        && key.starts_with(|c: char| c.is_ascii_alphabetic())
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '\'' | '-' | '_'))
}

fn clean_value(value: &str) -> String {
    let value = value.trim_matches(is_padding);
    unpack_narrow_bool(value).unwrap_or_else(|| value.to_owned())
}

fn unpack_narrow_bool(value: &str) -> Option<String> {
    if value.is_ascii() {
        return None;
    }
    let mut narrow = Vec::new();
    'units: for unit in value.encode_utf16() {
        for byte in unit.to_le_bytes() {
            if byte == 0 {
                break 'units;
            }
            narrow.push(byte);
        }
    }
    let text = String::from_utf8(narrow).ok()?;
    parse_bool_flag(&text).map(|b| if b { "True" } else { "False" }.to_owned())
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
    let colon = memchr::memmem::find(line_bytes, SEP)?;
    let key = cadmpeg_core::decode::utf16le(line_bytes.get(..colon)?)?;
    let after_colon = colon.checked_add(SEP.len())?;
    let mut value_bytes = line_bytes.get(after_colon..)?;
    if let Some(rest) = value_bytes.strip_prefix(b" \x00") {
        value_bytes = rest;
    }
    let value = if key.trim() == "IsSingleUserCloudModel"
        && matches!(value_bytes, b"False\x00" | b"True\x00" | b"False" | b"True")
    {
        String::from_utf8_lossy(value_bytes.strip_suffix(b"\x00").unwrap_or(value_bytes))
            .into_owned()
    } else {
        clean_value(&cadmpeg_core::decode::utf16le(value_bytes)?)
    };
    Some((key, value))
}

fn merge_property(info: &mut BasicFileInfo, key: &str, value: &str) {
    if !info.properties.iter().any(|(k, _)| k == key) {
        info.properties.push((key.to_owned(), value.to_owned()));
    }
    apply_kv(key, value, info);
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
        "Username" if info.username.is_none() => {
            info.username = Some(value.to_owned());
        }
        "Central Model Path" | "Central File Path" if info.central_model_path.is_none() => {
            info.central_model_path = Some(value.to_owned());
        }
        "Central Model Identity" if info.central_model_identity.is_none() => {
            info.central_model_identity = Some(value.to_owned());
        }
        "Open Workset Default" if info.open_workset_default.is_none() => {
            info.open_workset_default = value.trim().parse::<u32>().ok();
        }
        "Project Spark File" | "Revit LT File" if info.revit_lt_or_spark.is_none() => {
            info.revit_lt_or_spark = parse_bool_flag(value);
        }
        "Locale when saved" if info.locale.is_none() => {
            info.locale = Some(value.to_owned());
        }
        "All Local Changes Saved To Central" if info.all_local_changes_saved.is_none() => {
            info.all_local_changes_saved = parse_bool_flag(value);
        }
        "Central model's version number corresponding to the last reload latest"
            if info.central_reload_version.is_none() =>
        {
            info.central_reload_version = value.trim().parse::<u32>().ok();
        }
        "Central model's episode GUID corresponding to the last reload latest"
            if info.central_reload_guid.is_none() =>
        {
            info.central_reload_guid = Some(value.to_owned());
        }
        "Unique Document GUID" if info.unique_document_guid.is_none() => {
            info.unique_document_guid = Some(value.to_owned());
        }
        "Unique Document Increments" if info.unique_document_increments.is_none() => {
            info.unique_document_increments = Some(value.to_owned());
        }
        "Model Identity" if info.model_identity.is_none() => {
            info.model_identity = Some(value.to_owned());
        }
        "IsSingleUserCloudModel" if info.is_single_user_cloud_model.is_none() => {
            info.is_single_user_cloud_model = parse_bool_flag(value);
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

fn parse_bool_flag(value: &str) -> Option<bool> {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("true") || trimmed == "1" {
        Some(true)
    } else if trimmed.eq_ignore_ascii_case("false") || trimmed == "0" {
        Some(false)
    } else {
        None
    }
}

fn parse_release_year(value: &str) -> Option<u32> {
    let year = value.trim().parse::<u32>().ok()?;
    (MIN_RELEASE_YEAR..=MAX_RELEASE_YEAR)
        .contains(&year)
        .then_some(year)
}

/// Finds the first standalone 4-digit year run inside `text`. Longer digit
/// runs such as `20080321_1900` are skipped so a build date is not mistaken for
/// a release year.
fn extract_standalone_year(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    let mut i = 0_usize;
    while let Some(&byte) = bytes.get(i) {
        if !byte.is_ascii_digit() {
            i = i.checked_add(1)?;
            continue;
        }
        let start = i;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i = i.checked_add(1)?;
        }
        if i.checked_sub(start) == Some(4) {
            if let Some(window) = bytes.get(start..i) {
                if let Ok(s) = std::str::from_utf8(window) {
                    if let Some(year) = parse_release_year(s) {
                        return Some(year);
                    }
                }
            }
        }
    }
    None
}

/// Infers a release year from a `YYYYMMDD_HHMM` build tag when the stream
/// omits an explicit release year (as in Revit 2008 and 2009 saves).
fn release_from_build(build: &str) -> Option<u32> {
    let bytes = build.as_bytes();
    let max_start = bytes.len().checked_sub(13)?;
    for i in 0..=max_start {
        let end = i.checked_add(13)?;
        let Some(w) = bytes.get(i..end) else {
            break;
        };
        if w.get(..8).is_some_and(|d| d.iter().all(u8::is_ascii_digit))
            && w.get(8) == Some(&b'_')
            && w.get(9..13)
                .is_some_and(|d| d.iter().all(u8::is_ascii_digit))
        {
            let year_str = std::str::from_utf8(w.get(..4)?).ok()?;
            let build_year = year_str.parse::<u32>().ok()?;
            let release = build_year.checked_add(1)?;
            return (MIN_RELEASE_YEAR..=MAX_RELEASE_YEAR)
                .contains(&release)
                .then_some(release);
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

    fn push_u16str(out: &mut Vec<u8>, s: &str) {
        let units: Vec<u16> = s.encode_utf16().collect();
        out.extend_from_slice(&u32::try_from(units.len()).unwrap_or(0).to_le_bytes());
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
    }

    #[test]
    fn parses_version_6_binary_and_text_fields() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&6_u32.to_le_bytes());
        bytes.push(0); // workshared
        bytes.push(0); // central
        push_u16str(&mut bytes, "");
        push_u16str(&mut bytes, "");
        push_u16str(
            &mut bytes,
            "Autodesk Revit Architecture 2013 (Build: 20120221_2030(x64))",
        );
        push_u16str(&mut bytes, "model.rfa");
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes.push(0); // Revit LT flag
        push_u16str(&mut bytes, "00000000-0000-0000-0000-000000000000");
        push_u16str(&mut bytes, "ENU");
        bytes.extend_from_slice(b"\r\n");
        for line in [
            "Worksharing: Not enabled",
            "Revit Build: Autodesk Revit Architecture 2013 (Build: 20120221_2030(x64))",
            "Last Save Path: model.rfa",
            "Open Workset Default: 3",
            "Revit LT File: 0",
            "Locale when saved: ENU",
        ] {
            for u in line.encode_utf16() {
                bytes.extend_from_slice(&u.to_le_bytes());
            }
            bytes.extend_from_slice(b"\r\x00\n\x00");
        }
        let parsed = parse(View::over_retained(&bytes)).expect("v6 parses");
        assert_eq!(parsed.record_version, 6);
        assert!(parsed.binary_header_parsed);
        assert_eq!(parsed.release_year, Some(2013));
        assert_eq!(parsed.format_year.as_deref(), Some("2013"));
        assert_eq!(parsed.open_workset_default, Some(3));
        assert_eq!(parsed.revit_lt_or_spark, Some(false));
        assert_eq!(parsed.locale.as_deref(), Some("ENU"));
        assert_eq!(parsed.last_save_extension(), Some("rfa"));
    }

    #[test]
    fn parses_version_9_binary_without_model_id() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&9_u32.to_le_bytes());
        bytes.push(0);
        bytes.push(0);
        push_u16str(&mut bytes, "");
        push_u16str(&mut bytes, "");
        push_u16str(
            &mut bytes,
            "Autodesk Revit 2015 (Build: 20140117_1515(x64))",
        );
        push_u16str(&mut bytes, "model.rvt");
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes.push(0);
        push_u16str(&mut bytes, "00000000-0000-0000-0000-000000000000");
        push_u16str(&mut bytes, "ENU");
        bytes.push(0);
        bytes.extend_from_slice(&71_u32.to_le_bytes());
        push_u16str(&mut bytes, "2c1b971d-1f0e-44e9-89e2-eaf4473e5790");
        push_u16str(&mut bytes, "2c1b971d-1f0e-44e9-89e2-eaf4473e5790");
        push_u16str(&mut bytes, "71");
        bytes.extend_from_slice(b"\r\n");
        for line in [
            "Worksharing: Not enabled",
            "Revit Build: Autodesk Revit 2015 (Build: 20140117_1515(x64))",
            "Unique Document Increments: 71",
        ] {
            for u in line.encode_utf16() {
                bytes.extend_from_slice(&u.to_le_bytes());
            }
            bytes.extend_from_slice(b"\r\x00\n\x00");
        }
        let parsed = parse(View::over_retained(&bytes)).expect("v9 parses");
        assert_eq!(parsed.record_version, 9);
        assert!(parsed.binary_header_parsed);
        assert_eq!(parsed.release_year, Some(2015));
        assert_eq!(parsed.central_reload_version, Some(71));
        assert_eq!(parsed.unique_document_increments.as_deref(), Some("71"));
        assert_eq!(parsed.model_identity, None);
    }

    #[test]
    fn infers_release_year_from_build_date_without_false_match() {
        assert_eq!(extract_standalone_year("20080321_1900"), None);
        assert_eq!(release_from_build("20080321_1900"), Some(2009));
        assert_eq!(release_from_build("20070324_1700"), Some(2008));

        let mut bytes = Vec::new();
        bytes.extend_from_slice(&4_u32.to_le_bytes());
        bytes.extend_from_slice(b"\x00\r\n");
        for line in ["Worksharing: Not enabled", "Revit Build: 20080321_1900"] {
            for u in line.encode_utf16() {
                bytes.extend_from_slice(&u.to_le_bytes());
            }
            bytes.extend_from_slice(b"\r\x00\n\x00");
        }
        let parsed = parse(View::over_retained(&bytes)).expect("2009 build-only parses");
        assert_eq!(parsed.release_year, Some(2009));
        assert_eq!(parsed.format_year.as_deref(), Some("2009"));
    }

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
        assert_eq!(parsed.release_year, Some(2018));
        assert_eq!(
            parsed.build.as_deref(),
            Some("Autodesk Revit 2018 (Build: 20180329_1100(x64))")
        );
        assert_eq!(parsed.worksharing.as_deref(), Some("Not enabled"));
        assert_eq!(parsed.worksharing_role(), WorksharingRole::Disabled);
        assert_eq!(parsed.locale.as_deref(), Some("ENU"));
        assert_eq!(
            parsed.unique_document_guid.as_deref(),
            Some("8349d7e1-b5a6-4b36-b656-3eddefd91b40")
        );
        assert_eq!(parsed.unique_document_increments.as_deref(), Some("43"));
    }

    #[test]
    fn parses_version_14_binary_and_text_with_ascii_cloud_flag() {
        let bytes = build_basic_file_info_v14(crate::test_support::BasicFileInfoV14 {
            format_year: "2023",
            build: "20220503_1030(x64)",
            last_save_path: "model.rvt",
            locale: "ENU",
            doc_guid: "5062665a-0adc-4989-9c79-ce906cd5b5d7",
            doc_inc: "3",
            author: "Autodesk Revit",
            client_app: "RevitApplication",
        });
        let parsed = parse(View::over_retained(&bytes)).expect("v14 parses");
        assert_eq!(parsed.record_version, 14);
        assert_eq!(parsed.format_year.as_deref(), Some("2023"));
        assert_eq!(parsed.build.as_deref(), Some("20220503_1030(x64)"));
        assert_eq!(parsed.author.as_deref(), Some("Autodesk Revit"));
        assert_eq!(parsed.client_app_name.as_deref(), Some("RevitApplication"));
        assert!(!parsed.is_foreign_writer());
    }

    #[test]
    fn recovers_fields_after_narrow_true_alignment_flip() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&99_u32.to_le_bytes());
        bytes.push(0); // odd alignment offset
        for line in [
            "Worksharing: Central",
            "Format: 2025",
            "Build: 20240401_1515(x64)",
        ] {
            for u in line.encode_utf16() {
                bytes.extend_from_slice(&u.to_le_bytes());
            }
            bytes.extend_from_slice(b"\r\x00\n\x00");
        }
        // Narrow 5-byte "True\0" flips alignment for subsequent lines.
        for u in "IsSingleUserCloudModel: ".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        bytes.extend_from_slice(b"True\x00");
        for u in "\r\nAuthor: ForeignTool\r\nLocale when saved: DEU\r\n".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let parsed = parse(View::over_retained(&bytes)).expect("aligned recovery parses");
        assert!(parsed.alignment_recovered);
        assert_eq!(parsed.worksharing_role(), WorksharingRole::SingleUserCloud);
        assert_eq!(parsed.format_year.as_deref(), Some("2025"));
        assert_eq!(parsed.author.as_deref(), Some("ForeignTool"));
        assert!(parsed.is_foreign_writer());
        assert_eq!(parsed.locale.as_deref(), Some("DEU"));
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
        assert_eq!(parsed.worksharing_role(), WorksharingRole::Central);
        assert_eq!(parsed.locale.as_deref(), Some("DEU"));
    }

    #[test]
    fn parses_v1_v2_v3_and_central_worksharing_headers() {
        let push_s = |out: &mut Vec<u8>, s: &str| {
            let units: Vec<u16> = s.encode_utf16().collect();
            out.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
            for u in units {
                out.extend_from_slice(&u.to_le_bytes());
            }
        };
        let push_line = |out: &mut Vec<u8>, s: &str| {
            for u in s.encode_utf16() {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out.extend_from_slice(b"\r\x00\n\x00");
        };

        // Version 1 (2008): build-date-only, stops after last_save_path.
        let mut v1 = Vec::new();
        v1.extend_from_slice(&1_u32.to_le_bytes());
        v1.push(0);
        v1.push(0);
        push_s(&mut v1, "");
        push_s(&mut v1, "");
        push_s(&mut v1, "20070829_2300");
        push_s(&mut v1, "C:\\old\\fan.rfa");
        v1.extend_from_slice(b"\r\n");
        push_line(&mut v1, "Worksharing: Not enabled");
        push_line(&mut v1, "Central File Path: \\\\srv\\c.rvt");
        push_line(&mut v1, "Revit Build: 20070829_2300");
        let p1 = parse(View::over_retained(&v1)).expect("v1 parses");
        assert!(p1.binary_header_parsed);
        assert_eq!(p1.record_version, 1);
        assert_eq!(p1.release_year, Some(2008));
        assert_eq!(p1.open_workset_default, None);
        assert_eq!(p1.central_model_path.as_deref(), Some("\\\\srv\\c.rvt"));
        assert_eq!(p1.worksharing_role(), WorksharingRole::Disabled);

        // Version 3 (2012) with Central worksharing (ws=1, central_flag=0).
        let mut v3 = Vec::new();
        v3.extend_from_slice(&3_u32.to_le_bytes());
        v3.push(1);
        v3.push(0);
        push_s(&mut v3, "");
        push_s(&mut v3, "\\\\srv\\central.rvt");
        push_s(
            &mut v3,
            "Autodesk Revit Architecture 2012 (Build: 20110309_2315)",
        );
        push_s(&mut v3, "C:\\local\\central.rvt");
        v3.extend_from_slice(&3_u32.to_le_bytes());
        v3.extend_from_slice(b"\r\n");
        push_line(&mut v3, "Worksharing: Central");
        let p3 = parse(View::over_retained(&v3)).expect("v3 parses");
        assert!(p3.binary_header_parsed);
        assert_eq!(p3.record_version, 3);
        assert_eq!(p3.release_year, Some(2012));
        assert_eq!(p3.open_workset_default, Some(3));
        assert_eq!(p3.worksharing_role(), WorksharingRole::Central);
        assert!(p3
            .properties
            .iter()
            .any(|(k, v)| k == "Worksharing" && v == "Central"));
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

    #[test]
    fn malformed_utf16_in_aligned_text_sets_bad_utf16() {
        let mut bytes = 1_u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(&0xd800_u16.to_le_bytes());
        for ch in "Format: 2024".encode_utf16() {
            bytes.extend_from_slice(&ch.to_le_bytes());
        }
        let parsed = parse(View::over_retained(&bytes)).expect("parses");
        assert!(parsed.bad_utf16);
    }
}
