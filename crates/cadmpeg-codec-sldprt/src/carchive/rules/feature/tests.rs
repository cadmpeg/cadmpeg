//! Byte-level tests of the feature rules.

use super::axis::axistail;
use super::dimension::{display_object_at, next_display_object};
use super::{
    at_cut_list_tail, bend_displays_at, bend_later_tail, bend_trailer_end, block_after_zero_word,
    cutlist, declared_class_start, drafted_block_behind, feature, histitem, is_turn_block,
    long_head_zeros, named_object_has_id, named_object_start, named_object_within, nonefolder,
    scale_tail, scaled_bodies, sheet_metal_flags, short_block_behind, solidfolder,
    turn_block_after_zeros, weldment, zero12, BASE_FLANGE_TAILS, M12345,
};
use crate::carchive::reader::{Reader, Stop, V};
use crate::carchive::rules::endspec::fromendspec;
use crate::carchive::rules::favhandle::favhandle;
use crate::test_support::carchive::{
    axis_tail, chooser_with_unheld_reference, counted_profile_chains, inline_declaration,
    name_body, named_feature_object, put_empty_cstring, put_f64s, put_u32, reader_over,
    revolve_mark, AFTER_NAMED_OBJECT, NODE_NAME,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

const LIST: &[u8] = b"\xff\xff\x01\x00\x08\x00suObList";

#[test]
fn a_chooser_identifies_an_unheld_face_reference_from_its_header() {
    let bytes = chooser_with_unheld_reference();
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 20, Some(15000));
    let value = super::perbody(&mut reader).unwrap();
    assert!(matches!(value, V::List(ref entries) if entries.len() == 1));
    assert_eq!(reader.p, bytes.len());
    assert_eq!(
        reader.known.get(&300).map(AsRef::as_ref),
        Some("moFaceRef_c")
    );
    assert_eq!(reader.layout_assumptions.len(), 1);
}

#[test]
fn a_chooser_keeps_an_unheld_tag_unknown_without_the_identity_header() {
    let mut bytes = chooser_with_unheld_reference();
    bytes[4 + crate::layout::identity_reference_header::MARKER] = 0;
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 20, Some(15000));
    assert!(super::perbody(&mut reader).is_err());
    assert!(!reader.known.contains_key(&300));
    assert!(reader.layout_assumptions.is_empty());
}

fn with_reader<T>(bytes: &[u8], read: impl FnOnce(&Reader<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    read(&reader)
}

#[test]
fn a_turn_block_holds_a_reverse_byte_and_a_word() {
    for reverse in [0, 1] {
        for word in [0, 1] {
            let bytes = revolve_mark(0, reverse, word);
            assert_eq!(with_reader(&bytes, |r| is_turn_block(r, 0)), Ok(true));
        }
    }
    for (reverse, word) in [(2, 0), (0, 2)] {
        let bytes = revolve_mark(0, reverse, word);
        assert_eq!(with_reader(&bytes, |r| is_turn_block(r, 0)), Ok(false));
    }
    let mut led = revolve_mark(0, 1, 0);
    led[0] = 1;
    assert_eq!(with_reader(&led, |r| is_turn_block(r, 0)), Ok(false));
    let mut padded = revolve_mark(0, 1, 0);
    padded[3] = 1;
    assert_eq!(with_reader(&padded, |r| is_turn_block(r, 0)), Ok(false));
}

#[test]
fn zero_bytes_in_place_of_the_mark_record_end_at_the_turn_block() {
    for reverse in [0, 1] {
        for word in [0, 1] {
            let bytes = revolve_mark(64, reverse, word);
            assert_eq!(
                with_reader(&bytes, |r| turn_block_after_zeros(r, 0)),
                Ok(Some(64))
            );
        }
    }
    let short = revolve_mark(30, 1, 0);
    assert_eq!(
        with_reader(&short, |r| turn_block_after_zeros(r, 0)),
        Ok(None)
    );
}

#[test]
fn a_version_15000_axis_tail_holds_seven_f64_after_twenty_zero_bytes() {
    let (bytes, start) = axis_tail(15000);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, start, HashMap::new(), 0, None);
    let V::List(values) = axistail(&mut reader).expect("the tail reads") else {
        panic!("seven f64");
    };
    assert_eq!(
        values,
        [0.005, 0.0375, 0.0025, 0.0, 0.0, -1.0, 0.0].map(V::from)
    );
    assert_eq!(reader.p, start + 57);
    let (other, start) = axis_tail(16000);
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&other, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &other, start, HashMap::new(), 0, None);
    assert!(axistail(&mut reader).is_err());
}

