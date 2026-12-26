// SPDX-License-Identifier: Apache-2.0

use super::ParameterTable;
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
