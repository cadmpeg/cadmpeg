use super::{
    at_cut_list_tail, axistail, bend_displays_at, bend_later_tail, bend_trailer_end,
    cut_list_sort_head, cutlist, declared_class_start, detailcabinet, dimtol, display_object_at,
    displaydim, drafted_block_behind, favhandle, featdimhandle, feature, fromendspec, histitem,
    is_turn_block, livesectionfolder, long_head_zeros, named_object_has_id, named_object_start,
    next_display_object, next_named_object, ppdd, scaled_bodies, sheet_metal_flags,
    short_block_behind, solidfolder, turn_block_after_zeros, weldment, zero12, BASE_FLANGE_TAILS,
    M12345,
};
use crate::carchive::reader::Reader;
use crate::carchive::reader::Stop;
use crate::carchive::reader::V;
use crate::test_support::carchive::{named_feature_object, AFTER_NAMED_OBJECT};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

const LIST: &[u8] = b"\xff\xff\x01\x00\x08\x00suObList";

/// `zeros` zero bytes, the turn block with `reverse` at +2 and `word` at +5,
/// and a declared `suObList`.
fn revolve_mark(zeros: usize, reverse: u8, word: u32) -> Vec<u8> {
    let mut bytes = vec![0; zeros];
    bytes.extend([0, 0, reverse, 0, 0]);
    bytes.extend(word.to_le_bytes());
    bytes.extend(LIST);
    bytes.extend([0, 0]);
    bytes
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

/// A handle block's version `version`, twenty zero bytes, the seven f64 of an
/// axis tail (a value, a point and a direction) and its zero byte, with the
/// offset of the first f64.
fn axis_tail(version: u32) -> (Vec<u8>, usize) {
    let mut bytes = version.to_le_bytes().to_vec();
    bytes.extend([0; 20]);
    let start = bytes.len();
    for value in [0.005, 0.0375, 0.0025, 0.0, 0.0, -1.0, 0.0] {
        bytes.extend(f64::to_le_bytes(value));
    }
    bytes.push(0);
    bytes.extend([0xaa; 4]);
    (bytes, start)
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
fn a_scale_with_two_bodies_is_refused() {
    let mut bytes = 2u16.to_le_bytes().to_vec();
    bytes.extend([0; 16]);
    assert!(read_scale_tail(&bytes).0.is_err());
}

/// A cut-list folder tail whose word at +8 is `word`.
fn cut_list_tail(word: u32) -> Vec<u8> {
    cut_list_tail_with_flag(word, 1)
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

const SORT_OPTIONS: &[u8] = b"\xff\xff\x01\x00\x16\x00moCutListSortOptions_c";
/// A cut-list sort head with `word` and `six` as its six bytes, then `next`.
fn sort_head(word: u32, six: [u8; 6], next: &[u8]) -> Vec<u8> {
    let mut bytes = word.to_le_bytes().to_vec();
    bytes.extend(six);
    bytes.extend(next);
    bytes
}

#[test]
fn a_cut_list_sort_head_holds_word_zero_or_one() {
    for word in [0, 1] {
        let bytes = sort_head(word, [0; 6], SORT_OPTIONS);
        assert_eq!(with_reader(&bytes, cut_list_sort_head), Some(word));
    }
}

#[test]
fn a_cut_list_sort_head_with_another_word_is_not_a_head() {
    let bytes = sort_head(2, [0; 6], SORT_OPTIONS);
    assert_eq!(with_reader(&bytes, cut_list_sort_head), None);
}

#[test]
fn a_cut_list_sort_head_with_a_nonzero_byte_is_not_a_head() {
    let bytes = sort_head(0, [0, 0, 0, 1, 0, 0], SORT_OPTIONS);
    assert_eq!(with_reader(&bytes, cut_list_sort_head), None);
}

#[test]
fn twelve_zero_bytes_are_not_a_cut_list_sort_head() {
    let bytes = sort_head(0, [0; 6], &[0, 0, 0x01, 0x80]);
    assert_eq!(with_reader(&bytes, cut_list_sort_head), None);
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

#[test]
fn a_solid_body_folder_reads_its_cut_list_sort_head_and_sort_options() {
    for word in [0, 1] {
        let mut bytes = solid_body_folder_feature();
        bytes.extend(sort_head(word, [0; 6], SORT_OPTIONS));
        bytes.extend([0; 10]);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        let folder = solidfolder(&mut reader).expect("folder");
        assert_eq!(folder.get("sort_word").as_int(), Some(i64::from(word)));
        assert_eq!(reader.p, bytes.len());
    }
}

#[test]
fn a_cut_list_sort_head_cut_short_by_the_stream_end_is_not_a_head() {
    let bytes = sort_head(0, [0; 6], &[0xff]);
    assert_eq!(with_reader(&bytes, cut_list_sort_head), None);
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

#[test]
fn a_mate_group_is_a_feature_object_with_no_bytes_of_its_own() {
    let mut bytes = b"\xff\xff\x01\x00\x0d\x00moMateGroup_c".to_vec();
    bytes.extend(solid_body_folder_feature());
    bytes.truncate(bytes.len() - 4);
    let end = bytes.len();
    bytes.extend(LIST);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let group = reader.ptr(None).expect("mate group");
    assert_eq!(group.obj_class(), Some("moMateGroup_c"));
    assert_eq!(reader.p, end);
}

/// A `moLiveSectionFolder_c` feature with an empty block, the block u32, and
/// `own` as the folder's own bytes.
fn live_section_folder(own: &[u8]) -> Vec<u8> {
    let mut bytes = solid_body_folder_feature();
    bytes.truncate(bytes.len() - 4);
    bytes.extend(own);
    bytes
}

fn read_live_section_folder(bytes: &[u8]) -> Result<usize, String> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    livesectionfolder(&mut reader)
        .map(|_| reader.p)
        .map_err(|error| format!("{error:?}"))
}

#[test]
fn a_live_section_folder_reads_u32_one_of_its_own() {
    let mut bytes = live_section_folder(&1u32.to_le_bytes());
    let end = bytes.len();
    bytes.extend(LIST);
    assert_eq!(read_live_section_folder(&bytes), Ok(end));
    let mut bytes = b"\xff\xff\x01\x00\x15\x00moLiveSectionFolder_c".to_vec();
    bytes.extend(live_section_folder(&1u32.to_le_bytes()));
    let end = bytes.len();
    bytes.extend(LIST);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let folder = reader.ptr(None).expect("live section folder");
    assert_eq!(folder.obj_class(), Some("moLiveSectionFolder_c"));
    assert_eq!(reader.p, end);
}

#[test]
fn a_live_section_folder_with_another_own_word_is_refused() {
    for word in [0u32, 2, 0x0100_0000] {
        let mut bytes = live_section_folder(&word.to_le_bytes());
        bytes.extend(LIST);
        assert!(read_live_section_folder(&bytes).is_err(), "{word}");
    }
}

#[test]
fn a_live_section_folder_cut_short_by_the_stream_end_is_refused() {
    let mut bytes = live_section_folder(&1u32.to_le_bytes());
    bytes.truncate(bytes.len() - 3);
    assert!(read_live_section_folder(&bytes).is_err());
}
/// A `moFavoriteHandle_c` with empty strings and flag word `0x380096` (bit 7
/// set), `tail` zero bytes after its last `CString`, then `next`.
fn bit7_handle(tail: usize, next: &[u8]) -> (Vec<u8>, usize) {
    const EMPTY: [u8; 4] = [0xff, 0xfe, 0xff, 0];
    let mut bytes = vec![0; 206];
    for _ in 0..4 {
        bytes.extend(EMPTY);
    }
    bytes.extend([0; 92]);
    bytes.extend(EMPTY);
    bytes.extend(EMPTY);
    bytes.extend([0; 12]);
    bytes.extend(EMPTY);
    bytes.extend([0; 40]);
    bytes.extend(EMPTY);
    bytes.extend(0x0038_0096u32.to_le_bytes());
    bytes.extend([0; 50 + 52]);
    bytes.extend(EMPTY);
    bytes.extend(vec![0; tail]);
    let end = bytes.len();
    bytes.extend(next);
    bytes.extend([0xaa; 24]);
    (bytes, end)
}

/// The reader position after `favhandle` reads `bytes` at `version`.
fn favhandle_end(bytes: &[u8], version: Option<u32>) -> usize {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, version);
    favhandle(&mut reader).expect("the handle reads");
    reader.p
}

#[test]
fn a_bit_7_favourite_handle_tail_length_follows_the_version() {
    for (version, tail) in [
        (Some(12000), 14),
        (Some(13000), 12),
        (Some(13999), 12),
        (Some(14000), 14),
        (Some(15000), 14),
        (Some(16000), 18),
        (None, 18),
    ] {
        let (bytes, end) = bit7_handle(tail, &[]);
        assert_eq!(favhandle_end(&bytes, version), end, "swVersion {version:?}");
    }
}

#[test]
fn a_swversion_13000_bit_7_tail_is_14_bytes_before_an_object_at_14() {
    let (bytes, end) = bit7_handle(14, &[0xff, 0xff, 1, 0]);
    assert_eq!(favhandle_end(&bytes, Some(13000)), end);
    let (bytes, end) = bit7_handle(12, &[0xff, 0xff, 1, 0]);
    assert_eq!(favhandle_end(&bytes, Some(13000)), end);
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

/// A display dimension with one identifier and `gap` bytes between the identifier and the string: 151 bytes
/// before the count, the identifier, the gap, an empty `CString`, 132 bytes and two null pointers.
fn display_dimension(gap: usize) -> Vec<u8> {
    let mut bytes = vec![0; 151];
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(7u32.to_le_bytes());
    bytes.resize(bytes.len() + gap, 0);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 132]);
    bytes.extend([0; 4]);
    bytes
}

#[test]
fn a_display_dimension_before_11000_writes_105_bytes_before_its_string() {
    for version in [9000, 10000] {
        let bytes = display_dimension(105);
        let (result, end) = read_object(&bytes, Some(version), displaydim);
        assert!(result.is_ok());
        assert_eq!(end, bytes.len());
    }
}

#[test]
fn a_display_dimension_from_11000_writes_109_bytes_before_its_string() {
    for version in [11000, 13000] {
        let bytes = display_dimension(109);
        let (result, end) = read_object(&bytes, Some(version), displaydim);
        assert!(result.is_ok());
        assert_eq!(end, bytes.len());
    }
}

#[test]
fn a_display_dimension_with_the_gap_of_the_other_layout_stops() {
    let (before, _) = read_object(&display_dimension(109), Some(10000), displaydim);
    assert!(before.is_err());
    let (after, _) = read_object(&display_dimension(105), Some(11000), displaydim);
    assert!(after.is_err());
}

/// A `moDimTolerance_c` body up to its zero bytes: two u32, two f64, a byte `1`, three f64, two
/// empty `CString` values, a byte, u32 `1`, a byte `1` and three f64.
fn tolerance_body() -> Vec<u8> {
    let mut bytes = vec![0; 8];
    bytes.extend(0.0_f64.to_le_bytes());
    bytes.extend(0.0_f64.to_le_bytes());
    bytes.push(1);
    for value in [1.0_f64, 1.0, 0.5] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0xff, 0xfe, 0xff, 0x00, 0xff, 0xfe, 0xff, 0x00]);
    bytes.push(0);
    bytes.extend(1u32.to_le_bytes());
    bytes.push(1);
    for value in [1.0_f64, 1.0, 0.5] {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

/// The identifier a parameter's trailer holds after its tolerance.
const TOLERANCE_NEXT: [u8; 4] = [0x14, 0, 0, 0];

#[test]
fn a_tolerance_before_10000_ends_in_two_zero_bytes() {
    let mut bytes = tolerance_body();
    bytes.extend([0; 2]);
    let body_end = bytes.len();
    bytes.extend(TOLERANCE_NEXT);
    let (result, end) = read_object(&bytes, Some(9000), dimtol);
    assert!(result.is_ok());
    assert_eq!(end, body_end);
}

#[test]
fn a_tolerance_from_10000_ends_in_six_zero_bytes() {
    for version in [10000, 11000] {
        let mut bytes = tolerance_body();
        bytes.extend([0; 6]);
        let body_end = bytes.len();
        bytes.extend(TOLERANCE_NEXT);
        let (result, end) = read_object(&bytes, Some(version), dimtol);
        assert!(result.is_ok(), "{version}");
        assert_eq!(end, body_end, "{version}");
    }
}

#[test]
fn a_tolerance_with_the_zero_run_of_the_other_layout_stops() {
    let mut short = tolerance_body();
    short.extend([0; 2]);
    short.extend(TOLERANCE_NEXT);
    let (result, _) = read_object(&short, Some(10000), dimtol);
    assert!(result.is_err());
    let mut long = tolerance_body();
    long.extend([0; 6]);
    long.extend(TOLERANCE_NEXT);
    let (result, end) = read_object(&long, Some(9000), dimtol);
    assert!(result.is_ok());
    assert_ne!(end, long.len() - TOLERANCE_NEXT.len());
}

#[test]
fn a_tolerance_followed_by_strings_reads_three_strings_and_a_u32() {
    let mut bytes = tolerance_body();
    bytes.extend([0; 6]);
    for _ in 0..3 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 4]);
    let body_end = bytes.len();
    bytes.extend(TOLERANCE_NEXT);
    let (result, end) = read_object(&bytes, Some(17000), dimtol);
    assert!(result.is_ok());
    assert_eq!(end, body_end);
}

