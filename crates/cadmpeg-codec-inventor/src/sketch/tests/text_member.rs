// SPDX-License-Identifier: Apache-2.0
//! Text member records of a sketch.

use super::closed_square_inventory;
use super::projection;
use crate::pmdc::{PmDcReference, PmDcReferenceList};
use crate::record_identity::Located;
use crate::sketch::text::{parse_member, ParsedTextMember, TextMember};
use crate::sketch::{SketchInventory, SKETCH_TYPE};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

const TEXT_ORDINAL: u32 = 30;
const ANCHOR_ORDINAL: u32 = 31;
const GROUP_ORDINAL: u32 = 32;
const TEXT_TYPE: [u8; 16] = [
    0x01, 0x3c, 0xbb, 0x1f, 0xd2, 0x11, 0x4d, 0x68, 0xa0, 0x00, 0x9e, 0x9a, 0x3c, 0x3a, 0xa0, 0x76,
];
const ANCHOR_TYPE: [u8; 16] = [
    0x7f, 0x34, 0x10, 0x25, 0xae, 0x4a, 0x79, 0x96, 0x1d, 0x90, 0x47, 0x86, 0x9d, 0x5f, 0x4e, 0x48,
];
const GROUP_TYPE: [u8; 16] = [
    0x0e, 0xad, 0x98, 0x7a, 0xb9, 0x49, 0x5c, 0xee, 0xfc, 0x18, 0x67, 0x87, 0xa2, 0xa2, 0x06, 0x43,
];

pub(super) fn list_member(inventory: &mut SketchInventory, ordinal: u32) {
    let sketch = &inventory.sketches[0];
    let (marker, metadata, mut references) = sketch.entities.clone().into_parts();
    references
        .push(PmDcReference::new(ordinal + 1, false).expect("test reference index fits 31 bits"));
    let mut payload = (**sketch).clone();
    payload.entities =
        PmDcReferenceList::new(marker, metadata, references).expect("extended entity list");
    inventory.sketches[0] = Located::new(
        payload,
        crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        2,
    );
}

fn text_member(ordinal: u32, parsed: Option<ParsedTextMember>) -> TextMember {
    TextMember {
        segment_token: cadmpeg_ir::identity_key!("segment"),
        record_ordinal: ordinal,
        box_member: None,
        role_failures: Vec::new(),
        parsed,
    }
}

fn push_header(bytes: &mut Vec<u8>, version: u8, stamps: usize) {
    bytes.extend_from_slice(&0_u32.to_le_bytes()); // header_value
    bytes.extend_from_slice(&1_u16.to_le_bytes()); // header_id
    bytes.extend_from_slice(&0_u32.to_le_bytes()); // next
    bytes.extend_from_slice(&0_u32.to_le_bytes()); // flags
    if version >= 28 {
        bytes.extend_from_slice(&0_u32.to_le_bytes()); // flags_extension
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes()); // context
    bytes.extend_from_slice(&1_u32.to_le_bytes()); // source_index
    for _ in 0..stamps {
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
    }
}

fn push_utf16(bytes: &mut Vec<u8>, text: &str) {
    let units = text.encode_utf16().collect::<Vec<_>>();
    bytes.extend_from_slice(
        &u32::try_from(units.len())
            .expect("text length fits u32")
            .to_le_bytes(),
    );
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
}

fn ref_packed(ordinal: u32) -> u32 {
    (ordinal + 1) | 0x8000_0000
}

