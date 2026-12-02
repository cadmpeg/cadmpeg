use super::{
    at_cut_list_tail, axistail, cut_list_sort_head, favhandle, geo_frame, is_turn_block,
    scaled_bodies, shell, solidfolder, turn_block_after_zeros, weldment, M12345,
};
use crate::carchive::reader::Reader;
use crate::carchive::reader::V;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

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
    let mut bytes = 1u32.to_le_bytes().to_vec();
    bytes.extend([0xff; 4]);
    bytes.extend(word.to_le_bytes());
    bytes.extend([0; 23]);
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes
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

/// The classes a synthetic shell stream refers to by tag: `0x8001` to `0x8004`.
fn shell_classes() -> HashMap<u32, std::sync::Arc<str>> {
    [
        (1, "moNodeName_c"),
        (2, "moPMarkRecord_c"),
        (3, "suObList"),
        (4, "moLengthParameter_c"),
    ]
    .into_iter()
    .map(|(index, class)| (index, class.into()))
    .collect()
}

/// A `moShell_c` of a part of `swVersion` 10000: the feature, 58 bytes, a mark record in its id-range form
/// whose empty `suObList` follows the 30 zero bytes at once, `selection` bytes, the thickness with its placement
/// block, a second short placement block, a second empty `suObList` and u16 `0`.
fn shell_stream(selection: &[u8], thickness: bool) -> Vec<u8> {
    shell_stream_led(
        selection,
        &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 1, 0],
        thickness,
    )
}

/// As `shell_stream`, with `lead` between the second placement block and the second list.
fn shell_stream_led(selection: &[u8], lead: &[u8], thickness: bool) -> Vec<u8> {
    let mut bytes = solid_body_folder_feature();
    bytes.truncate(bytes.len() - 8);
    bytes.extend([0; 58]);
    bytes.extend([2, 0x80]);
    for word in [1_u32, 7, 1, 7] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0; 16 + 4 + 30]);
    bytes.extend([3, 0x80, 0, 0]);
    bytes.extend(selection);
    if !thickness {
        return bytes;
    }
    bytes.extend([4, 0x80, 1, 0x80, 0xff, 0xfe, 0xff, 0x02, b'D', 0, b'1', 0]);
    bytes.extend([0; 4 + 2 + 2]);
    bytes.extend(35_u32.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0, 0]);
    bytes.extend(0.005_f64.to_le_bytes());
    bytes.extend([0; 23 + 30]);
    for _ in 0..4 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 262]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 40]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([4, 0x80, 0, 0, 0, 0, 0, 0]);
    for _ in 0..4 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 20]);
    for _ in 0..2 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 12]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend(lead);
    bytes.extend([3, 0x80, 0, 0, 0, 0]);
    bytes
}

fn read_shell(bytes: &[u8]) -> Result<usize, String> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, shell_classes(), 20, Some(10000));
    shell(&mut reader)
        .map(|_| reader.p)
        .map_err(|error| format!("{error:?}"))
}

#[test]
fn a_shell_reads_its_face_list_thickness_and_second_list() {
    let bytes = shell_stream(&[0; 10], true);
    assert_eq!(read_shell(&bytes), Ok(bytes.len()));
}

#[test]
fn a_shell_selection_block_of_any_length_ends_at_the_thickness() {
    for selection in [0, 1, 300] {
        let bytes = shell_stream(&vec![0; selection], true);
        assert_eq!(read_shell(&bytes), Ok(bytes.len()), "{selection} bytes");
    }
}

#[test]
fn a_shell_second_list_stands_behind_a_few_non_zero_bytes() {
    let mut lead = vec![0, 0, 0, 0, 0, 0xf3, 0x02];
    lead.extend([0; 85]);
    let bytes = shell_stream_led(&[0; 10], &lead, true);
    assert_eq!(read_shell(&bytes), Ok(bytes.len()));
    let busy = vec![1; 20];
    let bytes = shell_stream_led(&[0; 10], &busy, true);
    assert!(read_shell(&bytes).is_err());
}

#[test]
fn a_shell_with_no_thickness_is_refused() {
    let bytes = shell_stream(&[0; 10], false);
    assert!(read_shell(&bytes).is_err());
}

/// A geometry trailer behind the box: f64 `1`'s head, kind `2`, `-1`, an identifier, a word, two lists of
/// one empty `suObList` each and `after`.
fn geometry_trailer(after: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0, 0, 0, 0, 0xf0, 0x3f, 0];
    bytes.extend([2, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
    bytes.extend(7_u32.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend([1, 0, 3, 0x80, 0, 0]);
    bytes.extend([1, 0, 3, 0x80, 0, 0]);
    bytes.extend(after);
    bytes
}

fn read_geometry_trailer(bytes: &[u8]) -> Result<usize, String> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, shell_classes(), 20, Some(10000));
    geo_frame(&mut reader, 700)
        .map(|()| reader.p)
        .map_err(|error| format!("{error:?}"))
}

#[test]
fn a_geometry_trailer_ends_its_lists_at_the_next_object_or_at_four_zero_bytes() {
    let next = [3, 0x80, 0, 0];
    let at_once = geometry_trailer(&next);
    assert_eq!(
        read_geometry_trailer(&at_once),
        Ok(at_once.len() - next.len())
    );
    let mut zeros = vec![0; 4];
    zeros.extend(next);
    let with_zeros = geometry_trailer(&zeros);
    assert_eq!(
        read_geometry_trailer(&with_zeros),
        Ok(with_zeros.len() - next.len())
    );
}

#[test]
fn a_geometry_trailer_with_neither_four_zero_bytes_nor_an_object_is_refused() {
    let bytes = geometry_trailer(&[0, 0, 9, 9]);
    assert!(read_geometry_trailer(&bytes).is_err());
}
