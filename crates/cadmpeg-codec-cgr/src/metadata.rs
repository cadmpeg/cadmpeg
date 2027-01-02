// SPDX-License-Identifier: Apache-2.0
//! `CATPropertySets` summary metadata and `CATPreview` JPEG thumbnail parsing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::bytes::find;
use cadmpeg_core::bytes::take_at;
use cadmpeg_core::decode::{bounded_len, index_from_u32, View};

/// Little-endian byte-order marker opening a `CATPropertySets` stream.
const LITTLE_ENDIAN_MARKER: [u8; 3] = [0x01, 0x01, 0x00];
/// Big-endian byte-order marker opening a `CATPropertySets` stream.
const BIG_ENDIAN_MARKER: [u8; 3] = [0x00, 0x00, 0x01];
/// Header length (3-byte byte-order marker + `u32` set count).
const HEADER_LEN: usize = 7;
/// Byte offset of `set_count` in the `CATPropertySets` header.
const SET_COUNT_OFFSET: usize = 3;
/// Marker set name that stores no property count or properties.
const PREVIEW_MARKER_SET: &str = "CATPreview";
/// Document summary-information set name.
const SUMMARY_SET: &str = "CATSummaryInformation";
/// User-defined properties set name.
const USER_PROPERTIES_SET: &str = "CATUserProperties";
/// Minimum bytes occupied by one property entry header (`u16` key len + `u32` type).
const MIN_PROPERTY_HEADER_BYTES: usize = 6;
/// Minimum bytes occupied by one set header (`u16` name len).
const MIN_SET_HEADER_BYTES: usize = 2;
/// Minimum bytes occupied by one list item (`u32` element type + 1-byte payload).
const MIN_LIST_ITEM_BYTES: usize = 5;
/// Maximum list nesting depth.
// resource-cap: MAX_LIST_DEPTH = 2
const MAX_LIST_DEPTH: usize = 4;
/// Four-byte zero prefix preceding a JPEG stream inside `CATPreview`.
const PREVIEW_PREFIX: [u8; 4] = [0x00, 0x00, 0x00, 0x00];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Endian {
    Little,
    Big,
}

impl Endian {
    fn from_marker(bytes: &[u8]) -> Option<Self> {
        let marker: [u8; 3] = bytes.get(0..3)?.try_into().ok()?;
        match marker {
            LITTLE_ENDIAN_MARKER => Some(Self::Little),
            BIG_ENDIAN_MARKER => Some(Self::Big),
            _ => None,
        }
    }

    fn u16_at(self, data: &[u8], at: usize) -> Option<u16> {
        match self {
            Self::Little => View::u16_le_at(data, at),
            Self::Big => View::u16_be_at(data, at),
        }
    }

    fn u32_at(self, data: &[u8], at: usize) -> Option<u32> {
        match self {
            Self::Little => View::u32_le_at(data, at),
            Self::Big => View::u32_be_at(data, at),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PropertyValue<'a> {
    U32(u32),
    Text(&'a [u8]),
    Skipped,
}

/// CATIA application version stored by `LastSaveVersion` or `FirstStreamed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SaveVersion {
    /// Tagged ASCII fields (`<Version>`, `<Release>`, `<ServicePack>`, `<BuildDate>`, optional `<HotFix>`).
    Tagged {
        version: u16,
        release: u16,
        service_pack: u16,
        hot_fix: Option<u16>,
        build_date: String,
    },
    /// Untagged text stored verbatim.
    Raw(String),
}

impl SaveVersion {
    pub(crate) fn summary(&self) -> String {
        match self {
            Self::Tagged {
                version,
                release,
                service_pack,
                hot_fix: Some(hot_fix),
                ..
            } => format!("V{version}R{release} SP{service_pack} HF{hot_fix}"),
            Self::Tagged {
                version,
                release,
                service_pack,
                hot_fix: None,
                ..
            } => format!("V{version}R{release} SP{service_pack}"),
            Self::Raw(text) => text.clone(),
        }
    }

    pub(crate) fn build_date(&self) -> Option<&str> {
        match self {
            Self::Tagged { build_date, .. } if !build_date.is_empty() => Some(build_date),
            _ => None,
        }
    }
}

/// Document-level metadata extracted from `CATSummaryInformation` and `CATUserProperties`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SummaryInformation {
    pub(crate) last_save_version: Option<SaveVersion>,
    pub(crate) first_streamed: Option<SaveVersion>,
    pub(crate) minimal_version_to_read: Option<String>,
    pub(crate) build_level: Option<String>,
    pub(crate) saved_unix_seconds: Option<u32>,
    pub(crate) author: Option<String>,
    pub(crate) user_properties: Vec<(String, String)>,
    pub(crate) controls_omitted: bool,
}

impl SummaryInformation {
    fn is_empty(&self) -> bool {
        self.last_save_version.is_none()
            && self.first_streamed.is_none()
            && self.minimal_version_to_read.is_none()
            && self.build_level.is_none()
            && self.saved_unix_seconds.is_none()
            && self.author.is_none()
            && self.user_properties.is_empty()
    }
}

/// Validated JPEG thumbnail metadata extracted from `CATPreview`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PreviewInfo {
    pub(crate) width: u16,
    pub(crate) height: u16,
    pub(crate) components: u8,
    pub(crate) byte_len: usize,
}

