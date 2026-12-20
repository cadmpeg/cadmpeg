// SPDX-License-Identifier: Apache-2.0
//! Member group records of a planar sketch.

use std::collections::HashSet;

use super::closed_square_inventory;
use super::text_member::list_member;
use crate::container::InventorContainer;
use crate::rse::{RecordFrameState, SegmentBulkState, SegmentKind};
use crate::sketch::curve::member_loss_counts;
use crate::sketch::group_member::{admit, is_group_member_type};
use crate::sketch::text::TextMember;
use crate::sketch::{inventory, project, SketchInventory};
use crate::test_support::test_fixtures::{content, content_at, primary_envelope_fixture};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::CodecError;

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
    push_u16(bytes, 2);
    push_u16(bytes, 0x3000);
    let count = u32::try_from(indexes.len()).expect("list count fits u32");
    push_u32(bytes, count);
    if count == 0 {
        return;
    }
    push_u32(bytes, count);
    push_u32(bytes, metadata);
    for index in indexes {
        push_u32(bytes, qualified(*index));
    }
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

fn inventory_with_record_at(payload: &[u8], version: u8) -> Result<SketchInventory, CodecError> {
    let bytes = primary_envelope_fixture();
    let payload = payload.to_vec();
    let arena = DecodeArena::new();
    let (setup_ctx, source) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("envelope view");
    let mut container = InventorContainer::open(&setup_ctx, source).expect("framed envelope");
    let segment = &mut container.rse.segments[0];
    segment.kind = SegmentKind::PmDc;
    segment
        .registry
        .as_mut()
        .expect("registry join fixture")
        .version_major = version;
    let SegmentBulkState::Framed(bulk) = &mut segment.bulk else {
        panic!("framed bulk fixture");
    };
    let RecordFrameState::Framed(table) = &mut bulk.records else {
        panic!("framed record fixture");
    };
    table.records[0].type_id = GROUP;
    table.records[0].payload = View::over_retained(&payload);
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("input view");
    inventory(&ctx, &container.rse)
}

#[test]
fn a_group_of_the_stated_grammar_is_admitted() {
    assert!(admitted(&group(16, -1, 0), 16));
    assert!(admitted(&group(20, -1, 0), 20));
    assert!(admitted(&group(23, -1, 0), 23));
    assert!(admitted(&group(29, -1, 16), 29));
}

#[test]
fn a_group_with_map_entries_is_admitted() {
    let mut bytes = content(1);
    push_i32(&mut bytes, -1);
    push_u32(&mut bytes, qualified(4));
    push_u16(&mut bytes, 6);
    push_u16(&mut bytes, 0x3000);
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, 8);
    push_u32(&mut bytes, qualified(7));
    bytes.extend_from_slice(&1.0f64.to_le_bytes());
    push_u16(&mut bytes, 6);
    push_u16(&mut bytes, 0x3000);
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, 16);
    push_u32(&mut bytes, 4);
    push_u32(&mut bytes, qualified(8));
    push_u32(&mut bytes, 0);
    member_list(&mut bytes, &[5, 6, 9], 0);
    assert!(admitted(&bytes, 20));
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
fn the_inventory_admits_a_group_member_and_keeps_a_broken_one_unresolved() {
    let admitted = inventory_with_record_at(&group(19, -1, 0), 19).expect("inventory");
    assert_eq!(admitted.text_members.len(), 1);
    assert!(admitted.text_members[0].box_member.is_none());
    let mut trailing = group(19, -1, 0);
    trailing.push(0);
    let refused = inventory_with_record_at(&trailing, 19).expect("inventory");
    assert!(refused.text_members.is_empty());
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

#[test]
fn admitted_group_members_report_a_pinned_loss_and_other_members_keep_theirs() {
    let unresolved = HashSet::from([("generated", 0), ("generated", 1)]);
    let admitted = HashSet::from([("generated", 0)]);
    let losses = member_loss_counts(
        &unresolved,
        &admitted,
        [GROUP, crate::sketch::LINE_TYPE]
            .into_iter()
            .enumerate()
            .map(|(ordinal, id)| {
                (
                    "generated",
                    u32::try_from(ordinal).expect("synthetic ordinal"),
                    id,
                )
            }),
    );
    let group = losses
        .iter()
        .find(|loss| loss.code.local_code() == "sketch.group-member-native")
        .expect("group loss");
    assert!(group.message.contains("Retained 1"));
    assert!(group.message.contains("stores no curve"));
    assert!(losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.member-native"
            && loss.message.contains("Retained 1")));
    assert_eq!(losses.len(), 2);
}
