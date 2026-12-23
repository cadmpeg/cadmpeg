// SPDX-License-Identifier: Apache-2.0

use super::ComponentProperties;
use crate::test_support::indexed_header;

const TYPE_GUID: &str = "8EF00D65-F18D-4179-A644-FE0CA39943D6";

fn text(bytes: &mut Vec<u8>, value: &str) {
    let units = value.encode_utf16().collect::<Vec<_>>();
    bytes.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    bytes.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
}

/// Read `frame` as an aggregate of a type version without a head text.
fn component_properties(frame: &[u8]) -> Option<ComponentProperties> {
    super::component_properties(frame, 23)
}

fn ascii(bytes: &mut Vec<u8>, value: &str) {
    bytes.extend_from_slice(&u32::try_from(value.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(value.as_bytes());
}

/// The head up to its property block.
fn start() -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"259", 22);
    bytes.extend_from_slice(&[0; 9]);
    bytes
}

/// The byte and the scale that end the head.
fn end_head(bytes: &mut Vec<u8>) {
    bytes.push(1);
    bytes.extend_from_slice(&1.0_f32.to_le_bytes());
}

/// A head whose property block is empty, or absent.
fn head(block: bool) -> Vec<u8> {
    let mut bytes = start();
    bytes.push(u8::from(block));
    if block {
        bytes.extend_from_slice(&0_u32.to_le_bytes());
    }
    end_head(&mut bytes);
    bytes
}

/// An aggregate whose property block holds one property of type `kind`.
fn aggregate_with_property(kind: &str, value: &[u8]) -> Vec<u8> {
    let mut bytes = start();
    bytes.push(1);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    ascii(&mut bytes, "Sectionable");
    ascii(&mut bytes, kind);
    bytes.extend_from_slice(value);
    end_head(&mut bytes);
    slots(&mut bytes, false);
    groups(&mut bytes, BUILT_IN);
    bytes
}

/// Seven references and one null reference.
fn slots(bytes: &mut Vec<u8>, typed: bool) {
    for target in 30_u64..38 {
        if target == 34 {
            bytes.push(0);
            continue;
        }
        bytes.push(1);
        bytes.extend_from_slice(&target.to_le_bytes());
        if typed {
            bytes.extend_from_slice(&36_u32.to_le_bytes());
            bytes.extend_from_slice(TYPE_GUID.as_bytes());
        }
        bytes.extend_from_slice(&[0, 0]);
    }
}

type Group<'a> = (&'a str, &'a [(&'a str, &'a str)]);