#[test]
fn an_axis_tail_ends_at_the_next_object_after_its_handle_block() {
    let values = [1.0_f64, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let mut bytes = vec![0; 20];
    let start = bytes.len();
    for value in values {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0);
    let end = bytes.len();
    bytes.extend(LIST);
    bytes.extend([0; 2]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, start, HashMap::new(), 0, None);
    assert_eq!(
        axistail(&mut reader).unwrap(),
        V::List(values.map(V::from).to_vec())
    );
    assert_eq!(reader.p, end);
}

#[test]
fn an_object_after_an_axis_tail_does_not_validate_an_invalid_direction() {
    let mut bytes = vec![0; 20];
    let start = bytes.len();
    for value in [1.0_f64, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0);
    bytes.extend(LIST);
    bytes.extend([0; 2]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let reader = Reader::new(&ctx, &bytes, start, HashMap::new(), 0, None);
    assert!(!super::axis::framed_axis_tail(&reader));
}

#[test]
fn a_full_handle_block_tail_after_a_version_and_zeros_is_read_whole() {
    let mut bytes = 15000u32.to_le_bytes().to_vec();
    bytes.extend([0; 20]);
    let start = bytes.len();
    bytes.extend([0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(127u32.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend(M12345);
    bytes.extend([0; 4]);
    bytes.extend(15000u32.to_le_bytes());
    bytes.extend([0; 20]);
    let tail = [0.005, 0.0375, 0.0025, 0.0, 0.0, -1.0, 0.0];
    for value in tail {
        bytes.extend(f64::to_le_bytes(value));
    }
    bytes.push(0);
    let end = bytes.len();
    bytes.extend([0xaa; 4]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, start, HashMap::new(), 0, None);
    assert_eq!(
        axistail(&mut reader),
        Ok(V::List(tail.map(V::from).to_vec()))
    );
    assert_eq!(reader.p, end);
}

/// The scale tail read from the start of `bytes`, and the position after it.
fn read_scale_tail(bytes: &[u8]) -> (Result<(), crate::carchive::reader::Stop>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    let result = scaled_bodies(&mut reader);
    (result, reader.p)
}

#[test]
fn a_scale_with_no_body_and_no_identifiers_ends_with_the_stream() {
    let mut bytes = 0u16.to_le_bytes().to_vec();
    bytes.extend(0u32.to_le_bytes());
    assert_eq!(read_scale_tail(&bytes), (Ok(()), bytes.len()));
}

#[test]
fn a_scale_with_no_body_before_another_object_ends_after_its_closing_bytes() {
    let mut bytes = 0u16.to_le_bytes().to_vec();
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(100_001u32.to_le_bytes());
    bytes.extend([0xff; 4]);
    bytes.extend([0; 12]);
    let end = bytes.len();
    bytes.extend([0xaa; 2]);
    assert_eq!(read_scale_tail(&bytes), (Ok(()), end));
}

#[test]
fn a_scale_with_one_body_reads_its_pointer_and_closing_bytes() {
    let mut bytes = 1u16.to_le_bytes().to_vec();
    bytes.extend([0, 0]);
    bytes.extend(0u32.to_le_bytes());
    bytes.extend([0xff; 4]);
    bytes.extend([0; 12]);
    let end = bytes.len();
    bytes.extend([0xaa; 2]);
    assert_eq!(read_scale_tail(&bytes), (Ok(()), end));
}

#[test]
fn a_scale_without_closing_bytes_before_more_stream_is_refused() {
    let mut bytes = 0u16.to_le_bytes().to_vec();
    bytes.extend(0u32.to_le_bytes());
    bytes.extend([0; 16]);
    bytes.extend([0xaa; 2]);
    assert!(read_scale_tail(&bytes).0.is_err());
}

#[test]
fn a_scale_with_part_of_its_closing_bytes_at_the_stream_end_is_refused() {
    let mut bytes = 0u16.to_le_bytes().to_vec();
    bytes.extend(0u32.to_le_bytes());
    bytes.extend([0xff, 0xff, 0xff, 0xff, 0, 0]);
    assert!(read_scale_tail(&bytes).0.is_err());
}

#[test]
fn a_scale_with_two_bodies_and_no_closing_bytes_is_refused() {
    let mut bytes = 2u16.to_le_bytes().to_vec();
    bytes.extend([0; 16]);
    assert!(read_scale_tail(&bytes).0.is_err());
}

#[test]
fn a_scale_with_two_bodies_reads_each_body_and_the_gap_between_them() {
    let mut bytes = 2u16.to_le_bytes().to_vec();
    for body in 0..2 {
        bytes.extend([0, 0]);
        bytes.extend(1u32.to_le_bytes());
        bytes.extend((100_001u32 + body).to_le_bytes());
        bytes.extend([0xff; 4]);
        if body == 0 {
            bytes.extend([0; 8]);
        }
    }
    bytes.extend([0; 12]);
    let end = bytes.len();
    bytes.extend([0xaa; 2]);
    assert_eq!(read_scale_tail(&bytes), (Ok(()), end));
}

/// The bytes of a scale after its mark record, with the factors `factors`.
fn scale_tail_bytes(factors: [f64; 3]) -> Vec<u8> {
    let mut bytes = 1u32.to_le_bytes().to_vec();
    for factor in factors {
        bytes.extend(factor.to_le_bytes());
    }
    bytes.extend([0; 6]);
    bytes.extend(0u16.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes
}

#[test]
fn a_scale_tail_records_its_three_factors_under_the_feature_name() {
    let bytes = scale_tail_bytes([2.0, 0.5, 25.4]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let read = scale_tail(&mut reader, Some("Scale1")).expect("tail");
    assert_eq!(read, vec![V::from(2.0), V::from(0.5), V::from(25.4)]);
    assert_eq!(reader.p, bytes.len());
    assert_eq!(
        reader.scale_tails,
        vec![crate::carchive::reader::ScaleTail {
            name: Some("Scale1".into()),
            factors: [2.0, 0.5, 25.4],
        }]
    );
}

#[test]
fn a_scale_tail_of_two_bodies_reads_flag_word_one() {
    let mut bytes = 1u32.to_le_bytes().to_vec();
    for factor in [2.5_f64; 3] {
        bytes.extend(factor.to_le_bytes());
    }
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(0u16.to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    for body in 0..2 {
        bytes.extend([0, 0]);
        bytes.extend(0u32.to_le_bytes());
        bytes.extend([0xff; 4]);
        if body == 0 {
            bytes.extend([0; 8]);
        }
    }
    bytes.extend([0; 12]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let read = scale_tail(&mut reader, Some("Scale1")).expect("tail");
    assert_eq!(read, vec![V::from(2.5); 3]);
    assert_eq!(reader.p, bytes.len());
}

#[test]
fn a_scale_tail_with_nonzero_bytes_after_its_factors_records_nothing() {
    let mut bytes = scale_tail_bytes([2.0; 3]);
    bytes[4 + 24 + 4] = 1;
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    assert!(scale_tail(&mut reader, Some("Scale1")).is_err());
    assert!(reader.scale_tails.is_empty());
}

/// A cut-list folder tail whose word at +8 is `word`.
fn cut_list_tail(word: u32) -> Vec<u8> {
    cut_list_tail_with_flag(word, 1)
}

#[test]
fn a_cut_list_tail_holds_word_two_or_three() {
    for word in [2, 3] {
        assert!(
            with_reader(&cut_list_tail(word), at_cut_list_tail),
            "word {word}"
        );
    }
}

#[test]
fn a_cut_list_tail_with_another_word_is_not_a_tail() {
    for word in [0, 1, 4] {
        assert!(
            !with_reader(&cut_list_tail(word), at_cut_list_tail),
            "word {word}"
        );
    }
}

#[test]
fn a_cut_list_tail_cut_short_by_the_stream_end_is_not_a_tail() {
    let mut bytes = cut_list_tail(3);
    bytes.pop();
    assert!(!with_reader(&bytes, at_cut_list_tail));
}

/// A `moSolidBodyFolder_c` feature with an empty block: an inline `moNodeName_c`
/// name, the named fields, the block head, twelve zero bytes, the 35 fixed bytes,
/// the empty +55 string and its 64-byte tail, the block u32 and the folder u32 0.
fn solid_body_folder_feature() -> Vec<u8> {
    let mut bytes = b"\xff\xff\x01\x00\x0c\x00moNodeName_c\xff\xfe\xff\x01A\x00".to_vec();
    bytes.extend([0; 4]);
    bytes.extend([0, 0, 0, 0]);
    bytes.extend(7u32.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 8]);
    bytes.extend([0; 12 + 35]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    let mut tail = vec![0; 64];
    tail[..5].copy_from_slice(&[0x00, 0xff, 0xff, 0x00, 0x00]);
    tail[54..56].copy_from_slice(&[0x02, 0x00]);
    bytes.extend(tail);
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes
}

const WELDMENT: &[u8] = b"\xff\xff\x01\x00\x13\x00moWeldmentFeature_c";

/// A `moWeldmentFeature_c` feature with an empty block, then `zero` and `one` as its own
/// two u32.
fn weldment_feature(zero: u32, one: u32) -> Vec<u8> {
    let mut bytes = solid_body_folder_feature();
    bytes.truncate(bytes.len() - 8);
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(zero.to_le_bytes());
    bytes.extend(one.to_le_bytes());
    bytes
}

fn read_weldment(bytes: &[u8]) -> Result<usize, String> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    weldment(&mut reader)
        .map(|_| reader.p)
        .map_err(|error| format!("{error:?}"))
}

#[test]
fn a_weldment_feature_reads_u32_zero_and_u32_one_of_its_own() {
    let mut bytes = WELDMENT.to_vec();
    bytes.extend(weldment_feature(0, 1));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let feature = reader.ptr(None).expect("weldment feature");
    assert_eq!(feature.obj_class(), Some("moWeldmentFeature_c"));
    assert_eq!(reader.p, bytes.len());
}

#[test]
fn a_weldment_feature_with_other_own_words_is_refused() {
    for (zero, one) in [(1, 1), (0, 0), (0, 2)] {
        let bytes = weldment_feature(zero, one);
        assert!(read_weldment(&bytes).is_err(), "{zero} {one}");
    }
    let bytes = weldment_feature(0, 1);
    assert_eq!(read_weldment(&bytes), Ok(bytes.len()));
}

#[test]
fn a_weldment_feature_cut_short_by_the_stream_end_is_refused() {
    let mut bytes = weldment_feature(0, 1);
    bytes.truncate(bytes.len() - 3);
    assert!(read_weldment(&bytes).is_err());
}

#[test]
fn a_weldment_feature_ends_where_the_next_object_starts() {
    let mut bytes = weldment_feature(0, 1);
    let end = bytes.len();
    bytes.extend(LIST);
    assert_eq!(read_weldment(&bytes), Ok(end));
    let mut bytes = weldment_feature(0, 1);
    bytes.extend(2u32.to_le_bytes());
    bytes.extend(LIST);
    assert!(read_weldment(&bytes).is_err());
}

/// The body of a per-body box up to its tail: u32 `1`, four f64, two zero
/// words, a u16 `2`, the identifiers `1` and `0`, u32 `0`, the reference
/// `0x06a6`, a zero continuation u16, u32 `1` and the tail words `0` and `1`.
fn per_body_box_head() -> Vec<u8> {
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 1);
    put_f64s(&mut bytes, &[0.0, 0.0, 0.102, 0.208]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0xa6, 0x06, 0, 0]);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 1);
    bytes
}

/// An in-place mark record up to its first face: 38 zero bytes, the
/// identifier `0`, the face count `1` and a `moCompFace_c` declaration.
fn inplace_mark_record_head() -> Vec<u8> {
    let mut bytes = vec![0; 38];
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 1);
    bytes.extend_from_slice(&inline_declaration("moCompFace_c"));
    bytes
}

#[test]
fn a_per_body_box_ends_before_an_in_place_mark_record() {
    let head = per_body_box_head();
    let mut bytes = head.clone();
    bytes.extend_from_slice(&inplace_mark_record_head());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    let value = super::bbox(&mut reader).expect("per-body box");
    assert!(!value.get("more").truthy());
    assert_eq!(reader.p, head.len());
    assert_eq!(super::inplace_pmark_at(&reader, reader.p), Ok(true));
}

#[test]
fn an_in_place_mark_record_lists_component_faces_after_its_pairs() {
    let mut bytes = vec![0; 38];
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0x6ba6_2354);
    put_u32(&mut bytes, 3);
    put_u32(&mut bytes, 14);
    bytes.extend_from_slice(&inline_declaration("moCompFace_c"));
    let mut other = bytes.clone();
    let tag = other.len() - "moCompFace_c".len();
    other[tag..].copy_from_slice(b"moCompEdge_c");
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = reader_over(&ctx, &bytes);
    assert_eq!(super::inplace_pmark_at(&reader, 0), Ok(true));
    let reader = reader_over(&ctx, &other);
    assert_eq!(super::inplace_pmark_at(&reader, 0), Ok(false));
}

#[test]
fn a_box_with_a_descending_index_list_reads_to_its_tail() {
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 1);
    put_f64s(&mut bytes, &[0.0005, 0.0, 0.108, 0.221]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    for index in [3, 2, 1, 0] {
        put_u32(&mut bytes, index);
    }
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0xb2, 0x16, 1, 0]);
    put_u32(&mut bytes, 1);
    bytes.extend_from_slice(&[0xb2, 0x16]);
    for word in [0, 0, 1, 0, 1] {
        put_u32(&mut bytes, word);
    }
    let end = bytes.len();
    bytes.extend_from_slice(&inline_declaration("moX_c"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    let value = super::bbox(&mut reader).expect("index-list box");
    assert_eq!(value.get("id").as_int(), Some(0x16b2));
    assert_eq!(reader.p, end);
}

/// The first of a feature block's fixed bytes.
const BLOCK_FIXED_FIRST: u8 = 0x65;

/// A feature block's zero run, fixed bytes, empty tail string and 64-byte
/// tail.
fn put_block_tail(bytes: &mut Vec<u8>) {
    bytes.extend_from_slice(&[0; 12]);
    bytes.push(BLOCK_FIXED_FIRST);
    bytes.extend_from_slice(&[0; 34]);
    put_empty_cstring(bytes);
    let tail = bytes.len();
    bytes.extend_from_slice(&[0, 0xff, 0xff, 0, 0]);
    bytes.resize(tail + 54, 0);
    bytes.extend_from_slice(&[2, 0]);
    bytes.resize(tail + 64, 0);
}

#[test]
fn a_motion_motor_ends_before_its_parent_block_zero_run() {
    let mut bytes = inline_declaration(NODE_NAME);
    bytes.extend_from_slice(&name_body());
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0; 4]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    put_empty_cstring(&mut bytes);
    bytes.extend_from_slice(&[0; 8]);
    put_block_tail(&mut bytes);
    put_u32(&mut bytes, 0);
    put_empty_cstring(&mut bytes);
    let end = bytes.len();
    put_block_tail(&mut bytes);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    super::motion_feature(&mut reader).expect("motion motor");
    assert_eq!(reader.p, end);
}

#[test]
fn a_transform_face_frame_ends_with_a_point_before_the_next_object() {
    let mut bytes = vec![0];
    for word in [0x281, 0xd0, 0, 0] {
        put_u32(&mut bytes, word);
    }
    put_u32(&mut bytes, 14000);
    bytes.extend_from_slice(&[0; 12]);
    put_f64s(
        &mut bytes,
        &[
            -0.029, -0.09, 0.0305, -0.0305, -0.039, 0.0107, -0.0793, -1.0, 0.0, 0.0,
        ],
    );
    bytes.push(1);
    put_f64s(
        &mut bytes,
        &[
            0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -0.039, 1.0,
        ],
    );
    bytes.push(0);
    put_f64s(&mut bytes, &[-0.039, 0.0, 0.0]);
    bytes.extend_from_slice(&inline_declaration("suObList"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = reader_over(&ctx, &bytes);
    assert!(super::component_transform::transform_face_frame_at(
        &reader, 0
    ));
    let mut early = bytes.clone();
    early.truncate(early.len() - inline_declaration("suObList").len() - 8);
    early.extend_from_slice(&inline_declaration("suObList"));
    let reader = reader_over(&ctx, &early);
    assert!(!super::component_transform::transform_face_frame_at(
        &reader, 0
    ));
}

#[test]
fn a_feature_reference_wrapper_can_close_with_a_u32_before_the_next_object() {
    let mut bytes = vec![0, 0];
    bytes.extend_from_slice(&[0; 8]);
    for _ in 0..3 {
        bytes.extend_from_slice(&(-12345_i32).to_le_bytes());
    }
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 14000);
    bytes.extend_from_slice(&[0; 12]);
    put_u32(&mut bytes, 0x187d);
    let end = bytes.len();
    bytes.extend_from_slice(&inline_declaration("moX_c"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    let value = super::featrefwrapper(&mut reader).expect("wrapper");
    assert_eq!(value.get("word").as_int(), Some(0x187d));
    assert_eq!(reader.p, end);
}

#[test]
fn a_detail_folder_view_ends_before_its_holding_block_zero_run() {
    let mut bytes = inline_declaration(NODE_NAME);
    bytes.extend_from_slice(&name_body());
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0; 4]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    put_empty_cstring(&mut bytes);
    bytes.extend_from_slice(&[0; 8]);
    put_block_tail(&mut bytes);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0; 32]);
    bytes.push(1);
    put_f64s(
        &mut bytes,
        &[
            0.0, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
    );
    bytes.extend_from_slice(&[0; 43]);
    let end = bytes.len();
    put_block_tail(&mut bytes);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    super::nonefolder(&mut reader, "moDetailFolder_c").expect("detail folder");
    assert_eq!(reader.p, end);
}

#[test]
fn a_plane_flag_tail_ends_before_the_next_object() {
    let mut bytes = vec![0; 4];
    put_u32(&mut bytes, 1);
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&inline_declaration("moProfileFeature_c"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = reader_over(&ctx, &bytes);
    assert!(super::ref_plane::byref_flag_tail_at(&reader, 0));
    assert!(!super::ref_plane::byref_flag_tail_at(&reader, 2));
}

/// A faceless in-place mark record's lead: u16 `0`, the flag word, twelve zero bytes and the two
/// identifier lists, the first with `pairs`.
fn bare_pmark_lead(pairs: &[(u32, u32)]) -> Vec<u8> {
    let mut bytes = vec![0; 18];
    put_u32(&mut bytes, u32::try_from(pairs.len()).expect("few pairs"));
    for &(a, b) in pairs {
        put_u32(&mut bytes, a);
        put_u32(&mut bytes, b);
    }
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    bytes
}

/// Reads a faceless in-place mark record from `bytes` and checks that it ends before the
/// `moEndSpec_c` declaration at `end`.
fn read_bare_pmark(bytes: &[u8], end: usize) -> super::V {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, bytes);
    assert_eq!(super::inplace_pmark_at(&reader, 0), Ok(true));
    assert_eq!(super::inplace_bare_pmark_end(&reader, 0), Some(end));
    let value = super::inplace_pmark(&mut reader).expect("mark record");
    assert_eq!(reader.p, end);
    value
}

#[test]
fn a_faceless_mark_record_ends_after_its_zero_entry_list() {
    let mut bytes = bare_pmark_lead(&[(0x7d, 0x7b), (0x7c, 0x79)]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0; 14]);
    let end = bytes.len();
    bytes.extend_from_slice(&inline_declaration("moEndSpec_c"));
    let value = read_bare_pmark(&bytes, end);
    assert_eq!(value.get("id"), &super::V::from(0_u32));
}

#[test]
fn a_faceless_mark_record_reads_its_extended_entries() {
    let mut bytes = bare_pmark_lead(&[]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 2);
    put_u32(&mut bytes, 0x6a44_7fed);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0x6a57_9db5);
    put_u32(&mut bytes, u32::MAX);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 2);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 2);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0; 10]);
    let end = bytes.len();
    bytes.extend_from_slice(&inline_declaration("moEndSpec_c"));
    let value = read_bare_pmark(&bytes, end);
    let super::V::List(entries) = value.get("entries") else {
        panic!("entries");
    };
    assert_eq!(entries.len(), 2);
}

