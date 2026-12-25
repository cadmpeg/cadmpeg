// SPDX-License-Identifier: Apache-2.0
//! Member group records of a planar sketch.

use super::closed_square_inventory;
use super::text_member::list_member;
use crate::sketch::group_member::{admit, is_group_member_type};
use crate::sketch::project;
use crate::sketch::text::TextMember;
use crate::test_support::reference_list::push_list;
use crate::test_support::test_fixtures::{content, content_at};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

/// Record type of a planar-sketch member group.
const GROUP: [u8; 16] = [
    0x9d, 0x85, 0x8c, 0x5d, 0x53, 0x46, 0x66, 0xea, 0x4b, 0xf6, 0xda, 0xa1, 0x82, 0xa8, 0x38, 0xf2,
];
/// The ordinal a closure test lists. The square uses ordinals below it.
const GROUP_ORDINAL: u32 = 30;

fn push_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_i32(bytes: &mut Vec<u8>, value: i32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn qualified(index: u32) -> u32 {
    0x8000_0000 | index
}

fn empty_map(bytes: &mut Vec<u8>) {
    push_u16(bytes, 6);
    push_u16(bytes, 0x3000);
    push_u32(bytes, 0);
}

fn member_list(bytes: &mut Vec<u8>, indexes: &[u32], metadata: u32) {
    let count = u32::try_from(indexes.len()).expect("list count fits u32");
    let members: Vec<_> = indexes.iter().map(|index| qualified(*index)).collect();
    push_list(bytes, 2, &[count, metadata], &members);
}

/// State −1, one reference, the maps a version above 16 stores, and a
/// two-entry member list.
fn group(version: u8, state: i32, metadata: u32) -> Vec<u8> {
    let mut bytes = if version >= 28 {
        content_at(1, version, &[])
    } else {
        content(1)
    };
    push_i32(&mut bytes, state);
    push_u32(&mut bytes, qualified(4));
    if version > 16 {
        empty_map(&mut bytes);
        empty_map(&mut bytes);
    }
    member_list(&mut bytes, &[5, 6], metadata);
    bytes
}

fn admitted(bytes: &[u8], version: u8) -> bool {
    admit(GROUP, View::over_retained(bytes), version).is_ok()
}

#[test]
fn a_group_that_breaks_the_grammar_is_refused() {
    let mut trailing = group(20, -1, 0);
    trailing.push(0);
    let mut extension = content_at(1, 29, &[]);
    extension[14..18].copy_from_slice(&1u32.to_le_bytes());
    push_i32(&mut extension, -1);
    push_u32(&mut extension, qualified(4));
    empty_map(&mut extension);
    empty_map(&mut extension);
    member_list(&mut extension, &[5, 6], 16);
    assert!(!admitted(&trailing, 20));
    assert!(!admitted(&group(20, 0, 0), 20));
    assert!(!admitted(&group(20, -1, 0), 16));
    assert!(!admitted(&group(16, -1, 0), 20));
    assert!(!admitted(&extension, 29));
    assert!(is_group_member_type(GROUP));
    assert!(!is_group_member_type(crate::sketch::LINE_TYPE));
    assert!(admit(
        crate::sketch::LINE_TYPE,
        View::over_retained(&group(20, -1, 0)),
        20
    )
    .is_err());
}

#[test]
fn a_listed_group_member_does_not_keep_its_sketch_open() {
    let (mut square, _) = closed_square_inventory();
    list_member(&mut square, GROUP_ORDINAL);
    square.text_members.push(TextMember {
        segment_token: cadmpeg_ir::identity_key!("segment"),
        record_ordinal: GROUP_ORDINAL,
        box_member: None,
        role_failures: Vec::new(),
    });
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let projected = project(&ctx, &square, &[]).expect("sketch projection");
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.reads.entities.len(), 8);
    assert_eq!(projected.reads.sketches[0].profiles.len(), 1);
}
