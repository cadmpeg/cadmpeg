// SPDX-License-Identifier: Apache-2.0
//! Bounded `KeyCreator` / CADKEY metadata extraction from OLE2 property-set
//! streams (`\x05SummaryInformation`, `\x05DocumentSummaryInformation`) and
//! structured `KeyCreator` / CADKEY header/body key-value records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_container::property_set::frame::{
    Dictionary, NamePadding, PropertyEntry, PropertySetStream, Section,
};
use cadmpeg_container::property_set::value::{
    Value, ValueHeader, CODE_PAGE_UTF16, VT_I2, VT_LPWSTR,
};
use cadmpeg_container::property_set::{
    Fault, DOCUMENT_SUMMARY_INFORMATION, PID_CODE_PAGE, PID_DICTIONARY, SUMMARY_INFORMATION,
    USER_DEFINED_PROPERTIES,
};
use cadmpeg_core::decode::View;
use cadmpeg_core::text::attribute_text_checked;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::CkdLossCode;

pub(crate) const SUMMARY_INFO_STREAM: &str = "\u{5}SummaryInformation";
pub(crate) const DOC_SUMMARY_INFO_STREAM: &str = "\u{5}DocumentSummaryInformation";

const PID_TITLE: u32 = 2;
const PID_SUBJECT: u32 = 3;
const PID_AUTHOR: u32 = 4;
const PID_KEYWORDS: u32 = 5;
const PID_COMMENTS: u32 = 6;
const PID_LAST_AUTHOR: u32 = 8;
const PID_REVISION_NUMBER: u32 = 9;
const PID_APP_NAME: u32 = 18;

const PID_COMPANY: u32 = 15;

const VT_LPSTR: u16 = 0x001e;
const CODE_PAGE_WIN1252: u16 = 1252;

// resource-cap: MAX_METADATA_VALUE_CHARS = 1
const MAX_METADATA_VALUE_CHARS: usize = 256;

// resource-cap: MAX_UTF16_LINE_CHARS = 1
const MAX_UTF16_LINE_CHARS: usize = MAX_METADATA_VALUE_CHARS + 64;

// resource-cap: MAX_OLE_PROPERTIES = 2
const MAX_OLE_PROPERTIES: usize = 128;

// resource-cap: MAX_OLE_TEXT_SCAN_BYTES = 2
const MAX_OLE_TEXT_SCAN_BYTES: usize = 256 * 1024;

// resource-cap: MAX_KEY_VALUE_SCAN_BYTES = 2
const MAX_KEY_VALUE_SCAN_BYTES: usize = 256 * 1024;

/// Extracted `KeyCreator` / CADKEY document metadata.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct CkdMetadata {
    pub(crate) title: Option<String>,
    pub(crate) subject: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) last_author: Option<String>,
    pub(crate) keywords: Option<String>,
    pub(crate) comments: Option<String>,
    pub(crate) revision: Option<String>,
    pub(crate) application: Option<String>,
    pub(crate) application_version: Option<String>,
    pub(crate) company: Option<String>,
    pub(crate) units: Option<String>,
}

impl CkdMetadata {
    /// Returns whether `application` or `company` explicitly names Kubotek,
    /// `KeyCreator`, or CADKEY (used for Tier-2 OLE2 disambiguation).
    pub(crate) fn has_vendor_identity(&self) -> bool {
        let matches_vendor = |value: &str| {
            let lower = value.to_ascii_lowercase();
            lower.contains("keycreator") || lower.contains("cadkey") || lower.contains("kubotek")
        };
        self.application.as_deref().is_some_and(matches_vendor)
            || self.company.as_deref().is_some_and(matches_vendor)
    }