#[test]
fn a_faceless_mark_record_can_hold_a_guid() {
    let mut bytes = bare_pmark_lead(&[]);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0x70);
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 2]);
    bytes.extend_from_slice(&[b'0', 0, b'1', 0]);
    bytes.extend_from_slice(&[0; 14]);
    let end = bytes.len();
    bytes.extend_from_slice(&inline_declaration("moEndSpec_c"));
    let value = read_bare_pmark(&bytes, end);
    assert_eq!(value.get("guid"), &super::V::Str("01".to_owned()));
}

#[test]
fn a_fillet_end_block_can_hold_a_flag() {
    let mut bytes = super::FILLET_END.to_vec();
    bytes[super::FILLET_END_FLAG] = 1;
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = reader_over(&ctx, &bytes);
    assert!(super::fillet_end_at(&reader, 0, super::FILLET_END.len()));
    let mut bad = bytes.clone();
    bad[super::FILLET_END_FLAG] = 2;
    let reader = reader_over(&ctx, &bad);
    assert!(!super::fillet_end_at(&reader, 0, super::FILLET_END.len()));
}

#[test]
fn fillet_values_before_the_ff_block_keep_their_bytes() {
    let mut bytes = vec![1, 0, 0, 0, 2, 2, 1, 0];
    put_f64s(&mut bytes, &[0.5]);
    let values = bytes.len();
    bytes.extend_from_slice(&[0xff; 8]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    let parts = super::fillet_values_before_ff(&mut reader).expect("values");
    assert_eq!(
        parts,
        super::V::List(vec![super::V::Bytes(bytes[..values].to_vec())])
    );
    assert_eq!(reader.p, values);
}

#[test]
fn a_counted_reference_list_needs_earlier_objects() {
    let mut bytes = 4_u16.to_le_bytes().to_vec();
    for index in [5_u16, 4, 3, 2] {
        bytes.extend_from_slice(&index.to_le_bytes());
    }
    let end = bytes.len();
    bytes.extend_from_slice(&[0; 4]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    reader.counter = 6;
    assert_eq!(super::reference_list_end(&reader, 0), Some(end));
    reader.counter = 5;
    assert_eq!(super::reference_list_end(&reader, 0), None);
}

#[test]
fn a_pair_of_view_frames_ends_after_its_second_scale() {
    let mut bytes = vec![1, 0, 0, 0, 0, 0, 1];
    put_f64s(&mut bytes, &[0.5; 12]);
    put_f64s(&mut bytes, &[1.0]);
    bytes.extend_from_slice(&[0, 0]);
    put_f64s(&mut bytes, &[0.25; 3]);
    put_f64s(&mut bytes, &[1.0]);
    let end = bytes.len();
    bytes.extend_from_slice(&[0; 8]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = reader_over(&ctx, &bytes);
    assert_eq!(super::view_frames_end(&reader, 0), Some(end));
    assert_eq!(super::view_frames_end(&reader, 1), None);
}

#[test]
fn a_mark_record_lists_short_and_long_back_references_after_its_guids() {
    let mut bytes = vec![0; 8];
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&0x71db_u16.to_le_bytes());
    bytes.extend_from_slice(&[0xff, 0x7f]);
    put_u32(&mut bytes, 0x857a);
    bytes.extend_from_slice(&[0; 4]);
    let end = bytes.len();
    bytes.extend_from_slice(&[1, 0]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    reader.counter = 0x9000;
    assert_eq!(
        super::pmark_guid_refs_at(&reader, 0),
        Some((vec![0x71db, 0x857a], end))
    );
    reader.counter = 0x8000;
    assert_eq!(super::pmark_guid_refs_at(&reader, 0), None);
}

#[test]
fn a_block_tail_lead_can_hold_a_small_word_between_zero_words() {
    let mut bytes = vec![0; 4];
    put_u32(&mut bytes, 1);
    bytes.extend_from_slice(&[0; 4]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = reader_over(&ctx, &bytes);
    assert!(super::word_lead_at(&reader, 0));
    assert!(!super::word_lead_at(&reader, 4));
}

#[test]
fn a_face_geometry_marker_holds_a_small_negative_word() {
    let mut words = vec![0, 0, 0, 0xfb, 0xff, 0xff, 0xff, 0, 0, 0, 0];
    assert!(super::geo_tail_words(&words));
    words[3] = 0xef;
    assert!(!super::geo_tail_words(&words));
}

/// A cut-list folder tail whose word at +8 is `word` and whose u32 after the zero bytes is `flag`.
fn cut_list_tail_with_flag(word: u32, flag: u32) -> Vec<u8> {
    let mut bytes = 1u32.to_le_bytes().to_vec();
    bytes.extend([0xff; 4]);
    bytes.extend(word.to_le_bytes());
    bytes.extend([0; 23]);
    bytes.extend(flag.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes
}

#[test]
fn a_cut_list_tail_holds_u32_zero_or_one_after_its_zero_bytes() {
    for flag in [0, 1] {
        assert!(
            with_reader(&cut_list_tail_with_flag(2, flag), at_cut_list_tail),
            "flag {flag}"
        );
    }
    for flag in [2, u32::MAX] {
        assert!(
            !with_reader(&cut_list_tail_with_flag(2, flag), at_cut_list_tail),
            "flag {flag}"
        );
    }
}

/// Reads the named feature object in `bytes` as a file of `version` and
/// returns its name and the offset the read ended at.
fn read_named_feature(bytes: &[u8], version: Option<u32>) -> Result<(String, usize), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, Arc::<str>::from("moNodeName_c"))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 2, version);
    let object = feature(&mut reader, "moFtrFolder_c")?;
    let name = object.get("name").as_str().expect("a name").to_owned();
    Ok((name, reader.p))
}

#[test]
fn a_named_object_before_10000_has_no_header_string_and_a_60_byte_tail() {
    let bytes = named_feature_object(false, false);
    let end = bytes.len() - AFTER_NAMED_OBJECT.len();
    for version in [9000, 9500] {
        assert_eq!(
            read_named_feature(&bytes, Some(version)),
            Ok(("A".to_owned(), end)),
            "{version}"
        );
    }
}

#[test]
fn a_named_object_before_10000_reads_a_header_string_that_stands_there() {
    let bytes = named_feature_object(true, false);
    let end = bytes.len() - AFTER_NAMED_OBJECT.len();
    assert_eq!(
        read_named_feature(&bytes, Some(9000)),
        Ok(("A".to_owned(), end))
    );
}

#[test]
fn a_named_object_from_10000_has_a_header_string_and_a_64_byte_tail() {
    let bytes = named_feature_object(true, true);
    let end = bytes.len() - AFTER_NAMED_OBJECT.len();
    assert_eq!(
        read_named_feature(&bytes, Some(10000)),
        Ok(("A".to_owned(), end))
    );
}

#[test]
fn a_named_object_without_a_header_string_selects_a_64_byte_tail_before_a_name_object() {
    let mut bytes = named_feature_object(false, true);
    bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
    let end = bytes.len();
    bytes.extend([0x01, 0x80, 0xff, 0xfe, 0xff, 0x01, b'B', 0x00]);
    for version in [Some(10000), Some(11000), None] {
        let result = read_named_feature(&bytes, version);
        assert_eq!(result, Ok(("A".into(), end)), "{version:?}");
    }
}

/// Reads the object at the start of `bytes` with `read` as a file of
/// `version`, with `moNodeName_c` at class index 1; returns the result and
/// the offset the read ended at.
fn read_object(
    bytes: &[u8],
    version: Option<u32>,
    read: impl FnOnce(&mut Reader<'_>) -> Result<V, Stop>,
) -> (Result<V, Stop>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, Arc::<str>::from("moNodeName_c"))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 2, version);
    let result = read(&mut reader);
    (result, reader.p)
}

/// A `moHistoryFeatItemData_c` body: u16 `0`, four u32, the `CString` when
/// `string`, and a null feature pointer.
fn history_item(string: bool) -> Vec<u8> {
    let mut bytes = vec![0, 0];
    for word in [1_u32, 0x4000_0000, u32::MAX, 0] {
        bytes.extend(word.to_le_bytes());
    }
    if string {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0, 0]);
    bytes
}

