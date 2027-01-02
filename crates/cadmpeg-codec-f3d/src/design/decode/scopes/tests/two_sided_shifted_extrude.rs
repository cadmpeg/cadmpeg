// SPDX-License-Identifier: Apache-2.0
//! Two-sided Extrudes with a shifted prologue, whose group lists follow the
//! side-two taper slot.

use super::super::extrude::exact_extrude_prologue_with_canonical_length;
use super::super::shared_frames::MARKED_REFERENCE_LEN;
use crate::layout::current_extrude_non_target_extent_pair as extent_pair;
use crate::layout::current_extrude_operation_fields as fields;
use crate::layout::shifted_extrude_prologue as shifted;
use crate::test_support::{push_marked_reference, write_indexed_header};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudePrologue};

const SLOTS: [Option<u32>; 7] = [None, None, Some(41), Some(42), Some(43), Some(44), None];
const SECOND_TAPER: u32 = 45;
const PROFILE_GROUP: u32 = 46;
const BODY_GROUP: u32 = 47;
const MEMBERS: [u32; 7] = [41, 42, 43, 44, SECOND_TAPER, PROFILE_GROUP, BODY_GROUP];
const FIRST_SIDE: usize = shifted::OPERATION + fields::LEN + 4 * MARKED_REFERENCE_LEN + 3;
const REFERENCE_COUNT: usize = 272;
/// The reference count, the references, the state, the name `Extrude`, and the
/// shortest scope tail.
const TABLE_AND_NAME: usize = 4 + MEMBERS.len() * MARKED_REFERENCE_LEN + 4 + 4 + 14 + 72;

/// A frame whose two sides have the extents `codes`.
fn frame(codes: [u32; 2]) -> Vec<u8> {
    let mut bytes = vec![0; shifted::OPERATION + fields::LEN];
    write_indexed_header(&mut bytes, *b"340", 90);
    let mut put = |at: usize, value: &[u8]| bytes[at..at + value.len()].copy_from_slice(value);
    put(shifted::PREFIX_CONSTANT, &1_u32.to_le_bytes());
    put(shifted::OPERATION, &2_u32.to_le_bytes());
    put(shifted::OPERATION + fields::DIRECTION, &2_u32.to_le_bytes());
    put(shifted::OPERATION + fields::GEOMETRY_KIND, &[1]);
    put(
        shifted::OPERATION + fields::PROFILE_NORMAL + 16,
        &1.0_f64.to_le_bytes(),
    );
    for slot in SLOTS {
        match slot {
            Some(record) => push_marked_reference(&mut bytes, record),
            None => bytes.push(0),
        }
    }
    assert_eq!(bytes.len(), FIRST_SIDE);
    bytes.extend(codes[0].to_le_bytes());
    bytes.resize(FIRST_SIDE + extent_pair::SECOND_SIDE_EXTENT, 0);
    bytes.extend(codes[1].to_le_bytes());
    bytes.extend([0; 6]);
    push_marked_reference(&mut bytes, SECOND_TAPER);
    bytes.extend([0; 5]);
    bytes.extend(1_u32.to_le_bytes());
    push_marked_reference(&mut bytes, PROFILE_GROUP);
    bytes.extend([0; 8]);
    bytes.extend(1_u32.to_le_bytes());
    push_marked_reference(&mut bytes, BODY_GROUP);
    bytes.resize(REFERENCE_COUNT + TABLE_AND_NAME, 0);
    bytes
}

fn read(bytes: &[u8]) -> DesignExtrudePrologue {
    exact_extrude_prologue_with_canonical_length(
        bytes,
        0,
        bytes.len(),
        "340",
        "261",
        REFERENCE_COUNT,
        &MEMBERS,
    )
    .unwrap_or_else(|_| panic!("a two-sided prologue"))
}

#[test]
fn the_sides_of_a_form_through_all_follow_its_slots() {
    for (codes, extent) in [
        ([1, 4], DesignExtrudeExtent::TwoSidedDistanceThroughAll),
        ([4, 1], DesignExtrudeExtent::TwoSidedThroughAllDistance),
        ([4, 4], DesignExtrudeExtent::TwoSidedThroughAll),
    ] {
        let prologue = read(&frame(codes));
        assert_eq!(prologue.extent(), Some(extent));
        let common = prologue.shifted().expect("the shared fields");
        assert_eq!(common.side_extent_discriminators, codes);
        assert_eq!(
            common.side_extent_discriminator_offsets,
            [FIRST_SIDE, FIRST_SIDE + extent_pair::SECOND_SIDE_EXTENT].map(u64_from_index)
        );
    }
}

#[test]
fn a_form_of_two_distances_keeps_its_extent() {
    let prologue = read(&frame([1, 1]));
    assert_eq!(
        prologue.extent(),
        Some(DesignExtrudeExtent::TwoSidedDistance)
    );
    assert!(matches!(
        prologue,
        DesignExtrudePrologue::LegacyShifted { .. }
    ));
}
