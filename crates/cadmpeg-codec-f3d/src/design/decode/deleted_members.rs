// SPDX-License-Identifier: Apache-2.0
//! Scope references that name deleted members.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::container::ContainerScan;
use crate::design::decode::text::design_record_id;
use crate::layout::record_timestamp_entry as entry;
use crate::layout::record_timestamp_table_prefix as table;
use crate::metastream::{indexed_record_header_at, IndexedRecordOffsets, RawIndexedRecordHeader};
#[cfg(test)]
use crate::metastream::{indexed_record_offsets, IndexedRecordHeader};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::records::{
    decal::DesignRecordHeader,
    feature::{
        deleted_members::{DesignDeletedMembers, DesignRecordTimestamp},
        scope::DesignParameterScope,
    },
    identity::Located,
};

pub(crate) fn mark_deleted_members(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    headers: &mut Vec<DesignRecordHeader>,
) -> Result<(), CodecError> {
    let held = headers
        .iter()
        .filter_map(|record| {
            Some((
                cadmpeg_f3d_native::ids::native_stream(&record.id)?.to_owned(),
                record.record_index,
            ))
        })
        .collect::<std::collections::HashSet<_>>();
    let mut table_headers = Vec::new();
    for stream_entry in scan.entries.iter().filter(|stream_entry| {
        super::sheet_metal_settings::is_settings_stream(
            scan,
            stream_entry,
            ContainerRole::Bulkstream,
        )
    }) {
        let stream = cadmpeg_f3d_native::ids::native_scope(&stream_entry.name);
        let mut bytes = None;
        let mut records = None;
        let mut owner_tables = None;
        for scope in scopes.iter_mut().filter(|scope| {
            cadmpeg_f3d_native::ids::native_stream(&scope.id) == Some(stream.as_str())
        }) {
            let absent = scope
                .reference_members()
                .values()
                .copied()
                .filter(|index| !held.contains(&(stream.clone(), *index)))
                .collect::<Vec<_>>();
            if absent.is_empty() {
                continue;
            }
            let bytes = match bytes {
                Some(bytes) => bytes,
                None => *bytes.insert(scan.entry_bytes(&stream_entry.name)?),
            };
            let records = match records.as_ref() {
                Some(records) => records,
                None => records.insert(scan.design_record_offsets(&stream_entry.name)?),
            };
            let owner_tables = owner_tables.get_or_insert_with(|| {
                cadmpeg_core::decode::unique_index(
                    records
                        .headers()
                        .iter()
                        .filter_map(|&raw| raw_timestamp_table(bytes, raw)),
                )
            });
            let (Ok(start), Ok(end)) = (
                usize::try_from(scope.byte_offset()),
                usize::try_from(scope.paired_byte_offset()),
            ) else {
                continue;
            };
            let Some(table) = owner_tables
                .get(&scope.record_index)
                .and_then(Option::as_ref)
            else {
                continue;
            };
            let Some(evidence) = deleted_members(bytes, records, table, start..end, &absent) else {
                continue;
            };
            table_headers.push(DesignRecordHeader {
                id: design_record_id(
                    &stream_entry.name,
                    ":design-record-header#",
                    evidence.table_byte_offset,
                ),
                record_index: evidence.table_record_index,
                class_tag: evidence.table_class_tag.clone(),
                byte_offset: evidence.table_byte_offset,
            });
            scope.deleted_members = Some(evidence);
        }
    }
    let mut held_offsets = headers
        .iter()
        .map(|header| header.id.clone())
        .collect::<std::collections::HashSet<_>>();
    for header in table_headers {
        if held_offsets.insert(header.id.clone()) {
            headers.push(header);
        }
    }
    headers.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

#[cfg(test)]
fn deleted_members_for_test(
    bytes: &[u8],
    frame: std::ops::Range<usize>,
    owner: u32,
    absent: &[u32],
) -> Option<DesignDeletedMembers> {
    let records = IndexedRecordOffsets::build(bytes);
    let table = owner_timestamp_table(bytes, owner)?;
    deleted_members(bytes, &records, &table, frame, absent)
}

fn deleted_members(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    table: &TimestampTable,
    frame: std::ops::Range<usize>,
    absent: &[u32],
) -> Option<DesignDeletedMembers> {
    let table_entry_offsets: cadmpeg_f3d_native::history_records::fast_map::FastSet<usize> =
        table.entries.iter().copied().collect();
    let table_entry_values: cadmpeg_f3d_native::history_records::fast_map::FastSet<u32> = table
        .entries
        .iter()
        .filter_map(|at| View::u32_le_at(bytes, *at))
        .collect();
    let mut seen = cadmpeg_f3d_native::history_records::fast_map::FastSet::default();
    let members = absent
        .iter()
        .copied()
        .filter(|index| seen.insert(*index))
        .filter(|index| table_entry_values.contains(index) && !records.contains_index(*index))
        .filter(|index| {
            let needle = index.to_le_bytes();
            let pivot = needle.iter().position(|&b| b != 0).unwrap_or(0);
            let anchor = needle[pivot];
            let Some(tail) = needle
                .len()
                .checked_sub(1_usize)
                .and_then(|last| last.checked_sub(pivot))
            else {
                return true;
            };
            let mut pos = 0_usize;
            while pos
                .checked_add(needle.len())
                .is_some_and(|end| end <= bytes.len())
            {
                let Some(search_start) = pos.checked_add(pivot) else {
                    break;
                };
                let Some(search_end) = bytes.len().checked_sub(tail) else {
                    break;
                };
                let Some(window) = bytes.get(search_start..search_end) else {
                    break;
                };
                let Some(rel) = memchr::memchr(anchor, window) else {
                    break;
                };
                let Some(at) = pos.checked_add(rel) else {
                    break;
                };
                let Some(match_end) = at.checked_add(needle.len()) else {
                    break;
                };
                if bytes.get(at..match_end) == Some(&needle[..]) {
                    let ok = (at >= frame.start
                        && at
                            .checked_add(4_usize)
                            .is_some_and(|last| last <= frame.end))
                        || table_entry_offsets.contains(&at);
                    if !ok {
                        return false;
                    }
                    pos = match_end;
                } else {
                    let Some(next) = at.checked_add(1_usize) else {
                        break;
                    };
                    pos = next;
                }
            }
            true
        })
        .collect::<Vec<_>>();
    let table_bytes = bytes.get(table.offset..table.end)?.to_vec();
    let evidence = table_evidence(&table_bytes, u64_from_index(table.offset))?;
    (!members.is_empty()).then(|| DesignDeletedMembers {
        table_record_index: evidence.record_index,
        table_byte_offset: u64_from_index(table.offset),
        table_class_tag: evidence.class_tag,
        table_bytes: table_bytes.into(),
        entries: evidence.entries,
        owner: evidence.owner,
        members,
    })
}

#[derive(Debug, PartialEq)]
pub(crate) struct TimestampTableEvidence {
    pub(crate) record_index: u32,
    pub(crate) class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    pub(crate) entries: Vec<DesignRecordTimestamp>,
    pub(crate) owner: DesignRecordTimestamp,
}

pub(crate) fn table_evidence(
    table_bytes: &[u8],
    table_byte_offset: u64,
) -> Option<TimestampTableEvidence> {
    let header = indexed_record_header_at(table_bytes, 0)?;
    let record_index = header.record_index;
    let class_tag = header.class_tag.clone();
    let (_, table) = raw_timestamp_table(
        table_bytes,
        RawIndexedRecordHeader {
            offset: header.offset,
            record_index: header.record_index,
            class_tag: [0; 3],
        },
    )?;
    if table.end != table_bytes.len() {
        return None;
    }
    let timestamp = |at: usize| {
        let timestamp_at = at
            .checked_sub(entry::RECORD_INDEX)?
            .checked_add(entry::TIMESTAMP)?;
        Some(DesignRecordTimestamp {
            record_index: Located {
                value: View::u32_le_at(table_bytes, at)?,
                offset: table_byte_offset.checked_add(u64_from_index(at))?,
            },
            timestamp: View::u64_le_at(table_bytes, timestamp_at)?,
        })
    };
    Some(TimestampTableEvidence {
        record_index,
        class_tag,
        entries: table
            .entries
            .iter()
            .map(|at| timestamp(*at))
            .collect::<Option<Vec<_>>>()?,
        owner: timestamp(table.owner_offset)?,
    })
}

struct TimestampTable {
    offset: usize,
    entries: Vec<usize>,
    owner_offset: usize,
    end: usize,
}

#[cfg(test)]
fn owner_timestamp_table(bytes: &[u8], owner: u32) -> Option<TimestampTable> {
    let mut tables = indexed_record_offsets(bytes)
        .filter_map(|header| timestamp_table(bytes, &header))
        .filter(|(table_owner, _)| *table_owner == owner);
    let (_, table) = tables.next()?;
    tables.next().is_none().then_some(table)
}

static LEN3_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(&[3, 0, 0, 0]));