#[test]
fn a_history_item_before_10000_has_no_string() {
    let bytes = history_item(false);
    for version in [9000, 9500] {
        let (result, end) = read_object(&bytes, Some(version), histitem);
        assert!(result.is_ok(), "{version}");
        assert_eq!(end, bytes.len(), "{version}");
    }
}

#[test]
fn a_history_item_before_10000_reads_a_string_that_stands_there() {
    let bytes = history_item(true);
    let (result, end) = read_object(&bytes, Some(9000), histitem);
    assert!(result.is_ok());
    assert_eq!(end, bytes.len());
}

#[test]
fn a_history_item_from_10000_has_a_string() {
    let bytes = history_item(true);
    for version in [Some(10000), Some(11000), None] {
        let (result, end) = read_object(&bytes, version, histitem);
        assert!(result.is_ok(), "{version:?}");
        assert_eq!(end, bytes.len(), "{version:?}");
    }
}

#[test]
fn a_history_item_from_10000_without_a_string_stops() {
    let bytes = history_item(false);
    for version in [Some(10000), Some(11000), None] {
        let (result, _) = read_object(&bytes, version, histitem);
        assert!(matches!(result, Err(Stop::Bad(_))), "{version:?}");
    }
}

/// A named feature object as a file of `version` writes it, without the
/// bytes after it.
fn feature_bytes(version: u32) -> Vec<u8> {
    let mut bytes = if version < 10000 {
        named_feature_object(false, false)
    } else {
        named_feature_object(true, true)
    };
    bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
    bytes
}