/// A detail cabinet before its own fields: `fields` is the bytes after the
/// block, `version` the file's.
fn detail_cabinet(version: u32, fields: &[u8]) -> Vec<u8> {
    let mut bytes = feature_bytes(version);
    bytes.extend(fields);
    bytes
}

/// The cabinet's u16 `0` and its two f64.
fn cabinet_scalars() -> Vec<u8> {
    let mut bytes = vec![0, 0];
    bytes.extend(0.0_f64.to_le_bytes());
    bytes.extend(1.0_f64.to_le_bytes());
    bytes
}

#[test]
fn a_detail_cabinet_before_10000_ends_in_two_zero_bytes_a_link_word_and_the_next_object() {
    for word in [0x0098_u16, 0x07f8, 0x7fff] {
        let mut fields = cabinet_scalars();
        fields.extend([0, 0]);
        fields.extend(word.to_le_bytes());
        let cabinet_end = detail_cabinet(9000, &fields).len();
        let mut bytes = detail_cabinet(9000, &fields);
        bytes.extend(next_object());
        let (result, end) = read_object(&bytes, Some(9000), detailcabinet);
        assert!(result.is_ok(), "{word:#x}");
        assert_eq!(end, cabinet_end, "{word:#x}");
    }
}

#[test]
fn a_detail_cabinet_before_10000_with_a_zero_or_class_word_stops() {
    for word in [0_u16, 0x8005] {
        let mut fields = cabinet_scalars();
        fields.extend([0, 0]);
        fields.extend(word.to_le_bytes());
        let mut bytes = detail_cabinet(9000, &fields);
        bytes.extend(next_object());
        let (result, _) = read_object(&bytes, Some(9000), detailcabinet);
        assert!(matches!(result, Err(Stop::Bad(_))), "{word:#x}");
    }
}

