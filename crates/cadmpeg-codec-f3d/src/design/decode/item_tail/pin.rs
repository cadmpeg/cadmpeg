// SPDX-License-Identifier: Apache-2.0
//! The occurrence that a pin names (f3d.md §3.1, "Occurrence pins").

use std::collections::HashSet;

use cadmpeg_core::decode::View;

use super::ItemTails;
use crate::design::assembly::OPERAND_PATH_LOCATOR_TYPE_GUID;
use crate::design::decode::scopes::shared_frames::zero_run_end;
use crate::design::decode::text::{fixed_guid_end, occurrence_key_text};
use crate::layout::{
    assembly_operand_path_wrapper as wrapper, indexed_design_record_header as header,
    occurrence_pin_locator_tail as locator_tail, occurrence_pin_prefix as prefix,
};
use crate::metastream::MetaStream;
use cadmpeg_f3d_native::bytes::local_reference_target;
use cadmpeg_f3d_native::records::entity_header::{
    DesignFeatureTimeline, DesignTimelinePin, PIN_TYPE_GUID,
};
use cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey;

const PIN_TYPE_VERSION: u32 = 1;
const WRAPPER_TYPE_GUID: &str = "FF415D89-A1DB-44AC-B824-E9A772B86ED4";
const EXTENSION_WORD: usize = 4;
const PATH_ZEROS: usize = 10;
// resource-cap: MAX_PATH_KEYS = 2
const MAX_PATH_KEYS: usize = 64;

impl ItemTails<'_> {
    pub(in crate::design::decode) fn pins(
        &self,
        meta: &MetaStream,
        timeline: &DesignFeatureTimeline,
    ) -> Vec<DesignTimelinePin> {
        let pins = meta
            .types
            .iter()
            .filter(|registered| {
                registered.version == PIN_TYPE_VERSION
                    && registered
                        .type_guid
                        .as_str()
                        .eq_ignore_ascii_case(PIN_TYPE_GUID)
            })
            .flat_map(|registered| registered.entities.values().copied())
            .collect::<HashSet<u64>>();
        timeline
            .frame()
            .items()
            .iter()
            .filter(|item| pins.contains(&item.value))
            .filter_map(|item| {
                Some(DesignTimelinePin {
                    record_index: item.value,
                    occurrence_keys: self.pinned_path(item.value)?,
                })
            })
            .collect()
    }

    fn pinned_path(&self, pin: u64) -> Option<Vec<DesignOccurrenceKey>> {
        let record = self.record(pin)?;
        zero_run_end(
            record,
            prefix::ZERO_RUN_9,
            prefix::EXTENSION - prefix::ZERO_RUN_9,
        )?;
        let shift = match record.get(prefix::EXTENSION)? {
            0 => 0,
            1 if View::u32_le_at(record, prefix::EXTENSION + 1)? == 0 => EXTENSION_WORD,
            _ => return None,
        };
        if record.get(prefix::MARKER + shift) != Some(&prefix::MARKER_VALUE) {
            return None;
        }
        let locator = self.typed(
            local_reference_target(record, prefix::LOCATOR_REFERENCE + shift, false)?,
            OPERAND_PATH_LOCATOR_TYPE_GUID,
        )?;
        let tail = locator.get(locator.len().checked_sub(locator_tail::LEN)?..)?;
        if local_reference_target(tail, locator_tail::PIN_BACKLINK, false).map(u64::from)
            != Some(pin)
            || View::u32_le_at(tail, locator_tail::PATH_COUNT)? != 1
        {
            return None;
        }
        zero_run_end(
            tail,
            locator_tail::ZERO_TAIL,
            locator_tail::LEN - locator_tail::ZERO_TAIL,
        )?;
        let holder = self.typed(
            local_reference_target(tail, locator_tail::WRAPPER_REFERENCE, false)?,
            WRAPPER_TYPE_GUID,
        )?;
        if holder.len() != wrapper::LEN || View::u32_le_at(holder, wrapper::CONSTANT_ONE_WORD)? != 1
        {
            return None;
        }
        zero_run_end(
            holder,
            wrapper::ZERO_RUN_10,
            wrapper::CONSTANT_ONE_BYTE - wrapper::ZERO_RUN_10,
        )?;
        path_keys(self.typed(
            local_reference_target(holder, wrapper::PATH_REFERENCE, false)?,
            TYPED_OCCURRENCE_PATH_TYPE_GUID,
        )?)
    }

    fn record(&self, index: u64) -> Option<&[u8]> {
        let (start, end) = *self.frames.get(&index)?;
        self.bytes.get(start..end)
    }

    fn typed(&self, index: u32, type_guid: &str) -> Option<&[u8]> {
        let index = u64::from(index);
        self.types
            .get(&index)?
            .iter()
            .any(|registered| registered.eq_ignore_ascii_case(type_guid))
            .then_some(())?;
        self.record(index)
    }
}

fn path_keys(path: &[u8]) -> Option<Vec<DesignOccurrenceKey>> {
    let count_at = zero_run_end(path, header::LEN, PATH_ZEROS)?;
    let count = usize::try_from(View::u32_le_at(path, count_at)?).ok()?;
    if !(1..=MAX_PATH_KEYS).contains(&count) {
        return None;
    }
    let mut at = count_at + 4;
    let mut keys = Vec::new();
    for _ in 0..count {
        let (key, after) = occurrence_key_text(path, at).ok().flatten()?;
        keys.push(key);
        at = after;
    }
    let identities = fixed_guid_end(path, fixed_guid_end(path, at)?)?;
    (View::u32_le_at(path, identities)? == 2).then_some(keys)
}

#[cfg(test)]
mod tests;
