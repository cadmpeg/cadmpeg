// SPDX-License-Identifier: Apache-2.0
//! Host entity metadata tests: face-colour binding, body membership, and Facts semantics.

use super::{scan_metadata, FACE_COLOR_FAMILY};
use cadmpeg_parasolid::xt::emitted::entity::{attribute_slot_count, scan_entities};

fn pointer(out: &mut Vec<u8>, value: u16) {
    cadmpeg_parasolid::pointer::write(out, u32::from(value)).unwrap();
}

fn bare_entity(attr: u16, seq: u32, disc: u16, refs: &[u16]) -> Vec<u8> {
    let mut bytes = vec![0, 0x51];
    bytes.extend_from_slice(&1_u32.to_be_bytes());
    bytes.extend_from_slice(&attr.to_be_bytes());
    bytes.extend_from_slice(&seq.to_be_bytes());
    bytes.extend_from_slice(&disc.to_be_bytes());
    bytes.extend(refs.iter().flat_map(|reference| reference.to_be_bytes()));
    bytes
}

fn bare_entity_slots(attr: u16, seq: u32, disc: u16, flo: u8, refs: &[u16]) -> Vec<u8> {
    let mut bytes = vec![0, 0x51];
    bytes.extend_from_slice(&u32::from(flo).to_be_bytes());
    pointer(&mut bytes, attr);
    bytes.extend_from_slice(&seq.to_be_bytes());
    pointer(&mut bytes, disc);
    for reference in refs {
        pointer(&mut bytes, *reference);
    }
    bytes
}

fn prefixed_entity(attr: u16, seq: u32, disc: u16, refs: &[u16]) -> Vec<u8> {
    let mut bytes = vec![0, 0x51];
    bytes.extend_from_slice(&1_u32.to_be_bytes());
    bytes.extend_from_slice(&attr.to_be_bytes());
    bytes.extend_from_slice(&seq.to_be_bytes());
    bytes.extend_from_slice(&disc.to_be_bytes());
    for reference in refs {
        bytes.push(1);
        bytes.extend_from_slice(&reference.to_be_bytes());
    }
    bytes.push(0);
    bytes
}

fn color(attr: u16, rgb: [f64; 3], prefixed: bool) -> Vec<u8> {
    let mut bytes = vec![0, 0x53];
    if prefixed {
        bytes.push(0xff);
    }
    bytes.extend_from_slice(&3_u32.to_be_bytes());
    bytes.extend_from_slice(&attr.to_be_bytes());
    for channel in rgb {
        bytes.extend_from_slice(&channel.to_be_bytes());
    }
    bytes
}

fn attribute_definition(family: &str, definition: u16) -> Vec<u8> {
    let name = family.as_bytes();
    let mut bytes = vec![0, 0x4f];
    bytes.extend_from_slice(
        &u32::try_from(name.len())
            .expect("name length fits u32")
            .to_be_bytes(),
    );
    bytes.extend_from_slice(&15_u16.to_be_bytes());
    bytes.extend_from_slice(name);
    bytes.extend_from_slice(&[0, 0x50]);
    bytes.extend_from_slice(&1_u32.to_be_bytes());
    bytes.extend_from_slice(&definition.to_be_bytes());
    bytes.extend_from_slice(&1_u16.to_be_bytes());
    bytes.extend_from_slice(&15_u16.to_be_bytes());
    bytes.extend_from_slice(&8001_u32.to_be_bytes());
    bytes.extend([0; 8]);
    bytes.extend_from_slice(&1_u16.to_be_bytes());
    bytes.extend([0; 14]);
    bytes.push(2);
    bytes
}

fn face_color_definition(definition: u16) -> Vec<u8> {
    attribute_definition(FACE_COLOR_FAMILY, definition)
}

#[test]
fn face_color_requires_the_adjacent_record_boundary() {
    let mut bytes = face_color_definition(16);
    bytes.extend(bare_entity(700, 1, 16, &[0, 0, 0, 0, 0, 900]));
    bytes.extend_from_slice(&[0xaa, 0xbb]);
    bytes.extend(color(900, [0.25, 0.5, 0.75], false));

    let facts = scan_metadata(&bytes, false);

    assert!(facts.face_colors.is_empty());
    assert_eq!(facts.unresolved_face_colors, 0);
}

#[test]
fn prefixed_face_color_uses_the_terminated_face_boundary() {
    let mut bytes = face_color_definition(16);
    bytes.extend(prefixed_entity(700, 4, 16, &[0, 0, 0, 0, 0, 900]));
    bytes.extend(color(900, [0.25, 0.5, 0.75], true));

    let facts = scan_metadata(&bytes, true);

    assert_eq!(facts.face_colors.len(), 1);
    assert_eq!(facts.face_colors[0].face_attr, 700);
    assert_eq!(facts.face_colors[0].color_attr, 900);
    assert_eq!(facts.face_colors[0].face_seq, 4);
}

#[test]
fn named_face_color_uses_inline_record_when_link_is_null_like() {
    let mut bytes = face_color_definition(16);
    bytes.extend(bare_entity(700, 1, 16, &[0, 0, 0, 0, 0, 1]));
    bytes.extend(color(900, [0.25, 0.5, 0.75], false));

    let facts = scan_metadata(&bytes, false);

    assert_eq!(facts.face_colors.len(), 1);
    assert_eq!(facts.face_colors[0].color_attr, 900);
}

