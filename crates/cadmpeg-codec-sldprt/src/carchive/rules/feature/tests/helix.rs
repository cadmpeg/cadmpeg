use super::super::dimension::tail_displays;
use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::super::helix::{
    helix_flag, helix_table, skip_helix_zeros, HELIX_RECORD_HEAD, HELIX_TABLE_MARK,
};
use crate::carchive::reader::{Reader, Stop};

/// Runs `action` on a reader over `bytes` in a file of `version`; returns its result and the read position.
fn read<T>(
    bytes: &[u8],
    version: u32,
    action: impl FnOnce(&mut Reader<'_>) -> Result<T, Stop>,
) -> (Result<T, Stop>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    let result = action(&mut reader);
    (result, reader.p)
}

/// One range record: the head, the count and `count` f64 values.
fn record(count: u32, fill: u8) -> Vec<u8> {
    let mut bytes = HELIX_RECORD_HEAD.to_vec();
    bytes.extend(count.to_le_bytes());
    for _ in 0..count {
        bytes.extend([fill; 8]);
    }
    bytes
}

/// A table of records with the counts `counts`, after its mark.
fn table(counts: &[u32]) -> Vec<u8> {
    let mut bytes = HELIX_TABLE_MARK.to_vec();
    for (fill, count) in (1_u8..).zip(counts) {
        bytes.extend(record(*count, fill));
    }
    bytes
}

#[test]
fn the_word_after_the_helix_block_is_zero_or_one() {
    for word in [0_u32, 1] {
        let (result, end) = read(&word.to_le_bytes(), 16000, helix_flag);
        assert_eq!(result.expect("flag"), word);
        assert_eq!(end, 4);
    }
}

#[test]
fn another_word_after_the_helix_block_stops() {
    for word in [2_u32, 3, 0x0100_0000] {
        let (result, _) = read(&word.to_le_bytes(), 16000, helix_flag);
        assert!(matches!(result, Err(Stop::Bad(_))), "{word}: {result:?}");
    }
}

#[test]
fn a_helix_table_reads_records_of_one_or_two_values() {
    let mut bytes = table(&[2, 1, 2, 2]);
    let table_len = bytes.len();
    bytes.extend([0; 6]);
    let (result, end) = read(&bytes, 16000, helix_table);
    assert_eq!(result.expect("table"), 4);
    assert_eq!(end, table_len);
}

#[test]
fn a_helix_table_with_a_record_of_another_count_stops() {
    for count in [0_u32, 3, 16] {
        let mut bytes = HELIX_TABLE_MARK.to_vec();
        bytes.extend(record(2, 1));
        bytes.extend(HELIX_RECORD_HEAD);
        bytes.extend(count.to_le_bytes());
        bytes.extend([0; 64]);
        let (result, _) = read(&bytes, 16000, helix_table);
        assert!(matches!(result, Err(Stop::Bad(_))), "{count}: {result:?}");
    }
}

#[test]
fn a_mark_without_a_record_is_no_helix_table() {
    let mut bytes = HELIX_TABLE_MARK.to_vec();
    bytes.extend([0; 32]);
    let (result, end) = read(&bytes, 16000, helix_table);
    assert_eq!(result.expect("table"), 0);
    assert_eq!(end, 0);
}

#[test]
fn bytes_that_are_not_the_mark_are_no_helix_table() {
    let mut bytes = table(&[2]);
    bytes[1] = 3;
    let (result, end) = read(&bytes, 16000, helix_table);
    assert_eq!(result.expect("table"), 0);
    assert_eq!(end, 0);
}

#[test]
fn zero_bytes_before_the_helix_displays_end_at_the_first_other_byte() {
    let mut bytes = vec![0; 17];
    bytes.push(0x80);
    let (result, end) = read(&bytes, 16000, skip_helix_zeros);
    result.expect("zeros");
    assert_eq!(end, 17);
}

/// A declared display dimension of `class` with `ids` identifiers whose pointers are null, in a file of 14000 or
/// later: 151 bytes, the count, the identifiers, 261 bytes, an empty `CString`, 132 bytes and two null pointers.
fn display(class: &str, ids: u32) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend(
        u16::try_from(class.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(class.as_bytes());
    bytes.extend([0; 151]);
    bytes.extend(ids.to_le_bytes());
    for id in 0..ids {
        bytes.extend((id + 7).to_le_bytes());
    }
    bytes.extend([0; 261]);
    bytes.extend([0xff, 0xfe, 0xff, 0]);
    bytes.extend([0; 132]);
    bytes.extend([0, 0, 0, 0]);
    bytes
}

#[test]
fn display_dimensions_after_a_sketch_tail_object_are_read_in_turn() {
    let mut bytes = display("moDisplayDistanceDim_c", 1);
    bytes.extend(display("moDisplayRadialDim_c", 2));
    let len = bytes.len();
    bytes.extend([0; 8]);
    let (result, end) = read(&bytes, 16000, tail_displays);
    assert_eq!(result.expect("displays"), 2);
    assert_eq!(end, len);
}

#[test]
fn no_display_dimension_leaves_the_read_position_alone() {
    let bytes = [0_u8; 16];
    let (result, end) = read(&bytes, 16000, tail_displays);
    assert_eq!(result.expect("displays"), 0);
    assert_eq!(end, 0);
}

#[test]
fn a_class_that_is_no_display_dimension_is_not_read_as_one() {
    let bytes = display("moLengthParameter_c", 1);
    let (result, end) = read(&bytes, 16000, tail_displays);
    assert_eq!(result.expect("displays"), 0);
    assert_eq!(end, 0);
}
