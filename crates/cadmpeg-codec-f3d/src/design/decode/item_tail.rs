// SPDX-License-Identifier: Apache-2.0
//! The feature item tail that ends the record of a timeline item
//! (f3d.md §3.1, "Feature item tail"), read from the end of the record.

use std::collections::HashMap;

use cadmpeg_core::decode::{u64_from_index, View};

use crate::bytes::{lp_utf16_bounded_view_no_control, take_reference, Reference};
use crate::design::decode::parameters::PARAMETER_OWNER_TYPE_GUID;
use crate::design::decode::scopes::parameter_scope::tail_label;
use crate::layout::named_parameter_scope_tail as tail;
use crate::metastream::{primary_record_frames, MetaStream};
use crate::records::body_ownership::roster::OWNER_GUID;
use crate::records::entity_header::{DesignFeatureTimeline, DesignTimelineItemTail};
use crate::records::feature::derived_base::CONTEXT_TYPE_GUID;
use crate::records::feature::scope::DesignScopeTailFlags;

mod paste;
mod pin;

const RESULTS_TYPE_GUID: &str = "B7F34D7B-DAC4-41A5-B67D-D672537C3BFA";
const COMPANION_TYPE_GUID: &str = "5FBE538E-139B-46D4-BCAF-CC796D1E1F78";
const TIMESTAMPS_TYPE_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
const LOCAL_REFERENCE_LEN: usize = 11;
/// The preceding history state, the evaluation epoch and the duration.
const ONE_EPOCH: usize = 4 + 4 + 8;
/// The history-state identity between the ordered reference table and the kind.
const STATE_LEN: usize = 4;
/// The kind of the context of a derive.
const CONTEXT_KIND: &str = "DerivedContext";
/// The most code units of a kind.
const KIND_UNITS: usize = 256;
/// `ONE_EPOCH` and the second evaluation epoch.
const TWO_EPOCHS: usize = ONE_EPOCH + 4;

/// The part of a tail between its tracked-results and companion references.
#[derive(Clone, Copy)]
struct ResultsForm {
    /// The length of the slot after the results: a null byte, a reference to
    /// an owner record, or omitted.
    slot: usize,
    preceding_to_companion: usize,
}

const RESULTS_FORMS: [ResultsForm; 4] = [
    ResultsForm {
        slot: 1,
        preceding_to_companion: TWO_EPOCHS,
    },
    ResultsForm {
        slot: LOCAL_REFERENCE_LEN,
        preceding_to_companion: TWO_EPOCHS,
    },
    ResultsForm {
        slot: 0,
        preceding_to_companion: TWO_EPOCHS,
    },
    ResultsForm {
        slot: 0,
        preceding_to_companion: ONE_EPOCH,
    },
];

/// The item records of one Design stream.
pub(super) struct ItemTails<'a> {
    bytes: &'a [u8],
    types: &'a HashMap<u64, Vec<&'a str>>,
    /// The start and the member end of each primary record.
    frames: HashMap<u64, (usize, usize)>,
}

impl<'a> ItemTails<'a> {
    /// The items of the stream `bytes` that `meta` indexes. An index whose
    /// records have no extents gives no item a state.
    pub(super) fn new(
        meta: &MetaStream,
        bytes: &'a [u8],
        types: &'a HashMap<u64, Vec<&'a str>>,
    ) -> Self {
        Self {
            bytes,
            types,
            frames: primary_record_frames(meta, bytes.len())
                .unwrap_or_default()
                .into_iter()
                .map(|frame| (frame.entity_id, (frame.start, frame.member_end)))
                .collect(),
        }
    }

    /// The stored state of each item of `timeline` whose record ends with an
    /// item tail, in item order.
    pub(super) fn of(&self, timeline: &DesignFeatureTimeline) -> Vec<DesignTimelineItemTail> {
        timeline
            .frame()
            .items()
            .iter()
            .filter_map(|item| {
                let (flags, preceding) = self.flags(item.value)?;
                Some(DesignTimelineItemTail {
                    record_index: item.value,
                    flags,
                    parameter_owner_record_indices: self.parameter_owners(item.value),
                    unlinked_derive: self.registers(item.value, CONTEXT_TYPE_GUID)
                        && View::u32_le_at(self.bytes, preceding) == Some(u32::MAX)
                        && self.context_links_nothing(item.value, flags.state_offset),
                })
            })
            .collect()
    }

