// SPDX-License-Identifier: Apache-2.0
//! The target words behind the offset references of an Extrude (§3.1).

use cadmpeg_core::decode::{index_from_u64, u64_from_index, View};

use crate::layout::current_extrude_face_target_payload as payload;
use cadmpeg_f3d_native::bytes::{local_reference_len, local_reference_target};
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudePrologue, DesignExtrudeTargetWords,
};

const TO_TARGET: u32 = 2;
const TWO_SIDED: u32 = 2;
const FIRST_REFERENCE: usize = payload::FIRST_SIDE_OFFSET_REFERENCE;
const SECOND_REFERENCE: usize = payload::SECOND_SIDE_OFFSET_REFERENCE - payload::SECOND_SIDE_EXTENT;
/// The second side extent, from the first one, without the offset reference
/// between them.
const SECOND_EXTENT_BESIDE_REFERENCE: usize = payload::SECOND_SIDE_EXTENT
    - (payload::FIRST_SIDE_TARGET_WORD - payload::FIRST_SIDE_OFFSET_REFERENCE);

fn target_extents(prologue: DesignExtrudePrologue, typed: bool) -> [Option<u64>; 2] {
    let Some(common) = prologue.shifted() else {
        return [None; 2];
    };
    let [direction, _] = common.direction_face_extend_values;
    let extents = common.side_extent_discriminators;
    let offsets = common.side_extent_discriminator_offsets;
    let first = (extents[0] == TO_TARGET).then_some(offsets[0]);
    let second = if extents[1] == TO_TARGET {
        Some(offsets[1])
    } else {
        first
            .filter(|_| direction == TWO_SIDED && extents[1] == 0)
            .and_then(|first| {
                first
                    .checked_add(u64_from_index(SECOND_EXTENT_BESIDE_REFERENCE))?
                    .checked_add(u64_from_index(local_reference_len(typed)))
            })
    };
    [first, second]
}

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
    View::u32_le_at(bytes, reference_at.checked_add(local_reference_len(typed))?)
}

pub(crate) fn exact_extrude_target_words(
    bytes: &[u8],
    prologue: DesignExtrudePrologue,
    typed: bool,
    members: &[u32],
) -> Option<DesignExtrudeTargetWords> {
    let [first, second] = target_extents(prologue, typed);
    let words = DesignExtrudeTargetWords {
        first: first.and_then(|at| target_word(bytes, at, FIRST_REFERENCE, typed, members)),
        second: second.and_then(|at| target_word(bytes, at, SECOND_REFERENCE, typed, members)),
    };
    words.is_stated().then_some(words)
}

pub(crate) fn settles_target_words(prologue: DesignExtrudePrologue, typed: bool) -> bool {
    !typed && matches!(prologue, DesignExtrudePrologue::ReferenceAware { .. })
}

pub(crate) fn extrude_target_words_admitted(
    words: DesignExtrudeTargetWords,
    prologue: DesignExtrudePrologue,
    typed: bool,
) -> bool {
    let [first, second] = target_extents(prologue, typed);
    words.is_stated()
        && (words.first.is_none() || first.is_some())
        && (words.second.is_none() || second.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{push_marked_reference, typed_local_reference};
    use cadmpeg_f3d_native::records::feature::extrude::{
        DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudeStart, ExtrudeShiftedCommon,
    };

    const GROUP: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
    const FIRST_EXTENT: usize = 9;
    const OFFSETS: [u32; 2] = [41, 42];

    fn two_targets(typed: bool, second_extent: u32) -> Vec<u8> {
        let mut bytes = vec![0; FIRST_EXTENT];
        let reference = |bytes: &mut Vec<u8>, record: u32| {
            if typed {
                typed_local_reference(bytes, u64::from(record), GROUP);
            } else {
                push_marked_reference(bytes, record);
            }
        };
        bytes.extend(TO_TARGET.to_le_bytes());
        reference(&mut bytes, OFFSETS[0]);
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(second_extent.to_le_bytes());
        bytes.push(0);
        reference(&mut bytes, OFFSETS[1]);
        bytes.extend(2_u32.to_le_bytes());
        bytes
    }

    fn prologue() -> DesignExtrudePrologue {
        DesignExtrudePrologue::ReferenceAware {
            reference: None,
            common: ExtrudeShiftedCommon {
                operation: DesignExtrudeOperation::Join,
                operation_offset: 0,
                direction_face_extend_values: [TWO_SIDED, 1],
                side_extent_discriminators: [TO_TARGET, 0],
                side_extent_discriminator_offsets: [u64_from_index(FIRST_EXTENT), 400],
                direction_face_extend_offsets: [4, 8],
                direction_reversed: false,
                direction_reversed_offset: 12,
                solid_operation: true,
                solid_operation_offset: 13,
                start: DesignExtrudeStart::ProfilePlane,
                start_offset: 14,
            },
            first_side_target_ordinal: None,
            distance_tail: None,
            opaque_distance_word: None,
            extent: DesignExtrudeExtent::TwoSidedToFaces,
        }
    }

    #[test]
    fn both_reference_spellings_state_the_target_word_of_each_side() {
        for typed in [false, true] {
            for (second_extent, second) in [(TO_TARGET, Some(2)), (1, None)] {
                let words = exact_extrude_target_words(
                    &two_targets(typed, second_extent),
                    prologue(),
                    typed,
                    &OFFSETS,
                )
                .expect("a target word");
                let expected = DesignExtrudeTargetWords {
                    first: Some(1),
                    second,
                };
                assert_eq!(words, expected, "typed {typed}, extent {second_extent}");
                assert!(extrude_target_words_admitted(words, prologue(), typed));
            }
        }
    }
}
