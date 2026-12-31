// SPDX-License-Identifier: Apache-2.0
//! Standard Thread scopes whose trailer counts their face-selection groups.

use super::*;
use crate::test_support::push_reference_u64;

const LEGACY: [u8; 5] = [1, 1, 0, 0, 0];
const COMPACT: [u8; 5] = [1, 2, 0, 0, 0];

/// The scope record up to the end of a trailer that states `count` and has the
/// `entries`, each with its spelling.
fn counted_bytes(marker: [u8; 5], count: u32, entries: &[(u32, bool)]) -> Vec<u8> {
    let mut bytes = scope_bytes_to_trailer(marker);
    bytes.extend([0, 0, 0, 1]);
    bytes.extend([0; 40]);
    bytes.extend(count.to_le_bytes());
    for (group, typed) in entries {
        if *typed {
            typed_local_reference(&mut bytes, u64::from(*group), OPERAND_GROUP_TYPE_GUID);
        } else {
            push_reference_u64(&mut bytes, u64::from(*group));
        }
    }
    bytes
}

#[test]
fn the_trailer_count_gives_the_face_groups_of_a_standard_thread() {
    let [first, _, second, _] = PAIRS;
    for (marker, form) in [
        (LEGACY, DesignThreadForm::StandardLegacy),
        (COMPACT, DesignThreadForm::StandardCompact),
    ] {
        for typed in [true, false] {
            let bytes = counted_bytes(marker, 2, &[(first, typed), (second, typed)]);
            assert_eq!(read_bytes(&bytes, &PAIRS), Ok((form, vec![first, second])));
        }
    }
}

#[test]
fn a_counted_trailer_can_omit_the_zero_block_and_start_with_two_zeros() {
    let [first, _, second, _] = PAIRS;
    for (marker, zeros, form) in [
        (LEGACY, 3, DesignThreadForm::StandardLegacy),
        (COMPACT, 3, DesignThreadForm::StandardCompact),
        (COMPACT, 2, DesignThreadForm::StandardCompact),
    ] {
        let mut bytes = scope_bytes_to_trailer(marker);
        bytes.extend(std::iter::repeat_n(0, zeros));
        bytes.push(1);
        bytes.extend(2_u32.to_le_bytes());
        for group in [first, second] {
            typed_local_reference(&mut bytes, u64::from(group), OPERAND_GROUP_TYPE_GUID);
        }
        assert_eq!(read_bytes(&bytes, &PAIRS), Ok((form, vec![first, second])));
    }
}

#[test]
fn owners_after_the_counted_pairs_are_no_face_group() {
    let [first, first_member, second, second_member] = PAIRS;
    let bytes = counted_bytes(COMPACT, 1, &[(first, true)]);
    assert_eq!(
        read_bytes(&bytes, &[first, first_member, OFFSET, LENGTH]),
        Ok((DesignThreadForm::StandardCompact, vec![first]))
    );
    let bytes = counted_bytes(COMPACT, 2, &[(first, true), (second, true)]);
    assert_eq!(
        read_bytes(
            &bytes,
            &[first, first_member, second, second_member, OFFSET, LENGTH]
        ),
        Ok((DesignThreadForm::StandardCompact, vec![first, second]))
    );
}

#[test]
fn a_counted_trailer_that_disagrees_with_the_reference_pairs_is_refused() {
    let [first, first_member, second, _] = PAIRS;
    let third = 90;
    for (count, entries) in [
        (0, &[(first, true)][..]),
        (2, &[(first, true)]),
        (2, &[(first, true), (first_member, true)]),
        (2, &[(first, false), (first_member, false)]),
        (2, &[(second, true), (first, true)]),
        (2, &[(first, true), (second, false)]),
        (2, &[(first, false), (second, true)]),
        (3, &[(first, true), (second, true), (third, true)]),
    ] {
        for marker in [LEGACY, COMPACT] {
            assert_eq!(
                read_bytes(&counted_bytes(marker, count, entries), &PAIRS),
                Err(ThreadRefusal::Payload)
            );
        }
    }
}

#[test]
fn an_entry_of_another_record_type_is_refused() {
    let [first, _, second, _] = PAIRS;
    let mut bytes = counted_bytes(COMPACT, 2, &[(first, true)]);
    typed_local_reference(&mut bytes, u64::from(second), PARAMETER_OWNER_TYPE_GUID);
    assert_eq!(read_bytes(&bytes, &PAIRS), Err(ThreadRefusal::Payload));
}
