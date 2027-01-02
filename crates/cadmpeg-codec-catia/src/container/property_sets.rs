// SPDX-License-Identifier: Apache-2.0
//! Typed property-set parser for outer `CATPropertySets` streams (§3.3).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::{bounded_len, index_from_u32};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use crate::layout::property_sets_header as header;
use crate::wire::tokens::ByteOrder;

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

/// One typed property value inside a `CATPropertySets` stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PropertyValue<'a> {
    /// Type `3`: 32-bit unsigned integer.
    U32(u32),
    /// Type `14`: length-prefixed UTF-8 text bytes.
    Text(&'a [u8]),
    /// Value of type `2`, `4`, `7`, `12`, or `13`, walked and not retained.
    Skipped,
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
    pub(crate) user_properties: BTreeMap<String, String>,
    /// Properties whose records disagree. Each keeps its first stated value.
    pub(crate) disagreeing: BTreeSet<String>,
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

    /// Add what a later record states to what earlier records stated.
    pub(crate) fn merge(&mut self, later: Self) {
        let disagreeing = &mut self.disagreeing;
        keep_first(
            &mut self.last_save_version,
            later.last_save_version,
            "last_save_version",
            disagreeing,
        );
        keep_first(
            &mut self.first_streamed,
            later.first_streamed,
            "first_streamed_version",
            disagreeing,
        );
        keep_first(
            &mut self.minimal_version_to_read,
            later.minimal_version_to_read,
            "minimal_version_to_read",
            disagreeing,
        );
        keep_first(
            &mut self.build_level,
            later.build_level,
            "build_level",
            disagreeing,
        );
        keep_first(
            &mut self.saved_unix_seconds,
            later.saved_unix_seconds,
            "last_saved_unix_seconds",
            disagreeing,
        );
        keep_first(&mut self.author, later.author, "author", disagreeing);
        for (key, value) in later.user_properties {
            self.state_user_property(key, value);
        }
        self.disagreeing.extend(later.disagreeing);
    }

    fn state_user_property(&mut self, key: String, value: String) {
        match self.user_properties.entry(key) {
            Entry::Vacant(entry) => {
                entry.insert(value);
            }
            Entry::Occupied(entry) if *entry.get() != value => {
                self.disagreeing
                    .insert(format!("user_property_{}", entry.key()));
            }
            Entry::Occupied(_) => {}
        }
    }
}

/// The first stated value stays. A later one that differs names the property.
fn keep_first<T: PartialEq>(
    held: &mut Option<T>,
    stated: Option<T>,
    property: &str,
    disagreeing: &mut BTreeSet<String>,
) {
    let Some(stated) = stated else {
        return;
    };
    match held {
        None => *held = Some(stated),
        Some(held) if *held != stated => {
            disagreeing.insert(property.to_owned());
        }
        Some(_) => {}
    }
}

struct Reader<'a> {
    data: &'a [u8],
    endian: ByteOrder,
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
        let bytes = self.read_bytes(len)?;
        std::str::from_utf8(bytes).ok()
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
                let count = bounded_len(
                    u64::from(raw_count),
                    MIN_LIST_ITEM_BYTES,
                    self.data.len().checked_sub(self.at)?,
                )?;
                for _ in 0..count {
                    let elem_type = self.read_u32()?;
                    self.read_value(elem_type, depth.checked_add(1)?)?;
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
    let marker: [u8; 3] = data
        .get(header::BYTE_ORDER..header::SET_COUNT)?
        .try_into()
        .ok()?;
    let endian = match marker {
        LITTLE_ENDIAN_MARKER => ByteOrder::Little,
        BIG_ENDIAN_MARKER => ByteOrder::Big,
        _ => return None,
    };
    let raw_count = endian.u32_at(data, header::SET_COUNT)?;
    let remaining = data.len().checked_sub(header::LEN)?;
    let set_count = bounded_len(u64::from(raw_count), MIN_SET_HEADER_BYTES, remaining)?;
    let mut reader = Reader {
        data,
        endian,
        at: header::LEN,
    };
    let mut sets = Vec::new();
    sets.try_reserve_exact(set_count).ok()?;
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
        let mut properties = Vec::new();
        if properties.try_reserve_exact(prop_count).is_err() {
            break;
        }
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
                    let mut stated = SummaryInformation::default();
                    match (entry.key, entry.value) {
                        ("LastSaveVersion", PropertyValue::Text(bytes)) => {
                            stated.last_save_version = parse_save_version(bytes);
                        }
                        ("FirstStreamed", PropertyValue::Text(bytes)) => {
                            stated.first_streamed = parse_save_version(bytes);
                        }
                        ("MinimalVersionToRead", PropertyValue::Text(bytes)) => {
                            stated.minimal_version_to_read = non_blank_utf8(bytes);
                        }
                        ("CATBuildLevel", PropertyValue::Text(bytes)) => {
                            stated.build_level = non_blank_utf8(bytes);
                        }
                        ("OMBDocument_0001", PropertyValue::U32(seconds)) if seconds > 0 => {
                            stated.saved_unix_seconds = Some(seconds);
                        }
                        ("Author", PropertyValue::Text(bytes)) => {
                            stated.author = non_blank_utf8(bytes);
                        }
                        _ => {}
                    }
                    summary.merge(stated);
                }
            }
            USER_PROPERTIES_SET => {
                for entry in set.properties {
                    if let PropertyValue::Text(bytes) = entry.value {
                        if let (Some(key), Some(value)) =
                            (non_blank_str(entry.key), non_blank_utf8(bytes))
                        {
                            summary.state_user_property(key, value);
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
    let start = find(data, open)?.checked_add(open.len())?;
    let relative_end = find(data.get(start..)?, close)?;
    let value = data.get(start..start.checked_add(relative_end)?)?;
    value
        .is_ascii()
        .then(|| std::str::from_utf8(value).ok())
        .flatten()
}

#[cfg(test)]
mod tests;
