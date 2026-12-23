// SPDX-License-Identifier: Apache-2.0
//! The history states of timeline items, from the members of the
//! feature-scope base types that end the record of each item (`f3d.md` §3.1,
//! "Feature scope base block").

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::View;

use crate::bytes::{lp_utf16_bounded, take_reference, Reference};
use crate::metastream::{primary_record_frames, MetaStream};
use crate::records::entity_header::{
    DesignFeatureTimeline, DesignTimelineItemHistory, SegmentTypeData, DESIGN_MODULE_FUSION,
};

const SCOPE_BASE_TYPE_GUID: &str = "A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB";
const EVALUATION_BASE_TYPE_GUID: &str = "E8BDB9D4-2E39-405C-B05E-E2206AD3F125";
const ITEM_BASE_TYPE_GUID: &str = "A0A15D26-1F3B-4120-A3F1-9CDDA189AB74";
const KEY_UNITS: usize = 36;
const TEXT_UNITS: usize = 256;

/// The fields of the block that depend on the versions of the base types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BlockForm {
    /// Zero bytes between the occurrence key and the reference count.
    key_zeros: usize,
    /// The nullable reference after the tracked-results table.
    slot: bool,
    second_epoch: bool,
    /// The byte `01` before the no-result flag.
    marker: bool,
}

impl BlockForm {
    /// The form of the blocks of a stream with the type table `types`, where
    /// the table has one row for each base type and their versions are
    /// specified.
    fn of(types: &[SegmentTypeData]) -> Option<Self> {
        let version = |guid: &str| {
            sole(types.iter().filter(|row| {
                row.module == DESIGN_MODULE_FUSION
                    && row.type_guid.as_str().eq_ignore_ascii_case(guid)
            }))
            .map(|row| row.version)
        };
        let (key_zeros, slot, second_epoch, marker) = match (
            version(SCOPE_BASE_TYPE_GUID)?,
            version(EVALUATION_BASE_TYPE_GUID)?,
            version(ITEM_BASE_TYPE_GUID)?,
        ) {
            (1, 2, 1) => (1, false, false, false),
            (1, 3, 1) => (1, false, true, false),
            (3, 3, 1) => (3, false, true, false),
            (4, 3, 1) => (3, true, true, false),
            (4, 3, 2) => (3, true, true, true),
            _ => return None,
        };
        Some(Self {
            key_zeros,
            slot,
            second_epoch,
            marker,
        })
    }
}

/// The blocks of the records of one Design stream whose types have the scope
/// base type in their chain of base types.
pub(in crate::design::decode) struct ItemBlocks<'a> {
    bytes: &'a [u8],
    form: Option<BlockForm>,
    /// The records of those types.
    records: HashSet<u64>,
    /// The start and the member end of each record.
    frames: HashMap<u64, (usize, usize)>,
}