    /// Merges any unset fields from `other` into `self`.
    pub(crate) fn merge_missing(&mut self, other: &Self) {
        set_if_absent(&mut self.title, other.title.clone());
        set_if_absent(&mut self.subject, other.subject.clone());
        set_if_absent(&mut self.author, other.author.clone());
        set_if_absent(&mut self.last_author, other.last_author.clone());
        set_if_absent(&mut self.keywords, other.keywords.clone());
        set_if_absent(&mut self.comments, other.comments.clone());
        set_if_absent(&mut self.revision, other.revision.clone());
        set_if_absent(&mut self.application, other.application.clone());
        set_if_absent(
            &mut self.application_version,
            other.application_version.clone(),
        );
        set_if_absent(&mut self.company, other.company.clone());
        set_if_absent(&mut self.units, other.units.clone());
    }
}

/// Parses an OLE2 `\x05SummaryInformation` or `\x05DocumentSummaryInformation`
/// property-set stream into `meta`.
///
/// Records a `ckd/metadata.unreadable` loss if the property-set framing is
/// malformed.
pub(crate) fn parse_ole_property_set(
    stream_name: &str,
    stream: View<'_>,
    meta: &mut CkdMetadata,
    losses: Option<&mut Vec<LossNote>>,
) {
    let header = match PropertySetStream::read(stream) {
        Ok(header) => header,
        Err(fault) => {
            if let Some(losses) = losses {
                losses.push(CkdLossCode::MetadataUnreadable.note(format!(
                    "OLE property set `{stream_name}` could not be parsed: {}",
                    fault.reason()
                )));
            }
            return;
        }
    };

    let mut remaining_text_bytes = MAX_OLE_TEXT_SCAN_BYTES;
    for entry in header.sections() {
        let is_supported = entry.fmtid == SUMMARY_INFORMATION
            || entry.fmtid == DOCUMENT_SUMMARY_INFORMATION
            || entry.fmtid == USER_DEFINED_PROPERTIES;
        if !is_supported {
            continue;
        }
        let section = match Section::read(stream, entry.offset) {
            Ok(section) => section,
            Err(fault) => {
                if let Some(losses) = losses {
                    losses.push(CkdLossCode::MetadataUnreadable.note(format!(
                        "OLE property-set section in `{stream_name}` could not be read: {}",
                        fault.reason()
                    )));
                }
                return;
            }
        };
        extract_section_properties(&section, entry.fmtid, &mut remaining_text_bytes, meta);
    }

    if meta.application_version.is_none() {
        if let Some(app) = meta.application.as_deref() {
            meta.application_version = extract_version_from_app_name(app);
        }
    }
}

