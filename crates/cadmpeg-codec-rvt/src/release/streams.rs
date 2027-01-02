// SPDX-License-Identifier: Apache-2.0
//! Typed metadata parsers for Revit's secondary global streams:
//! `Global/History`, `Global/PartitionTable`, `Global/ContentDocuments`, and
//! `Global/DocumentIncrementTable`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{utf16le_checked, View};

use crate::schema::Schema;
use crate::value::format_guid;

/// Fixed offsets in an inflated `Global/History` header storing four copies of
/// the project GUID in Windows byte order.
const PROJECT_GUID_OFFSETS: [usize; 4] = [0x16, 0x26, 0x36, 0x56];
const HISTORY_EPISODE_COUNT_OFFSET: usize = 0x0e;
const HISTORY_SKIPPED_TABLE_OFFSET: usize = 0x66;
const HISTORY_ENTRY_LEN: usize = 17;

// resource-cap: MAX_PARTITION_TABLE_ENTRIES = 2
const MAX_PARTITION_TABLE_ENTRIES: usize = 65_536;
// resource-cap: MAX_CONTENT_DOC_MARKERS = 2
const MAX_CONTENT_DOC_MARKERS: usize = 65_536;
// resource-cap: MAX_HISTORY_HEADER_EPISODES = 2
const MAX_HISTORY_HEADER_EPISODES: usize = 1_000_000;
// resource-cap: MAX_PARTITION_NAME_UNITS = 2
const MAX_PARTITION_NAME_UNITS: u32 = 4_096;

/// Typed summary extracted from the header and episode list of
/// `Global/History`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct HistoryHeaderMetadata {
    pub(crate) root_class_tag: Option<u16>,
    pub(crate) project_guid_raw: Option<[u8; 16]>,
    pub(crate) project_guid: Option<String>,
    /// Populated when offset `0x26` holds a non-zero GUID distinct from
    /// `0x16`/`0x36`/`0x56` (used on Central workshared models).
    pub(crate) secondary_guid: Option<String>,
    pub(crate) header_episode_count: usize,
    pub(crate) list_episode_count: Option<usize>,
    pub(crate) counts_agree: bool,
    pub(crate) terminator_counts: BTreeMap<u8, usize>,
}

/// One workset / partition entry extracted from `Global/PartitionTable`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PartitionTableEntry {
    pub(crate) guid: String,
    pub(crate) id: i64,
    pub(crate) kind: Option<u32>,
    pub(crate) name: String,
}

/// Typed summary extracted from `Global/PartitionTable`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PartitionTableMetadata {
    pub(crate) root_class_tag: Option<u16>,
    pub(crate) declared_count: u32,
    pub(crate) entries: Vec<PartitionTableEntry>,
    /// Whether a name holds U+FFFD for a code unit that does not decode.
    pub(crate) replaced_name: bool,
}

/// One `ContentMarker` header indexed from `Global/ContentDocuments`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ContentDocEntry {
    pub(crate) content_key: [u8; 16],
    pub(crate) element_count: u32,
}

/// Typed summary extracted from `Global/ContentDocuments`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ContentDocumentsMetadata {
    pub(crate) markers: Vec<ContentDocEntry>,
    pub(crate) is_empty: bool,
}