#[test]
fn a_detail_cabinet_before_10000_with_a_word_and_no_next_object_stops() {
    let mut fields = cabinet_scalars();
    fields.extend([0, 0, 0x98, 0]);
    let mut bytes = detail_cabinet(9000, &fields);
    bytes.extend([0x01, 0x00, 0x01, 0x00]);
    let (result, _) = read_object(&bytes, Some(9000), detailcabinet);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn a_detail_cabinet_from_10000_ends_in_two_zero_bytes_and_the_next_object() {
    let mut fields = cabinet_scalars();
    fields.extend([0, 0]);
    let cabinet_end = detail_cabinet(10000, &fields).len();
    let mut bytes = detail_cabinet(10000, &fields);
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(10000), detailcabinet);
    assert!(result.is_ok());
    assert_eq!(end, cabinet_end);
}

#[test]
fn a_detail_cabinet_from_11000_reads_a_link_word() {
    let mut fields = cabinet_scalars();
    fields.extend([0, 0, 0x98, 0]);
    let mut bytes = detail_cabinet(11000, &fields);
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(11000), detailcabinet);
    assert!(result.is_ok());
    assert_eq!(end, bytes.len() - next_object().len());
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
        with_known_reader(&bytes, |r| next_named_object(r, 0, 1024, true)),
        Ok(Some(wanted))
    );
    assert_eq!(
        with_known_reader(&bytes, |r| next_named_object(r, 0, 60, true)),
        Ok(None)
    );
    // The earlier form accepts the parameter object's known class tag and skips the declaration.
    assert_eq!(
        with_known_reader(&bytes, |r| next_named_object(r, 0, 1024, false)),
        Ok(Some(7))
    );
}