/// `LIST`, a declared object that follows a folder.
fn next_object() -> Vec<u8> {
    LIST.to_vec()
}

#[test]
fn a_body_folder_before_10000_ends_in_ten_zero_bytes() {
    let mut bytes = feature_bytes(9000);
    let folder_end = bytes.len();
    bytes.extend([0; 10]);
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(9000), |reader| zero12(reader, None));
    assert!(result.is_ok());
    assert_eq!(end, folder_end + 10);
}

#[test]
fn a_body_folder_before_10000_without_ten_zero_bytes_stops() {
    let mut bytes = feature_bytes(9000);
    bytes.extend([0; 9]);
    bytes.extend([0x01, 0x00, 0xff, 0xff]);
    let (result, _) = read_object(&bytes, Some(9000), |reader| zero12(reader, None));
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn a_body_folder_from_10000_ends_in_twelve_zero_bytes() {
    let mut bytes = feature_bytes(10000);
    let folder_end = bytes.len();
    bytes.extend([0; 12]);
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(10000), |reader| zero12(reader, None));
    assert!(result.is_ok());
    assert_eq!(end, folder_end + 12);
}

#[test]
fn a_body_folder_from_10000_with_ten_zero_bytes_stops() {
    let mut bytes = feature_bytes(10000);
    bytes.extend([0; 10]);
    bytes.extend([0x01, 0x00, 0xff, 0xff]);
    let (result, _) = read_object(&bytes, Some(10000), |reader| zero12(reader, None));
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn a_body_folder_before_10000_holds_a_flag_one_in_its_first_word() {
    let mut bytes = feature_bytes(9000);
    let folder_end = bytes.len();
    bytes.extend([1, 0]);
    bytes.extend([0; 8]);
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(9000), |reader| zero12(reader, None));
    assert!(result.is_ok());
    assert_eq!(end, folder_end + 10);
}

#[test]
fn a_body_folder_before_10000_with_another_first_word_stops() {
    for word in [2_u8, 7] {
        let mut bytes = feature_bytes(9000);
        bytes.extend([word, 0]);
        bytes.extend([0; 8]);
        bytes.extend(next_object());
        let (result, _) = read_object(&bytes, Some(9000), |reader| zero12(reader, None));
        assert!(matches!(result, Err(Stop::Bad(_))), "{word}");
    }
}

#[test]
fn a_body_folder_before_10000_with_a_flag_and_a_non_zero_byte_after_it_stops() {
    let mut bytes = feature_bytes(9000);
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0, 3, 0]);
    bytes.extend(next_object());
    let (result, _) = read_object(&bytes, Some(9000), |reader| zero12(reader, None));
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn a_body_folder_from_10000_with_a_flag_in_its_first_word_stops() {
    let mut bytes = feature_bytes(10000);
    bytes.extend([1, 0]);
    bytes.extend([0; 10]);
    bytes.extend(next_object());
    let (result, _) = read_object(&bytes, Some(10000), |reader| zero12(reader, None));
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn a_solid_body_folder_before_10000_holds_a_flag_one_in_its_first_word() {
    let mut bytes = feature_bytes(9000);
    bytes.extend([1, 0]);
    bytes.extend([0; 8]);
    bytes.extend(0x0098_u16.to_le_bytes());
    let folder_end = bytes.len();
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(9000), solidfolder);
    assert!(result.is_ok());
    assert_eq!(end, folder_end);
}

/// A block's fixed bytes, then the tail's empty string and marks: `zeros` zero bytes, `fixed`
/// bytes, the empty `CString`, the marks and the tail's `02 00` mark 54 bytes after them.
fn zero_run_then_fixed_bytes_and_tail(zeros: usize, fixed: usize) -> Vec<u8> {
    let mut bytes = vec![0; zeros];
    bytes.resize(zeros + fixed, 1);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0x00, 0xff, 0xff, 0x00, 0x00]);
    bytes.extend([0; 49]);
    bytes.extend([0x02, 0x00]);
    bytes
}

#[test]
fn a_long_zero_run_before_a_blocks_fixed_bytes_and_tail_is_read_whole() {
    for zeros in [17, 20, 27, 32] {
        let bytes = zero_run_then_fixed_bytes_and_tail(zeros, 35);
        assert_eq!(
            with_reader(&bytes, |reader| long_head_zeros(
                reader,
                "moProfileFeature_c"
            )),
            Ok(Some(zeros)),
            "{zeros}"
        );
    }
}

#[test]
fn a_long_zero_run_before_an_extrusions_block_leaves_thirty_seven_fixed_bytes() {
    let bytes = zero_run_then_fixed_bytes_and_tail(21, 37);
    assert_eq!(
        with_reader(&bytes, |reader| long_head_zeros(reader, "moExtrusion_c")),
        Ok(Some(21))
    );
    assert_eq!(
        with_reader(&bytes, |reader| long_head_zeros(
            reader,
            "moProfileFeature_c"
        )),
        Ok(None)
    );
}

#[test]
fn a_zero_run_outside_the_long_range_is_not_a_long_head() {
    for zeros in [16, 33] {
        let bytes = zero_run_then_fixed_bytes_and_tail(zeros, 35);
        assert_eq!(
            with_reader(&bytes, |reader| long_head_zeros(
                reader,
                "moProfileFeature_c"
            )),
            Ok(None),
            "{zeros}"
        );
    }
}

#[test]
fn a_long_zero_run_with_a_non_zero_byte_in_it_is_not_a_long_head() {
    let mut bytes = zero_run_then_fixed_bytes_and_tail(24, 35);
    bytes[10] = 5;
    assert_eq!(
        with_reader(&bytes, |reader| long_head_zeros(
            reader,
            "moProfileFeature_c"
        )),
        Ok(None)
    );
}

#[test]
fn a_solid_body_folder_before_10000_ends_in_ten_zero_bytes_and_a_word() {
    let mut bytes = feature_bytes(9000);
    bytes.extend([0; 10]);
    bytes.extend(0x0098_u16.to_le_bytes());
    let folder_end = bytes.len();
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(9000), solidfolder);
    assert!(result.is_ok());
    assert_eq!(end, folder_end);
}

/// A cut-list folder of a file of `version`: the feature, `zeros` zero bytes, an empty body
/// list and the folder tail.
fn cut_list_folder(version: u32, zeros: usize) -> Vec<u8> {
    let mut bytes = feature_bytes(version);
    bytes.extend(std::iter::repeat_n(0, zeros));
    bytes.extend(LIST);
    bytes.extend([0, 0]);
    bytes.extend(cut_list_tail(2));
    bytes
}

#[test]
fn a_cut_list_folder_before_10000_ends_its_header_in_ten_zero_bytes() {
    let bytes = cut_list_folder(9000, 10);
    let (result, end) = read_object(&bytes, Some(9000), cutlist);
    assert!(result.is_ok());
    assert_eq!(end, bytes.len());
}

#[test]
fn a_cut_list_folder_before_10000_with_twelve_zero_bytes_stops() {
    let bytes = cut_list_folder(9000, 12);
    let (result, end) = read_object(&bytes, Some(9000), cutlist);
    assert!(result.is_err());
    assert!(end < bytes.len());
}

#[test]
fn a_cut_list_folder_from_10000_ends_its_header_in_twelve_zero_bytes() {
    let bytes = cut_list_folder(10000, 12);
    let (result, end) = read_object(&bytes, Some(10000), cutlist);
    assert!(result.is_ok());
    assert_eq!(end, bytes.len());
}

#[test]
fn a_cut_list_folder_from_10000_with_ten_zero_bytes_stops() {
    let bytes = cut_list_folder(10000, 10);
    let (result, _) = read_object(&bytes, Some(10000), cutlist);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

/// A `moFromEndSpec_c` body that starts on the sketch plane: the start type `0`, `stamp`, the u32 flag when `flag`,
/// an f64 offset and an i32.
fn from_end_start(stamp: [u8; 16], flag: bool) -> Vec<u8> {
    let mut bytes = vec![0; 4];
    bytes.extend(stamp);
    if flag {
        bytes.extend(1u32.to_le_bytes());
    }
    bytes.extend(0.25_f64.to_le_bytes());
    bytes.extend((-1_i32).to_le_bytes());
    bytes
}

/// The offset a `moFromEndSpec_c` read of `bytes` as a file of `version` returns, and where the read ended.
fn read_from_end(bytes: &[u8], version: u32) -> Result<(V, usize), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    let offset = fromendspec(&mut reader)?;
    Ok((offset, reader.p))
}

