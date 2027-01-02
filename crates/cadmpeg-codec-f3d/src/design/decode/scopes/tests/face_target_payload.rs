// SPDX-License-Identifier: Apache-2.0
//! The face-target payload of a two-sided Extrude whose references have an
//! inline type.

use super::super::extrude::exact_typed_extrude_prologue;
use super::super::extrude::place_words::exact_extrude_target_words;
use super::super::fixed_parameters::reference_aware_lane_owners;
use crate::layout::current_extrude_operation_fields as fields;
use crate::layout::typed_reference_extrude_prologue::OPERATION;
use crate::test_support::typed_reference_scopes::typed_reference;
use crate::test_support::write_indexed_header;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudePrologue, DesignExtrudeTargetWords,
};

const FIRST_OFFSET: u32 = 41;
const SECOND_OFFSET: u32 = 42;
const SECOND_TAPER: u32 = 43;
const MEMBERS: [u32; 3] = [FIRST_OFFSET, SECOND_OFFSET, SECOND_TAPER];
const EXTENTS: usize = OPERATION + fields::LEN + 7;

/// A prologue with seven null slots, the payload with `option` and
/// `second_extent`, and the zero word before the reference count.
fn frame(option: u32, second_extent: u32, taper: Option<u32>) -> (Vec<u8>, usize) {
    let mut bytes = vec![0; EXTENTS];
    write_indexed_header(&mut bytes, *b"412", 90);
    for (field, value) in [(fields::OPERATION, 2_u32), (fields::DIRECTION, 2)] {
        bytes[OPERATION + field..][..4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[OPERATION + fields::GEOMETRY_KIND] = 1;
    bytes[OPERATION + fields::PROFILE_NORMAL + 16..][..8].copy_from_slice(&1.0_f64.to_le_bytes());
    bytes.extend(2_u32.to_le_bytes());
    typed_reference(&mut bytes, FIRST_OFFSET);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(option.to_le_bytes());
    bytes.extend(second_extent.to_le_bytes());
    bytes.push(0);
    if second_extent == 2 {
        typed_reference(&mut bytes, SECOND_OFFSET);
        bytes.extend(2_u32.to_le_bytes());
    }
    match taper {
        Some(taper) => typed_reference(&mut bytes, taper),
        None => bytes.push(0),
    }
    bytes.extend([0; 9]);
    let count_at = bytes.len();
    bytes.extend(3_u32.to_le_bytes());
    (bytes, count_at)
}

fn read(bytes: &[u8], count_at: usize) -> Option<DesignExtrudePrologue> {
    exact_typed_extrude_prologue(bytes, 0, count_at, &MEMBERS).ok()
}

#[test]
fn a_typed_payload_states_its_target_option_and_its_second_side() {
    use DesignExtrudeExtent as Extent;
    for (option, second_extent, expected) in [
        (0, 2, Extent::TwoSidedToTargetsOptionZero),
        (1, 2, Extent::TwoSidedToFaces),
        (2, 2, Extent::TwoSidedToTargetsOptionTwo),
        (0, 1, Extent::TwoSidedTargetToDistanceOptionZero),
    ] {
        for taper in [Some(SECOND_TAPER), None] {
            let (bytes, count_at) = frame(option, second_extent, taper);
            let prologue = read(&bytes, count_at).expect("a typed prologue");
            assert_eq!(prologue.extent(), Some(expected), "option {option}");
            let common = prologue.shifted().expect("side extents");
            assert_eq!(common.side_extent_discriminators, [2, second_extent]);
            assert_eq!(
                common.side_extent_discriminator_offsets,
                [EXTENTS, EXTENTS + 63].map(u64_from_index)
            );
            assert_eq!(
                exact_extrude_target_words(&bytes, prologue, true, &MEMBERS),
                Some(DesignExtrudeTargetWords {
                    first: Some(1),
                    second: (second_extent == 2).then_some(2),
                })
            );
        }
    }
}

#[test]
fn a_typed_payload_names_the_owners_of_its_fixed_lanes() {
    for taper in [Some(SECOND_TAPER), None] {
        let (bytes, count_at) = frame(1, 2, taper);
        let prologue = read(&bytes, count_at).expect("a typed prologue");
        let owners = reference_aware_lane_owners(&bytes, prologue, true).expect("lane owners");
        assert_eq!(owners.side_one_offset, Some(FIRST_OFFSET));
        assert_eq!(owners.side_two_offset, Some(SECOND_OFFSET));
        assert_eq!(owners.side_two_taper_angle, taper);
    }
}

#[test]
fn a_typed_payload_whose_reference_is_no_member_is_refused() {
    let (bytes, count_at) = frame(2, 2, Some(99));
    assert!(read(&bytes, count_at).is_none());
}