/// A `moFeatureDimHandle_c` body in a file of `swVersion` `version`: 42 bytes, the middle bytes of the version,
/// the bytes before the i32 `-1`, six zero bytes and a null pointer.
fn feature_dimension_handle(version: u32) -> Vec<u8> {
    let mut bytes = vec![0x07; 42];
    if version < 11000 {
        bytes.extend([0; 14]);
    } else {
        bytes.extend([0xff; 16]);
        bytes.extend([0; 20]);
        bytes.extend([0; 2]);
    }
    bytes.extend([0x00, 0xff, 0xff, 0xff, 0xff]);
    bytes.extend([0; 6]);
    bytes.extend([0, 0]);
    bytes
}

#[test]
fn a_dimension_handle_before_11000_writes_fourteen_zero_bytes_after_its_first_42() {
    for version in [9000, 10000] {
        let bytes = feature_dimension_handle(version);
        let (result, end) = read_object(&bytes, Some(version), featdimhandle);
        assert!(result.is_ok(), "{version}");
        assert_eq!(end, bytes.len(), "{version}");
    }
}

#[test]
fn a_dimension_handle_from_11000_writes_sixteen_ff_bytes_after_its_first_42() {
    let bytes = feature_dimension_handle(11000);
    let (result, end) = read_object(&bytes, Some(11000), featdimhandle);
    assert!(result.is_ok());
    assert_eq!(end, bytes.len());
}