#[test]
fn a_sketch_plane_start_holds_a_stamp_of_any_bytes() {
    let stamps = [
        [0; 16],
        [1, 2, 3, 4, 0, 0, 0, 0, 5, 6, 7, 8, 9, 10, 11, 12],
        [1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0, 9, 10, 11, 12],
        [0xff; 16],
    ];
    for stamp in stamps {
        for (version, flag) in [(14000, false), (16000, true), (19000, true)] {
            let bytes = from_end_start(stamp, flag);
            assert_eq!(
                read_from_end(&bytes, version),
                Ok((V::from(0.25), bytes.len())),
                "{stamp:?} {version}"
            );
        }
    }
}

#[test]
fn a_sketch_plane_start_with_another_start_type_or_too_few_bytes_is_refused() {
    let mut bytes = from_end_start([0; 16], true);
    bytes[0] = 7;
    assert!(read_from_end(&bytes, 16000).is_err());
    let bytes = from_end_start([0; 16], true);
    assert!(read_from_end(&bytes[..bytes.len() - 5], 16000).is_err());
    assert!(read_from_end(&bytes[..10], 16000).is_err());
}

/// The flag words of a sheet-metal feature, then four bytes that the read leaves.
fn sheet_flag_words(flag: u32, zero: u32) -> Vec<u8> {
    let mut bytes = flag.to_le_bytes().to_vec();
    bytes.extend(zero.to_le_bytes());
    bytes.extend([0xaa; 4]);
    bytes
}

fn read_sheet_flags(bytes: &[u8]) -> Result<usize, Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    sheet_metal_flags(&mut reader)?;
    Ok(reader.p)
}

#[test]
fn a_sheet_metal_flag_word_is_zero_or_one_before_u32_zero() {
    for flag in [0, 1] {
        assert_eq!(
            read_sheet_flags(&sheet_flag_words(flag, 0)),
            Ok(8),
            "{flag}"
        );
    }
    for (flag, zero) in [(2, 0), (0, 1), (1, 1), (u32::MAX, 0)] {
        assert!(
            read_sheet_flags(&sheet_flag_words(flag, zero)).is_err(),
            "{flag} {zero}"
        );
    }
    assert!(read_sheet_flags(&[1, 0, 0, 0, 0, 0]).is_err());
}

#[test]
fn a_base_flange_tail_is_one_of_five_lengths() {
    for length in [71, 74, 75, 77, 79] {
        assert!(BASE_FLANGE_TAILS.contains(&length), "{length}");
    }
    for length in [0, 70, 72, 73, 76, 78, 80] {
        assert!(!BASE_FLANGE_TAILS.contains(&length), "{length}");
    }
}

/// The 67-byte trailer that ends a bend's block.
fn bend_trailer() -> Vec<u8> {
    let mut bytes = 1.0_f64.to_le_bytes().to_vec();
    bytes.push(0);
    bytes.extend([0xff; 8]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 30]);
    bytes.extend([0xff; 12]);
    bytes
}

/// A bend's block of `length` bytes (a head, filler and the trailer), the flange's feature-object block (twelve zero
/// bytes, 35 bytes and a block tail whose +55 string is empty), then `after` filler bytes.
fn bend_block_and_flange_block(length: usize, after: usize) -> (Vec<u8>, usize) {
    let trailer = bend_trailer();
    let mut bytes = vec![0, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 1];
    bytes.resize(length - trailer.len(), 0x11);
    bytes.extend(&trailer);
    bytes.extend([0; 12]);
    bytes.extend([0x22; 35]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    let string_end = bytes.len();
    bytes.extend([0x00, 0xff, 0xff, 0x00, 0x00]);
    bytes.resize(string_end + 54, 0x33);
    bytes.extend([2, 0]);
    bytes.resize(string_end + 64 + 142 + after, 0x44);
    (bytes, string_end)
}

#[test]
fn a_bend_trailer_is_found_within_the_window() {
    let mut bytes = vec![0x11; 30];
    bytes.extend(bend_trailer());
    bytes.extend([0x11; 10]);
    assert_eq!(
        with_reader(&bytes, |r| bend_trailer_end(r, 0)),
        Some(30 + 67)
    );
    assert_eq!(with_reader(&bytes, |r| bend_trailer_end(r, 31)), None);
    let mut far = vec![0x11; 400];
    far.extend(bend_trailer());
    assert_eq!(with_reader(&far, |r| bend_trailer_end(r, 0)), None);
    for byte in [0, 8, 9, 17, 21, 25, 54, 55, 66] {
        let mut changed = bytes.clone();
        changed[30 + byte] ^= 0x01;
        assert_eq!(
            with_reader(&changed, |r| bend_trailer_end(r, 0)),
            None,
            "{byte}"
        );
    }
}

#[test]
fn the_displays_of_a_bend_begin_after_the_flange_block() {
    for length in [215, 287] {
        let (bytes, string_end) = bend_block_and_flange_block(length, 6);
        assert_eq!(
            with_reader(&bytes, |r| bend_displays_at(r, 0)),
            Ok(Some((string_end + 64, string_end + 64 + 142))),
            "{length}"
        );
        assert_eq!(
            with_reader(&bytes, |r| bend_displays_at(r, 20)),
            Ok(Some((string_end + 64, string_end + 64 + 142))),
            "{length}"
        );
    }
}

#[test]
fn a_bend_block_with_a_wrong_head_or_flange_block_has_no_later_form() {
    let (good, string_end) = bend_block_and_flange_block(215, 6);
    let mut head = good.clone();
    head[4] = 7;
    let mut zeros = good.clone();
    zeros[215 + 5] = 1;
    let mut tail = good.clone();
    tail[string_end + 54] = 3;
    let short = good[..string_end + 20].to_vec();
    for (name, bytes) in [
        ("head", head),
        ("zeros", zeros),
        ("tail", tail),
        ("short", short),
    ] {
        assert_eq!(
            with_reader(&bytes, |r| bend_displays_at(r, 0)),
            Ok(None),
            "{name}"
        );
    }
    let (odd, _) = bend_block_and_flange_block(250, 0);
    assert_eq!(with_reader(&odd, |r| bend_displays_at(r, 0)), Ok(None));
}

/// A class declaration of `name`.
fn declaration(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 0x01, 0x00];
    bytes.extend(u16::try_from(name.len()).expect("length").to_le_bytes());
    bytes.extend(name.as_bytes());
    bytes
}

/// A name `CString` of `name`, the eight bytes after it and the object identifier `id`.
fn name_and_id(name: &str, id: u32) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xfe, 0xff, u8::try_from(name.len()).expect("length")];
    for unit in name.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    bytes.extend([0, 0, 0, 0, 0, 0, 0, 0x40]);
    bytes.extend(id.to_le_bytes());
    bytes.extend([0; 4]);
    bytes
}

/// The class map with `moNodeName_c` at index 4.
fn node_name_known() -> HashMap<u32, Arc<str>> {
    HashMap::from([(4, Arc::from("moNodeName_c")), (5, Arc::from("Other_c"))])
}

fn with_known_reader<T>(bytes: &[u8], read: impl FnOnce(&Reader<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, node_name_known(), 0, None);
    read(&reader)
}

#[test]
fn a_class_declaration_is_found_by_its_end() {
    let mut bytes = vec![0x11; 5];
    bytes.extend(declaration("moLongClassName_c"));
    let end = bytes.len();
    assert_eq!(
        with_reader(&bytes, |r| declared_class_start(r, end)),
        Ok(Some(5))
    );
    assert_eq!(
        with_reader(&bytes, |r| declared_class_start(r, end - 1)),
        Ok(None)
    );
    let mut wrong_length = bytes.clone();
    wrong_length[9] += 1;
    assert_eq!(
        with_reader(&wrong_length, |r| declared_class_start(r, end)),
        Ok(None)
    );
    let mut bad_name = bytes.clone();
    bad_name[12] = b' ';
    assert_eq!(
        with_reader(&bad_name, |r| declared_class_start(r, end)),
        Ok(None)
    );
}

