// SPDX-License-Identifier: Apache-2.0
//! Borrowed monotone OM indexes retain the bounds needed to enumerate records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use super::{EntityRecord, FixedEntityRecord};
use cadmpeg_core::decode::View;
use std::ops::RangeInclusive;

/// Source-affine positions where adjacent little-endian words decrease.
#[derive(Debug)]
pub(super) struct DescendingU32Edges<'a> {
    bytes: &'a [u8],
    offsets_by_alignment: [Vec<usize>; 4],
}

impl<'a> DescendingU32Edges<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        let mut offsets_by_alignment = <[Vec<usize>; 4]>::default();
        for offset in bytes
            .len()
            .checked_sub(7)
            .into_iter()
            .flat_map(|last| 0..last)
        {
            if View::u32_le_at(bytes, offset)
                .zip(
                    offset
                        .checked_add(4)
                        .and_then(|next| View::u32_le_at(bytes, next)),
                )
                .is_some_and(|(current, next)| current > next)
            {
                offsets_by_alignment[offset % 4].push(offset);
            }
        }
        Self {
            bytes,
            offsets_by_alignment,
        }
    }

    pub(super) fn run_end(&self, start: usize) -> Option<usize> {
        let offsets = &self.offsets_by_alignment[start % 4];
        let first = offsets.partition_point(|offset| *offset < start);
        if let Some(&desc) = offsets.get(first) {
            desc.checked_add(4)
        } else {
            let rem = self.bytes.len().checked_sub(start)? % 4;
            self.bytes.len().checked_sub(rem)
        }
    }

    fn is_nondecreasing(&self, start: usize, end: usize) -> bool {
        let Some(diff) = end.checked_sub(start) else {
            return false;
        };
        if diff < 8 {
            return true;
        }
        let Some(last_word) = end.checked_sub(4) else {
            return false;
        };
        let offsets = &self.offsets_by_alignment[start % 4];
        let first = offsets.partition_point(|offset| *offset < start);
        offsets.get(first).is_none_or(|offset| *offset >= last_word)
    }

    fn records(&self, start: usize, count: usize, base: usize) -> Option<IndexRecords<'a>> {
        if count < 2 {
            return None;
        }
        let end = start.checked_add(count.checked_mul(4)?)?;
        let mut words = View::over_retained(self.bytes.get(start..end)?);
        if !self.is_nondecreasing(start, end) {
            return None;
        }
        let first = base.checked_add(cadmpeg_core::decode::index_from_u32(words.u32_le()?))?;
        let last = base.checked_add(cadmpeg_core::decode::index_from_u32(View::u32_le_at(
            self.bytes,
            end.checked_sub(4)?,
        )?))?;
        let source = self.bytes.get(..last)?;
        Some(IndexRecords {
            source,
            base,
            first,
            words,
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct IndexRecords<'a> {
    source: &'a [u8],
    base: usize,
    first: usize,
    words: View<'a>,
}

impl<'a> IndexRecords<'a> {
    fn records(self) -> impl Iterator<Item = EntityRecord<'a>> {
        let mut words = self.words;
        let mut start = self.first;
        std::iter::from_fn(move || {
            let end = self
                .base
                .checked_add(cadmpeg_core::decode::index_from_u32(words.u32_le()?))?;
            let record = EntityRecord {
                offset: start,
                bytes: self.source.get(start..end)?,
            };
            start = end;
            Some(record)
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct FixedIndex<'a> {
    index_start: usize,
    object_id_table_offset: usize,
    ids_start: usize,
    object_ids: View<'a>,
    records: IndexRecords<'a>,
}

impl<'a> FixedIndex<'a> {
    pub(super) fn new(
        edges: &DescendingU32Edges<'a>,
        index_start: usize,
        count: usize,
        base: usize,
        object_id_table_offset: usize,
    ) -> Option<Self> {
        if View::u32_le_at(edges.bytes, index_start) != Some(0) {
            return None;
        }
        let mut records = edges.records(index_start.checked_add(4)?, count, base)?;
        if records.first == base {
            return None;
        }
        let ids_start = object_id_table_offset.checked_add(8)?;
        let ids_end = ids_start.checked_add(records.words.remaining())?;
        if ids_end > records.first {
            return None;
        }
        let object_ids = View::over_retained(records.source.get(ids_start..ids_end)?);
        records.source.get(..index_start)?;
        records.first = ids_end;
        Some(Self {
            index_start,
            object_id_table_offset,
            ids_start,
            object_ids,
            records,
        })
    }

    pub(super) fn source(self) -> &'a [u8] {
        self.records.source
    }
    pub(super) fn base(self) -> usize {
        self.records.base
    }
    pub(super) fn index_start(self) -> usize {
        self.index_start
    }
    pub(super) fn object_id_table_offset(self) -> usize {
        self.object_id_table_offset
    }

    pub(super) fn records(self) -> impl Iterator<Item = FixedEntityRecord<'a>> {
        let mut ids = self.object_ids;
        let ids_start = self.ids_start;
        let ids = std::iter::from_fn(move || {
            let offset = ids_start.checked_add(ids.position())?;
            ids.u32_le()
                .map(|value| (value, cadmpeg_core::decode::u64_from_index(offset)))
        });
        self.records
            .records()
            .zip(ids)
            .map(|(record, object_id)| FixedEntityRecord {
                object_id,
                offset: record.offset,
                bytes: record.bytes,
            })
    }
}

#[derive(Debug, Clone)]
pub(super) struct OffsetIndex<'a> {
    index_start: usize,
    control: EntityRecord<'a>,
    records: IndexRecords<'a>,
}