/// Extracts the project GUID, episode count consistency, and entry terminator
/// histogram from an inflated `Global/History` stream. Accepts any episode
/// entry terminator byte (including `0x28` and `0x1e`).
pub(crate) fn parse_history_header(bytes: &[u8]) -> Result<HistoryHeaderMetadata, String> {
    if bytes.len() < HISTORY_SKIPPED_TABLE_OFFSET + 4 {
        return Err("`Global/History` shorter than header".into());
    }
    let root_class_tag = View::u16_le_at(bytes, 0);
    let header_episode_count = usize::try_from(
        View::u32_le_at(bytes, HISTORY_EPISODE_COUNT_OFFSET)
            .ok_or("missing history episode count")?,
    )
    .map_err(|_| "history episode count overflow")?;
    if header_episode_count > MAX_HISTORY_HEADER_EPISODES {
        return Err("history header episode count exceeds limit".into());
    }

    let first_guid = read_guid16(bytes, PROJECT_GUID_OFFSETS[0]);
    let second_guid = read_guid16(bytes, PROJECT_GUID_OFFSETS[1]);
    let project_guid_raw = first_guid.filter(|first| {
        *first != [0_u8; 16]
            && read_guid16(bytes, PROJECT_GUID_OFFSETS[2]) == Some(*first)
            && read_guid16(bytes, PROJECT_GUID_OFFSETS[3]) == Some(*first)
    });
    let project_guid = project_guid_raw.map(format_guid);
    let secondary_guid = match (project_guid_raw, second_guid) {
        (Some(primary), Some(other)) if other != [0_u8; 16] && other != primary => {
            Some(format_guid(other))
        }
        _ => None,
    };

    let skipped = usize::try_from(
        View::u32_le_at(bytes, HISTORY_SKIPPED_TABLE_OFFSET)
            .ok_or("missing history skipped table count")?,
    )
    .map_err(|_| "history skipped table count overflow")?;
    if skipped > MAX_HISTORY_HEADER_EPISODES {
        return Err("history skipped table count exceeds limit".into());
    }
    let list_at = HISTORY_SKIPPED_TABLE_OFFSET
        .checked_add(4)
        .and_then(|v| skipped.checked_mul(4).and_then(|s| v.checked_add(s)))
        .ok_or("history list offset overflow")?;

    let mut list_episode_count = None;
    let mut counts_agree = false;
    let mut terminator_counts: BTreeMap<u8, usize> = BTreeMap::new();
    if let Some(raw_lc) = View::u32_le_at(bytes, list_at) {
        let lc = usize::try_from(raw_lc).map_err(|_| "history list count overflow")?;
        if lc > MAX_HISTORY_HEADER_EPISODES {
            return Err("history list episode count exceeds limit".into());
        }
        list_episode_count = Some(lc);
        counts_agree = lc == header_episode_count;
        let start = list_at.checked_add(4).ok_or("history start overflow")?;
        let end = lc
            .checked_mul(HISTORY_ENTRY_LEN)
            .and_then(|n| start.checked_add(n))
            .ok_or("history list length overflow")?;
        if let Some(list_bytes) = bytes.get(start..end) {
            for entry in list_bytes.chunks_exact(HISTORY_ENTRY_LEN) {
                let term = entry[16];
                let count = terminator_counts.entry(term).or_insert(0);
                *count = (*count)
                    .checked_add(1)
                    .ok_or("history terminator count overflow")?;
            }
        } else {
            return Err(format!(
                "`Global/History` episode list overruns stream ({end} > {})",
                bytes.len()
            ));
        }
    }

    Ok(HistoryHeaderMetadata {
        root_class_tag,
        project_guid_raw,
        project_guid,
        secondary_guid,
        header_episode_count,
        list_episode_count,
        counts_agree,
        terminator_counts,
    })
}

/// Extracts partition / workset entries (GUID, id, kind, and UTF-16LE name)
/// from an inflated `Global/PartitionTable` stream.
pub(crate) fn parse_partition_table(bytes: &[u8]) -> Result<PartitionTableMetadata, String> {
    if bytes.len() < 10 {
        return Err("`Global/PartitionTable` shorter than header".into());
    }
    let root_class_tag = View::u16_le_at(bytes, 0);
    let declared_count = View::u32_le_at(bytes, 6).ok_or("missing partition count")?;
    let count = usize::try_from(declared_count).map_err(|_| "partition count overflow")?;
    if count > MAX_PARTITION_TABLE_ENTRIES {
        return Err("`Global/PartitionTable` entry count exceeds limit".into());
    }

    let mut replaced_name = false;
    let mut entries = Vec::with_capacity(count.min(64));
    let mut pos = 10_usize;
    for _ in 0..count {
        let Some(raw_guid) = read_guid16(bytes, pos) else {
            break;
        };
        // Entry layout (2019-2026+):
        //   +0x00 16B GUID
        //   +0x10 u32 workset id
        //   +0x14 3x u32 flags/owner/meta
        //   +0x20 u32 kind
        //   +0x24 u8 flag
        //   +0x25 u32 name UTF-16LE code-unit count
        //   +0x29 name_units * 2 bytes UTF-16LE name
        //   trailing 20B (5x u32) flags
        let Some(id_off) = pos.checked_add(16) else {
            break;
        };
        let Some(kind_off) = pos.checked_add(32) else {
            break;
        };
        let Some(name_len_off) = pos.checked_add(37) else {
            break;
        };
        let Some(id) = View::u32_le_at(bytes, id_off).map(i64::from) else {
            break;
        };
        let kind = View::u32_le_at(bytes, kind_off);
        let Some(name_units) = View::u32_le_at(bytes, name_len_off) else {
            break;
        };
        if name_units > MAX_PARTITION_NAME_UNITS {
            break;
        }
        let Some(name_start) = name_len_off.checked_add(4) else {
            break;
        };
        let Some(name_byte_len) = usize::try_from(name_units)
            .ok()
            .and_then(|u| u.checked_mul(2))
        else {
            break;
        };
        let Some(name_end) = name_start.checked_add(name_byte_len) else {
            break;
        };
        let Some(name_bytes) = bytes.get(name_start..name_end) else {
            break;
        };
        entries.push(PartitionTableEntry {
            guid: format_guid(raw_guid),
            id,
            kind,
            name: {
                let (name, replaced) = utf16le_checked(name_bytes);
                replaced_name |= replaced;
                name.trim().to_owned()
            },
        });
        let Some(next_pos) = name_end.checked_add(20) else {
            break;
        };
        pos = next_pos;
    }

    if usize::try_from(declared_count).map_or(true, |dc| entries.len() < dc) {
        return Err(format!(
            "`Global/PartitionTable` truncated: decoded {} of {declared_count} entries",
            entries.len()
        ));
    }

    Ok(PartitionTableMetadata {
        root_class_tag,
        declared_count,
        entries,
        replaced_name,
    })
}