/// Strips ASCII control characters from `text`, returning whether any were removed.
pub(crate) fn strip_controls(text: &str) -> (String, bool) {
    let mut removed = false;
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            removed = true;
        } else {
            out.push(ch);
        }
    }
    (out, removed)
}

struct Reader<'a> {
    data: &'a [u8],
    endian: Endian,
    at: usize,
}

impl<'a> Reader<'a> {
    fn read_u8(&mut self) -> Option<u8> {
        let value = *self.data.get(self.at)?;
        self.at = self.at.checked_add(1)?;
        Some(value)
    }

    fn read_u16(&mut self) -> Option<u16> {
        let value = self.endian.u16_at(self.data, self.at)?;
        self.at = self.at.checked_add(2)?;
        Some(value)
    }

    fn read_u32(&mut self) -> Option<u32> {
        let value = self.endian.u32_at(self.data, self.at)?;
        self.at = self.at.checked_add(4)?;
        Some(value)
    }

    fn read_bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        cadmpeg_core::bytes::take_at(self.data, &mut self.at, len)
    }

    fn read_utf8_u16(&mut self) -> Option<&'a str> {
        let len = usize::from(self.read_u16()?);
        std::str::from_utf8(self.read_bytes(len)?).ok()
    }

    fn read_value(&mut self, type_code: u32, depth: usize) -> Option<PropertyValue<'a>> {
        match type_code {
            2 | 4 => {
                self.read_u16()?;
                Some(PropertyValue::Skipped)
            }
            3 => Some(PropertyValue::U32(self.read_u32()?)),
            7 => {
                self.read_u8()?;
                Some(PropertyValue::Skipped)
            }
            12 => {
                if depth >= MAX_LIST_DEPTH {
                    return None;
                }
                let raw_count = self.read_u32()?;
                let remaining = self.data.len().checked_sub(self.at)?;
                let count = bounded_len(u64::from(raw_count), MIN_LIST_ITEM_BYTES, remaining)?;
                let next_depth = depth.checked_add(1)?;
                for _ in 0..count {
                    let elem_type = self.read_u32()?;
                    self.read_value(elem_type, next_depth)?;
                }
                Some(PropertyValue::Skipped)
            }
            13 => {
                let len = index_from_u32(self.read_u32()?);
                self.read_bytes(len)?;
                Some(PropertyValue::Skipped)
            }
            14 => {
                let len = index_from_u32(self.read_u32()?);
                Some(PropertyValue::Text(self.read_bytes(len)?))
            }
            _ => None,
        }
    }
}

/// Parses `CATSummaryInformation` and `CATUserProperties` from one `CATPropertySets` stream.
pub(crate) fn parse_summary(data: &[u8]) -> Option<SummaryInformation> {
    if data.len() < HEADER_LEN {
        return None;
    }
    let endian = Endian::from_marker(data)?;
    let raw_count = endian.u32_at(data, SET_COUNT_OFFSET)?;
    let remaining = data.len().checked_sub(HEADER_LEN)?;
    let set_count = bounded_len(u64::from(raw_count), MIN_SET_HEADER_BYTES, remaining)?;
    let mut reader = Reader {
        data,
        endian,
        at: HEADER_LEN,
    };
    let mut summary = SummaryInformation::default();
    for _ in 0..set_count {
        let Some(name) = reader.read_utf8_u16() else {
            break;
        };
        if name == PREVIEW_MARKER_SET {
            continue;
        }
        let Some(raw_props) = reader.read_u32() else {
            break;
        };
        let Some(rem) = reader.data.len().checked_sub(reader.at) else {
            break;
        };
        let Some(prop_count) = bounded_len(u64::from(raw_props), MIN_PROPERTY_HEADER_BYTES, rem)
        else {
            break;
        };
        let mut complete = true;
        for _ in 0..prop_count {
            let (Some(key), Some(type_code)) = (reader.read_utf8_u16(), reader.read_u32()) else {
                complete = false;
                break;
            };
            let Some(value) = reader.read_value(type_code, 0) else {
                complete = false;
                break;
            };
            match (name, key, value) {
                (SUMMARY_SET, "LastSaveVersion", PropertyValue::Text(bytes)) => {
                    if let Some((ver, omitted)) = parse_save_version(bytes) {
                        summary.controls_omitted |= omitted;
                        summary.last_save_version = Some(ver);
                    }
                }
                (SUMMARY_SET, "FirstStreamed", PropertyValue::Text(bytes)) => {
                    if let Some((ver, omitted)) = parse_save_version(bytes) {
                        summary.controls_omitted |= omitted;
                        summary.first_streamed = Some(ver);
                    }
                }
                (SUMMARY_SET, "MinimalVersionToRead", PropertyValue::Text(bytes)) => {
                    if let Some((text, omitted)) = decode_clean_text(bytes) {
                        summary.controls_omitted |= omitted;
                        summary.minimal_version_to_read = Some(text);
                    }
                }
                (SUMMARY_SET, "CATBuildLevel", PropertyValue::Text(bytes)) => {
                    if let Some((text, omitted)) = decode_clean_text(bytes) {
                        summary.controls_omitted |= omitted;
                        summary.build_level = Some(text);
                    }
                }
                (SUMMARY_SET, "Author", PropertyValue::Text(bytes)) => {
                    if let Some((text, omitted)) = decode_clean_text(bytes) {
                        summary.controls_omitted |= omitted;
                        summary.author = Some(text);
                    }
                }
                (SUMMARY_SET, "OMBDocument_0001", PropertyValue::U32(ts)) => {
                    summary.saved_unix_seconds = Some(ts);
                }
                (USER_PROPERTIES_SET, key, PropertyValue::Text(bytes)) => {
                    if let Some((val, val_omitted)) = decode_clean_text(bytes) {
                        let (clean_key, key_omitted) = strip_controls(key);
                        summary.controls_omitted |= key_omitted || val_omitted;
                        summary.user_properties.push((clean_key, val));
                    }
                }
                _ => {}
            }
        }
        if !complete {
            break;
        }
    }
    (!summary.is_empty()).then_some(summary)
}

