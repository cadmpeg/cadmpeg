// SPDX-License-Identifier: Apache-2.0
//! The frame that a Sketch stores beside the placement frame of its scope.

use super::super::{in_own_frame, parse_scope_sketch_placement};
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::loss::F3dLossCode;
use crate::test_support::{indexed_header, push_marked_reference, translation};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_ir::report::loss::LossNote;

const SCOPE: u32 = 60;
const FRAME: u32 = 70;
const SKETCH: u32 = 100;
const OWN: u32 = 110;

fn on_face() -> [[f64; 4]; 4] {
    translation(3.5, 1.25, 2.0)
}

fn at_foot() -> [[f64; 4]; 4] {
    translation(0.0, 0.0, 2.0)
}

fn push_rows(bytes: &mut Vec<u8>, rows: [[f64; 4]; 4]) {
    for value in rows.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

/// The placement of a Sketch whose scope names a 329-byte frame on a face, and
/// whose own frame record has `zeros` zero bytes before the matrix `own_rows`.
fn placed(
    zeros: usize,
    own_lead: u8,
    own_rows: [[f64; 4]; 4],
) -> (DesignSketchPlacement, usize, Vec<LossNote>) {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"301", FRAME);
    bytes.resize(55, 0);
    push_rows(&mut bytes, on_face());
    bytes.resize(329, 0);
    indexed_header(&mut bytes, *b"302", FRAME);
    bytes.resize(360, 0);
    let entity = bytes.len();
    indexed_header(&mut bytes, *b"303", SKETCH);
    bytes.resize(entity + 40, 0);
    indexed_header(&mut bytes, *b"304", SKETCH);
    bytes.extend_from_slice(&[0; 8]);
    push_marked_reference(&mut bytes, OWN);
    let own = bytes.len();
    indexed_header(&mut bytes, *b"305", OWN);
    bytes.push(own_lead);
    bytes.resize(own + 11 + zeros, 0);
    push_rows(&mut bytes, own_rows);
    bytes.push(0);
    push_marked_reference(&mut bytes, SKETCH);
    indexed_header(&mut bytes, *b"306", OWN + 1);

    let mut scope = Vec::new();
    push_marked_reference(&mut scope, FRAME);
    let records = indexed_record_offsets_for_test(&bytes);
    let name = "0_100".to_owned().try_into().unwrap();
    let of_scope = parse_scope_sketch_placement(&bytes, &scope, SCOPE, &name, &records)
        .expect("the frame of the scope");
    assert_eq!(*of_scope.transform(), on_face());
    let mut losses = Vec::new();
    let entity = u64_from_index(entity);
    let placement = in_own_frame(&bytes, of_scope, entity, &records, &mut losses);
    (placement, own, losses)
}

#[test]
fn a_sketch_with_a_scope_frame_is_placed_by_its_own_frame() {
    for (zeros, length) in [(10, 161), (11, 162)] {
        let (placement, own, losses) = placed(zeros, 0, at_foot());
        assert!(losses.is_empty());
        assert_eq!(*placement.transform(), at_foot());
        assert_eq!(placement.byte_offset(), u64_from_index(own));
        assert_eq!(placement.frame_length(), length);
        assert_eq!(
            placement.transform_offset(),
            Some(u64_from_index(own + 11 + zeros))
        );
        assert_eq!(placement.record_index, OWN);
        assert_eq!(placement.scope_record_index, Some(SCOPE));
        assert!(placement.member_run_head());

        let stored = json::to_value(&placement).unwrap();
        let read: DesignSketchPlacement = json::from_value(stored).unwrap();
        assert_eq!(read, placement);
    }
}

#[test]
fn a_sketch_whose_own_frame_is_not_read_keeps_the_frame_of_its_scope() {
    for zeros in [10, 11] {
        let (placement, _, losses) = placed(zeros, 1, at_foot());
        assert!(losses.is_empty());
        assert_eq!(*placement.transform(), on_face());
        assert_eq!(placement.scope_record_index, Some(SCOPE));
        assert!(!placement.member_run_head());
    }
}

#[test]
fn a_sketch_whose_own_frame_has_another_plane_or_other_axes_keeps_the_frame_of_its_scope() {
    let turned = [
        [0.0, -1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 2.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for own_rows in [translation(3.5, 1.25, 2.5), turned] {
        let (placement, _, losses) = placed(11, 0, own_rows);
        assert_eq!(*placement.transform(), on_face());
        assert!(!placement.member_run_head());
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code, F3dLossCode::SketchOriginAssumed.kind());
    }
}

/// The record of the Sketch has the length of a frame without a matrix.
#[test]
fn the_record_of_a_sketch_is_no_placement_frame_of_its_scope() {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"303", SKETCH);
    bytes.resize(201, 0);
    indexed_header(&mut bytes, *b"304", SKETCH);
    bytes.resize(240, 0);
    indexed_header(&mut bytes, *b"301", FRAME);
    bytes.resize(240 + 55, 0);
    push_rows(&mut bytes, on_face());
    bytes.resize(240 + 329, 0);
    indexed_header(&mut bytes, *b"302", FRAME);
    let records = indexed_record_offsets_for_test(&bytes);
    let read = |sketch: u32, references: &[u32]| {
        let mut scope = Vec::new();
        for reference in references {
            push_marked_reference(&mut scope, *reference);
        }
        let name = format!("0_{sketch}").try_into().unwrap();
        parse_scope_sketch_placement(&bytes, &scope, SCOPE, &name, &records)
            .map(|placement| placement.record_index)
    };
    assert_eq!(read(SKETCH, &[SKETCH, FRAME]), Some(FRAME));
    assert_eq!(read(SKETCH, &[SKETCH]), None);
    assert_eq!(read(OWN, &[SKETCH]), Some(SKETCH));
}

/// A byte `1` and ten zero bytes of other fields read as a reference to record
/// 0, and two headers of record 0 can lie one frame length apart.
#[test]
fn zero_bytes_of_a_scope_name_no_placement_frame() {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"303", 0);
    bytes.resize(201, 0);
    indexed_header(&mut bytes, *b"304", 0);
    bytes.resize(240, 0);
    indexed_header(&mut bytes, *b"301", FRAME);
    bytes.resize(240 + 55, 0);
    push_rows(&mut bytes, on_face());
    bytes.resize(240 + 329, 0);
    indexed_header(&mut bytes, *b"302", FRAME);
    let records = indexed_record_offsets_for_test(&bytes);
    let name = format!("0_{SKETCH}").try_into().unwrap();
    let read = |scope: &[u8]| {
        parse_scope_sketch_placement(&bytes, scope, SCOPE, &name, &records)
            .map(|placement| placement.record_index)
    };
    let mut scope = vec![1];
    scope.resize(11, 0);
    assert_eq!(read(&scope), None);
    push_marked_reference(&mut scope, FRAME);
    assert_eq!(read(&scope), Some(FRAME));
}