impl<'a> OffsetIndex<'a> {
    pub(super) fn new(
        edges: &DescendingU32Edges<'a>,
        index_start: usize,
        offset_count: usize,
        count_offset: usize,
    ) -> Option<Self> {
        if index_start.checked_add(offset_count.checked_mul(4)?)? != count_offset {
            return None;
        }
        let mut records = edges.records(index_start, offset_count, 0)?;
        if records.first < count_offset.checked_add(4)? {
            return None;
        }
        let control_start = records.first;
        let control_end = cadmpeg_core::decode::index_from_u32(records.words.u32_le()?);
        let control = EntityRecord {
            offset: control_start,
            bytes: &records.source[control_start..control_end],
        };
        records.first = control_end;
        Some(Self {
            index_start,
            control,
            records,
        })
    }

    pub(super) fn source(&self) -> &'a [u8] {
        self.records.source
    }
    pub(super) fn index_start(&self) -> usize {
        self.index_start
    }
    pub(super) fn control(&self) -> EntityRecord<'a> {
        self.control.clone()
    }
    pub(super) fn column_storage(&self) -> &'a [u8] {
        &self.records.source[self.records.first..]
    }
    pub(super) fn records(&self) -> impl Iterator<Item = EntityRecord<'a>> {
        self.records.records()
    }
}

#[derive(Debug)]
pub(super) struct FixedObjectTable<'a> {
    section: &'a [u8],
    section_file_offset: u64,
    base_offset: usize,
    offsets: Vec<u32>,
    object_ids: Vec<u32>,
    by_oid: std::collections::BTreeMap<u32, usize>,
}

