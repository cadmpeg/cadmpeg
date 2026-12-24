// SPDX-License-Identifier: Apache-2.0
//! The `Base Feature` scope that the tail of a paste object links
//! (f3d.md §3.1, "A paste or body-to-component timeline object").

use std::collections::HashSet;

use cadmpeg_core::decode::{bounded_len, View};

use super::{ItemTails, KIND_UNITS, LOCAL_REFERENCE_LEN, RESULTS_TYPE_GUID, STATE_LEN};
use crate::bytes::{lp_utf16_bounded_view_no_control, take_reference};
use crate::design::decode::scopes::base_feature::PASTE_BODIES_TYPE_GUID;
use crate::design::decode::scopes::parameter_scope::{family, tail_label};
use crate::layout::named_parameter_scope_tail as tail;
use crate::records::entity_header::{DesignFeatureTimeline, DesignTimelinePaste};
use crate::records::feature::scope::DesignFeatureKind;

impl ItemTails<'_> {
    /// Each paste object of `timeline` whose tail links one `Base Feature`
    /// scope that no other of them links and that is no item of the timeline,
    /// in item order.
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
        let mut linked = HashSet::new();
        let mut shared = pastes
            .iter()
            .map(|paste| paste.scope_record_index)
            .filter(|scope| !linked.insert(*scope))
            .collect::<HashSet<_>>();
        shared.extend(items.iter().map(|item| item.value));
        pastes.retain(|paste| !shared.contains(&paste.scope_record_index));
        pastes
    }

    /// The one `Base Feature` scope among the associated references of the
    /// tail of `item`, whose first one names the item. A record in which two
    /// tails fit links none.
    fn linked_base_feature(&self, item: u64) -> Option<u64> {
        let (start, end) = *self.frames.get(&item)?;
        let record = self.bytes.get(start..end)?;
        let mut tails = (0..record.len())
            .filter(|at| View::u32_le_at(record, *at) == Some(u32::MAX))
            .filter_map(|at| self.associated(record, at + STATE_LEN));
        let associated = tails.next().filter(|_| tails.next().is_none())?;
        let (own, others) = associated.split_first()?;
        let mut scopes = others.iter().copied().filter(|other| self.is_base(*other));
        let scope = scopes.next().filter(|_| scopes.next().is_none())?;
        (*own == item).then_some(scope)
    }

    /// The associated references of the tail that follows the LP-UTF16 kind
    /// at `kind_at` in `record`: a counted run before the three state bytes
    /// and the tracked-results reference. A tail with a nonzero state byte
    /// states no current result, and gives none.
    fn associated(&self, record: &[u8], kind_at: usize) -> Option<Vec<u64>> {
        let (_, kind_end) = lp_utf16_bounded_view_no_control(record, kind_at, 1..=KIND_UNITS)?;
        let label_at = kind_end.checked_add(tail::LABEL_LENGTH)?;
        let count_at = if View::u32_le_at(record, label_at)? == 0 {
            let unlabeled = View::u32_le_at(record, kind_end)? != 0
                && View::u32_le_at(record, kind_end.checked_add(tail::ZERO_WORD)?)? == 0;
            unlabeled.then_some(kind_end.checked_add(tail::ASSOCIATED_COUNT)?)?
        } else {
            kind_end.checked_add(tail_label(record, kind_end)?.1)?
        };
        let mut cursor = count_at.checked_add(4)?;
        let count = bounded_len(
            u64::from(View::u32_le_at(record, count_at)?),
            LOCAL_REFERENCE_LEN,
            record.len().checked_sub(cursor)?,
        )?;
        let mut associated = Vec::new();
        for _ in 0..count {
            associated.push(self.local(record, &mut cursor)?);
        }
        let state = cursor;
        cursor = cursor.checked_add(tail::FIRST_REFERENCE - tail::STATE_BYTES)?;
        (record.get(state..cursor)? == [0; tail::FIRST_REFERENCE - tail::STATE_BYTES])
            .then_some(())?;
        let results = self.local(record, &mut cursor)?;
        self.registers(results, RESULTS_TYPE_GUID)
            .then_some(associated)
    }

    /// The target of the same-segment reference at `at`, whose registered
    /// type an inline type GUID repeats.
    fn local(&self, record: &[u8], at: &mut usize) -> Option<u64> {
        let (target, inline) = take_reference(record, at)?.into_local()?;
        inline
            .is_none_or(|guid| self.registers(target, guid))
            .then_some(target)
    }

    fn is_base(&self, target: u64) -> bool {
        self.types.get(&target).is_some_and(|registered| {
            registered
                .iter()
                .any(|guid| family::from_type_guid(guid) == Some(DesignFeatureKind::BaseFeature))
        })
    }
}

#[cfg(test)]
mod tests;
