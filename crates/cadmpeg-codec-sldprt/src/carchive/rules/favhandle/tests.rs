//! The favourite handle: its strings, its bit-7 tail, its short form and its view flag.

use super::favhandle;
use crate::carchive::reader::{Reader, Stop};
use crate::test_support::carchive::{
    favourite_handle_end_in, favourite_handle_head, flange_display, read_object,
    with_display_reader,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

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
    let declaration = [&[0xff, 0xff, 1, 0, 12, 0][..], b"moNodeName_c"].concat();
    let (bytes, end) = bit7_handle(14, &declaration);
    assert_eq!(favhandle_end(&bytes, Some(13000)), end);
    let (bytes, end) = bit7_handle(12, &declaration);
    assert_eq!(favhandle_end(&bytes, Some(13000)), end);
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
fn view_fields_of_a_flag_with_bit_0_can_end_with_byte_one_before_the_next_object() {
    let mut bytes = favourite_handle_with_flag(0x0001_0001);
    let flag_end = bytes.len();
    bytes.extend([0; 85]);
    bytes.push(1);
    bytes.extend(flange_display());
    assert_eq!(favourite_handle_end(&bytes), Ok(flag_end + 86));
    // A flag without bit 0 ends with its view fields.
    let mut clear = favourite_handle_with_flag(0x0001_0000);
    let clear_end = clear.len();
    clear.extend([0; 85]);
    clear.extend(flange_display());
    assert_eq!(favourite_handle_end(&clear), Ok(clear_end + 85));
}

#[test]
fn a_favourite_handle_without_the_view_flag_keeps_its_short_form() {
    let mut bytes = favourite_handle_with_flag(1);
    let flag_end = bytes.len();
    bytes.extend([0; 30]);
    bytes.extend(flange_display());
    assert_eq!(favourite_handle_end(&bytes), Ok(flag_end + 30));
}

#[test]
fn a_favourite_handle_of_swversion_20000_is_followed_by_four_zero_bytes_before_an_object() {
    let mut bytes = favourite_handle_head(40);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend(0x204_u32.to_le_bytes());
    let flag_end = bytes.len();
    bytes.extend([0; 54]);
    bytes.extend(flange_display());
    assert_eq!(
        favourite_handle_end_in(&bytes, 20000, false),
        Ok(flag_end + 54)
    );
    // The same bytes in a file of an earlier version are not the later form.
    assert_ne!(
        favourite_handle_end_in(&bytes, 19000, false),
        Ok(flag_end + 54)
    );
    // Four nonzero bytes in their place are not.
    let mut other = favourite_handle_head(40);
    other.extend([0xff, 0xfe, 0xff, 0x00]);
    other.extend(0x204_u32.to_le_bytes());
    other.extend([0; 50]);
    other.extend([1, 2, 3, 4]);
    other.extend(flange_display());
    assert_ne!(
        favourite_handle_end_in(&other, 20000, false),
        Ok(flag_end + 54)
    );
}

/// The body of a favourite handle of a file below swVersion 9000 up to its flag word: 206 bytes, four empty
/// `CString` values, then a run of `lead` bytes that opens with u32 `0` and i32 `-1`, or, when `lead` is `None`, 92
/// bytes, two empty `CString` values and i32 `-1`.
fn favourite_handle_head_before_9000(lead: Option<usize>) -> Vec<u8> {
    let empty = [0xff, 0xfe, 0xff, 0x00];
    let mut bytes = vec![0_u8; 206];
    for _ in 0..4 {
        bytes.extend(empty);
    }
    if let Some(lead) = lead {
        let mut run = vec![0_u8; lead];
        run[4..8].fill(0xff);
        bytes.extend(run);
    } else {
        bytes.extend([0; 92]);
        bytes.extend(empty);
        bytes.extend(empty);
        bytes.extend([0xff; 4]);
    }
    bytes
}

/// [`favourite_handle_head_before_9000`], flag word `0x200`, its 46 bytes and a display object; returns the bytes and
/// the end of the handle.
fn plain_favourite_handle_before_9000(lead: Option<usize>) -> (Vec<u8>, usize) {
    let mut bytes = favourite_handle_head_before_9000(lead);
    bytes.extend(0x200_u32.to_le_bytes());
    bytes.extend([0; 46]);
    let end = bytes.len();
    bytes.extend(flange_display());
    (bytes, end)
}

#[test]
fn a_favourite_handle_below_7000_writes_its_flag_word_after_the_run_of_its_version_band() {
    for (version, lead) in [(4700, 38), (5000, 40), (6000, 68)] {
        let (bytes, end) = plain_favourite_handle_before_9000(Some(lead));
        for in_sketch in [false, true] {
            assert_eq!(
                favourite_handle_end_in(&bytes, version, in_sketch),
                Ok(end),
                "{version} {in_sketch}"
            );
        }
    }
    let (bytes, end) = plain_favourite_handle_before_9000(Some(40));
    assert_ne!(favourite_handle_end_in(&bytes, 6000, false), Ok(end));
}

#[test]
fn a_favourite_handle_below_7000_whose_run_lacks_its_head_stops() {
    let (mut bytes, _) = plain_favourite_handle_before_9000(Some(40));
    let run = 206 + 4 * 4;
    bytes[run + 4..run + 8].fill(0);
    assert!(favourite_handle_end_in(&bytes, 5000, false).is_err());
}

#[test]
fn a_favourite_handle_at_7000_writes_i32_minus_one_and_its_flag_word_after_its_two_strings() {
    let (bytes, end) = plain_favourite_handle_before_9000(None);
    for in_sketch in [false, true] {
        assert_eq!(
            favourite_handle_end_in(&bytes, 7000, in_sketch),
            Ok(end),
            "{in_sketch}"
        );
    }
}

#[test]
fn a_favourite_handle_at_7000_without_i32_minus_one_after_its_two_strings_stops() {
    let (mut bytes, _) = plain_favourite_handle_before_9000(None);
    let minus_one = 206 + 4 * 4 + 92 + 2 * 4;
    bytes[minus_one..minus_one + 4].fill(0);
    assert!(favourite_handle_end_in(&bytes, 7000, false).is_err());
}

#[test]
fn a_favourite_handle_below_9000_writes_8_bytes_after_its_flagged_string() {
    for (version, lead) in [
        (4700, Some(38)),
        (5000, Some(40)),
        (6000, Some(68)),
        (7000, None),
        (8000, None),
    ] {
        let mut bytes = favourite_handle_head_before_9000(lead);
        bytes.extend(0x0018_0086_u32.to_le_bytes());
        bytes.extend([0; 50 + 52]);
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
        bytes.extend([0; 8]);
        let end = bytes.len();
        bytes.extend(flange_display());
        for in_sketch in [false, true] {
            assert_eq!(
                favourite_handle_end_in(&bytes, version, in_sketch),
                Ok(end),
                "{version} {in_sketch}"
            );
        }
    }
}

/// The declaration of a display class.
const ANGULAR_DISPLAY: &[u8] = b"\xff\xff\x01\x00\x15\x00moDisplayAngularDim_c";

/// A favourite handle with the zero flag word after `head`, the 42 bytes `tail` and `next`.
fn zero_flag_handle_after(head: Vec<u8>, tail: [u8; 42], next: &[u8]) -> (Vec<u8>, usize) {
    let mut bytes = head;
    bytes.extend(0_u32.to_le_bytes());
    let flag_end = bytes.len();
    bytes.extend(tail);
    bytes.extend(next);
    bytes.extend([0; 16]);
    (bytes, flag_end)
}

/// The 42 bytes of the zero-flag tail: 36 zero bytes and six further bytes.
fn zero_flag_tail() -> [u8; 42] {
    let mut tail = [0; 42];
    tail[36..40].copy_from_slice(&0xcccc_cccd_u32.to_le_bytes());
    tail
}

/// A favourite handle of a file before 11000 with the zero flag word, the 42-byte tail and `next`.
fn zero_flag_handle(next: &[u8]) -> (Vec<u8>, usize) {
    zero_flag_handle_after(favourite_handle_head(40), zero_flag_tail(), next)
}

#[test]
fn a_favourite_handle_before_11000_ends_42_bytes_after_its_zero_flag_word_before_a_display() {
    for version in [9000, 10000] {
        let (bytes, flag_end) = zero_flag_handle(ANGULAR_DISPLAY);
        assert_eq!(
            favourite_handle_end_in(&bytes, version, false),
            Ok(flag_end + 42),
            "{version}"
        );
    }
}

#[test]
fn a_favourite_handle_tail_of_42_bytes_needs_a_display_after_it() {
    let (bytes, flag_end) = zero_flag_handle(b"\xff\xff\x01\x00\x0f\x00moCompFeature_c");
    assert_ne!(
        favourite_handle_end_in(&bytes, 9000, false),
        Ok(flag_end + 42)
    );
}

#[test]
fn a_favourite_handle_tail_of_42_bytes_needs_its_36_zero_bytes() {
    let mut tail = zero_flag_tail();
    tail[35] = 1;
    let (bytes, flag_end) =
        zero_flag_handle_after(favourite_handle_head(40), tail, ANGULAR_DISPLAY);
    assert_ne!(
        favourite_handle_end_in(&bytes, 9000, false),
        Ok(flag_end + 42)
    );
}

#[test]
fn a_favourite_handle_from_11000_keeps_its_46_byte_tail_before_a_display_at_42() {
    let mut head = favourite_handle_head(40);
    head.extend([0xff, 0xfe, 0xff, 0x00]);
    let (bytes, flag_end) = zero_flag_handle_after(head, zero_flag_tail(), ANGULAR_DISPLAY);
    assert_ne!(
        favourite_handle_end_in(&bytes, 11000, false),
        Ok(flag_end + 42)
    );
}

#[test]
fn a_favourite_handle_from_9000_outside_a_sketch_keeps_its_longer_flagged_string_tail() {
    let mut bytes = favourite_handle_head(40);
    bytes.extend(0x0018_0086_u32.to_le_bytes());
    bytes.extend([0; 50 + 52]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 8]);
    let end = bytes.len();
    bytes.extend(flange_display());
    assert_ne!(favourite_handle_end_in(&bytes, 9000, false), Ok(end));
}