impl<'a> ItemBlocks<'a> {
    /// No blocks where the versions select no form, or the primary index
    /// gives no record extents.
    pub(in crate::design::decode) fn new(meta: &MetaStream, bytes: &'a [u8]) -> Self {
        let form = BlockForm::of(&meta.types);
        let records = scope_records(&meta.types);
        let frames = form
            .and_then(|_| primary_record_frames(meta, bytes.len()).ok())
            .map(|frames| {
                frames
                    .into_iter()
                    .filter(|frame| records.contains(&frame.entity_id))
                    .map(|frame| (frame.entity_id, (frame.start, frame.member_end)))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            bytes,
            form,
            records,
            frames,
        }
    }

    /// The history states of each item of `timeline` whose block is read. An
    /// item whose no-result flag covers a current state states none.
    pub(in crate::design::decode) fn histories(
        &self,
        timeline: &DesignFeatureTimeline,
    ) -> Vec<DesignTimelineItemHistory> {
        timeline
            .frame()
            .items()
            .iter()
            .filter_map(|item| {
                let (start, end) = *self.frames.get(&item.value)?;
                let block = Block::read(self.bytes.get(start..end)?, self.form?)?;
                if block.no_result && block.state.is_some() {
                    return None;
                }
                let mut named = HashSet::from([item.value]);
                Some(DesignTimelineItemHistory {
                    record_index: item.value,
                    state: block.state,
                    associated_scopes: block
                        .associated
                        .into_iter()
                        .filter(|record| self.records.contains(record) && named.insert(*record))
                        .collect(),
                    previous_state: block.previous_state,
                })
            })
            .collect()
    }
}

/// The entities of the types of `types` whose chain of base types holds the
/// scope base type.
fn scope_records(types: &[SegmentTypeData]) -> HashSet<u64> {
    let mut derived = HashMap::<String, Vec<&SegmentTypeData>>::new();
    for row in types {
        if let Some(base) = row.base_type_guid.value() {
            derived
                .entry(base.as_str().to_ascii_uppercase())
                .or_default()
                .push(row);
        }
    }
    let mut records = HashSet::new();
    let mut bases = vec![SCOPE_BASE_TYPE_GUID.to_owned()];
    while let Some(base) = bases.pop() {
        for row in derived.remove(&base).unwrap_or_default() {
            records.extend(row.entities.values().copied());
            bases.push(row.type_guid.as_str().to_ascii_uppercase());
        }
    }
    records
}

fn sole<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

/// The members of one block that state the history of its item.
#[derive(Debug, PartialEq, Eq)]
struct Block {
    state: Option<u32>,
    previous_state: Option<u32>,
    associated: Vec<u64>,
    no_result: bool,
}

impl Block {
    /// The one block that ends `record`.
    fn read(record: &[u8], form: BlockForm) -> Option<Self> {
        let length = u32::try_from(KEY_UNITS).ok()?.to_le_bytes();
        sole(
            memchr::memmem::find_iter(record, &length)
                .filter_map(|at| Self::read_at(record, at, form)),
        )
    }

    /// The block whose occurrence key is at `at` and that ends `bytes`.
    fn read_at(bytes: &[u8], at: usize, form: BlockForm) -> Option<Self> {
        let mut cursor = Cursor { bytes, at };
        if !crate::bytes::is_guid_hyphenated(&cursor.text(KEY_UNITS..=KEY_UNITS)?) {
            return None;
        }
        cursor.zeros(form.key_zeros)?;
        for _ in 0..cursor.word()? {
            cursor.reference()?;
        }
        let state = cursor.state()?;
        cursor.text(0..=TEXT_UNITS)?;
        if cursor.word()? == 0 {
            return None;
        }
        cursor.zeros(4)?;
        cursor.text(0..=TEXT_UNITS)?;
        let mut associated = Vec::new();
        for _ in 0..cursor.word()? {
            associated.extend(cursor.reference()?);
        }
        cursor.take(3)?;
        cursor.reference()??;
        if form.slot {
            cursor.reference()?;
        }
        let previous_state = cursor.state()?;
        cursor.word()?;
        let duration = View::f64_le_at(cursor.take(8)?, 0)?;
        if !(duration.is_finite() && duration >= 0.0) {
            return None;
        }
        if form.second_epoch {
            cursor.word()?;
        }
        cursor.reference()??;
        if form.marker && cursor.take(1)? != [1] {
            return None;
        }
        let &[no_result @ (0 | 1), 0 | 1] = cursor.take(2)? else {
            return None;
        };
        cursor.reference()??;
        cursor.reference()?;
        cursor.zeros(1)?;
        (cursor.at == bytes.len()).then_some(Self {
            state,
            previous_state,
            associated,
            no_result: no_result == 1,
        })
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(count)?;
        let taken = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    fn zeros(&mut self, count: usize) -> Option<()> {
        self.take(count)?
            .iter()
            .all(|byte| *byte == 0)
            .then_some(())
    }

    fn word(&mut self) -> Option<u32> {
        View::u32_le_at(self.take(4)?, 0)
    }

    /// A history-state identity, `None` in it for null.
    fn state(&mut self) -> Option<Option<u32>> {
        let state = self.word()?;
        Some((state != u32::MAX).then_some(state))
    }

    fn text(&mut self, units: std::ops::RangeInclusive<usize>) -> Option<String> {
        let (text, end) = lp_utf16_bounded(self.bytes, self.at, units)?;
        self.at = end;
        (!text.chars().any(char::is_control)).then_some(text)
    }

    /// A nullable reference to a record of the segment.
    fn reference(&mut self) -> Option<Option<u64>> {
        match take_reference(self.bytes, &mut self.at)? {
            Reference::Null => Some(None),
            Reference::Local { target, .. } => (target != 0).then_some(Some(target)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
