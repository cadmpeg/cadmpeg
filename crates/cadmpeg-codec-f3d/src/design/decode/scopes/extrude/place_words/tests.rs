// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use crate::test_support::extrusion::prologue;
use crate::test_support::typed_reference_scopes::typed_reference;

const OWNERS: [u32; 2] = [400, 401];
const FIRST_AT: usize = 107;

fn stated(direction: u32, extents: [u32; 2], offsets: [usize; 2]) -> DesignExtrudePrologue {
    let mut stated = prologue(
        DesignExtrudeExtent::OneSidedToFace,
        DesignExtrudeStart::ProfilePlane,
    );
    let DesignExtrudePrologue::ReferenceAware {
        direction_face_extend_values,
        side_extent_discriminators,
        side_extent_discriminator_offsets,
        ..
    } = &mut stated
    else {
        panic!("a reference-aware prologue")
    };
    direction_face_extend_values[0] = direction;
    *side_extent_discriminators = extents;
    *side_extent_discriminator_offsets = offsets.map(u64_from_index);
    stated
}

fn marked(bytes: &mut Vec<u8>, owner: u32) {
    bytes.push(1);
    bytes.extend_from_slice(&u64::from(owner).to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
}

/// The two-sided target payload with `words`, at [`FIRST_AT`].
fn payload_bytes(words: [u32; 2]) -> Vec<u8> {
    let mut bytes = vec![0; FIRST_AT];
    bytes.extend_from_slice(&TO_TARGET.to_le_bytes());
    marked(&mut bytes, OWNERS[0]);
    bytes.extend_from_slice(&words[0].to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&TO_TARGET.to_le_bytes());
    bytes.push(0);
    marked(&mut bytes, OWNERS[1]);
    bytes.extend_from_slice(&words[1].to_le_bytes());
    bytes.resize(260, 0);
    bytes
}

fn read(first: Option<u32>, second: Option<u32>) -> Option<DesignExtrudeTargetWords> {
    Some(DesignExtrudeTargetWords { first, second })
}

#[test]
fn each_target_side_has_the_word_behind_its_offset_reference() {
    let second_at = FIRST_AT + payload::SECOND_SIDE_EXTENT;
    let one = stated(1, [2, 0], [FIRST_AT, 250]);
    let two = stated(2, [2, 2], [FIRST_AT, second_at]);
    let two_terminal = stated(2, [2, 0], [FIRST_AT, 250]);
    let second_only = stated(2, [1, 2], [FIRST_AT, second_at]);
    for words in [[1, 2], [2, 1], [0, 7]] {
        let bytes = payload_bytes(words);
        let [first, second] = words.map(Some);
        for (prologue, expected) in [
            (one, read(first, None)),
            (two, read(first, second)),
            (two_terminal, read(first, second)),
            (second_only, read(None, second)),
        ] {
            let stated = exact_extrude_target_words(&bytes, prologue, false, &OWNERS);
            assert_eq!(stated, expected, "{words:?} {prologue:?}");
            assert!(extrude_target_words_admitted(stated.unwrap(), prologue));
        }
    }
}

#[test]
fn a_typed_offset_reference_moves_the_word() {
    let mut bytes = vec![0; FIRST_AT];
    bytes.extend_from_slice(&TO_TARGET.to_le_bytes());
    typed_reference(&mut bytes, OWNERS[0]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.resize(260, 0);
    let one = stated(1, [2, 0], [FIRST_AT, 250]);
    assert_eq!(
        exact_extrude_target_words(&bytes, one, true, &OWNERS),
        read(Some(2), None)
    );
    assert!(settles_target_words(one, false));
    assert!(!settles_target_words(one, true));
}

#[test]
fn a_side_without_a_target_or_a_known_offset_owner_has_no_word() {
    let bytes = payload_bytes([1, 2]);
    let one = stated(1, [2, 0], [FIRST_AT, 250]);
    let distance = stated(1, [1, 0], [FIRST_AT, 250]);
    assert_eq!(
        exact_extrude_target_words(&bytes, one, false, &[OWNERS[1]]),
        None
    );
    assert_eq!(
        exact_extrude_target_words(&bytes, distance, false, &OWNERS),
        None
    );
    let words = |first, second| DesignExtrudeTargetWords { first, second };
    assert!(!extrude_target_words_admitted(
        words(Some(1), None),
        distance
    ));
    assert!(!extrude_target_words_admitted(words(Some(1), Some(1)), one));
    assert!(!extrude_target_words_admitted(words(None, None), one));
}