#[test]
fn a_dimension_handle_of_the_other_layout_stops() {
    let (before, _) = read_object(&feature_dimension_handle(11000), Some(10000), featdimhandle);
    assert!(matches!(before, Err(Stop::Bad(_))));
    let (after, _) = read_object(&feature_dimension_handle(10000), Some(11000), featdimhandle);
    assert!(matches!(after, Err(Stop::Bad(_))));
}

/// A `moFavoriteHandle_c` body up to its tail: 206 bytes, four empty `CString` values, 92 bytes, two empty
/// values, 12 bytes, an empty value, 40 bytes, `last` as the last value when it is `Some`, and a class
/// declaration.
fn favourite_handle(last: Option<&[u8]>) -> Vec<u8> {
    let empty = [0xff, 0xfe, 0xff, 0x00];
    let mut bytes = vec![0; 206];
    for _ in 0..4 {
        bytes.extend(empty);
    }
    bytes.extend([0; 92]);
    bytes.extend(empty);
    bytes.extend(empty);
    bytes.extend([0; 12]);
    bytes.extend(empty);
    bytes.extend([0; 40]);
    if let Some(last) = last {
        bytes.extend(last);
    }
    bytes.extend(b"\xff\xff\x01\x00\x0f\x00moCompFeature_c");
    bytes
}