#[test]
fn named_non_face_definition_does_not_select_a_face_color_family() {
    let mut bytes = attribute_definition("OTHER_FAMILY", 0x15);
    bytes.extend(bare_entity(700, 1, 0x15, &[0, 0, 0, 0, 0, 900]));
    bytes.extend(color(900, [0.25, 0.5, 0.75], false));

    let facts = scan_metadata(&bytes, false);

    assert!(facts.face_colors.is_empty());
    assert!(facts.face_color_versions.is_empty());
}

#[test]
fn unsupported_definition_framing_does_not_use_structural_color_fallback() {
    let mut bytes = face_color_definition(16);
    let field_names = 8 + FACE_COLOR_FAMILY.len() + 24;
    // Remainder word -32768 has no int16 magnitude (`parasolid.md` §1).
    bytes.splice(field_names..field_names + 2, [0x80, 0x00, 0, 1]);
    bytes.extend(bare_entity(700, 1, 16, &[0, 0, 0, 0, 0, 1]));
    bytes.extend(color(900, [0.25, 0.5, 0.75], false));

    let facts = scan_metadata(&bytes, false);

    assert!(facts.face_colors.is_empty());
    assert!(facts.face_color_versions.is_empty());
}

#[test]
fn conflicting_definition_does_not_use_structural_color_fallback() {
    let mut bytes = face_color_definition(16);
    bytes.extend(attribute_definition("OTHER_FAMILY", 16));
    bytes.extend(bare_entity(700, 1, 16, &[0, 0, 0, 0, 0, 900]));
    bytes.extend(color(900, [0.25, 0.5, 0.75], false));

    let facts = scan_metadata(&bytes, false);

    assert!(facts.face_colors.is_empty());
    assert!(facts.face_color_versions.is_empty());
}

#[test]
fn unrelated_adjacent_color_does_not_replace_the_referenced_color() {
    let mut bytes = face_color_definition(16);
    bytes.extend(bare_entity(700, 1, 16, &[0, 0, 0, 0, 0, 900]));
    bytes.extend(color(901, [0.25, 0.5, 0.75], false));

    let facts = scan_metadata(&bytes, false);

    assert!(facts.face_colors.is_empty());
    assert_eq!(facts.unresolved_face_colors, 0);
}

#[test]
fn referenced_color_uses_a_framed_inline_face_link() {
    let mut bytes = face_color_definition(16);
    bytes.extend(bare_entity(700, 1, 16, &[0, 0, 0, 0, 0, 900]));
    bytes.extend(bare_entity(701, 2, 16, &[0, 0, 0, 0, 700, 901]));
    bytes.extend(color(900, [0.25, 0.5, 0.75], false));

    let facts = scan_metadata(&bytes, false);

    assert_eq!(facts.face_colors.len(), 1);
    assert_eq!(facts.face_colors[0].face_attr, 700);
    assert_eq!(facts.face_colors[0].color_attr, 900);
}

#[test]
fn inline_face_link_frames_a_contiguous_color_run() {
    let mut bytes = face_color_definition(16);
    bytes.extend(bare_entity(700, 1, 16, &[0, 0, 0, 0, 0, 900]));
    bytes.extend(bare_entity(701, 2, 16, &[0, 0, 0, 0, 700, 901]));
    bytes.extend(color(900, [0.25, 0.5, 0.75], false));
    bytes.extend(color(901, [0.75, 0.5, 0.25], false));

    let facts = scan_metadata(&bytes, false);

    assert_eq!(facts.face_colors.len(), 2);
    assert!(facts
        .face_colors
        .iter()
        .any(|color| color.face_attr == 700 && color.color_attr == 900));
    assert!(facts
        .face_colors
        .iter()
        .any(|color| color.face_attr == 701 && color.color_attr == 901));
}

#[test]
fn bare_attribute_slot_counts_use_flo_only() {
    let seven = bare_entity_slots(700, 1, 0x9999, 2, &[2, 3, 4, 5, 6, 7, 8]);
    let nine = bare_entity_slots(701, 2, 0x1a, 4, &[9, 10, 11, 12, 13, 14, 15, 16, 17]);
    let terminal = bare_entity_slots(702, 3, 0x06, 2, &[18, 19, 1, 1, 1, 1, 1]);
    let ten = bare_entity_slots(703, 4, 0x1c, 5, &[20, 21, 22, 1, 1, 23, 1, 1, 1, 1]);
    let mut bytes = seven.clone();
    bytes.extend_from_slice(&nine);
    bytes.extend_from_slice(&terminal);
    bytes.extend_from_slice(&ten);
    bytes.extend([0; 16]);

    let records = scan_entities(&bytes, false);
    assert_eq!(records.len(), 4);
    assert_eq!(records[0].refs.len(), 7);
    assert_eq!(records[0].end, seven.len());
    assert_eq!(records[1].refs.len(), 9);
    assert_eq!(records[1].end, seven.len() + nine.len());
    assert_eq!(records[2].refs, [18, 19, 1, 1, 1, 1, 1]);
    assert_eq!(records[2].end, seven.len() + nine.len() + terminal.len());
    assert_eq!(records[3].refs, [20, 21, 22, 1, 1, 23, 1, 1, 1, 1]);
    assert_eq!(
        records[3].end,
        seven.len() + nine.len() + terminal.len() + ten.len()
    );
    assert_eq!(attribute_slot_count(1), Some(6));
    assert_eq!(attribute_slot_count(3), Some(8));
    assert_eq!(attribute_slot_count(5), Some(10));
    assert_eq!(attribute_slot_count(0), None);
}