/// Scans an inflated `Global/ContentDocuments` stream for `ContentMarker` +
/// `ContentKey` headers using the file's own schema tags.
pub(crate) fn parse_content_documents(
    bytes: &[u8],
    schema: &Schema,
) -> Result<ContentDocumentsMetadata, String> {
    if bytes.is_empty() {
        return Ok(ContentDocumentsMetadata {
            markers: Vec::new(),
            is_empty: true,
        });
    }
    let Some(marker_tag) = schema.named("ContentMarker").map(|c| c.tag) else {
        return Err("ContentMarker absent from schema".into());
    };
    let Some(key_tag) = schema.named("ContentKey").map(|c| c.tag) else {
        return Err("ContentKey absent from schema".into());
    };
    if bytes.len() <= 14 && View::u16_le_at(bytes, 0) == Some(marker_tag) {
        return Ok(ContentDocumentsMetadata {
            markers: Vec::new(),
            is_empty: true,
        });
    }

    let mut pattern = [0_u8; 8];
    pattern[0..2].copy_from_slice(&marker_tag.to_le_bytes());
    pattern[2..6].copy_from_slice(&u32::MAX.to_le_bytes());
    pattern[6..8].copy_from_slice(&key_tag.to_le_bytes());

    let mut markers = Vec::new();
    let mut pos = 0_usize;
    while let Some(rel) = memchr::memmem::find(bytes.get(pos..).unwrap_or(&[]), &pattern) {
        if markers.len() >= MAX_CONTENT_DOC_MARKERS {
            break;
        }
        let Some(hit) = pos.checked_add(rel) else {
            break;
        };
        let Some(payload_at) = hit.checked_add(pattern.len()) else {
            break;
        };
        if let (Some(key_at), Some(next_pos), Some(count)) = (
            payload_at.checked_add(4),
            payload_at.checked_add(20),
            View::u32_le_at(bytes, payload_at),
        ) {
            if let Some(key) = read_guid16(bytes, key_at) {
                markers.push(ContentDocEntry {
                    content_key: key,
                    element_count: count,
                });
                pos = next_pos;
                continue;
            }
        }
        let Some(next_pos) = hit.checked_add(2) else {
            break;
        };
        pos = next_pos;
    }

    Ok(ContentDocumentsMetadata {
        is_empty: markers.is_empty(),
        markers,
    })
}