#[test]
fn a_named_object_opens_with_a_known_class_or_a_declaration() {
    let mut known = vec![0x11; 6];
    known.extend([0x10, 0x80, 0x04, 0x80]);
    let known_cursor = known.len();
    known.extend(name_and_id("Bend1", 7));
    let mut declared = vec![0x11; 6];
    declared.extend(declaration("moExampleFeature_c"));
    declared.extend([0x04, 0x80]);
    let declared_cursor = declared.len();
    declared.extend(name_and_id("Hem1", 8));
    for with_declarations in [false, true] {
        assert_eq!(
            with_known_reader(&known, |r| named_object_start(
                r,
                known_cursor,
                with_declarations
            )),
            Ok(Some(6)),
            "{with_declarations}"
        );
    }
    assert_eq!(
        with_known_reader(&declared, |r| named_object_start(r, declared_cursor, false)),
        Ok(None)
    );
    assert_eq!(
        with_known_reader(&declared, |r| named_object_start(r, declared_cursor, true)),
        Ok(Some(6))
    );
    let mut other = known.clone();
    other[8] = 0x05;
    assert_eq!(
        with_known_reader(&other, |r| named_object_start(r, known_cursor, true)),
        Ok(None)
    );
    assert_eq!(
        with_known_reader(&known, |r| named_object_start(r, known_cursor + 1, true)),
        Ok(None)
    );
}

#[test]
fn a_parameter_object_has_no_identifier() {
    let mut bytes = vec![0x10, 0x80, 0x04, 0x80];
    bytes.extend(name_and_id("D1", u32::MAX));
    let cursor = 4;
    assert!(!with_known_reader(&bytes, |r| named_object_has_id(
        r, cursor
    )));
    let mut feature = vec![0x10, 0x80, 0x04, 0x80];
    feature.extend(name_and_id("D1", 93));
    assert!(with_known_reader(&feature, |r| named_object_has_id(
        r, cursor
    )));
    assert!(!with_known_reader(&feature[..20], |r| named_object_has_id(
        r, cursor
    )));
}

#[test]
fn the_next_named_object_after_a_bend_skips_parameter_objects() {
    let mut bytes = vec![0x11; 7];
    bytes.extend([0x46, 0x80, 0x04, 0x80]);
    bytes.extend(name_and_id("D3", u32::MAX));
    bytes.extend([0x11; 40]);
    bytes.extend(declaration("moTemplateFlatPattern_c"));
    let wanted = bytes.len() - declaration("moTemplateFlatPattern_c").len();
    bytes.extend([0x04, 0x80]);
    bytes.extend(name_and_id("Flat-Pattern", 93));
    bytes.extend([0x11; 20]);
    assert_eq!(
        with_known_reader(&bytes, |r| named_object_within(r, 0, 1024, true)),
        Ok(Some(wanted))
    );
    assert_eq!(
        with_known_reader(&bytes, |r| named_object_within(r, 0, 60, true)),
        Ok(None)
    );
    // The earlier form accepts the parameter object's known class tag and skips the declaration.
    assert_eq!(
        with_known_reader(&bytes, |r| named_object_within(r, 0, 1024, false)),
        Ok(Some(7))
    );
}

/// The class map with `moNodeName_c` at index 4 and a display class at index 6.
fn display_known() -> HashMap<u32, Arc<str>> {
    HashMap::from([
        (4, Arc::from("moNodeName_c")),
        (6, Arc::from("moDisplayRadialDim_c")),
    ])
}

/// Runs `read` on a reader over `bytes` that holds a display class, at the depth of a display object inside a bend.
fn with_display_reader<T>(bytes: &[u8], read: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, display_known(), 0, None);
    reader.depth = 2;
    read(&mut reader)
}

/// A display object of the flange: its class tag, the lead (sixteen zero bytes and the marks), the rest of the 151
/// bytes before the identifier count, a count of `0`, 261 bytes, an empty `CString`, 132 bytes and two null pointers.
fn flange_display() -> Vec<u8> {
    let mut bytes = vec![0x06, 0x80];
    let mut head = vec![0_u8; 151];
    head[16..25].copy_from_slice(&[0xff, 0xff, 0, 0, 3, 0xff, 0xff, 0xff, 0xff]);
    bytes.extend(head);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend([0; 261]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 132]);
    bytes.extend([0; 4]);
    bytes
}

#[test]
fn a_display_object_has_a_lead_of_zero_bytes_and_marks_after_its_class() {
    let display = flange_display();
    assert_eq!(
        with_display_reader(&display, |r| display_object_at(r, 0)),
        Ok(true)
    );
    for byte in [2, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26] {
        let mut changed = display.clone();
        changed[byte] ^= 0x01;
        assert_eq!(
            with_display_reader(&changed, |r| display_object_at(r, 0)),
            Ok(false),
            "{byte}"
        );
    }
    let mut other_class = display.clone();
    other_class[0] = 0x05;
    assert_eq!(
        with_display_reader(&other_class, |r| display_object_at(r, 0)),
        Ok(false)
    );
    let mut declared = declaration("moDisplayDistanceDim_c");
    declared.extend(&display[2..]);
    assert_eq!(
        with_display_reader(&declared, |r| display_object_at(r, 0)),
        Ok(true)
    );
    declared[40] = 1;
    assert_eq!(
        with_display_reader(&declared, |r| display_object_at(r, 0)),
        Ok(false)
    );
}

#[test]
fn the_next_display_object_is_the_first_one_within_the_window() {
    let mut bytes = vec![0x11; 30];
    let start = bytes.len();
    bytes.extend(flange_display());
    bytes.extend([0x11; 8]);
    assert_eq!(
        with_display_reader(&bytes, |r| next_display_object(r, 0, 400)),
        Ok(Some(start))
    );
    assert_eq!(
        with_display_reader(&bytes, |r| next_display_object(r, start, 400)),
        Ok(Some(start))
    );
    assert_eq!(
        with_display_reader(&bytes, |r| next_display_object(r, 0, 30)),
        Ok(None)
    );
    assert_eq!(
        with_display_reader(&bytes, |r| next_display_object(r, start + 1, 400)),
        Ok(None)
    );
}

/// A bend's block and flange block, then three display objects (the first followed by 24 bytes of its favourite
/// handle's view block, the second by 157 bytes, the third by 590 bytes of other data), and the next named object,
/// which opens with a class declaration and has the object identifier `next_id`.
fn bend_tail_with_gaps(next_id: u32) -> (Vec<u8>, usize) {
    let (mut bytes, _) = bend_block_and_flange_block(215, 0);
    bytes.extend(flange_display());
    bytes.extend([0x11; 24]);
    bytes.extend(flange_display());
    bytes.extend([0x11; 157]);
    bytes.extend(flange_display());
    bytes.extend([0x22; 590]);
    let wanted = bytes.len();
    bytes.extend(declaration("moTemplateFlatPattern_c"));
    bytes.extend([0x04, 0x80]);
    bytes.extend(name_and_id("Flat-Pattern", next_id));
    bytes.extend([0x11; 20]);
    (bytes, wanted)
}

#[test]
fn the_flange_displays_of_a_bend_are_read_across_the_view_blocks_between_them() {
    let (bytes, wanted) = bend_tail_with_gaps(93);
    let (end, read_at) = with_display_reader(&bytes, |r| {
        let mut dims = Vec::new();
        (bend_later_tail(r, &mut dims), (r.p, dims.len()))
    });
    assert_eq!(end, Ok(wanted));
    // The three flange display objects were read, and the read stood after the third.
    assert_eq!(read_at.1, 3);
    assert_eq!(read_at.0, wanted - 590);
}

#[test]
fn the_flange_displays_of_a_bend_stop_at_a_named_object() {
    let (mut bytes, _) = bend_block_and_flange_block(215, 0);
    bytes.extend(flange_display());
    bytes.extend([0x11; 24]);
    let named = bytes.len();
    bytes.extend(declaration("moTemplateFlatPattern_c"));
    bytes.extend([0x04, 0x80]);
    bytes.extend(name_and_id("Flat-Pattern", 93));
    bytes.extend([0x11; 10]);
    bytes.extend(flange_display());
    bytes.extend([0x11; 20]);
    let (end, read_at) = with_display_reader(&bytes, |r| {
        let mut dims = Vec::new();
        (bend_later_tail(r, &mut dims), (r.p, dims.len()))
    });
    assert_eq!(end, Ok(named));
    assert_eq!(read_at.1, 1);
}

