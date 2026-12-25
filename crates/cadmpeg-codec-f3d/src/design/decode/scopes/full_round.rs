// SPDX-License-Identifier: Apache-2.0
//! Full-round sets named by the prefix of a `Fillet` scope.

use super::fillet_set::fillet_scope_prefix;
use super::shared_frames::{marked_record_reference, MARKED_REFERENCE_LEN};
use crate::layout::fillet_set_full_round as set_frame;
use crate::layout::full_round_face_list as face_list;
use crate::layout::full_round_face_pick as face_pick;
use crate::layout::full_round_group_prefix as group_head;
use crate::layout::full_round_selection_prefix as prefix;
use crate::layout::full_round_selection_tail as tail;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;
use cadmpeg_f3d_native::records::feature::fillet_set::DesignFilletSetListForm;
use cadmpeg_f3d_native::records::feature::full_round::{
    DesignFullRound, DesignFullRoundFace, DesignFullRoundList, DesignFullRoundSelection,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText;
use cadmpeg_ir::scalar::FiniteReal;

/// Compatibility word of a list of full rounds.
const FULL_ROUND_COMPATIBILITY: u32 = 2;
const UUID_CODE_UNITS: usize = 36;

/// The full rounds of `scope`, admitted when the prefix and every set,
/// selection, face pick, and face list match their forms.
pub(super) fn full_round_list(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Option<DesignFullRoundList> {
    let stored = fillet_scope_prefix(bytes, scope)?;
    if stored.compatibility != FULL_ROUND_COMPATIBILITY
        || stored.form != DesignFilletSetListForm::Compact
        || stored.notes.padding_assumed
    {
        return None;
    }
    let rounds = stored
        .set_references
        .into_iter()
        .zip(stored.group_references)
        .map(|(set, group)| full_round(bytes, records, scope.record_index, set, group))
        .collect::<Option<Vec<_>>>()?;
    DesignFullRoundList::try_new(rounds).ok()
}

fn full_round(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope_record_index: u32,
    record_index: u32,
    group_record_index: u32,
) -> Option<DesignFullRound> {
    let [start] = records.offsets(record_index) else {
        return None;
    };
    let end = start.checked_add(set_frame::LEN)?;
    let frame = bytes.get(*start..end)?;
    if !is_zero(&frame[set_frame::ZERO_RUN_40..set_frame::GROUP_REFERENCE])
        || marked_record_reference(frame, set_frame::GROUP_REFERENCE)? != group_record_index
        || !is_zero(&frame[set_frame::ZERO_RUN_15..])
        || !records.offsets(group_record_index).contains(&end)
    {
        return None;
    }
    let group = bytes.get(end..end.checked_add(group_head::LEN)?)?;
    if !is_zero(&group[group_head::ZERO_RUN_10..group_head::MEMBER_COUNT])
        || View::u32_le_at(group, group_head::MEMBER_COUNT)? != group_head::MEMBER_COUNT_VALUE
    {
        return None;
    }
    let member = marked_record_reference(group, group_head::MEMBER_REFERENCE)?;
    Some(DesignFullRound {
        record_index,
        byte_offset: u64::try_from(*start).ok()?,
        group_record_index,
        selection: selection(bytes, records, scope_record_index, member)?,
    })
}

fn selection(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope_record_index: u32,
    record_index: u32,
) -> Option<DesignFullRoundSelection> {
    let [start, paired] = records.offsets(record_index) else {
        return None;
    };
    let head = bytes.get(*start..start.checked_add(prefix::LEN)?)?;
    let face_list_record = record_index.checked_add(9)?;
    if !is_zero(&head[prefix::ZERO_RUN_10..prefix::FACE_LIST_REFERENCE])
        || marked_record_reference(head, prefix::FACE_LIST_REFERENCE)? != face_list_record
        || View::u32_le_at(head, prefix::FIRST_WORD)? != prefix::FIRST_WORD_VALUE
        || View::u32_le_at(head, prefix::SECOND_WORD)? != prefix::SECOND_WORD_VALUE
        || View::u32_le_at(head, prefix::ZERO_WORD)? != prefix::ZERO_WORD_VALUE
    {
        return None;
    }
    let (asset_id, asset_end) = lp_utf16_bounded(
        head,
        prefix::ASSET_LENGTH,
        UUID_CODE_UNITS..=UUID_CODE_UNITS,
    )?;
    let (context_id, context_end) = lp_utf16_bounded(
        head,
        prefix::CONTEXT_LENGTH,
        UUID_CODE_UNITS..=UUID_CODE_UNITS,
    )?;
    if asset_end != prefix::CONTEXT_LENGTH || context_end != prefix::SECOND_WORD {
        return None;
    }
    let count = usize::try_from(View::u32_le_at(head, prefix::IDENTITY_COUNT)?).ok()?;
    let identities = start.checked_add(prefix::LEN)?;
    let tail_start = identities.checked_add(count.checked_mul(MARKED_REFERENCE_LEN)?)?;
    if tail_start.checked_add(tail::LEN)? != *paired {
        return None;
    }
    let identity_record_indices = bytes
        .get(identities..tail_start)?
        .chunks_exact(MARKED_REFERENCE_LEN)
        .map(|reference| marked_record_reference(reference, 0))
        .collect::<Option<Vec<_>>>()?;
    let end = bytes.get(tail_start..*paired)?;
    let tail_word = View::u32_le_at(end, tail::WORD)?;
    if View::u32_le_at(end, tail::FIRST_WORD)? != tail::FIRST_WORD_VALUE
        || View::u64_le_at(end, tail::ROLE_WORD)? != tail::ROLE_WORD_VALUE
        || !is_zero(&end[tail::ZERO_RUN_6..tail::WORD])
        || View::u32_le_at(end, tail::WORD_REPEAT)? != tail_word
        || marked_record_reference(end, tail::SECOND_RECORD_REFERENCE)?
            != record_index.checked_add(2)?
        || end[tail::FLAG_RUN..tail::FIRST_RECORD_REFERENCE] != tail::FLAG_RUN_VALUE
        || marked_record_reference(end, tail::FIRST_RECORD_REFERENCE)?
            != record_index.checked_add(1)?
        || end[tail::ZERO_BYTE] != tail::ZERO_BYTE_VALUE
        || marked_record_reference(end, tail::SCOPE_REFERENCE)? != scope_record_index
    {
        return None;
    }
    let [tail_scalar] = View::finite_f64s_le_at::<1>(end, tail::SCALAR)?;
    let [center, first, second] = [4, 6, 8].map(|step| {
        record_index
            .checked_add(step)
            .and_then(|pick| face(bytes, records, pick))
    });
    let (center, sides) = (center?, [first?, second?]);
    face_list_names(bytes, records, face_list_record, &center, &sides).then_some(())?;
    Some(DesignFullRoundSelection {
        record_index,
        byte_offset: u64::try_from(*start).ok()?,
        asset_id: DesignRelaxedGuidText::try_from(asset_id).ok()?,
        context_id: DesignRelaxedGuidText::try_from(context_id).ok()?,
        identity_record_indices,
        tail_record_index: marked_record_reference(end, tail::OPEN_REFERENCE)?,
        tail_word,
        tail_scalar: FiniteReal::new(tail_scalar)?,
        center,
        sides,
    })
}

/// The paired frame of `len` bytes that `record_index` starts.
fn paired_frame<'a>(
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    len: usize,
) -> Option<(usize, &'a [u8])> {
    let [start, paired] = records.offsets(record_index) else {
        return None;
    };
    (start.checked_add(len)? == *paired)
        .then(|| bytes.get(*start..*paired))
        .flatten()
        .map(|frame| (*start, frame))
}

fn face(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
) -> Option<DesignFullRoundFace> {
    let (start, frame) = paired_frame(bytes, records, record_index, face_pick::LEN)?;
    let recipe_record_index = marked_record_reference(frame, face_pick::RECIPE_REFERENCE)?;
    if !is_zero(&frame[face_pick::ZERO_RUN_10..face_pick::PARAMETERS])
        || recipe_record_index.checked_add(1)? != record_index
    {
        return None;
    }
    let [u, v] = View::finite_f64s_le_at::<2>(frame, face_pick::PARAMETERS)?;
    let point = View::finite_f64s_le_at::<3>(frame, face_pick::POINT)?;
    Some(DesignFullRoundFace {
        record_index,
        byte_offset: u64::try_from(start).ok()?,
        recipe_record_index,
        parameters: [FiniteReal::new(u)?, FiniteReal::new(v)?],
        point: [
            FiniteReal::new(point[0])?,
            FiniteReal::new(point[1])?,
            FiniteReal::new(point[2])?,
        ],
    })
}

/// Whether the face list names one face for each side and one center face.
fn face_list_names(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    center: &DesignFullRoundFace,
    sides: &[DesignFullRoundFace; 2],
) -> bool {
    let Some((_, frame)) = paired_frame(bytes, records, record_index, face_list::LEN) else {
        return false;
    };
    let [first, second] = sides;
    is_zero(&frame[face_list::ZERO_RUN_10..face_list::MARKER])
        && frame[face_list::MARKER] == face_list::MARKER_VALUE
        && [
            (
                face_list::FIRST_SIDE_COUNT,
                face_list::FIRST_SIDE_COUNT_VALUE,
                face_list::FIRST_SIDE_REFERENCE,
                first,
            ),
            (
                face_list::SECOND_SIDE_COUNT,
                face_list::SECOND_SIDE_COUNT_VALUE,
                face_list::SECOND_SIDE_REFERENCE,
                second,
            ),
            (
                face_list::CENTER_COUNT,
                face_list::CENTER_COUNT_VALUE,
                face_list::CENTER_REFERENCE,
                center,
            ),
        ]
        .into_iter()
        .all(|(count_at, count, reference_at, face)| {
            View::u32_le_at(frame, count_at) == Some(count)
                && marked_record_reference(frame, reference_at) == Some(face.record_index)
        })
}

fn is_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|byte| *byte == 0)
}