fn text_payload(version: u8, text_1: &str, text_2: &str, sketch_ord: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_header(&mut bytes, version, 2);
    for value in [0.0_f64, 1.0, 0.0, std::f64::consts::FRAC_PI_2] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(
        &u32::try_from(text_1.encode_utf16().count())
            .expect("text code-unit count fits u32")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&1.0_f32.to_le_bytes());
    bytes.extend_from_slice(&[0; 17]);
    bytes.extend_from_slice(&0.065_f64.to_le_bytes());
    push_utf16(&mut bytes, text_1);
    for value in [1_u32, 3, 0, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for _ in 0..2 {
        bytes.extend_from_slice(&0x3000_0002_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
    }
    for value in [-1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&0x20_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&ref_packed(sketch_ord).to_le_bytes());
    bytes.extend_from_slice(&0x3000_0002_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    push_utf16(&mut bytes, text_2);
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&0x0131_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 19]);
    bytes
}

fn anchor_payload(version: u8, point_ord: u32, text_ord: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_header(&mut bytes, version, 1);
    bytes.extend_from_slice(&ref_packed(point_ord).to_le_bytes());
    bytes.extend_from_slice(&ref_packed(text_ord).to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes
}

fn group_payload(version: u8, owner_ord: u32, entities: [u32; 8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_header(&mut bytes, version, 1);
    bytes.extend_from_slice(&ref_packed(owner_ord).to_le_bytes());
    for _ in 0..2 {
        bytes.extend_from_slice(&0x3000_0006_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
    }
    let flags = if version == 25 { 0_u32 } else { 0x10_u32 };
    bytes.extend_from_slice(&flags.to_le_bytes());
    for ord in entities {
        bytes.extend_from_slice(&ref_packed(ord).to_le_bytes());
    }
    bytes.push(0);
    bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    bytes
}

#[test]
fn a_listed_text_member_does_not_keep_its_sketch_open() {
    let (mut inventory, _) = closed_square_inventory();
    list_member(&mut inventory, TEXT_ORDINAL);
    inventory.text_members.push(text_member(TEXT_ORDINAL, None));
    let projected = projection(&inventory);
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.reads.entities.len(), 8);
    assert_eq!(projected.reads.sketches[0].profiles.len(), 1);
    assert!(projected.reads.texts.is_empty());
}

#[test]
fn a_text_member_at_another_ordinal_does_not_close_the_sketch() {
    let (mut inventory, _) = closed_square_inventory();
    list_member(&mut inventory, TEXT_ORDINAL);
    inventory
        .text_members
        .push(text_member(TEXT_ORDINAL + 1, None));
    let projected = projection(&inventory);
    assert!(projected.reads.sketches.is_empty());
}

#[test]
fn text_member_records_parse_in_versions_25_and_28_and_refuse_mismatch() {
    let arena = DecodeArena::new();
    for version in [25_u8, 28] {
        let tb = text_payload(version, "\\F5;C\\F1;", "\\F5;C\\F1;", 2);
        let (ctx, view) =
            DecodeContext::from_root_bytes(&tb, &arena, &DecodePolicy::service()).expect("ctx");
        let parsed = parse_member(&ctx, TEXT_TYPE, view, version).expect("valid text");
        assert!(matches!(parsed, ParsedTextMember::Text { ref text, .. } if text == "\\F5;C\\F1;"));

        let ab = anchor_payload(version, 10, TEXT_ORDINAL);
        let (ctx, view) =
            DecodeContext::from_root_bytes(&ab, &arena, &DecodePolicy::service()).expect("ctx");
        assert!(matches!(
            parse_member(&ctx, ANCHOR_TYPE, view, version),
            Ok(ParsedTextMember::Anchor { .. })
        ));

        let gb = group_payload(version, 40, [14, 15, 16, 17, 10, 11, 12, 13]);
        let (ctx, view) =
            DecodeContext::from_root_bytes(&gb, &arena, &DecodePolicy::service()).expect("ctx");
        assert!(matches!(
            parse_member(&ctx, GROUP_TYPE, view, version),
            Ok(ParsedTextMember::Group { .. })
        ));

        let mismatched = text_payload(version, "\\F5;C\\F1;", "\\F6;D\\F1;", 2);
        let (ctx, view) =
            DecodeContext::from_root_bytes(&mismatched, &arena, &DecodePolicy::service())
                .expect("ctx");
        assert!(matches!(
            parse_member(&ctx, TEXT_TYPE, view, version),
            Err(cadmpeg_core::CodecError::Malformed(_))
        ));
    }
    let unsupported = text_payload(23, "A", "A", 2);
    let (ctx, view) =
        DecodeContext::from_root_bytes(&unsupported, &arena, &DecodePolicy::service())
            .expect("ctx");
    assert!(matches!(
        parse_member(&ctx, TEXT_TYPE, view, 23),
        Err(cadmpeg_core::CodecError::NotImplemented(_))
    ));
}

#[test]
fn a_verified_text_trio_projects_as_sketch_text_with_frame() {
    let (mut inventory, _) = closed_square_inventory();
    // closed_square_inventory has 4 points at (0,0), (1,0), (1,1), (0,1) cm (ordinals 10..=13)
    // and 4 lines (ordinals 14..=17) on sketch ordinal 2.
    let points: Vec<u32> = inventory
        .entities
        .iter()
        .filter(|e| matches!(e.kind, crate::sketch::PmDcSketchEntityKind::Point { .. }))
        .map(|e| e.identity.record_ordinal)
        .collect();
    let lines: Vec<u32> = inventory
        .entities
        .iter()
        .filter(|e| matches!(e.kind, crate::sketch::PmDcSketchEntityKind::Line { .. }))
        .map(|e| e.identity.record_ordinal)
        .collect();
    assert_eq!(points.len(), 4);
    assert_eq!(lines.len(), 4);
    let mut group_refs = [0_u32; 8];
    group_refs[..4].copy_from_slice(&lines[..4]);
    group_refs[4..].copy_from_slice(&points[..4]);
    let text = ParsedTextMember::Text {
        anchor: [0.0, 0.0, 0.0],
        rotation: 0.0,
        text: "\\F5;C\\F1;".to_owned(),
        bbox_min: [0.0, 0.0, 0.0],
        bbox_max: [2.0, 1.0, 0.0],
        sketch_ref: PmDcReference::new(inventory.sketches[0].identity.record_ordinal + 1, true)
            .expect("sketch ref"),
    };
    let anchor = ParsedTextMember::Anchor {
        point: PmDcReference::new(points[0] + 1, true).expect("point ref"),
        text: PmDcReference::new(TEXT_ORDINAL + 1, true).expect("text ref"),
    };
    let group = ParsedTextMember::Group {
        entities: group_refs.map(|o| PmDcReference::new(o + 1, true).expect("entity ref")),
    };
    for (ord, parsed) in [
        (TEXT_ORDINAL, Some(text)),
        (ANCHOR_ORDINAL, Some(anchor)),
        (GROUP_ORDINAL, Some(group)),
    ] {
        list_member(&mut inventory, ord);
        inventory.text_members.push(text_member(ord, parsed));
    }
    let projected = projection(&inventory);
    assert_eq!(projected.reads.texts.len(), 1);
    assert_eq!(
        projected.reads.texts[0].native_ref,
        format!("inventor:rse:record#segment-{TEXT_ORDINAL}")
    );
    assert_eq!(projected.reads.texts[0].content.as_str(), "\\F5;C\\F1;");
    assert_eq!(projected.reads.texts[0].frame.len(), 4);
    assert_eq!(projected.reads.projected_text_members.len(), 3);
    let style_note = crate::sketch::text::style_loss(projected.reads.texts.len())
        .expect("projected sketch text emits style loss");
    assert_eq!(
        style_note.code,
        crate::loss::InventorLossCode::SketchTextStyleNative.kind()
    );

    // Negative check: shifted bbox corner refuses projection and leaves all 3 members native.
    inventory.text_members[0].parsed = Some(ParsedTextMember::Text {
        anchor: [0.0, 0.0, 0.0],
        rotation: 0.0,
        text: "\\F5;C\\F1;".to_owned(),
        bbox_min: [0.0, 0.0, 0.0],
        bbox_max: [3.0, 1.0, 0.0],
        sketch_ref: PmDcReference::new(inventory.sketches[0].identity.record_ordinal + 1, true)
            .expect("sketch ref"),
    });
    let rejected = projection(&inventory);
    assert!(rejected.reads.texts.is_empty());
    assert!(rejected.reads.projected_text_members.is_empty());
}
