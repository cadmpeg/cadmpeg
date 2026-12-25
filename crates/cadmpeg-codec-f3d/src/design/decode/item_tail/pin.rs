// SPDX-License-Identifier: Apache-2.0
//! The occurrence that a pin names (f3d.md §3.1, "Occurrence pins").

use std::collections::HashSet;

use cadmpeg_core::decode::View;

use super::ItemTails;
use crate::bytes::local_reference_target;
use crate::design::assembly::OPERAND_PATH_LOCATOR_TYPE_GUID;
use crate::design::decode::text::{fixed_guid_end, occurrence_key_text};
use crate::layout::{
    assembly_operand_path_wrapper as wrapper, indexed_design_record_header as header,
    occurrence_pin_locator_tail as locator_tail, occurrence_pin_prefix as prefix,
};
use crate::metastream::MetaStream;
use crate::records::entity_header::{DesignFeatureTimeline, DesignTimelinePin, PIN_TYPE_GUID};
use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use crate::records::mesh::DesignOccurrenceKey;

const PIN_TYPE_VERSION: u32 = 1;
const WRAPPER_TYPE_GUID: &str = "FF415D89-A1DB-44AC-B824-E9A772B86ED4";
/// Bytes of the zero u32 that an extension byte of one precedes.
const EXTENSION_WORD: usize = 4;
/// Zero bytes between the indexed header of a path record and its key count.
const PATH_ZEROS: usize = 10;
// resource-cap: MAX_PATH_KEYS = 2
const MAX_PATH_KEYS: usize = 64;

impl ItemTails<'_> {
    /// Each pin of `timeline` whose occurrence path reads, in item order.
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
        zeros(record, prefix::ZERO_RUN_9, prefix::EXTENSION)?;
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
        zeros(tail, locator_tail::ZERO_TAIL, locator_tail::LEN)?;
        let holder = self.typed(
            local_reference_target(tail, locator_tail::WRAPPER_REFERENCE, false)?,
            WRAPPER_TYPE_GUID,
        )?;
        if holder.len() != wrapper::LEN || View::u32_le_at(holder, wrapper::CONSTANT_ONE_WORD)? != 1
        {
            return None;
        }
        zeros(holder, wrapper::ZERO_RUN_10, wrapper::CONSTANT_ONE_BYTE)?;
        path_keys(self.typed(
            local_reference_target(holder, wrapper::PATH_REFERENCE, false)?,
            TYPED_OCCURRENCE_PATH_TYPE_GUID,
        )?)
    }

    fn record(&self, index: u64) -> Option<&[u8]> {
        let (start, end) = *self.frames.get(&index)?;
        self.bytes.get(start..end)
    }

    /// The bytes of the record `index`, which has the type `type_guid`.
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

fn zeros(bytes: &[u8], from: usize, to: usize) -> Option<()> {
    bytes
        .get(from..to)?
        .iter()
        .all(|byte| *byte == 0)
        .then_some(())
}

/// The occurrence keys of an identity-qualified path record.
fn path_keys(path: &[u8]) -> Option<Vec<DesignOccurrenceKey>> {
    let count_at = header::LEN + PATH_ZEROS;
    zeros(path, header::LEN, count_at)?;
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
