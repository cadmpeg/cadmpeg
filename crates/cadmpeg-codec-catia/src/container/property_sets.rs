// SPDX-License-Identifier: Apache-2.0
//! Typed property-set parser for outer `CATPropertySets` streams (§3.3).

use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::{bounded_len, index_from_u32, View};

use crate::layout::property_sets_header as header;

/// Little-endian byte-order marker opening a `CATPropertySets` stream.
const LITTLE_ENDIAN_MARKER: [u8; 3] = [0x01, 0x01, 0x00];
/// Big-endian byte-order marker opening a `CATPropertySets` stream.
const BIG_ENDIAN_MARKER: [u8; 3] = [0x00, 0x00, 0x01];
/// Marker set name that stores no property count or property entries.
const PREVIEW_MARKER_SET: &str = "CATPreview";
/// Document summary-information set name.
const SUMMARY_SET: &str = "CATSummaryInformation";
/// User-defined properties set name.
const USER_PROPERTIES_SET: &str = "CATUserProperties";
/// Minimum bytes occupied by one property entry header (u16 key length + u32 type).
const MIN_PROPERTY_HEADER_BYTES: usize = 6;
/// Minimum bytes occupied by one set header (u16 name length).
const MIN_SET_HEADER_BYTES: usize = 2;
/// Minimum bytes occupied by one list item (u32 element type + 1-byte payload).
const MIN_LIST_ITEM_BYTES: usize = 5;
/// Maximum list nesting depth.
// resource-cap: MAX_LIST_DEPTH = 2
const MAX_LIST_DEPTH: usize = 4;

/// Integer byte order declared by the `CATPropertySets` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Endian {
    Little,
    Big,
}

impl Endian {
    fn from_marker(bytes: &[u8]) -> Option<Self> {
        let marker: [u8; 3] = bytes.get(..header::SET_COUNT)?.try_into().ok()?;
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

/// One typed property value inside a `CATPropertySets` stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PropertyValue<'a> {
    /// Type `2`: 16-bit unsigned integer.
    U16(u16),
    /// Type `3`: 32-bit unsigned integer.
    U32(u32),
    /// Type `4`: 16-bit flag/state word.
    Flag16(u16),
    /// Type `7`: 8-bit boolean/flag byte.
    Flag8(u8),
    /// Type `12`: counted list of typed values.
    List(Vec<Self>),
    /// Type `13`: length-prefixed raw byte string.
    Bytes(&'a [u8]),
    /// Type `14`: length-prefixed UTF-8 text bytes.
    Text(&'a [u8]),
}

/// One named key/value entry inside a property set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PropertyEntry<'a> {
    pub(crate) key: &'a str,
    pub(crate) value: PropertyValue<'a>,
}

/// One parsed property set inside a `CATPropertySets` stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PropertySet<'a> {
    pub(crate) name: &'a str,
    pub(crate) properties: Vec<PropertyEntry<'a>>,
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
    /// Untagged text stored verbatim (such as early release strings).
    Raw(String),
}

impl SaveVersion {
    /// Human-readable summary string (`V5R27 SP2 HF0`, `V5R12 SP0`, or raw text).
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

struct Reader<'a> {
    data: &'a [u8],
    endian: Endian,
    at: usize,
}

impl<'a> Reader<'a> {
    fn read_u8(&mut self) -> Option<u8> {
        let value = *self.data.get(self.at)?;
        self.at += 1;
        Some(value)
    }

    fn read_u16(&mut self) -> Option<u16> {
        let value = self.endian.u16_at(self.data, self.at)?;
        self.at += 2;
        Some(value)
    }

    fn read_u32(&mut self) -> Option<u32> {
        let value = self.endian.u32_at(self.data, self.at)?;
        self.at += 4;
        Some(value)
    }

    fn read_bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(len)?;
        let bytes = self.data.get(self.at..end)?;
        self.at = end;
        Some(bytes)
    }

    fn read_utf8_u16(&mut self) -> Option<&'a str> {
        let len = usize::from(self.read_u16()?);
        let bytes = self.read_bytes(len)?;
        std::str::from_utf8(bytes).ok()
    }

    fn read_value(&mut self, type_code: u32, depth: usize) -> Option<PropertyValue<'a>> {
        match type_code {
            2 => Some(PropertyValue::U16(self.read_u16()?)),
            3 => Some(PropertyValue::U32(self.read_u32()?)),
            4 => Some(PropertyValue::Flag16(self.read_u16()?)),
            7 => Some(PropertyValue::Flag8(self.read_u8()?)),
            12 => {
                if depth >= MAX_LIST_DEPTH {
                    return None;
                }
                let raw_count = self.read_u32()?;
                let count = bounded_len(
                    u64::from(raw_count),
                    MIN_LIST_ITEM_BYTES,
                    self.data.len().checked_sub(self.at)?,
                )?;
                let mut items = Vec::with_capacity(count);
                for _ in 0..count {
                    let elem_type = self.read_u32()?;
                    items.push(self.read_value(elem_type, depth + 1)?);
                }
                Some(PropertyValue::List(items))
            }
            13 => {
                let len = index_from_u32(self.read_u32()?);
                Some(PropertyValue::Bytes(self.read_bytes(len)?))
            }
            14 => {
                let len = index_from_u32(self.read_u32()?);
                Some(PropertyValue::Text(self.read_bytes(len)?))
            }
            _ => None,
        }
    }
}

