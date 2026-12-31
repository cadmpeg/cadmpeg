// SPDX-License-Identifier: Apache-2.0
//! The occurrence that a pin names (f3d.md §3.1, "Occurrence pins").

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_f3d_native::bytes::empty_prologue_end;
use std::collections::HashSet;

use cadmpeg_core::decode::View;

use super::ItemTails;
use crate::design::assembly::OPERAND_PATH_LOCATOR_TYPE_GUID;
use crate::design::decode::occurrence_path::{
    parse_path_keys, parse_wrapper_path, PATH_WRAPPER_TYPE_GUID, PATH_WRAPPER_VERSION,
    TYPED_OCCURRENCE_PATH_VERSION,
};
use crate::design::decode::scopes::shared_frames::zero_run_end;
use crate::layout::{occurrence_pin_locator_tail as locator_tail, occurrence_pin_prefix as prefix};
use crate::loss::F3dLossCode;
use crate::metastream::MetaStream;
use cadmpeg_f3d_native::bytes::local_reference_target;
use cadmpeg_f3d_native::records::entity_header::{
    DesignFeatureTimeline, DesignTimelinePin, SegmentTypeData, PIN_TYPE_GUID,
};
use cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey;
use cadmpeg_ir::report::loss::LossNote;

const PIN_TYPE_VERSION: u32 = 1;

impl ItemTails<'_> {
    pub(in crate::design::decode) fn pins(
        &self,
        meta: &MetaStream,
        timeline: &DesignFeatureTimeline,
        losses: &mut Vec<LossNote>,
    ) -> Vec<DesignTimelinePin> {
        let pins = meta
            .entities_matching(|registered| {
                registered.version == PIN_TYPE_VERSION && registered.is_type(PIN_TYPE_GUID)
            })
            .collect::<HashSet<u64>>();
        timeline
            .frame()
            .items()
            .iter()
            .filter(|item| pins.contains(&item.value))
            .filter_map(|item| match self.pinned_path(item.value, &meta.types)? {
                Ok(occurrence_keys) => Some(DesignTimelinePin {
                    record_index: item.value,
                    occurrence_keys,
                }),
                Err(path) => {
                    losses.push(F3dLossCode::FeatureOccurrencePathUnresolved.note(format!(
                        "Timeline {}: path record {path} is not read; the occurrence that pin record {} fixes is not stated",
                        timeline.id(),
                        item.value
                    )));
                    None
                }
            })
            .collect()
    }

    /// The occurrence keys that `pin` names, or the path record that is not
    /// read.
    fn pinned_path(
        &self,
        pin: u64,
        types: &[SegmentTypeData],
    ) -> Option<Result<Vec<DesignOccurrenceKey>, u32>> {
        const BASE_PROLOGUE_LEN: usize = prefix::EXTENSION + 1;
        const ZERO_TAIL_LEN: usize = locator_tail::LEN - locator_tail::ZERO_TAIL;
        let record = self.record(pin)?;
        let shift = empty_prologue_end(record, 0)?.checked_sub(BASE_PROLOGUE_LEN)?;
        if record.get(prefix::MARKER.checked_add(shift)?) != Some(&prefix::MARKER_VALUE) {
            return None;
        }
        let locator = self.typed(
            local_reference_target(record, prefix::LOCATOR_REFERENCE.checked_add(shift)?, false)?,
            OPERAND_PATH_LOCATOR_TYPE_GUID,
            None,
            types,
        )?;
        let tail = locator.get(locator.len().checked_sub(locator_tail::LEN)?..)?;
        if local_reference_target(tail, locator_tail::PIN_BACKLINK, false).map(u64::from)
            != Some(pin)
            || View::u32_le_at(tail, locator_tail::PATH_COUNT)? != 1
        {
            return None;
        }
        zero_run_end(tail, locator_tail::ZERO_TAIL, ZERO_TAIL_LEN)?;
        let holder = self.typed(
            local_reference_target(tail, locator_tail::WRAPPER_REFERENCE, false)?,
            PATH_WRAPPER_TYPE_GUID,
            Some(PATH_WRAPPER_VERSION),
            types,
        )?;
        let path_index = parse_wrapper_path(holder)?;
        let path = self.typed(
            path_index,
            TYPED_OCCURRENCE_PATH_TYPE_GUID,
            Some(TYPED_OCCURRENCE_PATH_VERSION),
            types,
        )?;
        Some(
            parse_path_keys(path)
                .map(|(keys, _)| keys)
                .ok_or(path_index),
        )
    }

    fn record(&self, index: u64) -> Option<&[u8]> {
        let (start, end) = *self.frames.get(&index)?;
        self.bytes.get(start..end)
    }

    fn typed(
        &self,
        index: u32,
        type_guid: &str,
        expected_version: Option<u32>,
        types: &[SegmentTypeData],
    ) -> Option<&[u8]> {
        let index = u64::from(index);
        self.types.has(index, type_guid).then_some(())?;
        if let Some(expected) = expected_version {
            let (_, row) = crate::metastream::sole_row(types.iter().enumerate(), index)?;
            (row.version == expected).then_some(())?;
        }
        self.record(index)
    }
}

#[cfg(test)]
mod tests;
