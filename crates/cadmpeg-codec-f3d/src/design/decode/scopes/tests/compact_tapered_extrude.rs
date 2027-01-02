// SPDX-License-Identifier: Apache-2.0
//! A compact symmetric Extrude whose side-two taper slot holds a reference.

use super::super::extrude::exact_extrude_prologue_with_canonical_length;
use super::super::extrude::frame_layouts::frame_stores;
use super::super::shared_frames::MARKED_REFERENCE_LEN;
use crate::layout::compact_shifted_extrude_extent_and_table_prefix as extent;
use crate::layout::compact_shifted_extrude_prologue as compact;
use crate::layout::current_extrude_non_target_extent_pair as extent_pair;
use crate::layout::current_extrude_operation_fields as fields;
use crate::layout::shifted_extrude_prologue as shifted;
use crate::test_support::{indexed_header, push_marked_reference, write_indexed_header};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeMeasurement, DesignExtrudePrologue, DesignExtrudeStart,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_f3d_native::records::identity::ReferenceRun;

/// The reference count, five references, the state, the name `Extrude`, and the
/// shortest scope tail.
const TABLE_AND_NAME: usize = 4 + 5 * 11 + 4 + 4 + 14 + 72;
const OFFSET: u32 = 41;
const DISTANCE: u32 = 42;
const START: u32 = 43;
const TAPER: u32 = 44;
const MEMBERS: [u32; 5] = [OFFSET, DISTANCE, START, TAPER, 45];
const ONE_SIDED: [u32; 2] = [1, 0];
const SYMMETRIC: [u32; 2] = [3, 1];
const TARGET_OPTION: u32 = 77;
/// The bytes from the first side extent to the reference count, without a
/// side-two taper reference.
const TAIL: usize = extent::REFERENCE_COUNT - extent::FIRST_SIDE_EXTENT;

struct Frame {
    bytes: Vec<u8>,
    first_side: usize,
    reference_count: usize,
    length: usize,
}

/// A frame of `direction` whose second-side word is `second_side`.
fn frame([direction, second_side]: [u32; 2], measurement: u32, taper: Option<u32>) -> Frame {
    let mut bytes = vec![0; compact::OPERATION + fields::LEN];
    write_indexed_header(&mut bytes, *b"340", 90);
    let mut put = |at: usize, value: &[u8]| bytes[at..at + value.len()].copy_from_slice(value);
    put(shifted::PREFIX_CONSTANT, &1_u32.to_le_bytes());
    put(compact::OPERATION, &2_u32.to_le_bytes());
    put(
        compact::OPERATION + fields::DIRECTION,
        &direction.to_le_bytes(),
    );
    put(
        compact::OPERATION + fields::FACE_EXTEND,
        &2_u32.to_le_bytes(),
    );
    put(compact::OPERATION + fields::GEOMETRY_KIND, &[1]);
    put(compact::OPERATION + fields::START_SUPPORT, &[2]);
    put(
        compact::OPERATION + fields::PROFILE_NORMAL + 16,
        &1.0_f64.to_le_bytes(),
    );
    for slot in [
        Some(OFFSET),
        Some(DISTANCE),
        Some(DISTANCE),
        Some(START),
        None,
        Some(TAPER),
        None,
    ] {
        match slot {
            Some(record) => push_marked_reference(&mut bytes, record),
            None => bytes.push(0),
        }
    }
    let first_side = bytes.len();
    bytes.extend(1_u32.to_le_bytes());
    bytes.resize(first_side + extent_pair::TARGET_OPTION, 0);
    bytes.extend(TARGET_OPTION.to_le_bytes());
    bytes.extend(second_side.to_le_bytes());
    bytes.extend([0; 6]);
    match taper {
        Some(record) => push_marked_reference(&mut bytes, record),
        None => bytes.push(0),
    }
    bytes.push(0);
    bytes.extend(measurement.to_le_bytes());
    let reference_count = first_side + TAIL + MARKED_REFERENCE_LEN - 1;
    bytes.resize(reference_count + TABLE_AND_NAME, 0);
    let length = bytes.len();
    indexed_header(&mut bytes, *b"261", 90);
    Frame {
        bytes,
        first_side,
        reference_count,
        length,
    }
}