/// A swVersion 9000 favourite handle with a zero flag word, `zeros` further zero bytes and the u32
/// `word`, then a drafted extrusion block: its lead, zero bytes and, when `slot`, a display object in
/// its pointer slot. Returns the bytes and the offset of the block.
fn handle_before_drafted_block(zeros: usize, word: u32, slot: bool) -> (Vec<u8>, usize) {
    let mut bytes = favourite_handle_head(40);
    bytes.extend([0; 4]);
    bytes.extend(vec![0; zeros]);
    bytes.extend(word.to_le_bytes());
    let block = bytes.len();
    bytes.extend([0, 0, 1, 0, 0, 1, 0, 0]);
    bytes.extend([0; 32]);
    if slot {
        bytes.extend(flange_display());
    }
    bytes.extend([0xaa; 96]);
    (bytes, block)
}

#[test]
fn a_9000_favourite_handle_ends_forty_bytes_after_its_flag_word_before_a_drafted_block() {
    for word in [0, 0x7fed_9101] {
        let (bytes, block) = handle_before_drafted_block(36, word, true);
        assert_eq!(
            favourite_handle_end_in(&bytes, 9000, false),
            Ok(block),
            "{word:#x}"
        );
    }
}

#[test]
fn the_forty_byte_tail_needs_swversion_9000_36_zero_bytes_and_an_object_in_the_slot() {
    let word = 0x7fed_9101;
    let (bytes, block) = handle_before_drafted_block(36, word, true);
    assert_ne!(favourite_handle_end_in(&bytes, 10000, false), Ok(block));
    let (bytes, block) = handle_before_drafted_block(36, word, false);
    assert_ne!(favourite_handle_end_in(&bytes, 9000, false), Ok(block));
    for zeros in [35, 37] {
        let (bytes, block) = handle_before_drafted_block(zeros, word, true);
        assert_ne!(
            favourite_handle_end_in(&bytes, 9000, false),
            Ok(block),
            "{zeros}"
        );
    }
}

