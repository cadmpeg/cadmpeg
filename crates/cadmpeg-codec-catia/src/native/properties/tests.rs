// SPDX-License-Identifier: Apache-2.0
//! Property tables of synthetic value payloads.

use super::Properties;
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