fn extract_section_properties(
    section: &Section<'_>,
    fmtid: [u8; 16],
    remaining_text_bytes: &mut usize,
    meta: &mut CkdMetadata,
) {
    let entries: Vec<PropertyEntry> = section.properties().take(MAX_OLE_PROPERTIES).collect();
    let code_page = entries
        .iter()
        .find(|entry| entry.id == PID_CODE_PAGE)
        .and_then(|entry| read_value(section, entry.offset, CODE_PAGE_UTF16).ok())
        .and_then(|(_, val)| match val {
            Value::Signed(cp) => i16::try_from(cp).ok().map(i16::cast_unsigned),
            _ => None,
        })
        .unwrap_or(CODE_PAGE_WIN1252);

    let mut dict_names: BTreeMap<u32, String> = BTreeMap::new();
    if fmtid == USER_DEFINED_PROPERTIES {
        if let Some(dict_entry) = entries.iter().find(|entry| entry.id == PID_DICTIONARY) {
            let padding = if code_page == CODE_PAGE_UTF16 {
                NamePadding::Any
            } else {
                NamePadding::Packed
            };
            if let Ok(dict_view) = section.value_at(dict_entry.offset) {
                if let Ok(dict) = Dictionary::read(dict_view, code_page, padding) {
                    for item in dict.take(MAX_OLE_PROPERTIES) {
                        let Ok((id, stored_name)) = item else {
                            break;
                        };
                        if let Some(text) = decode_bounded_text(stored_name, remaining_text_bytes) {
                            dict_names.insert(id, text);
                        }
                    }
                }
            }
        }
    }

    for PropertyEntry { id, offset } in entries {
        if id == PID_DICTIONARY || id == PID_CODE_PAGE {
            continue;
        }
        let Ok((type_code, val)) = read_value(section, offset, code_page) else {
            continue;
        };
        if type_code != VT_LPSTR && type_code != VT_LPWSTR {
            continue;
        }
        let Value::Text(stored) = val else {
            continue;
        };
        let Some(clean) = decode_bounded_text(stored, remaining_text_bytes) else {
            continue;
        };

        if fmtid == SUMMARY_INFORMATION {
            match id {
                PID_TITLE => set_if_absent(&mut meta.title, Some(clean)),
                PID_SUBJECT => set_if_absent(&mut meta.subject, Some(clean)),
                PID_AUTHOR => set_if_absent(&mut meta.author, Some(clean)),
                PID_KEYWORDS => set_if_absent(&mut meta.keywords, Some(clean)),
                PID_COMMENTS => set_if_absent(&mut meta.comments, Some(clean)),
                PID_LAST_AUTHOR => set_if_absent(&mut meta.last_author, Some(clean)),
                PID_REVISION_NUMBER => set_if_absent(&mut meta.revision, Some(clean)),
                PID_APP_NAME => {
                    let inferred = extract_version_from_app_name(&clean);
                    set_if_absent(&mut meta.application, Some(clean));
                    set_if_absent(&mut meta.application_version, inferred);
                }
                _ => {}
            }
        } else if fmtid == DOCUMENT_SUMMARY_INFORMATION {
            if id == PID_COMPANY {
                set_if_absent(&mut meta.company, Some(clean));
            }
        } else if fmtid == USER_DEFINED_PROPERTIES {
            if let Some(name) = dict_names.get(&id) {
                apply_named_field(name, &clean, meta);
            }
        }
    }
}

fn read_value<'a>(
    section: &Section<'a>,
    offset: u32,
    code_page: u16,
) -> Result<(u16, Value<'a>), Fault> {
    let mut cursor = section.value_at(offset)?;
    let header = ValueHeader::read(&mut cursor)?;
    let kind = header.type_code;
    if kind != VT_LPSTR && kind != VT_LPWSTR && kind != VT_I2 {
        return Ok((kind, Value::Empty));
    }
    let value = Value::read(&mut cursor, kind, code_page)?;
    Ok((kind, value))
}

fn decode_bounded_text(
    stored: cadmpeg_container::property_set::value::StoredText<'_>,
    remaining_text_bytes: &mut usize,
) -> Option<String> {
    let raw_len = stored.view.window().len();
    *remaining_text_bytes = remaining_text_bytes.checked_sub(raw_len)?;
    let decoded = stored.decode().ok()?;
    sanitize_metadata_text(&decoded)
}

/// Scans ASCII/UTF-8 and UTF-16LE `Key=Value` or `Key: Value` pairs from a
/// bounded `KeyCreator` / CADKEY header or metadata slice.
pub(crate) fn extract_key_value_metadata(slice: &[u8], meta: &mut CkdMetadata) {
    let capped = &slice[..slice.len().min(MAX_KEY_VALUE_SCAN_BYTES)];
    for record in capped.split(|&b| b == b'\n' || b == b'\r' || b == 0) {
        if record.len() < 3 || record.len() > 1024 {
            continue;
        }
        let Ok(text) = std::str::from_utf8(record) else {
            continue;
        };
        apply_key_value_line(text, meta);
    }

    extract_utf16le_key_values(capped, meta);
}

