// SPDX-License-Identifier: Apache-2.0
//! The target words behind the offset references of an Extrude (§3.1).

use cadmpeg_core::decode::{index_from_u64, u64_from_index, View};

use crate::bytes::{local_reference_target, TYPED_LOCAL_REFERENCE_LEN};
use crate::layout::current_extrude_face_target_payload as payload;
use crate::records::feature::extrude::{DesignExtrudePrologue, DesignExtrudeTargetWords};

const TO_TARGET: u32 = 2;
const TWO_SIDED: u32 = 2;
const FIRST_REFERENCE: usize = payload::FIRST_SIDE_OFFSET_REFERENCE;
const SECOND_REFERENCE: usize = payload::SECOND_SIDE_OFFSET_REFERENCE - payload::SECOND_SIDE_EXTENT;
const PLAIN_REFERENCE_LEN: usize =
    payload::FIRST_SIDE_TARGET_WORD - payload::FIRST_SIDE_OFFSET_REFERENCE;

/// The offset of the extent value of each side of `prologue` that can end at a
/// target.
fn target_extents(prologue: DesignExtrudePrologue) -> [Option<u64>; 2] {
    let (DesignExtrudePrologue::ReferenceAware {
        direction_face_extend_values: [direction, _],
        side_extent_discriminators: extents,
        side_extent_discriminator_offsets: offsets,
        ..
    }
    | DesignExtrudePrologue::ShiftedReferenceAware {
        direction_face_extend_values: [direction, _],
        side_extent_discriminators: extents,
        side_extent_discriminator_offsets: offsets,
        ..
    }
    | DesignExtrudePrologue::LegacyShifted {
        direction_face_extend_values: [direction, _],
        side_extent_discriminators: extents,
        side_extent_discriminator_offsets: offsets,
        ..
    }) = prologue
    else {
        return [None; 2];
    };
    let first = (extents[0] == TO_TARGET).then_some(offsets[0]);
    let second = if extents[1] == TO_TARGET {
        Some(offsets[1])
    } else {
        // The second extent of the prologue is the terminal extent word here.
        first
            .filter(|_| direction == TWO_SIDED && extents[1] == 0)
            .and_then(|first| first.checked_add(u64_from_index(payload::SECOND_SIDE_EXTENT)))
    };
    [first, second]
}

/// The word behind the offset reference that starts `reference` bytes after the
/// target extent at `extent_at`.
fn target_word(
    bytes: &[u8],
    extent_at: u64,
    reference: usize,
    typed: bool,
    members: &[u32],
) -> Option<u32> {
    let extent_at = index_from_u64(extent_at)?;
    if View::u32_le_at(bytes, extent_at)? != TO_TARGET {
        return None;
    }
    let reference_at = extent_at.checked_add(reference)?;
    let offset_owner = local_reference_target(bytes, reference_at, typed)?;
    if !members.contains(&offset_owner) {
        return None;
    }
    let length = if typed {
        TYPED_LOCAL_REFERENCE_LEN
    } else {
        PLAIN_REFERENCE_LEN
    };
    View::u32_le_at(bytes, reference_at.checked_add(length)?)
}

/// The target words of the sides of `prologue` that end at a target.
pub(crate) fn exact_extrude_target_words(
    bytes: &[u8],
    prologue: DesignExtrudePrologue,
    typed: bool,
    members: &[u32],
) -> Option<DesignExtrudeTargetWords> {
    let [first, second] = target_extents(prologue);
    let words = DesignExtrudeTargetWords {
        first: first.and_then(|at| target_word(bytes, at, FIRST_REFERENCE, typed, members)),
        second: second.and_then(|at| target_word(bytes, at, SECOND_REFERENCE, typed, members)),
    };
    words.is_stated().then_some(words)
}

/// Whether the meaning of the target words `1` and `2` is settled for
/// `prologue`.
pub(crate) fn settles_target_words(prologue: DesignExtrudePrologue, typed: bool) -> bool {
    !typed && matches!(prologue, DesignExtrudePrologue::ReferenceAware { .. })
}

/// Whether [`exact_extrude_target_words`] can state `words` for `prologue`.
pub(crate) fn extrude_target_words_admitted(
    words: DesignExtrudeTargetWords,
    prologue: DesignExtrudePrologue,
) -> bool {
    let [first, second] = target_extents(prologue);
    words.is_stated()
        && (words.first.is_none() || first.is_some())
        && (words.second.is_none() || second.is_some())
}

#[cfg(test)]
mod tests;