fn decode_clean_text(bytes: &[u8]) -> Option<(String, bool)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let trimmed = text.trim_end_matches('\0');
    Some(strip_controls(trimmed))
}

fn parse_save_version(bytes: &[u8]) -> Option<(SaveVersion, bool)> {
    let raw = std::str::from_utf8(bytes).ok()?.trim_end_matches('\0');
    if raw.is_empty() {
        return None;
    }
    let version = tagged_value(raw, "Version").and_then(|v| v.parse::<u16>().ok());
    let release = tagged_value(raw, "Release").and_then(|v| v.parse::<u16>().ok());
    let service_pack = tagged_value(raw, "ServicePack").and_then(|v| v.parse::<u16>().ok());
    if let (Some(version), Some(release), Some(service_pack)) = (version, release, service_pack) {
        let hot_fix = tagged_value(raw, "HotFix").and_then(|v| v.parse::<u16>().ok());
        let raw_date = tagged_value(raw, "BuildDate").unwrap_or("");
        let (build_date, omitted) = strip_controls(raw_date);
        return Some((
            SaveVersion::Tagged {
                version,
                release,
                service_pack,
                hot_fix,
                build_date,
            },
            omitted,
        ));
    }
    let (clean, omitted) = strip_controls(raw);
    (!clean.is_empty()).then_some((SaveVersion::Raw(clean), omitted))
}

fn tagged_value<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = find(text.as_bytes(), open.as_bytes())?.checked_add(open.len())?;
    let rest = text.get(start..)?;
    let end = find(rest.as_bytes(), close.as_bytes())?;
    rest.get(..end)
}

/// The bytes of a `CATPreview` logical stream behind its optional zero prefix.
pub(crate) fn preview_body(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&PREVIEW_PREFIX).unwrap_or(bytes)
}

/// Validates a `CATPreview` logical stream and returns its JPEG dimensions.
pub(crate) fn parse_preview(bytes: &[u8]) -> Option<PreviewInfo> {
    let body = preview_body(bytes);
    if body.get(..2) != Some(&[0xff, 0xd8]) {
        return None;
    }
    let mut at = 2usize;
    let mut frame: Option<(u16, u16, u8)> = None;
    let mut in_entropy = false;
    while let Some(next_at) = at.checked_add(1) {
        if next_at >= body.len() {
            break;
        }
        if body.get(at) != Some(&0xff) {
            if in_entropy {
                at = next_at;
                continue;
            }
            return None;
        }
        at = next_at;
        while body.get(at) == Some(&0xff) {
            at = at.checked_add(1)?;
        }
        let marker = *body.get(at)?;
        at = at.checked_add(1)?;
        if in_entropy && marker == 0x00 {
            continue;
        }
        if marker == 0xd9 {
            let (width, height, components) = frame?;
            return Some(PreviewInfo {
                width,
                height,
                components,
                byte_len: at,
            });
        }
        if matches!(marker, 0x01 | 0xd0..=0xd8) {
            continue;
        }
        let length = usize::from(View::u16_be_at(body, at)?);
        if length < 2 {
            return None;
        }
        // The length counts its own two bytes.
        let segment = take_at(body, &mut at, length)?.get(2..)?;
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            let height = View::u16_be_at(segment, 1)?;
            let width = View::u16_be_at(segment, 3)?;
            let components = *segment.get(5)?;
            if width == 0 || height == 0 || components == 0 {
                return None;
            }
            frame = Some((width, height, components));
        } else if marker == 0xda {
            in_entropy = true;
        }
    }
    None
}