impl<'a> FixedObjectTable<'a> {
    /// `without_id` states how many objects of the section can have a place
    /// and no object ID.
    pub(super) fn parse(
        section: &'a [u8],
        section_file_offset: u64,
        base_offset: usize,
        min_tail: usize,
        without_id: RangeInclusive<usize>,
    ) -> Option<Self> {
        let max_off_u32 = u32::try_from(section.len().checked_sub(base_offset)?).ok()?;
        let edges = DescendingU32Edges::new(section);
        let mut best: Option<(usize, usize, usize, usize)> = None;
        let mut at = 16_usize;
        while at
            .checked_add(min_tail)
            .is_some_and(|end| end <= section.len())
        {
            let Some(rel) = cadmpeg_core::bytes::find(&section[at..], &[0, 0, 0, 0]) else {
                break;
            };
            let Some(zero_pos) = at.checked_add(rel) else {
                break;
            };
            let Some(offs_start) = zero_pos.checked_add(4) else {
                break;
            };
            let (Some(first), Some(second)) = (
                View::u32_le_at(section, offs_start),
                offs_start
                    .checked_add(4)
                    .and_then(|off| View::u32_le_at(section, off)),
            ) else {
                break;
            };
            if !(first > 0 && first <= second && second <= max_off_u32) {
                let Some(next) = zero_pos.checked_add(1) else {
                    break;
                };
                at = next;
                continue;
            }
            let Some(run_len) = edges
                .run_end(offs_start)
                .and_then(|e| e.checked_sub(offs_start))
            else {
                at = offs_start;
                continue;
            };
            let (mut lo, mut hi) = (0_usize, run_len / 4);
            while lo < hi {
                let Some(mid) = hi.checked_sub(lo).and_then(|diff| lo.checked_add(diff / 2)) else {
                    break;
                };
                if mid
                    .checked_mul(4)
                    .and_then(|off| offs_start.checked_add(off))
                    .and_then(|off| View::u32_le_at(section, off))
                    .is_some_and(|v| v <= max_off_u32)
                {
                    let Some(next_lo) = mid.checked_add(1) else {
                        break;
                    };
                    lo = next_lo;
                } else {
                    hi = mid;
                }
            }
            let run = lo;
            let Some(cursor) = lo
                .checked_mul(4)
                .and_then(|off| offs_start.checked_add(off))
            else {
                at = offs_start;
                continue;
            };
            if let Some(count_u32) = (run >= 2)
                .then(|| View::u32_le_at(section, cursor))
                .flatten()
            {
                let count = cadmpeg_core::decode::index_from_u32(count_u32);
                let Some(ids_start) = cursor.checked_add(4) else {
                    at = offs_start;
                    continue;
                };
                let ids_end = count.checked_mul(4).and_then(|b| ids_start.checked_add(b));
                let run_ok = run
                    .checked_sub(count)
                    .is_some_and(|surplus| without_id.contains(&surplus));
                if let Some(end) =
                    ids_end.filter(|end| count >= 1 && run_ok && *end <= section.len())
                {
                    if best.is_none_or(|(best_count, ..)| count > best_count) {
                        best = Some((count, offs_start, run, ids_start));
                    }
                    at = end;
                    continue;
                }
            }
            at = offs_start;
        }
        let (count, offs_start, run, ids_start) = best?;
        let offsets_end = offs_start.checked_add(run.checked_mul(4)?)?;
        run.checked_add(usize::from(run == count))?;
        let mut offsets = Vec::new();
        for word in section.get(offs_start..offsets_end)?.chunks_exact(4) {
            offsets.push(View::u32_le_at(word, 0)?);
        }
        if run == count {
            offsets.push(max_off_u32);
        }
        let ids_end = ids_start.checked_add(count.checked_mul(4)?)?;
        let mut object_ids = Vec::new();
        let mut by_oid = std::collections::BTreeMap::new();
        for (i, word) in section.get(ids_start..ids_end)?.chunks_exact(4).enumerate() {
            let oid = View::u32_le_at(word, 0)?;
            object_ids.push(oid);
            by_oid.entry(oid).or_insert(i);
        }
        Some(Self {
            section,
            section_file_offset,
            base_offset,
            offsets,
            object_ids,
            by_oid,
        })
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.object_ids.len()
    }

    pub(super) fn section_file_offset(&self) -> u64 {
        self.section_file_offset
    }

    pub(super) fn object(&self, index: usize) -> Option<(&'a [u8], u64)> {
        let start = self
            .base_offset
            .checked_add(cadmpeg_core::decode::index_from_u32(
                *self.offsets.get(index)?,
            ))?;
        let end = self
            .base_offset
            .checked_add(cadmpeg_core::decode::index_from_u32(
                *self.offsets.get(index.checked_add(1)?)?,
            ))?;
        let file_offset = super::checked_relocate(self.section_file_offset, start)?;
        Some((self.section.get(start..end)?, file_offset))
    }

    pub(super) fn object_id(&self, index: usize) -> Option<u32> {
        self.object_ids.get(index).copied()
    }

    pub(super) fn index_by_oid(&self, oid: u32) -> Option<usize> {
        self.by_oid.get(&oid).copied()
    }

    /// Each object ID with the place of its object.
    pub(super) fn objects_by_id(&self) -> impl Iterator<Item = (u32, usize)> + '_ {
        self.by_oid.iter().map(|(oid, index)| (*oid, *index))
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn om_index_monotone_cache_rejects_a_decrease_inside_a_candidate() {
        {
            let words = [10_u32, 20, 30, 25, 40];
            let bytes = words
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>();
            let edges = super::DescendingU32Edges::new(&bytes);

            assert!(edges.is_nondecreasing(0, 12));
            assert!(!edges.is_nondecreasing(0, 16));
            assert!(edges.is_nondecreasing(4, 12));
            assert!(edges.is_nondecreasing(12, 20));
        }
    }
}