fn read_guid16(bytes: &[u8], offset: usize) -> Option<[u8; 16]> {
    let end = offset.checked_add(16)?;
    let slice = bytes.get(offset..end)?;
    let mut out = [0_u8; 16];
    out.copy_from_slice(slice);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema;
    use crate::test_support::SchemaBuilder;

    #[test]
    fn parses_history_header_with_mixed_terminators() {
        let mut buf = vec![0_u8; 0x6a + 4 + 4 + 2 * 17];
        buf[0..2].copy_from_slice(&1117_u16.to_le_bytes());
        buf[HISTORY_EPISODE_COUNT_OFFSET..HISTORY_EPISODE_COUNT_OFFSET + 4]
            .copy_from_slice(&2_u32.to_le_bytes());
        let proj_guid: [u8; 16] = [
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e,
            0x0f, 0x10,
        ];
        for off in PROJECT_GUID_OFFSETS {
            buf[off..off + 16].copy_from_slice(&proj_guid);
        }
        buf[HISTORY_SKIPPED_TABLE_OFFSET..HISTORY_SKIPPED_TABLE_OFFSET + 4]
            .copy_from_slice(&1_u32.to_le_bytes());
        let list_at = HISTORY_SKIPPED_TABLE_OFFSET + 4 + 4;
        buf[list_at..list_at + 4].copy_from_slice(&2_u32.to_le_bytes());
        buf[list_at + 4 + 16] = 0x28;
        buf[list_at + 4 + 17 + 16] = 0x1e;

        let meta = parse_history_header(&buf).expect("history header parses");
        assert_eq!(meta.root_class_tag, Some(1117));
        assert_eq!(meta.project_guid_raw, Some(proj_guid));
        assert_eq!(meta.secondary_guid, None);
        assert!(meta.counts_agree);
        assert_eq!(meta.terminator_counts.get(&0x28), Some(&1));
        assert_eq!(meta.terminator_counts.get(&0x1e), Some(&1));

        // Central workshared models can carry a distinct GUID at 0x26 while
        // preserving 0x16 == 0x36 == 0x56.
        let alt_guid = [0x99_u8; 16];
        buf[0x26..0x36].copy_from_slice(&alt_guid);
        let central = parse_history_header(&buf).expect("central history parses");
        assert_eq!(central.project_guid_raw, Some(proj_guid));
        assert_eq!(central.secondary_guid, Some(format_guid(alt_guid)));
    }

    #[test]
    fn parses_partition_table_workset_name() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&2759_u16.to_le_bytes());
        buf.extend_from_slice(&1_u32.to_le_bytes());
        buf.extend_from_slice(&1_u32.to_le_bytes());
        buf.extend_from_slice(&[0xaa; 16]);
        buf.extend_from_slice(&0_u32.to_le_bytes());
        buf.extend_from_slice(&u32::MAX.to_le_bytes());
        buf.extend_from_slice(&0_u32.to_le_bytes());
        buf.extend_from_slice(&u32::MAX.to_le_bytes());
        buf.extend_from_slice(&1_u32.to_le_bytes());
        buf.push(0);
        let name: Vec<u16> = "Workset1".encode_utf16().collect();
        buf.extend_from_slice(&u32::try_from(name.len()).unwrap_or(0).to_le_bytes());
        for u in name {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf.extend_from_slice(&[0; 20]);
        let pt = parse_partition_table(&buf).expect("partition table parses");
        assert_eq!(pt.declared_count, 1);
        assert_eq!(pt.entries.len(), 1);
        assert_eq!(pt.entries[0].id, 0);
        assert_eq!(pt.entries[0].kind, Some(1));
        assert_eq!(pt.entries[0].name, "Workset1");
    }

    #[test]
    fn truncated_partition_table_returns_error() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&2759_u16.to_le_bytes());
        buf.extend_from_slice(&1_u32.to_le_bytes());
        buf.extend_from_slice(&2_u32.to_le_bytes()); // declares 2 entries, only 1 present
        buf.extend_from_slice(&[0xaa; 16]);
        buf.extend_from_slice(&0_u32.to_le_bytes());
        buf.extend_from_slice(&u32::MAX.to_le_bytes());
        buf.extend_from_slice(&0_u32.to_le_bytes());
        buf.extend_from_slice(&u32::MAX.to_le_bytes());
        buf.extend_from_slice(&1_u32.to_le_bytes());
        buf.push(0);
        let name: Vec<u16> = "Workset1".encode_utf16().collect();
        buf.extend_from_slice(&u32::try_from(name.len()).unwrap_or(0).to_le_bytes());
        for u in name {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf.extend_from_slice(&[0; 20]);
        let err = parse_partition_table(&buf).expect_err("truncated table must error");
        assert!(err.contains("decoded 1 of 2"), "unexpected error: {err}");
    }

    #[test]
    fn parses_content_documents_markers() {
        let mut sb = SchemaBuilder::new(true);
        sb.add_class("ContentMarker", 0, &[]);
        sb.add_class("ContentKey", 0, &[]);
        let raw_sch = sb.finish();
        let sch = schema::parse(None, &raw_sch).unwrap().unwrap();
        let marker_tag = sch.named("ContentMarker").unwrap().tag;
        let key_tag = sch.named("ContentKey").unwrap().tag;
        let key = [0x42_u8; 16];
        let mut buf = Vec::new();
        buf.extend_from_slice(&marker_tag.to_le_bytes());
        buf.extend_from_slice(&u32::MAX.to_le_bytes());
        buf.extend_from_slice(&key_tag.to_le_bytes());
        buf.extend_from_slice(&17_u32.to_le_bytes());
        buf.extend_from_slice(&key);
        buf.extend_from_slice(&[0_u8; 8]);
        let cd = parse_content_documents(&buf, &sch).expect("content docs parse");
        assert!(!cd.is_empty);
        assert_eq!(cd.markers.len(), 1);
        assert_eq!(cd.markers[0].element_count, 17);
        assert_eq!(cd.markers[0].content_key, key);
    }
}
