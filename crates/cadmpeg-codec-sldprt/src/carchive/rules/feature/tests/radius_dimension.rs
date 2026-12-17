//! A fillet's radius object and the favourite handle of its display, in files below `swVersion` 10000.

use crate::carchive::reader::{Reader, Stop};
use crate::carchive::rules::feature::edgeradius;
use crate::test_support::carchive::{
    favourite_handle_end_in, favourite_handle_head, flange_display,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The map index of the `suObList` class in these tests.
const OBLIST_INDEX: u32 = 8;

/// The class tag of a `suObList` object in these tests.
const OBLIST_TAG: u16 = 0x8008;

/// An `edgeRadiusObject_c` body after its class: a null radius display, a null edge, `zeros` zero bytes, `one`,
/// a `suObList` of no objects, 58 bytes and a count of no components.
fn radius_object(zeros: usize, one: u8) -> Vec<u8> {
    let mut bytes = vec![0_u8; 4];
    bytes.resize(bytes.len() + zeros, 0);
    bytes.push(one);
    bytes.extend(OBLIST_TAG.to_le_bytes());
    bytes.extend([0; 2]);
    bytes.extend([0; 58]);
    bytes.extend([0; 4]);
    bytes
}

/// Reads the radius object at the start of `bytes` in a file of `version`; returns the result and the position.
fn read_radius(bytes: &[u8], version: u32) -> (Result<(), Stop>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(OBLIST_INDEX, Arc::<str>::from("suObList"))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 9, Some(version));
    let result = edgeradius(&mut reader).map(|_| ());
    (result, reader.p)
}

#[test]
fn a_radius_object_before_10000_holds_62_zero_bytes_before_its_byte_one() {
    let bytes = radius_object(62, 1);
    assert_eq!(read_radius(&bytes, 9000), (Ok(()), bytes.len()));
}

#[test]
fn a_radius_object_from_10000_holds_66_zero_bytes_before_its_byte_one() {
    let bytes = radius_object(66, 1);
    for version in [9000, 10000, 11000] {
        assert_eq!(
            read_radius(&bytes, version),
            (Ok(()), bytes.len()),
            "{version}"
        );
    }
}

#[test]
fn a_radius_object_from_10000_with_62_zero_bytes_before_its_byte_one_stops() {
    for version in [10000, 11000] {
        let (result, _) = read_radius(&radius_object(62, 1), version);
        assert!(matches!(result, Err(Stop::Bad(_))), "{version}");
    }
}

#[test]
fn a_radius_object_before_10000_with_another_zero_count_stops() {
    for zeros in [60, 61, 63, 64, 65] {
        let (result, _) = read_radius(&radius_object(zeros, 1), 9000);
        assert!(matches!(result, Err(Stop::Bad(_))), "{zeros}");
    }
}

/// The favourite handle of a display in a file below 10000 whose block holds the flag word of the short form, then
/// the next display object at once.
fn short_handle_before_display(word: u32) -> (Vec<u8>, usize) {
    let mut bytes = favourite_handle_head(36);
    bytes.extend(word.to_le_bytes());
    let end = bytes.len() + 46;
    bytes.extend([0; 46]);
    bytes.extend(flange_display());
    (bytes, end)
}

#[test]
fn a_favourite_handle_outside_a_sketch_before_10000_writes_36_bytes_for_each_nonzero_flag_word() {
    for word in [0x204_u32, 0x200, 0x4000_0204] {
        let (bytes, end) = short_handle_before_display(word);
        assert_eq!(
            favourite_handle_end_in(&bytes, 9000, false),
            Ok(end),
            "{word:#x}"
        );
    }
}

#[test]
fn a_favourite_handle_outside_a_sketch_before_10000_ends_where_an_object_stands_36_bytes_on() {
    let mut bytes = favourite_handle_head(36);
    let end = bytes.len();
    bytes.extend(flange_display());
    assert_eq!(favourite_handle_end_in(&bytes, 9000, false), Ok(end));
    assert_eq!(favourite_handle_end_in(&bytes, 9000, true), Ok(end));
}

#[test]
fn a_flagged_string_of_a_favourite_handle_outside_a_sketch_before_10000_is_followed_by_8_bytes() {
    let mut bytes = favourite_handle_head(36);
    bytes.extend(0x0018_0096_u32.to_le_bytes());
    bytes.extend([0; 50 + 52]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 8]);
    let end = bytes.len();
    bytes.extend(flange_display());
    assert_eq!(favourite_handle_end_in(&bytes, 9000, false), Ok(end));
}

#[test]
fn a_favourite_handle_from_10000_keeps_the_40_byte_block_for_each_word_after_36_bytes() {
    let mut bytes = favourite_handle_head(40);
    bytes.extend(0x204_u32.to_le_bytes());
    let end = bytes.len() + 46;
    bytes.extend([0; 46]);
    bytes.extend(flange_display());
    assert_eq!(favourite_handle_end_in(&bytes, 10000, false), Ok(end));
    assert_eq!(favourite_handle_end_in(&bytes, 10000, true), Ok(end));
}
