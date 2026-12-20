// SPDX-License-Identifier: Apache-2.0
//! Reference-form occurrence identity and placement unit tests.

use super::*;

#[test]
fn reference_form_occurrence_ends_after_its_record_reference() {
    let bytes = reference_occurrence_fixture(38, 0x8000_00c9);
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic occurrence fits policy");
    let occurrence = parse_occurrence(&ctx, root, 15).expect("reference-form occurrence");
    assert_eq!(occurrence.occurrence_id, 38);
    assert_eq!(occurrence.child_reference, 0x8000_004c);
    assert_eq!(occurrence.flags, 0x0200);

    let low = reference_occurrence_fixture(38, 0x0000_00c9);
    let (ctx, root) = DecodeContext::from_root_bytes(&low, &arena, &DecodePolicy::default())
        .expect("synthetic occurrence fits policy");
    assert!(parse_occurrence(&ctx, root, 15).is_err());

    let mut trailed = reference_occurrence_fixture(38, 0x8000_00c9);
    push_u32(&mut trailed, 18);
    let (ctx, root) = DecodeContext::from_root_bytes(&trailed, &arena, &DecodePolicy::default())
        .expect("synthetic occurrence fits policy");
    assert!(parse_occurrence(&ctx, root, 15).is_err());
}

#[test]
fn reference_form_placement_continues_at_the_graphics_index() {
    let bytes = reference_placement_fixture(38, 0x8000_00c9);
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic placement fits policy");
    let placement = parse_placement(&ctx, root, 27).expect("reference-form placement");
    assert_eq!(placement.occurrence_id, 38);
    assert_eq!(placement.branch, 2);
    assert_eq!(placement.graphics_state, 7);
    assert_eq!(placement.graphics_index, 0x0a);
    assert_eq!(placement.object_reference, 0x8000_000d);
    assert_eq!(placement.suffix.window().len(), 4);

    let mut repeated = bytes.clone();
    let at = repeated.len() - 8;
    repeated[at] ^= 1;
    let (ctx, root) = DecodeContext::from_root_bytes(&repeated, &arena, &DecodePolicy::default())
        .expect("synthetic placement fits policy");
    assert!(parse_placement(&ctx, root, 27).is_err());
}

fn reference_occurrence_fixture(occurrence_id: u32, reference: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 6);
    push_u16(&mut bytes, 31);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0x0200);
    push_u32(&mut bytes, 0x8000_0003);
    push_u32(&mut bytes, 9);
    push_u32(&mut bytes, u32::MAX);
    push_u32(&mut bytes, u32::MAX);
    push_u32(&mut bytes, 0x3000_0002);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 5);
    push_u32(&mut bytes, 0x3000_0002);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0x8000_004c);
    push_u16(&mut bytes, 0x0202);
    push_u32(&mut bytes, occurrence_id);
    push_u32(&mut bytes, reference);
    bytes
}

fn reference_placement_fixture(occurrence_id: u32, reference: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 0);
    push_u16(&mut bytes, 0xa2);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0);
    bytes.push(1);
    push_u16(&mut bytes, 0x8421);
    push_u16(&mut bytes, 0x7bde);
    bytes.push(2);
    bytes.push(7);
    push_u32(&mut bytes, occurrence_id);
    push_u32(&mut bytes, reference);
    push_u32(&mut bytes, 0x0a);
    push_u32(&mut bytes, 0x8000_000d);
    push_u32(&mut bytes, occurrence_id);
    bytes.extend_from_slice(&[0xff; 4]);
    bytes
}