fn extract_utf16le_key_values(slice: &[u8], meta: &mut CkdMetadata) {
    let mut index = 0usize;
    while let Some(end) = index.checked_add(8) {
        if end > slice.len() {
            break;
        }
        let preceded_by_ascii = index
            .checked_sub(1)
            .and_then(|prev| slice.get(prev))
            .is_some_and(u8::is_ascii_graphic);
        let Some(first_hi_idx) = index.checked_add(1) else {
            break;
        };
        if !preceded_by_ascii
            && slice[index].is_ascii_alphabetic()
            && slice.get(first_hi_idx) == Some(&0)
        {
            let start = index;
            let mut decoded = String::new();
            while let Some(hi_idx) = index.checked_add(1) {
                if hi_idx >= slice.len() || decoded.len() >= MAX_UTF16_LINE_CHARS {
                    break;
                }
                let lo = slice[index];
                let hi = slice[hi_idx];
                if hi == 0 && (0x20..=0x7e).contains(&lo) {
                    decoded.push(char::from(lo));
                    let Some(next) = index.checked_add(2) else {
                        break;
                    };
                    index = next;
                } else {
                    break;
                }
            }
            if decoded.len() >= 4 && (decoded.contains('=') || decoded.contains(':')) {
                apply_key_value_line(&decoded, meta);
            }
            if index == start {
                let Some(next) = index.checked_add(2) else {
                    break;
                };
                index = next;
            }
        } else {
            let Some(next) = index.checked_add(1) else {
                break;
            };
            index = next;
        }
    }
}

fn apply_key_value_line(raw: &str, meta: &mut CkdMetadata) {
    let trimmed = raw.trim();
    let Some((key, val)) = split_key_value(trimmed) else {
        return;
    };
    let Some(clean_val) = sanitize_metadata_text(val) else {
        return;
    };
    apply_named_field(key, &clean_val, meta);
}

fn apply_named_field(raw_key: &str, value: &str, meta: &mut CkdMetadata) {
    let key = normalize_key(raw_key);
    match key.as_str() {
        "title" | "partname" | "documenttitle" | "ckdtitle" => {
            set_if_absent(&mut meta.title, Some(value.to_owned()));
        }
        "subject" | "description" | "documentsubject" => {
            set_if_absent(&mut meta.subject, Some(value.to_owned()));
        }
        "author" | "creator" | "documentauthor" => {
            set_if_absent(&mut meta.author, Some(value.to_owned()));
        }
        "lastauthor" | "lastsavedby" | "modifiedby" => {
            set_if_absent(&mut meta.last_author, Some(value.to_owned()));
        }
        "keywords" => set_if_absent(&mut meta.keywords, Some(value.to_owned())),
        "comments" | "comment" => set_if_absent(&mut meta.comments, Some(value.to_owned())),
        "revision" | "revisionnumber" | "partrevision" => {
            set_if_absent(&mut meta.revision, Some(value.to_owned()));
        }
        "application" | "appname" | "creatingapplication" | "product" => {
            let inferred = extract_version_from_app_name(value);
            set_if_absent(&mut meta.application, Some(value.to_owned()));
            set_if_absent(&mut meta.application_version, inferred);
        }
        "appversion" | "applicationversion" | "ckdversion" | "keycreatorversion"
        | "cadkeyversion" | "version" => {
            set_if_absent(&mut meta.application_version, Some(value.to_owned()));
        }
        "company" | "organization" => set_if_absent(&mut meta.company, Some(value.to_owned())),
        "units" | "unit" | "modelunits" | "linearunits" | "partunits" => {
            if let Some(normalized) = normalize_units(value) {
                set_if_absent(&mut meta.units, Some(normalized.to_owned()));
            }
        }
        _ => {}
    }
}

/// Normalizes linear unit tokens observed in `KeyCreator` / CADKEY metadata
/// into canonical unit names.
pub(crate) fn normalize_units(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => Some("mm"),
        "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => Some("cm"),
        "m" | "meter" | "meters" | "metre" | "metres" => Some("m"),
        "in" | "inch" | "inches" | "english" | "imperial" => Some("in"),
        "ft" | "foot" | "feet" => Some("ft"),
        "um" | "micrometer" | "micrometers" | "micron" | "microns" => Some("um"),
        _ => None,
    }
}