/// A favourite handle with empty strings and a flag word with bit 7 set, led by `lead` zero bytes.
fn flagged_handle(lead: usize) -> Vec<u8> {
    let empty = [0xff, 0xfe, 0xff, 0x00];
    let mut bytes = vec![0; 206];
    for _ in 0..4 {
        bytes.extend(empty);
    }
    bytes.extend([0; 92]);
    for _ in 0..2 {
        bytes.extend(empty);
    }
    bytes.extend([0; 12]);
    bytes.extend(empty);
    bytes.extend([0; 40]);
    bytes.extend(empty);
    bytes.extend(vec![0; lead]);
    bytes.extend(0x0038_0086_u32.to_le_bytes());
    bytes.extend([0; 50 + 52]);
    bytes.extend(empty);
    bytes.extend([0; 18]);
    bytes
}

#[test]
fn a_flag_word_with_bit_seven_ends_after_its_string_with_and_without_the_zero_lead() {
    for (version, lead) in [(19000, 0), (20000, 0), (20000, 4)] {
        let bytes = flagged_handle(lead);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 2, Some(version));

        favhandle(&mut reader).unwrap();

        assert_eq!(reader.p, bytes.len(), "version {version}, lead {lead}");
    }
}

/// A flag word `1`, u32 `word`, three zero bytes and a pair of view frames: u32 `1`, u16 `0`,
/// then a flag byte `1`, twelve f64 and f64 `1`, a zero byte and the second frame.
fn word_frames(word: u32, scale: f64) -> (Vec<u8>, usize) {
    let mut bytes = word.to_le_bytes().to_vec();
    bytes.extend([0; 3]);
    bytes.extend([1, 0, 0, 0, 0, 0]);
    for frame in 0..2 {
        if frame != 0 {
            bytes.push(0);
        }
        bytes.push(1);
        for value in 0..12_u8 {
            bytes.extend((f64::from(value) / 16.0).to_le_bytes());
        }
        bytes.extend(scale.to_le_bytes());
    }
    let end = bytes.len();
    bytes.extend([0xaa; 16]);
    (bytes, end)
}

#[test]
fn a_flag_word_one_can_write_a_small_word_and_view_frames() {
    let arena = DecodeArena::new();
    for (word, scale, flag, expected) in [
        (5, 1.0, 1, true),
        (16, 1.0, 1, true),
        (17, 1.0, 1, false),
        (5, 2.0, 1, false),
        (5, 1.0, 0, false),
    ] {
        let (bytes, end) = word_frames(word, scale);
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        assert_eq!(
            super::word_view_frames_end(&reader, flag),
            expected.then_some(end),
            "{word} {scale} {flag}"
        );
    }
}