pub(in crate::design::decode) fn timestamp_table_spans_by_owner(
    bytes: &[u8],
) -> std::collections::HashMap<u32, Option<std::ops::Range<usize>>> {
    cadmpeg_core::decode::unique_index(LEN3_FINDER.find_iter(bytes).filter_map(|at| {
        let raw = crate::metastream::raw_indexed_record_header_at(bytes, at)?;
        let (owner, table) = raw_timestamp_table(bytes, raw)?;
        Some((owner, table.offset..table.end))
    }))
}

#[cfg(test)]
fn timestamp_table(bytes: &[u8], header: &IndexedRecordHeader) -> Option<(u32, TimestampTable)> {
    raw_timestamp_table(
        bytes,
        RawIndexedRecordHeader {
            offset: header.offset,
            record_index: header.record_index,
            class_tag: [0; 3],
        },
    )
}

fn raw_timestamp_table(
    bytes: &[u8],
    header: RawIndexedRecordHeader,
) -> Option<(u32, TimestampTable)> {
    let start = header.offset;
    let zero_run = start.checked_add(table::ZERO_RUN)?..start.checked_add(table::FIRST_MARKER)?;
    let prefix_valid = zeros_in(bytes, zero_run)
        && *bytes.get(start.checked_add(table::FIRST_MARKER)?)? == table::FIRST_MARKER_VALUE
        && *bytes.get(start.checked_add(table::SECOND_MARKER)?)? == table::SECOND_MARKER_VALUE;
    if !prefix_valid {
        return None;
    }
    let count = usize::try_from(View::u32_le_at(
        bytes,
        start.checked_add(table::ENTRY_COUNT)?,
    )?)
    .ok()?;
    let first = start.checked_add(table::LEN)?;
    let owner_entry = count.checked_mul(entry::LEN)?.checked_add(first)?;
    let end = owner_entry.checked_add(entry::LEN)?;
    if end > bytes.len() {
        return None;
    }
    let mut entries = Vec::with_capacity(count);
    for at in (first..owner_entry).step_by(entry::LEN) {
        entries.push(entry_record_index(bytes, at)?.1);
    }
    let (table_owner, owner_offset) = entry_record_index(bytes, owner_entry)?;
    Some((
        table_owner,
        TimestampTable {
            offset: header.offset,
            entries,
            owner_offset,
            end,
        },
    ))
}

fn entry_record_index(bytes: &[u8], at: usize) -> Option<(u32, usize)> {
    let index_at = at.checked_add(entry::RECORD_INDEX)?;
    let zero_run = at.checked_add(entry::ZERO_RUN)?..at.checked_add(entry::TIMESTAMP)?;
    (*bytes.get(at.checked_add(entry::MARKER)?)? == entry::MARKER_VALUE
        && zeros_in(bytes, zero_run))
    .then_some((View::u32_le_at(bytes, index_at)?, index_at))
}

#[cfg(test)]
mod tests;
