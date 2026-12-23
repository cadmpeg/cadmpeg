// SPDX-License-Identifier: Apache-2.0
//! Property tables of synthetic value payloads.

use super::{Item, Properties, PropertyValue};
use crate::native::CatiaCatalog;
use crate::test_support::test_object_graph::catalog_stream;

const FIRST: u8 = 0x37;
const SECOND: u8 = 0x38;
const CLASS: u8 = 0x39;
const WORD: u8 = 0x3a;

fn catalog() -> CatiaCatalog {
    let bytes = catalog_stream(&[
        "catalogManager",
        "catalogLinks",
        "",
        "first",
        "second",
        "class",
        "word",
    ]);
    let parsed = crate::catalog::parse(&bytes).catalogs;
    CatiaCatalog::from_source(parsed.into_iter().next().expect("one catalog"))
}

/// The property `first` with a kind, a value, and a null slot.
fn property(kind: [u8; 2], value: &[u8]) -> Vec<u8> {
    let mut bytes = vec![FIRST, 0x81, 0xe8, kind[0], kind[1], CLASS];
    bytes.extend_from_slice(value);
    bytes.push(0xfe);
    bytes
}

/// The property `second` with the integer 5.
const NEXT: [u8; 8] = [SECOND, 0x81, 0xe8, 0xc0, 0x1c, CLASS, 0x86, 0xfe];

fn real(value: f64) -> Vec<u8> {
    [&[0xe6][..], &value.to_le_bytes()].concat()
}

/// Whether the property after `payload` is read.
fn reads_the_next(payload: &[u8]) -> bool {
    let payload = [payload, &NEXT, &[0xfe]].concat();
    Properties::of(&payload, &catalog()).integer("second") == Some(5)
}

#[test]
fn a_kind_selects_the_form_of_the_value() {
    let one = real(2.5);
    let listed = [&[0x84, 0x81, 0xe7, 0xe9][..], &one].concat();
    for (kind, value, expected) in [
        (
            [0x00, 0x1c],
            vec![0x83],
            PropertyValue::One(Item::Integer(2)),
        ),
        (
            [0xc0, 0x08],
            vec![0xd1, 0xfe],
            PropertyValue::One(Item::Integer(254)),
        ),
        (
            [0x00, 0x1c],
            vec![0x80, 0xff, 0xff, 0xff, 0xff],
            PropertyValue::One(Item::Integer(-1)),
        ),
        (
            [0xd4, 0x17],
            vec![0x85],
            PropertyValue::One(Item::Integer(4)),
        ),
        (
            [0x00, 0x07],
            one.clone(),
            PropertyValue::One(Item::Real(2.5)),
        ),
        (
            [0x20, 0x07],
            listed,
            PropertyValue::List(vec![Item::Real(1.0), Item::Real(-1.0), Item::Real(2.5)]),
        ),
        (
            [0x20, 0x07],
            vec![0x81, 0x81],
            PropertyValue::List(Vec::new()),
        ),
        ([0x20, 0x1c], vec![0x81], PropertyValue::List(Vec::new())),
        (
            [0x20, 0x0a],
            vec![0x83, 0x81, 0xfe, 0x40],
            PropertyValue::Octets(&[0xfe, 0x40]),
        ),
        (
            [0x00, 0x18],
            vec![0x82, 0xe5, 2, 0, 0, 0, 0xfe, 0x40],
            PropertyValue::One(Item::Identity(Some(&[0xfe, 0x40]))),
        ),
        (
            [0x20, 0x18],
            vec![
                0x83, 0x81, 0x82, 0xe5, 1, 0, 0, 0, 0xfe, 0x81, 0x83, 0xe8, 0x01, 0x6f, 0x81,
            ],
            PropertyValue::List(vec![Item::Identity(Some(&[0xfe])), Item::Identity(None)]),
        ),
        ([0x00, 0x1c], vec![0xfe], PropertyValue::One(Item::Null)),
        ([0x20, 0x07], vec![0xfe], PropertyValue::One(Item::Null)),
    ] {
        let payload = property(kind, &value);
        let catalog = catalog();
        let properties = Properties::of(&payload, &catalog);
        assert_eq!(properties.one("first"), Some(&expected), "{kind:02x?}");
        assert!(reads_the_next(&payload), "{kind:02x?}");
    }
}

