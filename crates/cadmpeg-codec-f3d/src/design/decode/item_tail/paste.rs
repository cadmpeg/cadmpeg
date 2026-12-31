// SPDX-License-Identifier: Apache-2.0
//! The `Base Feature` scope that the tail of a paste object links
//! (f3d.md §3.1, "A paste or body-to-component timeline object").

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{bounded_len, unique_keys, View};
use cadmpeg_f3d_native::bytes::Utf16Controls;

use super::{
    associated_count_at, reference, ClosingForm, ItemTails, COMPANION_TYPE_GUID, KIND_UNITS,
    LOCAL_REFERENCE_LEN, OWNER_GUID, RESULTS_TYPE_GUID, STATE_LEN, TIMESTAMPS_TYPE_GUID,
};
use crate::design::decode::scopes::base_feature::PASTE_BODIES_TYPE_GUID;
use crate::design::decode::scopes::parameter_scope::family;
use crate::layout::named_parameter_scope_tail as tail;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded_view;
use cadmpeg_f3d_native::records::entity_header::{DesignFeatureTimeline, DesignTimelinePaste};
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;

impl ItemTails<'_> {
    pub(in crate::design::decode) fn pastes(
        &self,
        timeline: &DesignFeatureTimeline,
    ) -> Vec<DesignTimelinePaste> {
        let items = timeline.frame().items();
        let mut pastes = items
            .iter()
            .filter(|item| self.registers(item.value, PASTE_BODIES_TYPE_GUID))
            .filter_map(|item| {
                Some(DesignTimelinePaste {
                    record_index: item.value,
                    scope_record_index: self.linked_base_feature(item.value)?,
                })
            })
            .collect::<Vec<_>>();
        let mut unshared = unique_keys(pastes.iter().map(|paste| paste.scope_record_index));
        for item in items {
            unshared.remove(&item.value);
        }
        pastes.retain(|paste| unshared.contains(&paste.scope_record_index));
        pastes
    }

    fn linked_base_feature(&self, item: u64) -> Option<u64> {
        let (start, end) = *self.frames.get(&item)?;
        let record = self.bytes.get(start..end)?;
        let mut tails = (0..record.len())
            .filter(|at| View::u32_le_at(record, *at) == Some(u32::MAX))
            .filter_map(|at| self.associated(item, record, at.checked_add(STATE_LEN)?));
        let associated = tails.next().filter(|_| tails.next().is_none())?;
        let (own, others) = associated.split_first()?;
        let mut scopes = others.iter().copied().filter(|other| self.is_base(*other));
        let scope = scopes.next().filter(|_| scopes.next().is_none())?;
        (*own == item).then_some(scope)
    }

    fn associated(&self, item: u64, record: &[u8], kind_at: usize) -> Option<Vec<u64>> {
        const ZERO_RUN_LEN: usize = tail::FIRST_REFERENCE - tail::STATE_BYTES;
        let (_, kind_end) =
            lp_utf16_bounded_view(record, kind_at, 1..=KIND_UNITS, Utf16Controls::Reject)?;
        let count_at = associated_count_at(record, kind_end)?;
        let mut cursor = count_at.checked_add(4)?;
        let count = bounded_len(
            u64::from(View::u32_le_at(record, count_at)?),
            LOCAL_REFERENCE_LEN,
            record.len().checked_sub(cursor)?,
        )?;
        let mut associated = Vec::new();
        for _ in 0..count {
            let member = reference(record, &mut cursor)?;
            let target = u64::from(member.record.value);
            member
                .inline_type
                .is_none_or(|guid| self.registers(target, guid))
                .then_some(())?;
            associated.push(target);
        }
        let state = cursor;
        cursor = cursor.checked_add(ZERO_RUN_LEN)?;
        (record.get(state..cursor)? == [0; ZERO_RUN_LEN]).then_some(())?;
        let results = reference(record, &mut cursor)?;
        self.refers(results, RESULTS_TYPE_GUID).then_some(())?;
        let mut flags = ClosingForm::all().filter_map(|form| {
            let closing = form.read(record, cursor)?;
            let own = closing.own(record).ok()?;
            (self.refers(closing.companion, COMPANION_TYPE_GUID)
                && self.refers(closing.timestamps, TIMESTAMPS_TYPE_GUID)
                && closing
                    .middle
                    .is_none_or(|middle| self.refers(middle, OWNER_GUID))
                && own.is_none_or(|own| u64::from(own.record.value) == item))
            .then(|| record.get(closing.flags) == Some(&1))
        });
        (flags.next() == Some(false) && flags.next().is_none()).then_some(associated)
    }

    fn is_base(&self, target: u64) -> bool {
        self.types
            .of(target)
            .iter()
            .any(|guid| family::from_type_guid(guid) == Some(DesignFeatureKind::BaseFeature))
    }
}

#[cfg(test)]
mod tests;
