use super::{options, read};
use crate::carchive::reader::{Reader, Stop, V};
use crate::test_support::carchive::{named_feature_object, AFTER_NAMED_OBJECT};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The map index of the class of the mark record.
const MARK_CLASS: u16 = 2;

/// The map index of the class of the name object, which is also the class of an object that follows the loft.
const NODE_NAME_CLASS: u16 = 1;

/// The map count at which a read starts.
const FIRST_INDEX: u32 = 0x40;

/// The `swVersion` of the file.
const VERSION: u32 = 17000;

/// The mark of the mark record.
const MARK: u32 = 9;

/// The u32 words and bytes of the options block that are not fixed.
const FREE_RANGES: [(usize, usize); 8] = [
    (0, 4),
    (8, 12),
    (16, 32),
    (40, 64),
    (64, 72),
    (96, 99),
    (139, 160),
    (176, 192),
];

/// The offsets of one byte in each fixed field of the options block.
const FIXED_BYTES: [usize; 14] = [
    4, 12, 32, 72, 95, 99, 107, 122, 123, 131, 160, 175, 192, 200,
];

/// The body head of a feature with no children and no bodies.
fn body_head(groups: u32) -> Vec<u8> {
    let mut bytes = vec![0; 6];
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend([0, 0]);
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend([0, 0]);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(groups.to_le_bytes());
    if groups != 0 {
        bytes.extend(0_u16.to_le_bytes());
        return bytes;
    }
    bytes.extend(7_u32.to_le_bytes());
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend([1, 0]);
    bytes.extend([0; 18]);
    bytes.extend([1, 0, 0, 0]);
    bytes
}

/// A mark record of the form with no lists and no object.
fn mark_record() -> Vec<u8> {
    let mut bytes = (0x8000 | MARK_CLASS).to_le_bytes().to_vec();
    bytes.extend(MARK.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend([0; 16]);
    bytes.extend([0; 4]);
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend([0; 14]);
    bytes
}

/// An options block whose fixed fields hold their stated values and whose other bytes hold `filler`.
fn options_block(filler: u8) -> Vec<u8> {
    let mut bytes = vec![filler; options::LEN];
    for (start, end) in [
        (options::ONE, options::ONE + 4),
        (options::ZERO, options::ZERO + 4),
        (options::ZERO_F64, options::ZERO_F64 + 8),
        (options::ZERO_RUN, options::ZERO_RUN + 24),
        (options::ZERO_GAP, options::ZERO_GAP + 16),
    ] {
        bytes[start..end].fill(0);
    }
    bytes[options::ONE..options::ONE + 4].copy_from_slice(&options::ONE_VALUE.to_le_bytes());
    for at in [
        options::UNIT_FIRST,
        options::UNIT_SECOND,
        options::UNIT_THIRD,
    ] {
        bytes[at..at + 8].copy_from_slice(&1.0_f64.to_le_bytes());
    }
    bytes[options::FLAGS_LEAD..options::FLAGS_LEAD + 16]
        .copy_from_slice(&options::FLAGS_LEAD_VALUE);
    bytes[options::FLAGS_TAIL..options::FLAGS_TAIL + 9].copy_from_slice(&options::FLAGS_TAIL_VALUE);
    bytes
}

/// A loft with `sections` in its u16 and `total` in its u32 and no cross-sections, then `block`.
fn loft(groups: u32, total: u32, sections: u16, block: &[u8]) -> Vec<u8> {
    let mut bytes = named_feature_object(true, true);
    bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
    // The block-tail u32 that a file from `swVersion` 11000 writes where no object follows the block.
    bytes.extend([0; 4]);
    bytes.extend(body_head(groups));
    bytes.extend(mark_record());
    bytes.extend(total.to_le_bytes());
    bytes.extend(sections.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend(block);
    bytes
}

/// Reads the loft at the start of `bytes`: the result and the position after it.
fn read_loft(bytes: &[u8]) -> (Result<V, Stop>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([
        (u32::from(NODE_NAME_CLASS), Arc::<str>::from("moNodeName_c")),
        (u32::from(MARK_CLASS), Arc::<str>::from("moPMarkRecord_c")),
    ]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, FIRST_INDEX, Some(VERSION));
    let result = read(&mut reader);
    (result, reader.p)
}

#[test]
fn a_loft_ends_at_the_end_of_the_stream_after_its_options_block() {
    for filler in [0x00, 0x37, 0xff] {
        let bytes = loft(0, 0, 0, &options_block(filler));
        let (result, end) = read_loft(&bytes);
        let value = result.expect("the loft reads");
        assert_eq!(value.get("sections").as_int(), Some(0), "{filler}");
        assert_eq!(end, bytes.len(), "{filler}");
    }
}

#[test]
fn a_loft_ends_where_the_next_object_begins() {
    let mut bytes = loft(0, 0, 0, &options_block(0x37));
    let next = bytes.len();
    bytes.extend((0x8000 | NODE_NAME_CLASS).to_le_bytes());
    bytes.extend([0x11; 8]);
    let (result, end) = read_loft(&bytes);
    assert!(result.is_ok());
    assert_eq!(end, next);
}

#[test]
fn bytes_that_are_no_object_after_the_options_block_are_refused() {
    let mut bytes = loft(0, 0, 0, &options_block(0x37));
    bytes.extend([0x11; 8]);
    let (result, _) = read_loft(&bytes);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn the_free_words_of_the_options_block_take_any_value() {
    for filler in [0x00, 0x5a, 0xc3, 0xff] {
        let mut block = options_block(0x37);
        for (start, end) in FREE_RANGES {
            block[start..end].fill(filler);
        }
        let (result, end) = read_loft(&loft(0, 0, 0, &block));
        assert!(result.is_ok(), "{filler}");
        assert!(end > options::LEN, "{filler}");
    }
}

#[test]
fn a_fixed_field_of_the_options_block_that_differs_is_refused() {
    for at in FIXED_BYTES {
        let mut block = options_block(0x37);
        block[at] ^= 0x40;
        let (result, _) = read_loft(&loft(0, 0, 0, &block));
        assert!(matches!(result, Err(Stop::Bad(_))), "{at}");
    }
}

#[test]
fn an_options_block_cut_short_is_refused() {
    let block = options_block(0x37);
    for cut in [1, 9, options::LEN] {
        let (result, _) = read_loft(&loft(0, 0, 0, &block[..block.len() - cut]));
        assert!(result.is_err(), "{cut}");
    }
}

#[test]
fn a_loft_whose_two_cross_section_counts_differ_is_refused() {
    for (total, sections) in [(2, 1), (1, 2), (3, 0)] {
        let (result, _) = read_loft(&loft(0, total, sections, &options_block(0x37)));
        assert!(matches!(result, Err(Stop::Bad(_))), "{total} {sections}");
    }
}

#[test]
fn a_loft_whose_head_names_several_bodies_is_refused() {
    let (result, _) = read_loft(&loft(1, 0, 0, &options_block(0x37)));
    assert!(matches!(result, Err(Stop::Bad(_))));
}
