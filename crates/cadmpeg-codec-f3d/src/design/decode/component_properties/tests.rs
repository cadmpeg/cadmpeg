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