/// Extracts a dotted or 4-digit release version token from an application name
/// such as `"Kubotek KeyCreator 2024.1"` or `"CADKEY 19.0"`.
pub(crate) fn extract_version_from_app_name(app: &str) -> Option<String> {
    for raw_token in app.split(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '-' | ':')) {
        let trimmed = raw_token
            .trim_start_matches(['v', 'V'])
            .trim_end_matches([',', ';', ')']);
        if is_version_token(trimmed) {
            return Some(trimmed.to_owned());
        }
    }
    None
}

pub(crate) fn is_version_token(token: &str) -> bool {
    if token.is_empty() || token.len() > 16 {
        return false;
    }
    if let Some((major, rest)) = token.split_once('.') {
        let minor = rest.split('.').next().unwrap_or("");
        return !major.is_empty()
            && !minor.is_empty()
            && major.bytes().all(|b| b.is_ascii_digit())
            && rest
                .split('.')
                .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()));
    }
    (token.len() == 4 || token.len() == 2) && token.bytes().all(|b| b.is_ascii_digit())
}

fn split_key_value(line: &str) -> Option<(&str, &str)> {
    let eq = line.find('=');
    let colon = line.find(':');
    let idx = match (eq, colon) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    let key = line.get(..idx)?.trim();
    let val = line.get(idx.checked_add(1)?..)?.trim();
    if key.is_empty() || key.len() > 40 || val.is_empty() {
        return None;
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b' ' | b'.'))
    {
        return None;
    }
    Some((key, val))
}

fn normalize_key(key: &str) -> String {
    key.bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| char::from(b.to_ascii_lowercase()))
        .collect()
}

pub(crate) fn sanitize_metadata_text(raw: &str) -> Option<String> {
    let (cleaned, _) = attribute_text_checked(raw);
    let text = cleaned?;
    let mut out = String::new();
    for ch in text.chars() {
        if out.len() >= MAX_METADATA_VALUE_CHARS {
            break;
        }
        out.push(ch);
    }
    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn set_if_absent(slot: &mut Option<String>, value: Option<String>) {
    if slot.is_none() {
        if let Some(v) = value {
            if !v.is_empty() {
                *slot = Some(v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_units_and_app_versions() {
        assert_eq!(normalize_units("Millimeters"), Some("mm"));
        assert_eq!(normalize_units("INCHES"), Some("in"));
        assert_eq!(normalize_units("meters"), Some("m"));
        assert_eq!(normalize_units("unknown"), None);

        assert_eq!(
            extract_version_from_app_name("Kubotek KeyCreator 2024.1"),
            Some("2024.1".to_owned())
        );
        assert_eq!(
            extract_version_from_app_name("CADKEY V19.0"),
            Some("19.0".to_owned())
        );
        assert_eq!(
            extract_version_from_app_name("KeyCreator 2023"),
            Some("2023".to_owned())
        );
    }

    #[test]
    fn extracts_ascii_and_utf16le_key_value_metadata() {
        let mut bytes = b"Title=Bracket Housing\0Author=Jane Engineer\0Units=inches\0".to_vec();
        for unit in "Application=Kubotek KeyCreator 2024.2\0".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let mut meta = CkdMetadata::default();
        extract_key_value_metadata(&bytes, &mut meta);
        assert_eq!(meta.title.as_deref(), Some("Bracket Housing"));
        assert_eq!(meta.author.as_deref(), Some("Jane Engineer"));
        assert_eq!(meta.units.as_deref(), Some("in"));
        assert_eq!(
            meta.application.as_deref(),
            Some("Kubotek KeyCreator 2024.2")
        );
        assert_eq!(meta.application_version.as_deref(), Some("2024.2"));
        assert!(meta.has_vendor_identity());
    }
}
