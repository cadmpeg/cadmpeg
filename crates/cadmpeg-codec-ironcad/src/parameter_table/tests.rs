// SPDX-License-Identifier: Apache-2.0

use super::{frame, ParameterTable, PLACEMENT_TABLE};
use crate::shape_fixtures::{table, Dialect, Slot};

const DIALECTS: [Dialect; 2] = [Dialect::Modern, Dialect::Legacy];

#[test]
fn a_table_gives_its_values_and_the_offset_after_it() {
    for dialect in DIALECTS {
        let mut bytes = table(
            dialect,
            13,
            &[
                (55, Slot::Formula("1 + 2", 0.025)),
                (56, Slot::Unset),
                (1, Slot::Integer(1)),
                (37, Slot::Angle(1.5)),
                (9, Slot::Lengths(&[1.0, -0.5])),
            ],
        );
        let end = bytes.len();
        bytes.extend([7; 5]);
        let (read, after) = ParameterTable::read(&bytes).expect("the table reads");
        assert_eq!((read.kind, after), (13, end), "{dialect:?}");
        assert_eq!(read.real(55), Some(0.025));
        assert_eq!(read.real(37), Some(1.5));
        assert_eq!(read.reals(9), Some(vec![1.0, -0.5]));
        assert_eq!(read.integer(1), Some(1));
        assert_eq!(read.set().collect::<Vec<_>>(), [55, 1, 37, 9]);
    }
}

#[test]
fn a_slot_without_a_value_is_zero_and_an_absent_slot_is_nothing() {
    let bytes = table(Dialect::Modern, 13, &[(56, Slot::Unset)]);
    let (read, _) = ParameterTable::read(&bytes).expect("the table reads");
    assert_eq!(read.real(56), Some(0.0));
    assert!(!read.is_set(56));
    assert_eq!(read.real(55), None);
    assert_eq!(read.integer(56), None);
}

#[test]
fn the_lead_word_and_the_element_count_of_an_unset_slot_are_free() {
    let mut bytes = table(Dialect::Modern, 13, &[(56, Slot::Unset)]);
    bytes[24] = 9;
    bytes[32] = 0;
    let (read, _) = ParameterTable::read(&bytes).expect("the table reads");
    assert_eq!(read.real(56), Some(0.0));
}

#[test]
fn values_of_the_other_type_are_not_converted() {
    let slots = [(1, Slot::Integer(1)), (2, Slot::Lengths(&[1.0, 2.0]))];
    let bytes = table(Dialect::Modern, 13, &slots);
    let (read, _) = ParameterTable::read(&bytes).expect("the table reads");
    assert_eq!(read.real(1), None);
    assert_eq!(read.integer(2), None);
    assert_eq!(read.real(2), None, "an array is no single value");
}

#[test]
fn the_two_legacy_markers_open_the_same_table() {
    let mut bytes = table(Dialect::Legacy, 6, &[(1, Slot::Lengths(&[0.5]))]);
    let first = ParameterTable::read(&bytes);
    bytes[..4].copy_from_slice(&(-2_i32).to_le_bytes());
    assert!(first.is_some());
    assert_eq!(ParameterTable::read(&bytes), first);
}

#[test]
fn slot_nine_one_reflects_the_local_x_axis_of_a_frame() {
    let build = |slot9| {
        let mut slots = vec![(1, Slot::Lengths(&[0.01])), (7, Slot::Angle(0.0))];
        if let Some(slot) = slot9 {
            slots.push((9, slot));
        }
        let bytes = table(Dialect::Legacy, PLACEMENT_TABLE, &slots);
        let (read, _) = ParameterTable::read(&bytes).expect("the table reads");
        frame(&read, 1000.0)
    };
    let plain = build(None).expect("no slot 9");
    let zero = build(Some(Slot::Integer(0))).expect("slot 9 = 0");
    assert_eq!(plain, zero);
    assert!(plain.is_proper_rigid());
    let mirrored = build(Some(Slot::Integer(1))).expect("slot 9 = 1");
    assert!(!mirrored.is_proper_rigid());
    assert_eq!(
        mirrored.affine_rows(),
        [
            [-1.0, 0.0, 0.0, 10.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]
    );
    assert_eq!(build(Some(Slot::Integer(2))), None);
}

#[test]
fn a_table_that_breaks_its_grammar_does_not_read() {
    let whole = table(Dialect::Modern, 6, &[(1, Slot::Lengths(&[0.5]))]);
    assert!(ParameterTable::read(&whole).is_some());
    for end in 0..whole.len() {
        assert_eq!(ParameterTable::read(&whole[..end]), None, "cut at {end}");
    }
    // The slot starts at byte 24: four words, then the type, count and flags.
    for (what, at, value) in [
        ("marker", 0, 9),
        ("length", 4, 0xff),
        ("slot count", 20, 0xff),
        ("value type", 40, 3),
        ("value count", 42, 2),
        ("value flags", 44, 1),
    ] {
        let mut broken = whole.clone();
        broken[at] = value;
        assert_eq!(ParameterTable::read(&broken), None, "{what}");
    }
    let infinite = table(Dialect::Modern, 6, &[(1, Slot::Lengths(&[f64::INFINITY]))]);
    assert_eq!(ParameterTable::read(&infinite), None);
}

#[test]
fn array_slots_accept_fewer_stored_values_than_elements() {
    let mut bytes = table(
        Dialect::Legacy,
        17,
        &[
            (1, Slot::Integer(3)),
            (3, Slot::Lengths(&[0.01])),
            (6, Slot::Lengths(&[0.01, 0.005])),
        ],
    );
    // Find the array slot (index 6, elements 2) and raise its capacity to 4.
    let slot_header = [6_u32.to_le_bytes(), 2_u32.to_le_bytes()].concat();
    let at = bytes
        .windows(slot_header.len())
        .position(|window| window == slot_header)
        .expect("array slot header");
    bytes[at + 4..at + 8].copy_from_slice(&4_u32.to_le_bytes());

    let (read, after) = ParameterTable::read(&bytes).expect("short array table reads");
    assert_eq!((read.kind, after), (17, bytes.len()));
    assert_eq!(read.integer(1), Some(3));
    assert_eq!(read.real(3), Some(0.01));
    assert_eq!(read.reals(6), Some(vec![0.01, 0.005]));

    // Raising the stored count above the declared element capacity fails closed.
    let mut over = bytes.clone();
    over[at + 4..at + 8].copy_from_slice(&1_u32.to_le_bytes());
    assert_eq!(ParameterTable::read(&over), None);
}

#[test]
fn scalar_slots_reject_count_mismatch() {
    let mut bytes = table(Dialect::Legacy, 17, &[(3, Slot::Lengths(&[0.01]))]);
    let slot_header = [3_u32.to_le_bytes(), 1_u32.to_le_bytes()].concat();
    let at = bytes
        .windows(slot_header.len())
        .position(|window| window == slot_header)
        .expect("scalar slot header");
    bytes[at + 4..at + 8].copy_from_slice(&2_u32.to_le_bytes());
    assert_eq!(ParameterTable::read(&bytes), None);
}