fn groups(bytes: &mut Vec<u8>, groups: &[Group<'_>]) {
    bytes.extend_from_slice(&u32::try_from(groups.len()).unwrap().to_le_bytes());
    for (set, pairs) in groups {
        text(bytes, set);
        bytes.extend_from_slice(&u32::try_from(pairs.len()).unwrap().to_le_bytes());
        for (name, value) in *pairs {
            text(bytes, name);
            text(bytes, value);
        }
    }
    bytes.extend_from_slice(&301_u64.to_le_bytes());
}

fn aggregate(block: bool, typed: bool, stored: &[Group<'_>]) -> Vec<u8> {
    let mut bytes = head(block);
    slots(&mut bytes, typed);
    groups(&mut bytes, stored);
    bytes
}

const BUILT_IN: &[Group<'_>] = &[("", &[("Description", "Wide plate"), ("Part Number", "W-1")])];

#[test]
fn a_head_with_and_without_a_property_block_states_the_built_in_properties() {
    for (block, typed) in [(true, false), (true, true), (false, false), (false, true)] {
        assert_eq!(
            component_properties(&aggregate(block, typed, BUILT_IN)),
            Some(ComponentProperties {
                part_number: Some("W-1".to_owned()),
                description: Some("Wide plate".to_owned()),
                unassigned: Vec::new(),
            }),
            "block {block}, typed {typed}"
        );
    }
}

#[test]
fn both_values_of_the_head_byte_before_the_scale_are_read() {
    for (block, at) in [(true, 25), (false, 21)] {
        let mut bytes = aggregate(block, false, BUILT_IN);
        assert_eq!(bytes[at], 1);
        bytes[at] = 0;
        assert!(component_properties(&bytes).is_some(), "byte {at}");
    }
}

#[test]
fn an_aggregate_without_groups_states_no_property() {
    assert_eq!(
        component_properties(&aggregate(true, false, &[])),
        Some(ComponentProperties::default())
    );
}

#[test]
fn a_named_set_and_another_name_are_unassigned() {
    let stored: &[Group<'_>] = &[
        ("", &[("Part Number", "W-1"), ("Finish", "Anodized")]),
        ("BOARD", &[("Part Number", "R1"), ("Value", "10k")]),
    ];
    assert_eq!(
        component_properties(&aggregate(true, false, stored)),
        Some(ComponentProperties {
            part_number: Some("W-1".to_owned()),
            description: None,
            unassigned: [("", "Finish"), ("BOARD", "Part Number"), ("BOARD", "Value")]
                .map(|(set, name)| (set.to_owned(), name.to_owned()))
                .to_vec(),
        })
    );
}

#[test]
fn a_repeated_built_in_property_is_not_read() {
    for name in ["Part Number", "Description"] {
        let pairs = [(name, "A"), (name, "B")];
        assert_eq!(
            component_properties(&aggregate(true, false, &[("", &pairs)])),
            None,
            "{name}"
        );
    }
}

#[test]
fn a_head_with_another_value_is_not_read() {
    for (block, changes) in [
        (true, [(11, 1), (19, 1), (20, 2), (25, 2), (29, 0x40)]),
        (false, [(11, 1), (19, 1), (20, 2), (21, 2), (25, 0x40)]),
    ] {
        let stated = aggregate(block, false, BUILT_IN);
        assert!(component_properties(&stated).is_some());
        for (at, value) in changes {
            let mut bytes = stated.clone();
            bytes[at] = value;
            assert_eq!(
                component_properties(&bytes),
                None,
                "block {block}, byte {at}"
            );
        }
    }
}

#[test]
fn each_property_type_of_the_block_is_passed_at_its_width() {
    let mut text_value = Vec::new();
    text(&mut text_value, "wide");
    let mut byte_text = Vec::new();
    ascii(&mut byte_text, "{\"a\": \"\u{e9}\"}");
    let mut reference = vec![1];
    reference.extend_from_slice(&40_u64.to_le_bytes());
    reference.extend_from_slice(&[0, 0]);
    let mut typed_reference = vec![1];
    typed_reference.extend_from_slice(&40_u64.to_le_bytes());
    ascii(&mut typed_reference, TYPE_GUID);
    typed_reference.extend_from_slice(&[0, 0]);
    for (kind, value) in [
        ("IntrinsicMetaTypebool", vec![0]),
        ("IntrinsicMetaTypebool", vec![1]),
        ("IntrinsicMetaTypeuint64", 7_u64.to_le_bytes().to_vec()),
        ("IntrinsicMetaTypedouble", 0.5_f64.to_le_bytes().to_vec()),
        ("IntrinsicMetaTypeHString", byte_text),
        ("IntrinsicMetaTypeIString", text_value),
        ("StrongRefMetaType", reference),
        ("StrongRefMetaType", typed_reference),
    ] {
        let read = component_properties(&aggregate_with_property(kind, &value));
        assert_eq!(
            read.and_then(|read| read.part_number).as_deref(),
            Some("W-1"),
            "{kind}"
        );
    }
}

#[test]
fn a_block_property_of_another_type_or_value_is_not_read() {
    assert!(
        component_properties(&aggregate_with_property("IntrinsicMetaTypebool", &[1])).is_some()
    );
    for (kind, value) in [("IntrinsicMetaTypebool", 2), ("IntrinsicMetaTypebyte", 1)] {
        assert_eq!(
            component_properties(&aggregate_with_property(kind, &[value])),
            None,
            "{kind} {value}"
        );
    }
}

#[test]
fn the_head_text_belongs_to_two_type_versions() {
    for block in [false, true] {
        let mut stored = Vec::new();
        text(&mut stored, "1_3");
        let mut with_text = aggregate(block, false, BUILT_IN);
        let at = if block { 25 } else { 21 };
        with_text.splice(at..at, stored);
        let plain = aggregate(block, false, BUILT_IN);
        for version in 18..=23 {
            let stores_text = matches!(version, 20 | 21);
            for (bytes, has_text) in [(&with_text, true), (&plain, false)] {
                assert_eq!(
                    super::component_properties(bytes, version).is_some(),
                    stores_text == has_text,
                    "block {block}, version {version}, text {has_text}"
                );
            }
        }
    }
}

#[test]
fn a_slot_with_a_reference_to_another_segment_is_not_read() {
    let mut bytes = head(true);
    bytes.push(1);
    bytes.extend_from_slice(&30_u64.to_le_bytes());
    bytes.extend_from_slice(&[0, 1]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    let end = bytes.len();
    assert!(matches!(
        crate::bytes::take_reference(&bytes, &mut head(true).len().clone()),
        Some(crate::bytes::Reference::CrossSegment { .. })
    ));
    bytes.extend_from_slice(&[0; 7]);
    groups(&mut bytes, BUILT_IN);
    assert_eq!(component_properties(&bytes), None);
    bytes.splice(head(true).len()..end, [0]);
    assert!(component_properties(&bytes).is_some());
}

#[test]
fn a_slot_with_a_reference_to_another_document_is_not_read() {
    let reference = crate::test_support::cross_document_reference(30, "link");
    let mut at = 0;
    assert!(matches!(
        crate::bytes::take_reference(&reference, &mut at),
        Some(crate::bytes::Reference::CrossDocument { .. })
    ));
    let mut bytes = head(true);
    bytes.extend_from_slice(&reference[..at]);
    bytes.extend_from_slice(&[0; 7]);
    groups(&mut bytes, BUILT_IN);
    assert_eq!(component_properties(&bytes), None);
}

#[test]
fn groups_that_leave_no_room_for_the_counter_are_not_read() {
    let mut bytes = aggregate(true, false, BUILT_IN);
    assert!(component_properties(&bytes).is_some());
    bytes.pop();
    assert_eq!(component_properties(&bytes), None);
}