    /// Whether the associated-reference list before the state bytes at
    /// `state` of the derive context `item` is empty: a null history-state
    /// identity, the kind, the ordinal, the zero word, the label, and a zero
    /// count.
    fn context_links_nothing(&self, item: u64, state: u64) -> bool {
        let Some(&(start, _)) = self.frames.get(&item) else {
            return false;
        };
        let Some(count) = usize::try_from(state)
            .ok()
            .and_then(|state| state.checked_sub(tail::STATE_BYTES - tail::ASSOCIATED_COUNT))
        else {
            return false;
        };
        View::u32_le_at(self.bytes, count) == Some(0)
            && (start..count)
                .filter(|at| View::u32_le_at(self.bytes, *at) == Some(u32::MAX))
                .filter_map(|at| {
                    let kind = at.checked_add(STATE_LEN)?;
                    lp_utf16_bounded_view_no_control(self.bytes, kind, 1..=KIND_UNITS)
                })
                .any(|(kind, kind_end)| {
                    kind.chars().eq(CONTEXT_KIND.chars()) && self.count_at(kind_end) == Some(count)
                })
    }

    /// The offset of the associated count in the tail after the kind that
    /// ends at `kind_end`.
    fn count_at(&self, kind_end: usize) -> Option<usize> {
        if let Some((_, label_end)) = tail_label(self.bytes, kind_end) {
            return kind_end.checked_add(label_end);
        }
        let word = |field: usize| View::u32_le_at(self.bytes, kind_end.checked_add(field)?);
        (word(0)? != 0 && word(tail::ZERO_WORD)? == 0 && word(tail::LABEL_LENGTH)? == 0)
            .then(|| kind_end.checked_add(tail::ASSOCIATED_COUNT))?
    }

    /// The parameter owners that the ordered reference table of `item` names:
    /// a u32 count and that many references, before a history-state identity
    /// and an LP-UTF16 kind. A record with several tables that name an owner
    /// states none.
    fn parameter_owners(&self, item: u64) -> Vec<u64> {
        let Some(record) = self
            .frames
            .get(&item)
            .and_then(|(start, end)| self.bytes.get(*start..*end))
        else {
            return Vec::new();
        };
        let mut tables = (0..record.len())
            .filter_map(|at| reference_table(record, at))
            .map(|table| {
                table
                    .into_iter()
                    .filter(|target| self.registers(*target, PARAMETER_OWNER_TYPE_GUID))
                    .collect::<Vec<_>>()
            })
            .filter(|owners| !owners.is_empty());
        match (tables.next(), tables.next()) {
            (Some(owners), None) => owners,
            _ => Vec::new(),
        }
    }

    /// The state of the only tail form that fits the end of the record, and
    /// the offset of its preceding history-state identity. A record that fits
    /// two forms states nothing.
    fn flags(&self, item: u64) -> Option<(DesignScopeTailFlags, usize)> {
        let (start, end) = *self.frames.get(&item)?;
        let mut state = None;
        for slot in [1, LOCAL_REFERENCE_LEN] {
            let Some(lanes) = self.lanes(item, end, slot) else {
                continue;
            };
            let Some(companion) = self.companion(lanes) else {
                continue;
            };
            for form in RESULTS_FORMS {
                let Some(fitting) = self.state(start, lanes, companion, form) else {
                    continue;
                };
                if state.replace(fitting).is_some() {
                    return None;
                }
            }
        }
        state
    }

    /// The offset of the no-result flag in a record of `item` that ends at
    /// `end` with a last slot of `slot` bytes: null, or a reference to the item.
    fn lanes(&self, item: u64, end: usize, slot: usize) -> Option<usize> {
        let timestamps = end.checked_sub(1 + slot + LOCAL_REFERENCE_LEN)?;
        self.names(timestamps, TIMESTAMPS_TYPE_GUID)?;
        let mut at = timestamps + LOCAL_REFERENCE_LEN;
        let own = match take_reference(self.bytes, &mut at)? {
            Reference::Null => true,
            reference => reference.into_local()?.0 == item,
        };
        (own && at + 1 == end && self.bytes.get(at) == Some(&0)).then_some(())?;
        timestamps.checked_sub(2)
    }

