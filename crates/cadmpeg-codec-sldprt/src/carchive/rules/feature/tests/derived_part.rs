//! Byte-level tests of the objects of derived and mirrored parts.

use super::super::mirror_stock::mirrorstock;
use super::super::{hole_wizard_info, refaxisdata};
use super::feature_bytes;
use crate::carchive::reader::Reader;
use crate::carchive::rules::config::thread_holder;
use crate::carchive::rules::refs::derivedfeatref;
use crate::carchive::rules::sketch::context_plane_box_lead;
use crate::test_support::carchive::{declaration, put_f64s, put_u32, read_object};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

#[test]
fn a_thread_holder_with_no_hops_ends_after_its_zero_bytes_and_two_words() {
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 0x54);
    bytes.extend([0; 8]);
    put_u32(&mut bytes, 0x65);
    put_u32(&mut bytes, 0x6e);
    let (result, end) = read_object(&bytes, Some(18000), thread_holder);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

#[test]
fn hole_wizard_info_values_end_at_the_next_object() {
    let mut bytes = Vec::new();
    put_f64s(&mut bytes, &[0.0179, 0.0068]);
    bytes.extend([0xff, 0xfe, 0xff, 2, b'M', 0, b'8', 0]);
    let end = bytes.len();
    bytes.extend(declaration("moCompFace_c"));
    let (result, at) = read_object(&bytes, Some(18000), hole_wizard_info);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(at, end);
}

/// Fourteen f64 of a reference axis's data.
fn axis_values() -> Vec<u8> {
    let mut bytes = Vec::new();
    put_f64s(&mut bytes, &[0.25; 14]);
    bytes
}

#[test]
fn reference_axis_data_can_end_with_its_values() {
    let mut bytes = axis_values();
    let end = bytes.len();
    bytes.extend(declaration("moCompFace_c"));
    let (result, at) = read_object(&bytes, Some(18000), refaxisdata);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(at, end);
}

#[test]
fn a_derived_part_reference_axis_ends_with_its_kind_and_points() {
    for (kind, points) in [(0_u32, 0_u32), (4, 1)] {
        let mut bytes = axis_values();
        put_u32(&mut bytes, 0);
        put_u32(&mut bytes, kind);
        bytes.extend([0xff; 4]);
        put_u32(&mut bytes, points);
        for _ in 0..points {
            put_f64s(&mut bytes, &[0.175, 0.0, 0.032]);
        }
        let end = bytes.len();
        bytes.extend(declaration("moDerivedFeatRef_w"));
        let (result, at) = read_object(&bytes, Some(18000), refaxisdata);
        assert!(result.is_ok(), "{kind}: {result:?}");
        assert_eq!(at, end, "{kind}");
    }
}

#[test]
fn a_mirror_stock_whose_block_reaches_the_stream_end_has_no_head() {
    let mut bytes = feature_bytes(16000);
    bytes.extend([0; 4]);
    let (block, block_end) = read_object(&bytes, Some(16000), |r| {
        super::super::feature(r, "moMirrorStock_c")
    });
    assert!(block.is_ok(), "{block:?}");
    assert_eq!(block_end, bytes.len());
    let (result, end) = read_object(&bytes, Some(16000), mirrorstock);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

#[test]
fn a_derived_feature_reference_reads_its_feature_words_and_a_zero_word_before_its_data() {
    let mut bytes = vec![5, 0];
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0x229);
    bytes.extend([0; 12]);
    bytes.extend([0xff; 4]);
    bytes.extend(declaration("moFR_c"));
    bytes.extend([6, 0]);
    put_u32(&mut bytes, 0x24);
    put_u32(&mut bytes, 0x6ad7_a9c0);
    put_u32(&mut bytes, 0x1dc);
    bytes.extend([0, 0]);
    bytes.extend(declaration("loopRadiusObject_c"));
    bytes.extend([7, 0]);
    let (result, end) = read_object(&bytes, Some(18000), derivedfeatref);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

/// The lead that an in-context plane takes at the start of `bytes`.
fn plane_lead(bytes: &[u8]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(18000));
    context_plane_box_lead(&reader)
}

/// An in-context plane's fields from its u16 `1`, its handle block and, with `minus_one`, i32
/// `-1`, then a box plane: a box, a point and a normal, flag `0`, three f64 and scale `1`.
fn context_plane(minus_one: bool) -> (Vec<u8>, usize) {
    let mut bytes = vec![0, 0, 0, 0, 0, 0, 1, 0];
    bytes.extend([0; 20]);
    put_u32(&mut bytes, 18000);
    bytes.extend([0; 12]);
    if minus_one {
        bytes.extend([0xff; 4]);
    }
    let lead = bytes.len();
    put_f64s(&mut bytes, &[0.01, -0.25, 0.05, -0.01]);
    put_f64s(&mut bytes, &[0.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    bytes.push(0);
    put_f64s(&mut bytes, &[0.0, 0.0, 0.0, 1.0]);
    (bytes, lead)
}

#[test]
fn an_in_context_plane_box_can_follow_i32_minus_one() {
    for minus_one in [false, true] {
        let (bytes, lead) = context_plane(minus_one);
        assert_eq!(plane_lead(&bytes), Some(lead), "{minus_one}");
    }
}

/// A mirror stock's bytes between its scale and its identifier pairs, with `ids` identifiers in
/// their list.
fn mirror_ids(ids: u32) -> Vec<u8> {
    let mut bytes = vec![0; 8];
    for word in [0x0180_9385, 2, 4, 16, 1, ids] {
        put_u32(&mut bytes, word);
    }
    for id in 0..ids {
        put_u32(&mut bytes, 0x72 + id);
    }
    bytes.extend([0; 20]);
    bytes
}

/// The length that a mirror stock takes for `bytes` before its identifier pairs.
fn mirror_ids_len(bytes: &[u8]) -> usize {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(18000));
    super::super::mirror_stock::mirror_stock_ids_len(&reader).expect("the length reads")
}

#[test]
fn a_mirror_stock_identifier_list_sets_the_bytes_before_its_pairs() {
    for ids in [1, 2, 3] {
        let mut bytes = mirror_ids(ids);
        let len = bytes.len();
        bytes.extend([0; 8]);
        assert_eq!(mirror_ids_len(&bytes), len, "{ids}");
    }
    assert_eq!(mirror_ids(1).len(), 56);
}
