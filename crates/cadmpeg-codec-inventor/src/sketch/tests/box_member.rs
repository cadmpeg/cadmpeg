// SPDX-License-Identifier: Apache-2.0
//! Box frame and box group member records of a sketch.

use super::closed_square_inventory;
use super::text_member::list_member;
use crate::pmdc::PmDcReference;
use crate::record_identity::Located;
use crate::sketch::box_member::{admit, check_roles, BoxMember, BoxRole};
use crate::sketch::text::TextMember;
use crate::sketch::{PmDcSketchEntityPayload, SketchInventory};
use crate::test_support::test_fixtures::content;
use cadmpeg_core::decode::View;

/// Record type of a box frame.
const FRAME: [u8; 16] = [
    0x08, 0xdb, 0x93, 0xdc, 0xc1, 0x49, 0xf2, 0x6f, 0xf2, 0x29, 0xec, 0xb1, 0x80, 0x4d, 0x97, 0x84,
];
/// The segment major version of the admitted body grammar.
const VERSION: u8 = 19;

fn reference(index: u32) -> [u8; 4] {
    (0x8000_0000 | index).to_le_bytes()
}

/// A box frame body: sketch reference, width, height, corner, a u32 value, a
/// placement matrix with explicit cells 3 and 7, and the fixed tail.
fn frame(width: f64, height: f64, sketch: u32) -> Vec<u8> {
    let mut bytes = content(0);
    bytes.extend_from_slice(&reference(sketch));
    for value in [width, height, -1.0, 3.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&0x8421u16.to_le_bytes());
    bytes.extend_from_slice(&0x7b56u16.to_le_bytes());
    for value in [-1.0f64, 3.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0x0100u16.to_le_bytes());
    bytes.extend_from_slice(&1.0f64.to_le_bytes());
    bytes.push(1);
    bytes
}

fn admitted(type_id: [u8; 16], bytes: &[u8], version: u8) -> bool {
    admit(type_id, View::over_retained(bytes), version).is_ok()
}

#[test]
fn a_frame_that_breaks_the_grammar_is_refused() {
    let mut trailing = frame(4.0, 2.0, 1);
    trailing.push(0);
    let truncated = frame(4.0, 2.0, 1)[..frame(4.0, 2.0, 1).len() - 1].to_vec();
    assert!(!admitted(FRAME, &trailing, VERSION));
    assert!(!admitted(FRAME, &truncated, VERSION));
    assert!(!admitted(FRAME, &frame(0.0, 2.0, 1), VERSION));
    assert!(!admitted(FRAME, &frame(4.0, -2.0, 1), VERSION));
    assert!(!admitted(FRAME, &frame(4.0, f64::NAN, 1), VERSION));
    assert!(!admitted(FRAME, &frame(4.0, 2.0, 0), VERSION));
}

/// Record ordinal of the frame in the synthetic sketch.
const FRAME_ORDINAL: u32 = 20;
/// Record ordinal of the group in the synthetic sketch.
const GROUP_ORDINAL: u32 = 21;
/// Reference index of the frame record.
const FRAME_INDEX: u32 = FRAME_ORDINAL + 1;
/// Reference index of the sketch record of the square.
const SKETCH_INDEX: u32 = 3;
/// Reference index that no record of the synthetic sketch holds.
const OTHER_SKETCH_INDEX: u32 = 99;
/// Reference indices of the four corner points of the square.
const POINTS: [u32; 4] = [4, 5, 6, 7];
/// Reference indices of the four lines of the square.
const LINES: [u32; 4] = [8, 9, 10, 11];
/// Entity-flag bit of a box line.
const BOX_LINE_BIT: u32 = 0x8_0000;

fn reference_to(index: u32) -> PmDcReference {
    PmDcReference::new(index, false).expect("test reference index fits 31 bits")
}

fn replace_entity(
    inventory: &mut SketchInventory,
    index: usize,
    edit: impl FnOnce(&mut PmDcSketchEntityPayload),
) {
    let mut payload = PmDcSketchEntityPayload::clone(&inventory.entities[index]);
    edit(&mut payload);
    let identity = inventory.entities[index].identity.clone();
    inventory.entities[index] = Located::new(
        payload,
        identity.type_id.clone(),
        identity.segment_token.clone(),
        identity.record_ordinal,
    );
}

/// The square with box lines, a frame, and a group, all listed by the sketch.
/// `frame_sketch` is the frame sketch reference and `group` the seven group
/// references.
fn box_inventory(frame_sketch: u32, group: [u32; 7]) -> SketchInventory {
    let (mut inventory, _) = closed_square_inventory();
    for index in 4..8 {
        replace_entity(&mut inventory, index, |payload| {
            payload.entity_flags = BOX_LINE_BIT;
        });
    }
    let token = cadmpeg_ir::identity_key!("segment");
    inventory.text_members.push(TextMember {
        segment_token: token.clone(),
        record_ordinal: FRAME_ORDINAL,
        box_member: Some(BoxMember::Frame {
            sketch: reference_to(frame_sketch),
        }),
        role_failures: Vec::new(),
    });
    inventory.text_members.push(TextMember {
        segment_token: token,
        record_ordinal: GROUP_ORDINAL,
        box_member: Some(BoxMember::Group {
            references: group.map(reference_to),
        }),
        role_failures: Vec::new(),
    });
    list_member(&mut inventory, FRAME_ORDINAL);
    list_member(&mut inventory, GROUP_ORDINAL);
    inventory
}

fn good_group() -> [u32; 7] {
    [
        POINTS[0],
        LINES[0],
        LINES[1],
        LINES[2],
        LINES[3],
        FRAME_INDEX,
        POINTS[0],
    ]
}

/// The failed roles of the frame and of the group after the role check.
fn failures(mut inventory: SketchInventory) -> (Vec<BoxRole>, Vec<BoxRole>) {
    check_roles(&mut inventory);
    assert_eq!(inventory.text_members.len(), 2);
    (
        inventory.text_members[0].role_failures.clone(),
        inventory.text_members[1].role_failures.clone(),
    )
}

#[test]
fn a_frame_and_a_group_that_fill_their_roles_report_no_failure() {
    let (frame, group) = failures(box_inventory(SKETCH_INDEX, good_group()));
    assert!(frame.is_empty());
    assert!(group.is_empty());
}

#[test]
fn a_frame_that_names_another_sketch_fails_the_sketch_role() {
    let (frame, group) = failures(box_inventory(OTHER_SKETCH_INDEX, good_group()));
    assert_eq!(frame, [BoxRole::FrameSketch]);
    assert!(group.is_empty());
}

#[test]
fn every_failed_role_of_a_group_is_reported() {
    let references = [40, 41, 42, 43, 44, 45, 46];
    let (_, group) = failures(box_inventory(SKETCH_INDEX, references));
    assert_eq!(
        group,
        [
            BoxRole::GroupCorner,
            BoxRole::GroupFrame,
            BoxRole::GroupLines
        ]
    );
}