fn read(frame: &Frame) -> Option<DesignExtrudePrologue> {
    exact_extrude_prologue_with_canonical_length(
        &frame.bytes,
        0,
        frame.length,
        "340",
        "261",
        frame.reference_count,
        &MEMBERS,
    )
    .ok()
}

fn scope(frame: &Frame, prologue: DesignExtrudePrologue) -> DesignParameterScope {
    let stored = DesignExtrudeScope {
        extrude_prologue: Some(prologue),
        ..DesignExtrudeScope::default()
    };
    let payload = DesignScopePayload::Extrude(Some(stored));
    let mut scope = DesignParameterScope::try_empty("generated:extrude#90", payload, 90).unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = u64_from_index(frame.length);
            draft.reference_count_offset = u64_from_index(frame.reference_count);
            draft.paired_byte_offset = u64_from_index(frame.length);
            draft.reference_members = ReferenceRun::unlocated(MEMBERS.to_vec());
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

#[test]
fn the_extent_of_a_symmetric_form_with_a_second_taper_follows_its_slots() {
    for (word, measurement) in [
        (1, DesignExtrudeMeasurement::WholeTravel),
        (2, DesignExtrudeMeasurement::EachSide),
    ] {
        let frame = frame(SYMMETRIC, word, Some(TAPER));
        let prologue = read(&frame).expect("a symmetric prologue");
        assert_eq!(
            prologue.extent(),
            Some(DesignExtrudeExtent::SymmetricDistance)
        );
        assert_eq!(prologue.start(), DesignExtrudeStart::FromFace);
        let common = prologue.shifted().expect("the shared fields");
        assert_eq!(
            common.side_extent_discriminator_offsets[0],
            u64_from_index(frame.first_side)
        );
        let tail = prologue.distance_tail().expect("a distance tail");
        assert_eq!(tail.measurement, measurement);
        assert_eq!(tail.target_option, TARGET_OPTION);
        assert!(frame_stores(&scope(&frame, prologue), prologue));
        let mut moved = prologue;
        let DesignExtrudePrologue::LegacyShifted {
            distance_tail: Some(tail),
            ..
        } = &mut moved
        else {
            panic!("a legacy distance tail");
        };
        tail.measurement_offset -= 10;
        assert!(!frame_stores(&scope(&frame, moved), moved));
    }
}

#[test]
fn an_unknown_measurement_word_leaves_the_extent_without_a_distance_tail() {
    let frame = frame(SYMMETRIC, 9, Some(TAPER));
    let prologue = read(&frame).expect("a symmetric prologue");
    assert_eq!(
        prologue.extent(),
        Some(DesignExtrudeExtent::SymmetricDistance)
    );
    assert_eq!(prologue.distance_tail(), None);
    assert!(frame_stores(&scope(&frame, prologue), prologue));
}

#[test]
fn a_form_without_a_second_taper_behind_symmetric_extents_stays_unread() {
    let other_direction = frame(ONE_SIDED, 0, Some(TAPER));
    let no_taper = frame(SYMMETRIC, 2, None);
    let foreign_taper = frame(SYMMETRIC, 2, Some(99));
    let mut moved_count = frame(SYMMETRIC, 2, Some(TAPER));
    moved_count.reference_count += 10;
    let mut early_slots = frame(SYMMETRIC, 2, Some(TAPER));
    let last_reference = early_slots.first_side - 1 - MARKED_REFERENCE_LEN;
    early_slots.bytes[last_reference..early_slots.first_side].fill(0);
    for refused in [
        other_direction,
        no_taper,
        foreign_taper,
        moved_count,
        early_slots,
    ] {
        assert_eq!(read(&refused), None);
    }
}