#[test]
fn a_bend_whose_next_named_object_is_a_parameter_object_has_no_later_tail() {
    let (bytes, _) = bend_tail_with_gaps(u32::MAX);
    let (end, _) = with_display_reader(&bytes, |r| {
        let mut dims = Vec::new();
        (bend_later_tail(r, &mut dims), r.p)
    });
    assert!(matches!(end, Err(Stop::Bad(_))));
}

/// A plane by references: its class declaration, the 145 bytes of its plane data, a null first reference and `tail`,
/// then a `moNodeName_c` tag and zero bytes.
fn plane_by_references(tail: &[u8]) -> Vec<u8> {
    let mut bytes = declaration("moPerLinePtRefPlnData_c");
    bytes.extend([0; 48]);
    bytes.push(0);
    bytes.extend([0; 32]);
    bytes.push(0);
    bytes.extend([0; 32]);
    bytes.extend([0; 6]);
    bytes.extend([0; 9]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend([0, 0]);
    bytes.extend(tail);
    bytes.extend([0x04, 0x80]);
    bytes.extend([0; 100]);
    bytes
}

/// The position after the plane by references in `bytes`, read through its class declaration.
fn read_plane_by_references(bytes: &[u8]) -> Result<usize, Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, node_name_known(), 0, None);
    reader.ptr(None).map(|_| reader.p)
}

#[test]
fn a_plane_by_references_ends_with_the_tail_of_a_reference_curve() {
    let tail = [0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let bytes = plane_by_references(&tail);
    let end = bytes.len() - 102;
    assert_eq!(read_plane_by_references(&bytes), Ok(end));
}

/// A tail that opens with u16 `0` and ends with u16 `0` before the next object holds values that
/// the plane keeps; a tail that ends with another word is refused.
#[test]
fn a_plane_by_references_keeps_values_between_zero_words_and_refuses_another_tail() {
    for (changed, kept) in [(4, true), (8, true), (13, false)] {
        let mut tail = [0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        tail[changed] = 2;
        let bytes = plane_by_references(&tail);
        let read = read_plane_by_references(&bytes);
        if kept {
            assert_eq!(read, Ok(bytes.len() - 102), "{changed}");
        } else {
            assert!(matches!(read, Err(Stop::Bad(_))), "{changed}");
        }
    }
}

/// `lead` bytes, the 72-byte short extrusion block (u32 `0x10000`, `00 01 00 00`, zero bytes and
/// u32 `1` at +64) and a declared `suObList`.
fn short_extrusion_block(lead: usize) -> Vec<u8> {
    let mut bytes = vec![7; lead];
    bytes.extend([0, 0, 1, 0, 0, 1, 0, 0]);
    bytes.resize(lead + 64, 0);
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(LIST);
    bytes
}

/// The reader's position after `short_block_behind` at position `at` of `bytes`, with whether it
/// found a block.
fn short_block_end(bytes: &[u8], at: usize) -> (bool, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    reader.p = at;
    let found = short_block_behind(&mut reader);
    (found, reader.p)
}

#[test]
fn a_short_extrusion_block_can_start_four_bytes_behind_the_reader() {
    let bytes = short_extrusion_block(6);
    assert_eq!(short_block_end(&bytes, 10), (true, 6 + 72));
}

#[test]
fn a_short_extrusion_block_needs_its_head_zeros_and_object() {
    let mut head = short_extrusion_block(6);
    head[11] = 0;
    assert_eq!(short_block_end(&head, 10), (false, 10));
    let mut middle = short_extrusion_block(6);
    middle[40] = 1;
    assert_eq!(short_block_end(&middle, 10), (false, 10));
    let mut tail = short_extrusion_block(6);
    tail[6 + 70] = 1;
    assert_eq!(short_block_end(&tail, 10), (false, 10));
    let mut object = short_extrusion_block(6);
    object[6 + 72] = 0;
    assert_eq!(short_block_end(&object, 10), (false, 10));
    assert_eq!(short_block_end(&short_extrusion_block(6), 2), (false, 2));
}

#[test]
fn a_drafted_extrusion_block_behind_the_reader_needs_a_display_object_at_plus_40() {
    let arena = DecodeArena::new();
    let mut bytes = vec![7, 7, 0, 0, 7, 7, 0, 1, 0, 0];
    bytes.resize(2 + 40, 0);
    bytes.extend([0, 0]);
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    reader.p = 4;
    assert!(!drafted_block_behind(&mut reader).expect("no block"));
    assert_eq!(reader.p, 4);
}

mod bend;
mod bend_table;
mod block_ends;
mod break_corner;
mod component_dimension_handle;
mod corner_relief;
mod cut_list;
mod detail_cabinet;
mod dimension;
mod end_point_handle;
mod extrusion_block;
mod favourite_handle;
mod favourite_view;
mod flat_pattern;
mod folder_own_bytes;
mod helix;
mod hem;
mod hem_bend;
mod plane_geometry;
mod radius_dimension;
mod reference_dimension;
mod revolve_axis;
mod sheet_metal;
mod shell;
mod spatial_dimension_handle;
mod spatial_profile;

mod bounding_box_bodies;
mod header_forms;
mod profile_instance;

/// A `moDetailFolder_c` with an empty block whose 64-byte tail is followed by `tail`, then a
/// declared `suObList`.
fn detail_folder_with_tail(tail: &[u8]) -> Vec<u8> {
    let mut bytes = solid_body_folder_feature();
    bytes.truncate(bytes.len() - 8);
    bytes.extend(tail);
    bytes.extend(LIST);
    bytes
}

fn read_detail_folder(bytes: &[u8]) -> Result<usize, String> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    nonefolder(&mut reader, "moDetailFolder_c")
        .map(|_| reader.p)
        .map_err(|error| format!("{error:?}"))
}

#[test]
fn a_detail_folder_reads_the_u16_one_before_the_object_it_holds() {
    let bytes = detail_folder_with_tail(&[1, 0]);
    assert_eq!(read_detail_folder(&bytes), Ok(bytes.len() - LIST.len()));
}

#[test]
fn a_detail_folder_with_the_block_u32_and_folder_u32_keeps_its_form() {
    let mut tail = 1u32.to_le_bytes().to_vec();
    tail.extend(0u32.to_le_bytes());
    let bytes = detail_folder_with_tail(&tail);
    assert_eq!(read_detail_folder(&bytes), Ok(bytes.len() - LIST.len()));
}

#[test]
fn a_detail_folder_with_another_u16_before_the_object_is_refused() {
    let bytes = detail_folder_with_tail(&[2, 0]);
    assert!(read_detail_folder(&bytes).is_err());
}

mod pattern;

fn extrusion_block(lead: [u8; 4]) -> Vec<u8> {
    let mut bytes = lead.to_vec();
    let mut block = vec![0_u8; 76];
    block[4..8].copy_from_slice(&[0x00, 0x01, 0x00, 0x00]);
    bytes.extend(block);
    bytes.extend(LIST);
    bytes
}

#[test]
fn an_extrusion_block_can_follow_four_zero_bytes() {
    let zeros = extrusion_block([0; 4]);
    assert!(with_reader(&zeros, block_after_zero_word));
    // Polarity control: four nonzero bytes in front of the block are not the later form.
    let nonzero = extrusion_block([1, 2, 3, 4]);
    assert!(!with_reader(&nonzero, block_after_zero_word));
    // The block at the reader itself is the ordinary form.
    let mut plain = extrusion_block([0; 4]);
    plain.drain(..4);
    plain.extend([0; 8]);
    assert!(!with_reader(&plain, block_after_zero_word));
}

#[test]
fn a_referenced_profile_can_count_its_chains_before_the_sketch_tail() {
    let bytes = counted_profile_chains(3, 3);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(15000));
    assert!(super::counted_profile_tail(&mut reader).unwrap());
    assert_eq!(reader.p, bytes.len());
    assert_eq!(reader.layout_assumptions.len(), 1);
}

#[test]
fn a_profile_count_trial_restores_the_reader_when_the_tail_does_not_fit() {
    for (count, actual) in [(3, 2), (2, 3)] {
        let bytes = counted_profile_chains(count, actual);
        let arena = DecodeArena::new();
        let (ctx, _root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(15000));
        assert!(!super::counted_profile_tail(&mut reader).unwrap());
        assert_eq!(reader.p, 0);
        assert!(reader.known.is_empty());
        assert!(reader.layout_assumptions.is_empty());
    }
}

#[test]
fn equal_words_without_a_following_chain_do_not_start_a_profile_trial() {
    let bytes = [3_u32.to_le_bytes(); 2].concat();
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(15000));
    assert!(!super::counted_profile_tail(&mut reader).unwrap());
    assert_eq!(reader.p, 0);
    assert!(reader.known.is_empty());
}
