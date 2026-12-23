// SPDX-License-Identifier: Apache-2.0
//! The feature item tail that ends the record of a timeline item
//! (f3d.md §3.1, "Feature item tail"), read from the end of the record.

use std::collections::HashMap;

use cadmpeg_core::decode::u64_from_index;

use crate::bytes::{take_reference, Reference};
use crate::metastream::{primary_record_frames, MetaStream};
use crate::records::body_ownership::roster::OWNER_GUID;
use crate::records::entity_header::{DesignFeatureTimeline, DesignTimelineItemTail};
use crate::records::feature::scope::DesignScopeTailFlags;

const RESULTS_TYPE_GUID: &str = "B7F34D7B-DAC4-41A5-B67D-D672537C3BFA";
const COMPANION_TYPE_GUID: &str = "5FBE538E-139B-46D4-BCAF-CC796D1E1F78";
const TIMESTAMPS_TYPE_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
const LOCAL_REFERENCE_LEN: usize = 11;
/// The preceding history state, the two epochs and the duration between them.
const PRECEDING_TO_COMPANION: usize = 4 + 4 + 8 + 4;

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
                Some(DesignTimelineItemTail {
                    record_index: item.value,
                    flags: self.flags(item.value)?,
                })
            })
            .collect()
    }

    fn flags(&self, item: u64) -> Option<DesignScopeTailFlags> {
        let (start, end) = *self.frames.get(&item)?;
        // The slot after the timestamps is null or names the item itself.
        [1, LOCAL_REFERENCE_LEN].into_iter().find_map(|slot| {
            let timestamps = end.checked_sub(1 + slot + LOCAL_REFERENCE_LEN)?;
            self.names(timestamps, TIMESTAMPS_TYPE_GUID)?;
            let mut at = timestamps + LOCAL_REFERENCE_LEN;
            let own = match take_reference(self.bytes, &mut at)? {
                Reference::Null => true,
                reference => reference.into_local()?.0 == item,
            };
            (own && at + 1 == end && self.bytes.get(at) == Some(&0)).then_some(())?;
            self.before(start, timestamps.checked_sub(2)?)
        })
    }

    /// The state whose no-result flag is at `lanes` in the record at `start`.
    fn before(&self, start: usize, lanes: usize) -> Option<DesignScopeTailFlags> {
        // The 78-byte tail stores a one between the companion and the flags.
        let companion = [1, 0].into_iter().find_map(|one| {
            let companion = lanes.checked_sub(one + LOCAL_REFERENCE_LEN)?;
            (one == 0 || self.bytes.get(lanes - 1) == Some(&1)).then_some(())?;
            self.names(companion, COMPANION_TYPE_GUID)?;
            Some(companion)
        })?;
        let preceding = companion.checked_sub(PRECEDING_TO_COMPANION)?;
        // The slot after the results is null, names an owner record, or is
        // omitted.
        let results = [1, LOCAL_REFERENCE_LEN, 0].into_iter().find_map(|slot| {
            let at = preceding.checked_sub(slot)?;
            match slot {
                0 => {}
                1 => (self.bytes.get(at) == Some(&0)).then_some(())?,
                _ => self.names(at, OWNER_GUID)?,
            }
            let results = at.checked_sub(LOCAL_REFERENCE_LEN)?;
            self.names(results, RESULTS_TYPE_GUID)?;
            Some(results)
        })?;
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
        Some(DesignScopeTailFlags {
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
        })
    }

    /// Whether an eleven-byte local reference at `at` names a record of type
    /// `type_guid`.
    fn names(&self, mut at: usize, type_guid: &str) -> Option<()> {
        let end = at.checked_add(LOCAL_REFERENCE_LEN)?;
        let target = take_reference(self.bytes, &mut at)?.into_local()?.0;
        (at == end
            && self
                .types
                .get(&target)?
                .iter()
                .any(|registered| registered.eq_ignore_ascii_case(type_guid)))
        .then_some(())
    }
}

#[cfg(test)]
mod tests;
