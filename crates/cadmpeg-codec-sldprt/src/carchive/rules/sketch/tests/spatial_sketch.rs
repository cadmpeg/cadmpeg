use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::super::{record, sketch, skip_record_gap};
use super::attribute_record;
use crate::carchive::reader::{Reader, Stop};

/// The file version the records are read in.
const VERSION: u32 = 16000;

/// A point record of two coordinates: the head, a null object pointer, the selector, nine bytes, f64 `1`, eight
/// zero bytes, the coordinate mask `1e 00`, two f64, two u16, three null pointers, i32 `-2`, 42 bytes and the
/// u32 identifier.
fn point_record() -> Vec<u8> {
    let mut bytes = attribute_record();
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0, 0]);
    bytes.extend([0xff, 0xff, 0xff, 0xff]);
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend([0x00, 0x00, 0x80, 0xbf]);
    bytes.extend([0, 0]);
    bytes.extend(4_u16.to_le_bytes());
    bytes.extend([0; 9]);
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend([0; 8]);
    bytes.extend(0x001e_u16.to_le_bytes());
    bytes.extend(0.25_f64.to_le_bytes());
    bytes.extend(0.5_f64.to_le_bytes());
    bytes.extend([0, 0, 0, 0]);
    bytes.extend([0; 6]);
    bytes.extend((-2_i32).to_le_bytes());
    bytes.extend([0; 42]);
    bytes.extend(7_u32.to_le_bytes());
    bytes
}

/// A point record, `zeros` zero bytes, the u32 `third`, the u32 `index` and a second point record.
fn two_records(zeros: usize, third: u32, index: u32) -> (Vec<u8>, usize, usize) {
    let mut bytes = point_record();
    let first_end = bytes.len();
    bytes.extend(std::iter::repeat_n(0, zeros));
    bytes.extend(third.to_le_bytes());
    bytes.extend(index.to_le_bytes());
    let second = bytes.len();
    bytes.extend(point_record());
    (bytes, first_end, second)
}

/// Where reading one record at the start of `bytes` ends, and where the gap skip after it ends.
fn ends_of_first(bytes: &[u8]) -> Result<(usize, usize), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(VERSION));
    record(&mut reader)?;
    let record_end = reader.p;
    skip_record_gap(&mut reader)?;
    Ok((record_end, reader.p))
}

#[test]
fn a_gap_that_holds_zero_is_skipped_by_the_record_itself() {
    for index in [2, 15] {
        let (bytes, first_end, second) = two_records(8, 0, index);
        assert_eq!(second - first_end, 16);
        assert_eq!(ends_of_first(&bytes), Ok((second, second)), "{index}");
    }
}

#[test]
fn a_gap_that_holds_another_u32_is_skipped_after_the_record() {
    for (third, index) in [(3, 2), (5, 3), (0x0102_0304, 9)] {
        let (bytes, first_end, second) = two_records(8, third, index);
        assert_eq!(
            ends_of_first(&bytes),
            Ok((first_end, second)),
            "{third} {index}"
        );
    }
}

#[test]
fn an_index_outside_one_to_fifteen_leaves_the_gap_unread() {
    for index in [0, 16, 1000] {
        let (bytes, first_end, _) = two_records(8, 3, index);
        assert_eq!(ends_of_first(&bytes), Ok((first_end, first_end)), "{index}");
    }
}

#[test]
fn a_short_zero_run_before_the_u32_leaves_the_gap_unread() {
    let (mut bytes, first_end, _) = two_records(8, 3, 2);
    bytes[first_end + 7] = 1;
    assert_eq!(ends_of_first(&bytes), Ok((first_end, first_end)));
}

/// The start of an `sgSketch` body: the record count, three u16 and the u32 index of the first record.
fn sketch_head(count: u32, first: u16, second: u16, third: u16) -> Vec<u8> {
    let mut bytes = count.to_le_bytes().to_vec();
    bytes.extend(first.to_le_bytes());
    bytes.extend(second.to_le_bytes());
    bytes.extend(third.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes
}

/// Reads an `sgSketch` body from the start of `bytes`.
fn read_sketch(bytes: &[u8]) -> Result<(), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(VERSION));
    sketch(&mut reader).map(|_| ())
}

#[test]
fn the_first_word_after_a_sketchs_record_count_is_zero_or_one() {
    // The head is accepted and the read goes on to the bytes after the records, which end the input.
    for (first, second) in [(0, 0), (1, 0), (0, 2), (1, 5)] {
        let result = read_sketch(&sketch_head(0, first, second, 0));
        assert!(
            matches!(result, Err(Stop::End(_))),
            "{first} {second}: {result:?}"
        );
    }
}

#[test]
fn a_first_word_above_one_after_a_sketchs_record_count_stops() {
    let result = read_sketch(&sketch_head(0, 3, 5, 0));
    assert!(matches!(result, Err(Stop::Bad(_))), "{result:?}");
}

#[test]
fn a_non_zero_third_word_after_a_sketchs_record_count_stops() {
    let result = read_sketch(&sketch_head(0, 0, 2, 1));
    assert!(matches!(result, Err(Stop::Bad(_))), "{result:?}");
}

#[test]
fn a_sketch_reads_its_counted_records_across_any_gap_between_them() {
    for third in [0, 3, 5] {
        let (records, _, _) = two_records(8, third, 2);
        let mut bytes = sketch_head(2, 0, 0, 0);
        bytes.extend(records);
        assert_eq!(read_sketch(&bytes), Err(Stop::End(bytes.len())), "{third}");
    }
}