#[test]
fn a_favourite_handle_before_11000_writes_no_string_after_its_last_40_bytes() {
    for version in [9000, 10000] {
        let bytes = favourite_handle(None);
        let end = bytes.len() - b"\xff\xff\x01\x00\x0f\x00moCompFeature_c".len();
        let (result, at) = read_object(&bytes, Some(version), favhandle);
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, end, "{version}");
    }
}

#[test]
fn a_favourite_handle_from_11000_writes_a_string_after_its_last_40_bytes() {
    let bytes = favourite_handle(Some(&[0xff, 0xfe, 0xff, 0x00]));
    let end = bytes.len() - b"\xff\xff\x01\x00\x0f\x00moCompFeature_c".len();
    let (result, at) = read_object(&bytes, Some(11000), favhandle);
    assert!(result.is_ok());
    assert_eq!(at, end);
}

#[test]
fn a_favourite_handle_from_11000_without_a_string_after_its_last_40_bytes_stops() {
    let (result, _) = read_object(&favourite_handle(None), Some(11000), favhandle);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

/// The body of a favourite handle up to the block that precedes its flag word, `block` bytes long: 206 bytes, four
/// empty `CString` values, 92 bytes, two empty values, 12 bytes and an empty value.
fn favourite_handle_head(block: usize) -> Vec<u8> {
    let empty = [0xff, 0xfe, 0xff, 0x00];
    let mut bytes = vec![0_u8; 206];
    for _ in 0..4 {
        bytes.extend(empty);
    }
    bytes.extend([0; 92]);
    bytes.extend(empty);
    bytes.extend(empty);
    bytes.extend([0; 12]);
    bytes.extend(empty);
    bytes.extend(vec![0_u8; block]);
    bytes
}

/// The position after the favourite handle `bytes` of a file of `version`, read with a sketch open when `in_sketch`.
fn favourite_handle_end_in(bytes: &[u8], version: u32, in_sketch: bool) -> Result<usize, Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, display_known(), 0, Some(version));
    reader.depth = 3;
    if in_sketch {
        reader.open.push((Arc::from("sgSketch"), 0));
    }
    favhandle(&mut reader).map(|_| reader.p)
}

#[test]
fn a_favourite_handle_in_a_sketch_before_10000_writes_36_bytes_before_its_flag_word() {
    let mut bytes = favourite_handle_head(36);
    bytes.extend(0x204_u32.to_le_bytes());
    let flag_end = bytes.len();
    bytes.extend([0; 46]);
    bytes.extend(flange_display());
    assert_eq!(
        favourite_handle_end_in(&bytes, 9000, true),
        Ok(flag_end + 46)
    );
    // Outside a sketch the nonzero word 36 bytes after the string selects the same form.
    assert_eq!(
        favourite_handle_end_in(&bytes, 9000, false),
        Ok(flag_end + 46)
    );
}

#[test]
fn a_favourite_handle_outside_a_sketch_before_10000_writes_40_bytes_when_the_word_at_36_is_zero() {
    let mut bytes = favourite_handle_head(40);
    bytes.extend(0x204_u32.to_le_bytes());
    let flag_end = bytes.len();
    bytes.extend([0; 46]);
    bytes.extend(flange_display());
    assert_eq!(
        favourite_handle_end_in(&bytes, 9000, false),
        Ok(flag_end + 46)
    );
    assert_ne!(
        favourite_handle_end_in(&bytes, 9000, true),
        Ok(flag_end + 46)
    );
}