    /// The offset of the companion reference before the flags at `lanes`. The
    /// 78-byte tail stores a one between the two.
    fn companion(&self, lanes: usize) -> Option<usize> {
        [1, 0].into_iter().find_map(|one| {
            let companion = lanes.checked_sub(one + LOCAL_REFERENCE_LEN)?;
            (one == 0 || self.bytes.get(lanes - 1) == Some(&1)).then_some(())?;
            self.names(companion, COMPANION_TYPE_GUID)?;
            Some(companion)
        })
    }

    /// The state of a tail of `form` with its companion reference at
    /// `companion` and its no-result flag at `lanes`, and the offset of its
    /// preceding history-state identity.
    fn state(
        &self,
        start: usize,
        lanes: usize,
        companion: usize,
        form: ResultsForm,
    ) -> Option<(DesignScopeTailFlags, usize)> {
        let preceding = companion.checked_sub(form.preceding_to_companion)?;
        let slot = preceding.checked_sub(form.slot)?;
        match form.slot {
            0 => {}
            1 => (self.bytes.get(slot) == Some(&0)).then_some(())?,
            _ => self.names(slot, OWNER_GUID)?,
        }
        let results = slot.checked_sub(LOCAL_REFERENCE_LEN)?;
        self.names(results, RESULTS_TYPE_GUID)?;
        let state = results.checked_sub(3).filter(|state| *state > start)?;
        let stored: [u8; 3] = self.bytes.get(state..state + 3)?.try_into().ok()?;
        let bit = |at: usize| match self.bytes.get(at)? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        let no_result = bit(lanes)?;
        if !no_result && stored != [0; 3] {
            return None;
        }
        let flags = DesignScopeTailFlags {
            suppression: [stored[0] != 0, stored[1] != 0],
            unevaluated: stored[2] != 0,
            wide_state: stored
                .iter()
                .any(|byte| *byte > 1)
                .then_some(cadmpeg_ir::native::bytes::NativeBytes::new(stored)),
            state_offset: u64_from_index(state),
            no_result,
            rolled_back: bit(lanes + 1)?,
            no_result_offset: u64_from_index(lanes),
            envelope_offset: None,
        };
        Some((flags, preceding))
    }

    /// Whether an eleven-byte local reference at `at` names a record of type
    /// `type_guid`.
    fn names(&self, mut at: usize, type_guid: &str) -> Option<()> {
        let end = at.checked_add(LOCAL_REFERENCE_LEN)?;
        let target = take_reference(self.bytes, &mut at)?.into_local()?.0;
        (at == end && self.registers(target, type_guid)).then_some(())
    }

    /// Whether the type table registers `record` with `type_guid`.
    fn registers(&self, record: u64, type_guid: &str) -> bool {
        self.types.get(&record).is_some_and(|registered| {
            registered
                .iter()
                .any(|registered| registered.eq_ignore_ascii_case(type_guid))
        })
    }
}

/// The local references of the ordered reference table whose count is at
/// `at`: a u32 count, that many references, a history-state identity, and an
/// LP-UTF16 kind.
fn reference_table(record: &[u8], at: usize) -> Option<Vec<u64>> {
    let count = usize::try_from(View::u32_le_at(record, at)?).ok()?;
    let mut cursor = at.checked_add(4)?;
    let room = record.len().checked_sub(cursor)?;
    (count != 0 && count <= room / LOCAL_REFERENCE_LEN).then_some(())?;
    let mut targets = Vec::new();
    for _ in 0..count {
        targets.push(take_reference(record, &mut cursor)?.into_local()?.0);
    }
    lp_utf16_bounded_view_no_control(record, cursor.checked_add(STATE_LEN)?, 1..=KIND_UNITS)?;
    Some(targets)
}

#[cfg(test)]
mod tests;
