// SPDX-License-Identifier: Apache-2.0
//! The feature item tail that ends the record of a timeline item
//! (f3d.md §3.1, "Feature item tail"), read from the end of the record.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_f3d_native::bytes::Utf16Controls;
use std::collections::HashMap;

use cadmpeg_core::decode::View;

use crate::design::decode::parameters::PARAMETER_OWNER_TYPE_GUID;
use crate::layout::named_parameter_scope_tail as tail;
use crate::metastream::{primary_record_frames, MetaStream, RegisteredTypes};
use cadmpeg_f3d_native::bytes::{lp_utf16_bounded_view, take_reference, TYPED_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::records::body_ownership::roster::OWNER_GUID;
use cadmpeg_f3d_native::records::entity_header::{DesignFeatureTimeline, DesignTimelineItemTail};
use cadmpeg_f3d_native::records::feature::derived_base::CONTEXT_TYPE_GUID;
use cadmpeg_f3d_native::records::feature::scope::DesignScopeTailFlags;

mod closing;
mod paste;
mod pin;

use closing::TailReference;
pub(in crate::design::decode) use closing::{associated_count_at, reference, ClosingForm};

const RESULTS_TYPE_GUID: &str = crate::design::registrations::TRACKED_RESULTS_TABLE.guid;
const COMPANION_TYPE_GUID: &str = "5FBE538E-139B-46D4-BCAF-CC796D1E1F78";
const TIMESTAMPS_TYPE_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
const LOCAL_REFERENCE_LEN: usize = 11;
const STATE_LEN: usize = 4;
const CONTEXT_KIND: &str = "DerivedContext";
const KIND_UNITS: usize = 256;

pub(super) struct ItemTails<'a> {
    bytes: &'a [u8],
    types: &'a RegisteredTypes<'a>,
    frames: HashMap<u64, (usize, usize)>,
}

impl<'a> ItemTails<'a> {
    pub(super) fn new(meta: &MetaStream, bytes: &'a [u8], types: &'a RegisteredTypes<'a>) -> Self {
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

    fn context_links_nothing(&self, item: u64, state: u64) -> bool {
        const ASSOCIATED_COUNT_BACK: usize = tail::STATE_BYTES - tail::ASSOCIATED_COUNT;
        let Some(&(start, _)) = self.frames.get(&item) else {
            return false;
        };
        let Some(count) = usize::try_from(state)
            .ok()
            .and_then(|state| state.checked_sub(ASSOCIATED_COUNT_BACK))
        else {
            return false;
        };
        View::u32_le_at(self.bytes, count) == Some(0)
            && (start..count)
                .filter(|at| View::u32_le_at(self.bytes, *at) == Some(u32::MAX))
                .filter_map(|at| {
                    let kind = at.checked_add(STATE_LEN)?;
                    lp_utf16_bounded_view(self.bytes, kind, 1..=KIND_UNITS, Utf16Controls::Reject)
                })
                .any(|(kind, kind_end)| {
                    kind.chars().eq(CONTEXT_KIND.chars())
                        && associated_count_at(self.bytes, kind_end) == Some(count)
                })
    }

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

    fn flags(&self, item: u64) -> Option<(DesignScopeTailFlags, usize)> {
        let (start, end) = *self.frames.get(&item)?;
        let bytes = self.bytes.get(..end)?;
        let mut fits = ClosingForm::all()
            .flat_map(|form| {
                [LOCAL_REFERENCE_LEN, TYPED_LOCAL_REFERENCE_LEN]
                    .into_iter()
                    .flat_map(move |rlen| [1_usize, rlen].map(move |own| (form, rlen, own)))
            })
            .filter_map(|(form, rlen, own)| {
                let length = form.length(rlen)?.checked_add(own)?.checked_add(1)?;
                let slot = end.checked_sub(length)?;
                let closing = form.read(bytes, slot)?;
                let own = closing.own(bytes).ok()?;
                (self.refers(closing.timestamps, TIMESTAMPS_TYPE_GUID)
                    && self.refers(closing.companion, COMPANION_TYPE_GUID)
                    && closing
                        .middle
                        .is_none_or(|middle| self.refers(middle, OWNER_GUID))
                    && own.is_none_or(|own| u64::from(own.record.value) == item))
                .then_some(())?;
                let results = slot.checked_sub(rlen)?;
                self.names(results, rlen, RESULTS_TYPE_GUID)?;
                let state = results.checked_sub(3).filter(|state| *state > start)?;
                let flags = DesignScopeTailFlags::read(bytes, state, closing.flags)?;
                Some((flags, closing.preceding))
            });
        fits.next().filter(|_| fits.next().is_none())
    }

    fn refers(&self, reference: TailReference<'_>, type_guid: &str) -> bool {
        let target = u64::from(reference.record.value);
        self.registers(target, type_guid)
            && reference
                .inline_type
                .is_none_or(|guid| self.registers(target, guid))
    }

    /// Whether a local reference of `len` bytes at `at` names a record of type
    /// `type_guid`.
    fn names(&self, mut at: usize, len: usize, type_guid: &str) -> Option<()> {
        let end = at.checked_add(len)?;
        let (target, inline_type) = take_reference(self.bytes, &mut at)?.into_local()?;
        (at == end
            && self.registers(target, type_guid)
            && inline_type.is_none_or(|guid| self.registers(target, guid)))
        .then_some(())
    }

    fn registers(&self, record: u64, type_guid: &str) -> bool {
        self.types.has(record, type_guid)
    }
}

fn reference_table(record: &[u8], at: usize) -> Option<Vec<u64>> {
    let count = usize::try_from(View::u32_le_at(record, at)?).ok()?;
    let mut cursor = at.checked_add(4)?;
    let room = record.len().checked_sub(cursor)?;
    (count != 0 && count <= room / LOCAL_REFERENCE_LEN).then_some(())?;
    let mut targets = Vec::new();
    for _ in 0..count {
        targets.push(take_reference(record, &mut cursor)?.into_local()?.0);
    }
    lp_utf16_bounded_view(
        record,
        cursor.checked_add(STATE_LEN)?,
        1..=KIND_UNITS,
        Utf16Controls::Reject,
    )?;
    Some(targets)
}

#[cfg(test)]
mod tests;