#[test]
fn a_text_property_states_its_entry_and_the_offset_of_its_token() {
    let catalog = catalog();
    for (value, offset) in [(vec![WORD], 6), (vec![0x32, 7, 0, 0, 0], 6)] {
        for kind in [0x12, 0x1d] {
            let payload = property([0xc0, kind], &value);
            let properties = Properties::of(&payload, &catalog);
            let text = properties.text("first").expect("a text");
            assert_eq!((text.offset, text.entry.value.as_str()), (offset, "word"));
        }
    }
}

#[test]
fn a_null_text_of_a_list_is_empty() {
    let catalog = catalog();
    for (kind, value, expected) in [
        (
            [0xe0, 0x12],
            vec![0x84, 0x81, WORD, 0xfe, WORD],
            Some(vec!["word", "", "word"]),
        ),
        ([0xc0, 0x12], vec![WORD], Some(vec!["word"])),
        ([0xe0, 0x1c], vec![0x82, 0x81, 0x83], None),
        ([0xe0, 0x12], vec![0x81, 0x81], None),
    ] {
        let payload = property(kind, &value);
        let properties = Properties::of(&payload, &catalog);
        assert_eq!(properties.texts("first"), expected, "{value:02x?}");
    }
}

/// The slot after a value selects an entry or is null.
#[test]
fn a_selected_slot_does_not_open_a_property() {
    let mut payload = property([0x00, 0x1c], &[0xc0]);
    *payload.last_mut().expect("a slot") = WORD;
    let catalog = catalog();
    let properties = Properties::of(&payload, &catalog);
    assert_eq!(properties.integer("first"), Some(63));
    assert!(reads_the_next(&payload));
}

/// Layout bit `01` stores a state between the value and the slot.
#[test]
fn a_layout_with_state_keeps_the_value() {
    let state = [
        &[0x88, 0x81, 0x81, 0x81, 0x81][..],
        &[0x80, 0xfe, 0xff, 0xff, 0xff, WORD, CLASS],
        &[0x83, 0xe7],
        &real(2.0),
        &[0x81],
    ]
    .concat();
    for layout in [0x01, 0x05] {
        let mut payload = vec![FIRST, 0x81, 0xe9, 0xc1, 0x12, layout, CLASS, WORD];
        payload.extend(&state);
        payload.push(0xfe);
        let catalog = catalog();
        let properties = Properties::of(&payload, &catalog);
        let text = properties.text("first").expect("a text");
        assert_eq!(text.entry.value, "word");
        assert!(reads_the_next(&payload));
    }
    let without = [FIRST, 0x81, 0xe9, 0xc1, 0x12, 0x04, CLASS, WORD, 0xfe];
    assert!(reads_the_next(&without));
}

#[test]
fn a_run_of_terminators_can_follow_each_property() {
    let payload = [&[0xfe][..], &property([0x00, 0x1c], &[0x82]), &[0xfe; 3]].concat();
    assert!(reads_the_next(&payload));
}

#[test]
fn the_properties_before_a_byte_of_no_property_are_read() {
    for tail in [
        &[0x00][..],
        &[SECOND, 0x81, 0xe7, 0x00, 0x1c, CLASS, 0x82, 0xfe],
        &[SECOND, 0x81, 0xe8, 0x00, 0x07, CLASS, 0xe6, 0],
        &[SECOND, 0x81, 0xe8, 0x20, 0x07, CLASS, 0x83, 0x81, 0xe7],
        &[SECOND, 0x81, 0xe8, 0x00],
    ] {
        let payload = [&property([0x00, 0x1c], &[0x83]), tail].concat();
        let catalog = catalog();
        let properties = Properties::of(&payload, &catalog);
        assert_eq!(properties.integer("first"), Some(2), "{tail:02x?}");
        assert_eq!(properties.one("second"), None, "{tail:02x?}");
    }
}

#[test]
fn a_repeated_property_has_no_one_value() {
    let payload = [NEXT, NEXT].concat();
    assert_eq!(Properties::of(&payload, &catalog()).integer("second"), None);
}
