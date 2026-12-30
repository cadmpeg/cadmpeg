// SPDX-License-Identifier: Apache-2.0
use super::super::*;
use crate::test_support::test_b2::append_b2_frame;

const FACE: usize = 7;

fn child(distance: u8) -> u8 {
    4 * distance + 3
}

/// A group of two class-`65` lumps with one shell each. The rosters are the
/// payloads of the class-`61` records 3 and 6, before the face record 7.
fn two_lumps(rosters: [&[u8]; 2]) -> Option<GroupFaces> {
    let mut slots = vec![0x82, child(0), child(3), 9, 1];
    for value in [-1.0_f32, 1.0, -1.0, 1.0, -1.0, 1.0] {
        slots.extend(value.to_le_bytes());
    }
    slots.push(3);
    let mut bytes = Vec::new();
    bytes.extend([
        0xb2,
        0x13,
        0x5b,
        u8::try_from(slots.len()).expect("short group"),
        5,
    ]);
    bytes.extend(slots);
    for roster in rosters {
        append_b2_frame(&mut bytes, 0x65, &[0x81, child(0), 1, 0, 0, 0, 3, 0]);
        append_b2_frame(&mut bytes, 0x60, &[0x81, child(0)]);
        append_b2_frame(&mut bytes, 0x61, roster);
    }
    append_b2_frame(&mut bytes, 0x5f, &[0x82]);
    let alloc = Allocations::read(&bytes, 0, Some(bytes.len()));
    assert_eq!(alloc.records.len(), FACE + 1);
    alloc.faces_and_containers_from_group(&bytes, &alloc.records[0], true)
}

#[test]
fn a_face_that_two_lumps_name_belongs_to_both_with_the_sense_of_each() {
    let first = [0x81, child(3), 0, 0x13, 3];
    let second = [0x81, child(0), 0, 0x03, 3];

    let group = two_lumps([&first, &second]).expect("both lumps");

    assert_eq!(group.faces, [(3, FACE, true), (6, FACE, false)]);
    assert_eq!(group.containers, BTreeMap::from([(3, (2, 0)), (6, (5, 0))]));
}

#[test]
fn a_roster_that_names_a_face_twice_is_refused() {
    let first = [0x81, child(3), 0, 0x13, 3];
    let twice = [0x82, child(0), child(0), 0, 0x03, 3];

    assert!(two_lumps([&first, &twice]).is_none());
}