/// Parse complete property sets from one `CATPropertySets` logical stream.
///
/// Returns `None` when the seven-byte header is absent or unrecognized.
/// Completed sets remain when trailing padding follows the declared set count
/// or when EOF occurs cleanly between sets. Parsing stops before any truncated
/// or unrecognized property entry.
pub(crate) fn parse_property_sets(data: &[u8]) -> Option<Vec<PropertySet<'_>>> {
    if data.len() < header::LEN {
        return None;
    }
    let endian = Endian::from_marker(data)?;
    let raw_count = endian.u32_at(data, header::SET_COUNT)?;
    let remaining = data.len().checked_sub(header::LEN)?;
    let set_count = bounded_len(u64::from(raw_count), MIN_SET_HEADER_BYTES, remaining)?;
    let mut reader = Reader {
        data,
        endian,
        at: header::LEN,
    };
    let mut sets = Vec::with_capacity(set_count);
    for _ in 0..set_count {
        if reader.at == data.len() {
            break;
        }
        let Some(name) = reader.read_utf8_u16() else {
            break;
        };
        if name == PREVIEW_MARKER_SET {
            sets.push(PropertySet {
                name,
                properties: Vec::new(),
            });
            continue;
        }
        let Some(raw_props) = reader.read_u32() else {
            break;
        };
        let Some(prop_count) = data
            .len()
            .checked_sub(reader.at)
            .and_then(|left| bounded_len(u64::from(raw_props), MIN_PROPERTY_HEADER_BYTES, left))
        else {
            break;
        };
        let mut properties = Vec::with_capacity(prop_count);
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
            properties.push(PropertyEntry { key, value });
        }
        sets.push(PropertySet { name, properties });
        if !complete {
            break;
        }
    }
    Some(sets)
}

/// Extract document-level summary information and user properties from a
/// `CATPropertySets` logical stream. Returns `None` when the stream does not
/// carry `CATSummaryInformation` (such as container-level `CATProjectFlags`
/// streams).
pub(crate) fn parse_summary(data: &[u8]) -> Option<SummaryInformation> {
    let sets = parse_property_sets(data)?;
    let mut summary = SummaryInformation::default();
    let mut has_summary_set = false;
    for set in sets {
        match set.name {
            SUMMARY_SET => {
                has_summary_set = true;
                for entry in set.properties {
                    match (entry.key, entry.value) {
                        ("LastSaveVersion", PropertyValue::Text(bytes)) => {
                            summary.last_save_version = parse_save_version(bytes);
                        }
                        ("FirstStreamed", PropertyValue::Text(bytes)) => {
                            summary.first_streamed = parse_save_version(bytes);
                        }
                        ("MinimalVersionToRead", PropertyValue::Text(bytes)) => {
                            summary.minimal_version_to_read = non_blank_utf8(bytes);
                        }
                        ("CATBuildLevel", PropertyValue::Text(bytes)) => {
                            summary.build_level = non_blank_utf8(bytes);
                        }
                        ("OMBDocument_0001", PropertyValue::U32(seconds)) if seconds > 0 => {
                            summary.saved_unix_seconds = Some(seconds);
                        }
                        ("Author", PropertyValue::Text(bytes)) => {
                            summary.author = non_blank_utf8(bytes);
                        }
                        _ => {}
                    }
                }
            }
            USER_PROPERTIES_SET => {
                for entry in set.properties {
                    if let PropertyValue::Text(bytes) = entry.value {
                        if let (Some(key), Some(value)) =
                            (non_blank_str(entry.key), non_blank_utf8(bytes))
                        {
                            summary.user_properties.push((key, value));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    (has_summary_set && !summary.is_empty()).then_some(summary)
}

fn non_blank_str(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn non_blank_utf8(bytes: &[u8]) -> Option<String> {
    std::str::from_utf8(bytes).ok().and_then(non_blank_str)
}

/// Parse a `LastSaveVersion` or `FirstStreamed` type-`14` text value.
///
/// Recognizes `<Version>`, `<Release>`, `<ServicePack>`, `<BuildDate>`, and
/// optional `<HotFix>` tags. Untagged non-blank UTF-8 text is retained as
/// [`SaveVersion::Raw`].
pub(crate) fn parse_save_version(data: &[u8]) -> Option<SaveVersion> {
    if let (Some(version), Some(release), Some(service_pack), Some(build_date)) = (
        tagged_ascii(data, b"<Version>", b"/<Version>").and_then(|s| s.parse().ok()),
        tagged_ascii(data, b"<Release>", b"/<Release>").and_then(|s| s.parse().ok()),
        tagged_ascii(data, b"<ServicePack>", b"/<ServicePack>").and_then(|s| s.parse().ok()),
        tagged_ascii(data, b"<BuildDate>", b"/<BuildDate>"),
    ) {
        let hot_fix = match tagged_ascii(data, b"<HotFix>", b"/<HotFix>") {
            Some(text) => Some(text.parse().ok()?),
            None => None,
        };
        return Some(SaveVersion::Tagged {
            version,
            release,
            service_pack,
            hot_fix,
            build_date: build_date.to_owned(),
        });
    }
    non_blank_utf8(data).map(SaveVersion::Raw)
}

fn tagged_ascii<'a>(data: &'a [u8], open: &[u8], close: &[u8]) -> Option<&'a str> {
    let start = find(data, open)? + open.len();
    let relative_end = find(&data[start..], close)?;
    let value = data.get(start..start + relative_end)?;
    value
        .is_ascii()
        .then(|| std::str::from_utf8(value).ok())
        .flatten()
}

#[cfg(test)]
mod tests;
