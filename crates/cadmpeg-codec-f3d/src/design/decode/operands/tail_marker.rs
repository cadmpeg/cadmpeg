// SPDX-License-Identifier: Apache-2.0
//! The status record that the tail of an operand record names.
//!
//! The status record of operand record `N` is record `N + 2`, or a separate
//! record after the operand. The nested record of an operand with a separate
//! status record is `N + 2` instead of `N + 3`.

use crate::bytes::take_reference;
use crate::design::decode::component_properties::skip_block_property;
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::layout::{
    indexed_design_record_header as indexed_header, operand_status_record_prefix as status_record,
};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;

/// Length of an untyped marked record reference.
const REFERENCE_LEN: usize = 11;

/// Distance from an operand record to its nested record when the status record
/// is record `N + 2`.
pub(super) const NESTED_AFTER_MARKER: u32 = 3;

/// Distance from an operand record to its nested record when the status record
/// is a separate record.
pub(super) const NESTED_WITHOUT_MARKER: u32 = 2;

/// Whether `record_index` names exactly one record at or after `after`, and
/// that record has the status layout.
pub(super) fn is_following_tail_marker(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    after: usize,
) -> bool {
    let &[target] = records.offsets(record_index) else {
        return false;
    };
    target >= after && is_status_record(bytes, records, target).unwrap_or(false)
}

/// Whether the record at `start` is a prologue with an optional property
/// block, a counted reference run, and a status word, and ends there.
fn is_status_record(bytes: &[u8], records: &IndexedRecordOffsets, start: usize) -> Option<bool> {
    let body = start.checked_add(indexed_header::LEN)?;
    let frame = bytes.get(start..records.next_offset(body)?)?;
    if frame.get(status_record::ZERO_RUN_9..status_record::PROPERTY_BLOCK)? != [0; 9] {
        return None;
    }
    let mut at = status_record::LEN;
    match frame.get(status_record::PROPERTY_BLOCK)? {
        0 => {}
        1 => {
            let properties = View::u32_le_at(frame, at)?;
            at += size_of::<u32>();
            for _ in 0..properties {
                skip_block_property(frame, &mut at)?;
            }
        }
        _ => return None,
    }
    let references = View::u32_le_at(frame, at)?;
    at += size_of::<u32>();
    for _ in 0..references {
        take_reference(frame, &mut at)?.into_local()?;
    }
    View::u32_le_at(frame, at)?;
    Some(at + size_of::<u32>() == frame.len())
}

/// Distance from the operand record at `start` to its nested record.
///
/// The tail before the same-index paired header is the status reference, two
/// or three flag bytes, the reference to record `N + 1`, a zero byte, and the
/// owner reference.
pub(super) fn nested_record_delta(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    start: usize,
    record_index: u32,
) -> u32 {
    if names_separate_marker(bytes, records, start, record_index).unwrap_or(false) {
        NESTED_WITHOUT_MARKER
    } else {
        NESTED_AFTER_MARKER
    }
}

/// The records of an operand from its same-index paired header to its nested
/// record.
#[derive(Clone, Copy)]
pub(super) struct NestedRecord {
    pub(super) paired_at: usize,
    pub(super) record_index: u32,
    pub(super) at: usize,
    pub(super) separate_status: bool,
}

impl NestedRecord {
    /// Whether the recipe name at `recipe_at` lies in this nested record.
    ///
    /// A recipe prefix can hold header-shaped tokens. The next record header
    /// has the following index, or the zero entity word and the empty name that
    /// every record header stores. After an ordinary status record the readers
    /// identify the members without a recipe by their own frames.
    pub(super) fn holds_recipe(
        self,
        bytes: &[u8],
        records: &IndexedRecordOffsets,
        recipe_at: usize,
    ) -> bool {
        if !self.separate_status {
            return true;
        }
        let mut position = self.at + indexed_header::LEN;
        while let Some(header) = records
            .next_header(position)
            .filter(|header| header.offset < recipe_at)
        {
            let body = header.offset + indexed_header::LEN;
            if Some(header.record_index) == self.record_index.checked_add(1)
                || bytes.get(body..body + 8) == Some(&[0; 8])
            {
                return false;
            }
            position = header.offset + 1;
        }
        true
    }
}

/// Follow the consecutive indexed headers of the operand record at `start`.
pub(super) fn nested_record(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    start: usize,
    record_index: u32,
) -> Option<NestedRecord> {
    let paired_at =
        records.first_at_or_after(start.checked_add(indexed_header::LEN)?, record_index)?;
    let delta = nested_record_delta(bytes, records, start, record_index);
    let mut nested = NestedRecord {
        paired_at,
        record_index,
        at: paired_at,
        separate_status: delta == NESTED_WITHOUT_MARKER,
    };
    for _ in 0..delta {
        nested.record_index = nested.record_index.checked_add(1)?;
        nested.at = records.first_at_or_after(
            nested.at.checked_add(indexed_header::LEN)?,
            nested.record_index,
        )?;
    }
    Some(nested)
}

fn names_separate_marker(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    start: usize,
    record_index: u32,
) -> Option<bool> {
    let body = start.checked_add(indexed_header::LEN)?;
    let paired_at = records.first_at_or_after(body, record_index)?;
    let owner_at = paired_at.checked_sub(REFERENCE_LEN)?;
    let separator_at = owner_at.checked_sub(1)?;
    let first_nested_at = separator_at.checked_sub(REFERENCE_LEN)?;
    marked_record_reference(bytes, owner_at)?;
    if bytes.get(separator_at) != Some(&0)
        || marked_record_reference(bytes, first_nested_at) != record_index.checked_add(1)
    {
        return None;
    }
    let ordinary = record_index.checked_add(2)?;
    let after = paired_at.checked_add(indexed_header::LEN)?;
    Some([2usize, 3].into_iter().any(|flag_bytes| {
        first_nested_at
            .checked_sub(REFERENCE_LEN + flag_bytes)
            .filter(|&at| at >= body)
            .and_then(|at| marked_record_reference(bytes, at))
            .is_some_and(|marker| {
                marker > ordinary && is_following_tail_marker(bytes, records, marker, after)
            })
    }))
}

/// Distance from sketch-profile operand `record_index` at `start` to the
/// selection record that its prefix names.
pub(super) fn sketch_profile_selection_delta(
    bytes: &[u8],
    start: usize,
    record_index: u32,
) -> Option<u32> {
    marked_record_reference(bytes, start.checked_add(21)?)?
        .checked_sub(record_index)
        .filter(|delta| matches!(*delta, NESTED_WITHOUT_MARKER | NESTED_AFTER_MARKER))
}
