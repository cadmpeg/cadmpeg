// SPDX-License-Identifier: Apache-2.0
//! The status record that the tail of an operand record names.
//!
//! The status record of operand record `N` is record `N + 2`, or a separate
//! record after the operand. The nested record of an operand with a separate
//! status record is `N + 2` instead of `N + 3`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::decode::dimension_frames::adjacent_recipes;
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::layout::{
    indexed_design_record_header as indexed_header, operand_status_record_prefix as status_record,
    recipe_selection_v2_prefix as recipe_v2, recipe_selection_v3_prefix as recipe_v3,
};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::bytes::{take_reference, TYPED_LOCAL_REFERENCE_LEN};

const REFERENCE_LEN: usize = 11;

/// Closing reference sequence of a selection record before its paired header:
/// status reference, two- or three-byte flag separator, reference to
/// `record_index + 1`, zero byte, and owner-scope reference.
pub(in crate::design::decode) struct SelectionClose<'a> {
    pub(in crate::design::decode) status_at: usize,
    pub(in crate::design::decode) status: u32,
    pub(in crate::design::decode) separator: &'a [u8],
    pub(in crate::design::decode) owner: u32,
    pub(in crate::design::decode) paired_at: usize,
}

fn take_local_u32(bytes: &[u8], cursor: &mut usize) -> Option<u32> {
    let start = *cursor;
    let reference = take_reference(bytes, cursor)?;
    let target = u32::try_from(reference.local()?.0).ok()?;
    let width = cursor.checked_sub(start)?;
    matches!(width, REFERENCE_LEN | TYPED_LOCAL_REFERENCE_LEN).then_some(target)
}

/// Read the closing reference sequence starting at `at`.
///
/// Matches a two-byte or three-byte separator between the status reference and
/// the reference to `record_index + 1`. When `expected_paired_at` is `Some`,
/// the closing must end exactly there.
pub(in crate::design::decode) fn selection_close(
    bytes: &[u8],
    at: usize,
    record_index: u32,
    expected_paired_at: Option<usize>,
) -> Option<SelectionClose<'_>> {
    let next_index = record_index.checked_add(1)?;
    let mut after_status = at;
    let status = take_local_u32(bytes, &mut after_status)?;
    let width = after_status.checked_sub(at)?;
    for sep_len in [2usize, 3] {
        let sep_end = after_status.checked_add(sep_len)?;
        let Some(separator) = bytes.get(after_status..sep_end) else {
            continue;
        };
        let mut cursor = sep_end;
        let next_start = cursor;
        if take_local_u32(bytes, &mut cursor) != Some(next_index)
            || cursor.checked_sub(next_start) != Some(width)
        {
            continue;
        }
        if bytes.get(cursor) != Some(&0) {
            continue;
        }
        let Some(next) = cursor.checked_add(1_usize) else {
            continue;
        };
        cursor = next;
        let owner_start = cursor;
        let Some(owner) = take_local_u32(bytes, &mut cursor) else {
            continue;
        };
        if cursor.checked_sub(owner_start) != Some(width) {
            continue;
        }
        if expected_paired_at.is_some_and(|expected| cursor != expected) {
            continue;
        }
        return Some(SelectionClose {
            status_at: at,
            status,
            separator,
            owner,
            paired_at: cursor,
        });
    }
    None
}

/// Check the closing sequence for a fixed expected status (`record_index + 2`)
/// and owner scope.
pub(in crate::design::decode) fn exact_selection_close(
    bytes: &[u8],
    at: usize,
    record_index: u32,
    scope_record_index: u32,
    expected_paired_at: Option<usize>,
) -> Option<SelectionClose<'_>> {
    let close = selection_close(bytes, at, record_index, expected_paired_at)?;
    (Some(close.status) == record_index.checked_add(2) && close.owner == scope_record_index)
        .then_some(close)
}

pub(super) const NESTED_AFTER_MARKER: u32 = 3;

pub(super) const NESTED_WITHOUT_MARKER: u32 = 2;

pub(super) fn is_following_tail_marker(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    after: usize,
) -> bool {
    let &[target] = records.offsets(record_index) else {
        return false;
    };
    target >= after && status_references(bytes, records, target).is_some()
}

/// The target and the inline type GUID of each reference of a status record.
type StatusReferences<'a> = Vec<(u64, Option<&'a str>)>;

/// The references of the complete status record at `start`.
pub(super) fn status_references<'a>(
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    start: usize,
) -> Option<StatusReferences<'a>> {
    read_status(bytes, records, start).map(|(references, _)| references)
}

/// The word of the complete status record at `start`.
pub(super) fn status_word(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    start: usize,
) -> Option<u32> {
    read_status(bytes, records, start).map(|(_, word)| word)
}