#[test]
fn a_favourite_handle_in_a_sketch_before_10000_writes_8_bytes_after_its_flagged_string() {
    let mut bytes = favourite_handle_head(36);
    bytes.extend(0x0018_0086_u32.to_le_bytes());
    bytes.extend([0; 50 + 52]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 8]);
    assert_eq!(favourite_handle_end_in(&bytes, 9000, true), Ok(bytes.len()));
    assert_eq!(
        favourite_handle_end_in(&bytes, 9000, false),
        Ok(bytes.len())
    );
}

#[test]
fn a_favourite_handle_in_a_sketch_from_10000_keeps_its_40_byte_block() {
    for version in [10000, 11000] {
        let mut bytes = favourite_handle_head(40);
        if version >= 11000 {
            bytes.extend([0xff, 0xfe, 0xff, 0x00]);
        }
        let end = bytes.len();
        bytes.extend(b"\xff\xff\x01\x00\x0f\x00moCompFeature_c");
        assert_eq!(
            favourite_handle_end_in(&bytes, version, true),
            Ok(end),
            "{version}"
        );
        assert_eq!(
            favourite_handle_end_in(&bytes, version, false),
            Ok(end),
            "{version}"
        );
    }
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

/// The body of a favourite handle up to its flag word: 206 bytes, four empty `CString`s, 92 bytes, two empty
/// `CString`s, 12 bytes, an empty `CString`, 40 bytes and an empty `CString`; then `flag`.
fn favourite_handle_with_flag(flag: u32) -> Vec<u8> {
    let empty = [0xff, 0xfe, 0xff, 0x00];
    let mut bytes = vec![0_u8; 206];
    for _ in 0..4 {
        bytes.extend(empty);
    }
    bytes.extend([0; 92]);
    bytes.extend(empty);
    bytes.extend(empty);
    bytes.extend([0; 12]);
    bytes.extend(empty);
    bytes.extend([0; 40]);
    bytes.extend(empty);
    bytes.extend(flag.to_le_bytes());
    bytes
}

/// The position after the favourite handle `bytes` that `favhandle` reads.
fn favourite_handle_end(bytes: &[u8]) -> Result<usize, Stop> {
    with_display_reader(bytes, |r| favhandle(r).map(|_| r.p))
}

#[test]
fn a_favourite_handle_with_the_view_flag_and_a_display_after_30_bytes_ends_at_the_display() {
    for flag in [0x0001_0001_u32, 0x0001_0000, 0x0001_0080] {
        let mut bytes = favourite_handle_with_flag(flag);
        let flag_end = bytes.len();
        bytes.extend([0; 30]);
        bytes.extend(flange_display());
        assert_eq!(favourite_handle_end(&bytes), Ok(flag_end + 30), "{flag:#x}");
    }
}

#[test]
fn a_favourite_handle_with_the_view_flag_and_no_display_after_30_bytes_reads_its_view_fields() {
    let mut bytes = favourite_handle_with_flag(0x0001_0001);
    let flag_end = bytes.len();
    bytes.extend([0; 85]);
    bytes.extend(flange_display());
    assert_eq!(favourite_handle_end(&bytes), Ok(flag_end + 85));

    let mut broken = favourite_handle_with_flag(0x0001_0001);
    broken.extend([0; 30]);
    let mut display = flange_display();
    display[20] ^= 0x01;
    broken.extend(display);
    broken.extend([0; 85]);
    assert_eq!(
        favourite_handle_end(&broken),
        Ok(favourite_handle_with_flag(0x0001_0001).len() + 85)
    );
}

#[test]
fn a_favourite_handle_without_the_view_flag_keeps_its_short_form() {
    let mut bytes = favourite_handle_with_flag(1);
    let flag_end = bytes.len();
    bytes.extend([0; 30]);
    bytes.extend(flange_display());
    assert_eq!(favourite_handle_end(&bytes), Ok(flag_end + 30));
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

#[test]
fn a_plane_by_references_with_another_tail_is_refused() {
    for changed in [4, 8, 13] {
        let mut tail = [0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        tail[changed] = 2;
        let bytes = plane_by_references(&tail);
        assert!(
            matches!(read_plane_by_references(&bytes), Err(Stop::Bad(_))),
            "{changed}"
        );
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
mod corner_relief;
mod cut_list;
mod end_point_handle;
mod extrusion_block;
mod favourite_view;
mod flat_pattern;
mod helix;
mod hem;
mod hem_bend;
mod plane_geometry;
mod radius_dimension;
mod reference_dimension;
mod revolve_axis;
mod sheet_metal;
mod spatial_dimension_handle;
mod spatial_profile;

/// The placement block of a dimension that shows a back-referenced parameter: four empty `CString` values, 262 bytes,
/// an empty value, 40 bytes and an empty value.
fn feature_dimension_placement() -> Vec<u8> {
    let mut bytes = Vec::new();
    for _ in 0..4 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 262]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 40]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes
}

#[test]
fn a_class_tag_lookalike_before_the_placement_block_of_a_feature_dimension_takes_no_map_index() {
    let mut bytes = vec![0; 4];
    bytes.extend(7_u16.to_le_bytes());
    bytes.extend([0x11; 20]);
    bytes.extend(0x8001_u16.to_le_bytes());
    bytes.extend([0; 2]);
    bytes.extend([0x22; 20]);
    let placement = bytes.len();
    bytes.extend(feature_dimension_placement());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, Arc::<str>::from("moNodeName_c"))]);
    let mut reader = Reader::new(&ctx, &bytes, 0, known, 9, Some(10000));
    assert!(ppdd(&mut reader).is_ok());
    assert_eq!(reader.p, bytes.len());
    assert_eq!(reader.counter, 9);
    assert!(placement < reader.p);
}

