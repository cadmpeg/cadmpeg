// SPDX-License-Identifier: Apache-2.0
//! The occurrence that a pin names (f3d.md §3.1, "Occurrence pins").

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
use crate::metastream::MetaStream;
use cadmpeg_f3d_native::bytes::local_reference_target;
use cadmpeg_f3d_native::records::entity_header::{
    DesignFeatureTimeline, DesignTimelinePin, PIN_TYPE_GUID,
};
use cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey;

const PIN_TYPE_VERSION: u32 = 1;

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
                registered.version == PIN_TYPE_VERSION && registered.is_type(PIN_TYPE_GUID)
            })
            .flat_map(|registered| registered.entities.values().copied())
            .collect::<HashSet<u64>>();
        let versions = crate::metastream::sole_types(meta.types.iter())
            .into_iter()
            .map(|(entity, row)| (entity, row.version))
            .collect();
        timeline
            .frame()
            .items()
            .iter()
            .filter(|item| pins.contains(&item.value))
            .filter_map(|item| {
                Some(DesignTimelinePin {
                    record_index: item.value,
                    occurrence_keys: self.pinned_path(item.value, &versions)?,
                })
            })
            .collect()
    }

    fn pinned_path(
        &self,
        pin: u64,
        versions: &std::collections::HashMap<u64, u32>,
    ) -> Option<Vec<DesignOccurrenceKey>> {
        let record = self.record(pin)?;
        let shift = empty_prologue_end(record, 0)? - (prefix::EXTENSION + 1);
        if record.get(prefix::MARKER + shift) != Some(&prefix::MARKER_VALUE) {
            return None;
        }
        let locator = self.typed(
            local_reference_target(record, prefix::LOCATOR_REFERENCE + shift, false)?,
            OPERAND_PATH_LOCATOR_TYPE_GUID,
            None,
            versions,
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
            PATH_WRAPPER_TYPE_GUID,
            Some(PATH_WRAPPER_VERSION),
            versions,
        )?;
        let path_index = parse_wrapper_path(holder)?;
        let path = self.typed(
            path_index,
            TYPED_OCCURRENCE_PATH_TYPE_GUID,
            Some(TYPED_OCCURRENCE_PATH_VERSION),
            versions,
        )?;
        parse_path_keys(path).map(|(keys, _)| keys)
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
        versions: &std::collections::HashMap<u64, u32>,
    ) -> Option<&[u8]> {
        let index = u64::from(index);
        self.types.has(index, type_guid).then_some(())?;
        if let Some(expected) = expected_version {
            (versions.get(&index).copied() == Some(expected)).then_some(())?;
        }
        self.record(index)
    }
}

#[cfg(test)]
mod tests;