fn read_status<'a>(
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    start: usize,
) -> Option<(StatusReferences<'a>, u32)> {
    let body = start.checked_add(indexed_header::LEN)?;
    let frame = bytes.get(start..records.next_offset(body)?)?;
    if frame.get(status_record::ZERO_RUN_9..status_record::PROPERTY_BLOCK)? != [0; 9] {
        return None;
    }
    let mut at = PropertyBlock::read(frame, status_record::PROPERTY_BLOCK)?.end();
    let count = View::u32_le_at(frame, at)?;
    at = at.checked_add(size_of::<u32>())?;
    let mut references = Vec::new();
    for _ in 0..count {
        references.push(take_reference(frame, &mut at)?.into_local()?);
    }
    let word = View::u32_le_at(frame, at)?;
    (at.checked_add(size_of::<u32>()) == Some(frame.len())).then_some((references, word))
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

#[derive(Clone, Copy)]
pub(super) struct NestedRecord {
    pub(super) paired_at: usize,
    pub(super) record_index: u32,
    pub(super) at: usize,
    pub(super) separate_status: bool,
}

impl NestedRecord {
    pub(super) fn selected_face_recipe(
        self,
        bytes: &[u8],
        records: &IndexedRecordOffsets,
        start: usize,
    ) -> Self {
        self.own_face_recipe(bytes, records, start).unwrap_or(self)
    }

    fn own_face_recipe(
        self,
        bytes: &[u8],
        records: &IndexedRecordOffsets,
        start: usize,
    ) -> Option<Self> {
        let record_index = [recipe_v3::NESTED_REFERENCE, recipe_v2::NESTED_REFERENCE]
            .into_iter()
            .find_map(|offset| marked_record_reference(bytes, start.checked_add(offset)?))?;
        if record_index <= self.record_index {
            return None;
        }
        let at =
            records.first_at_or_after(self.at.checked_add(indexed_header::LEN)?, record_index)?;
        let adjacent = adjacent_recipes(bytes.get(at.checked_add(indexed_header::LEN)?..)?)?;
        (adjacent.first_record_index == self.record_index
            && adjacent.first_record_index.checked_add(adjacent.count) == Some(record_index))
        .then_some(Self {
            record_index,
            at,
            ..self
        })
    }

    pub(super) fn holds_recipe(
        self,
        bytes: &[u8],
        records: &IndexedRecordOffsets,
        recipe_at: usize,
    ) -> bool {
        if !self.separate_status {
            return true;
        }
        let Some(mut position) = self.at.checked_add(indexed_header::LEN) else {
            return false;
        };
        while let Some(header) = records
            .next_header(position)
            .filter(|header| header.offset < recipe_at)
        {
            let Some(body) = header.offset.checked_add(indexed_header::LEN) else {
                return false;
            };
            if Some(header.record_index) == self.record_index.checked_add(1)
                || body
                    .checked_add(8_usize)
                    .and_then(|end| bytes.get(body..end))
                    == Some(&[0; 8])
            {
                return false;
            }
            let Some(next) = header.offset.checked_add(1_usize) else {
                return false;
            };
            position = next;
        }
        true
    }
}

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
    let ordinary = record_index.checked_add(2)?;
    let close = tail_close(bytes, records, start, record_index)?;
    let after = close.paired_at.checked_add(indexed_header::LEN)?;
    Some(close.status > ordinary && is_following_tail_marker(bytes, records, close.status, after))
}

/// The status record that the tail of the operand record at `start` names.
pub(super) fn tail_status(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    start: usize,
    record_index: u32,
) -> Option<u32> {
    tail_close(bytes, records, start, record_index).map(|close| close.status)
}

fn tail_close<'a>(
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    start: usize,
    record_index: u32,
) -> Option<SelectionClose<'a>> {
    const CANDIDATE_LENGTHS: [usize; 4] = [
        3 * REFERENCE_LEN + 3,
        3 * REFERENCE_LEN + 4,
        3 * TYPED_LOCAL_REFERENCE_LEN + 3,
        3 * TYPED_LOCAL_REFERENCE_LEN + 4,
    ];
    let body = start.checked_add(indexed_header::LEN)?;
    let paired_at = records.first_at_or_after(body, record_index)?;
    CANDIDATE_LENGTHS.into_iter().find_map(|length| {
        let status_at = paired_at.checked_sub(length).filter(|&at| at >= body)?;
        selection_close(bytes, status_at, record_index, Some(paired_at))
    })
}

pub(super) fn sketch_profile_selection_delta(
    bytes: &[u8],
    start: usize,
    record_index: u32,
) -> Option<u32> {
    marked_record_reference(bytes, start.checked_add(21)?)?
        .checked_sub(record_index)
        .filter(|delta| matches!(*delta, NESTED_WITHOUT_MARKER | NESTED_AFTER_MARKER))
}