mod bounding_box_bodies;
mod header_forms;
mod profile_instance;

#[test]
fn a_detail_cabinet_at_10000_reads_a_bounded_link_tail() {
    for word in [1_u16, 634, 636, 0x7fff] {
        let mut fields = cabinet_scalars();
        fields.extend([0, 0]);
        fields.extend(word.to_le_bytes());
        let mut bytes = detail_cabinet(10000, &fields);
        let expected_end = bytes.len();
        bytes.extend(next_object());
        let (result, end) = read_object(&bytes, Some(10000), |reader| {
            let value = detailcabinet(reader)?;
            assert_eq!(reader.cabinet_tails.len(), 1);
            let tail = &reader.cabinet_tails[0];
            assert_eq!(tail.selector, 0);
            assert_eq!(tail.option, None);
            assert_eq!(tail.values, [0.0, 1.0]);
            assert_eq!(tail.word, word);
            Ok(value)
        });
        assert!(result.is_ok());
        assert_eq!(end, expected_end);
    }
    for tail in [[0, 0, 0, 0], [0, 0, 5, 0x80], [0, 0, 0x7a, 2]] {
        let mut fields = cabinet_scalars();
        fields.extend(tail);
        let bytes = detail_cabinet(10000, &fields);
        let (result, _) = read_object(&bytes, Some(10000), detailcabinet);
        assert!(result.is_err());
    }
}

#[test]
fn a_detail_cabinet_link_tail_keeps_the_selector_option() {
    let mut fields = vec![1, 0, 7, 0];
    fields.extend(1.0_f64.to_le_bytes());
    fields.extend(1.0_f64.to_le_bytes());
    fields.extend([0, 0, 1, 0]);
    let mut bytes = detail_cabinet(10000, &fields);
    let expected_end = bytes.len();
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(10000), |reader| {
        let value = detailcabinet(reader)?;
        let tail = reader.cabinet_tails.first().unwrap();
        assert_eq!(tail.selector, 1);
        assert_eq!(tail.option, Some(7));
        assert_eq!(tail.values, [1.0, 1.0]);
        assert_eq!(tail.word, 1);
        Ok(value)
    });
    assert!(result.is_ok());
    assert_eq!(end, expected_end);
}
