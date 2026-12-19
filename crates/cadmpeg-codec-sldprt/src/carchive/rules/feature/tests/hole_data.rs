//! Byte-level tests of the Hole Wizard rule's catalogue tail.

use super::super::holewzd;
use crate::carchive::reader::{Reader, Stop, V};
use crate::carchive::rules::feature::hole_data::SHORT_PREFIX_ASSUMED;
use crate::test_support::carchive::{
    named_feature_object, put_empty_cstring, put_f64s, put_u32, AFTER_NAMED_OBJECT,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// A declared class that follows a hole's catalogue prefix.
const NEXT_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x08\x00sgSketch";

/// A hole wizard record of a file of `swVersion` 9000 whose catalogue prefix ends at its sentinel,
/// then `suffix` before [`NEXT_DECLARATION`]; returns the bytes and the offset of that declaration.
fn short_catalogue_hole(suffix: &[u8]) -> (Vec<u8>, usize) {
    let mut bytes = named_feature_object(false, false);
    bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
    // The body head: no input, no mask word, no groups, and an x word other than `1`, so no units.
    bytes.extend([0; 6]);
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(0_u16.to_le_bytes());
    for _ in 0..5 {
        put_u32(&mut bytes, 0);
    }
    bytes.extend(2_u16.to_le_bytes());
    // A long back-reference to the mark record.
    bytes.extend(0x7fff_u16.to_le_bytes());
    put_u32(&mut bytes, 7);
    // The 18-byte data header: end condition `0`, u16 `0`, depth `0`, u32 `1`.
    put_u32(&mut bytes, 0);
    bytes.extend(0_u16.to_le_bytes());
    put_f64s(&mut bytes, &[0.0]);
    put_u32(&mut bytes, 1);
    for _ in 0..2 {
        put_empty_cstring(&mut bytes);
    }
    for _ in 0..3 {
        put_u32(&mut bytes, 0);
    }
    for _ in 0..3 {
        put_empty_cstring(&mut bytes);
    }
    put_f64s(&mut bytes, &[0.0, 1.0, 0.0, 0.0, 0.0]);
    put_empty_cstring(&mut bytes);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    put_empty_cstring(&mut bytes);
    put_empty_cstring(&mut bytes);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    put_empty_cstring(&mut bytes);
    // The hole list word, then no instances.
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    // The instance tail: 48 zero bytes and its flag, then a `CString` and the twelve bytes before
    // the catalogue prefix.
    bytes.extend([0; 48]);
    put_u32(&mut bytes, 0);
    put_empty_cstring(&mut bytes);
    for _ in 0..3 {
        put_u32(&mut bytes, 0);
    }
    // The twelve-byte catalogue prefix.
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, u32::MAX);
    bytes.extend(suffix);
    bytes.extend(NEXT_DECLARATION);
    let at = bytes.len() - NEXT_DECLARATION.len();
    (bytes, at)
}

/// Whether the catalogue prefix recorded its layout assumption exactly once. The block rule records
/// its own assumption about the fixture's block tail, which no object follows.
fn assumes_short_prefix(assumptions: &[String]) -> bool {
    assumptions
        .iter()
        .filter(|assumption| *assumption == SHORT_PREFIX_ASSUMED)
        .count()
        == 1
}

/// Reads the hole wizard object in `bytes` as a file of `swVersion` 9000 with `moNodeName_c` at
/// class index 1 and `moPMarkRecord_c` at index 2; returns the value, the end offset and the
/// layout assumptions the read recorded.
fn read_hole(bytes: &[u8]) -> (Result<V, Stop>, usize, Vec<String>) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([
        (1, Arc::<str>::from("moNodeName_c")),
        (2, Arc::<str>::from("moPMarkRecord_c")),
    ]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 2, Some(9000));
    let value = holewzd(&mut reader);
    let at = reader.p;
    (value, at, reader.layout_assumptions)
}

#[test]
fn a_catalogue_prefix_that_ends_at_its_sentinel_ends_the_record_at_the_next_object() {
    let (bytes, next) = short_catalogue_hole(&[]);
    let (value, end, assumptions) = read_hole(&bytes);
    let value = value.expect("a hole wizard record");
    assert_eq!(end, next);
    assert_eq!(value.get("catalog_native"), &V::Bytes(Vec::new()));
    assert!(assumes_short_prefix(&assumptions), "{assumptions:?}");
}

#[test]
fn a_catalogue_prefix_that_ends_at_the_stream_end_ends_the_record_there() {
    let (bytes, _) = short_catalogue_hole(&[]);
    let bytes = &bytes[..bytes.len() - NEXT_DECLARATION.len()];
    let (value, end, assumptions) = read_hole(bytes);
    value.expect("a hole wizard record");
    assert_eq!(end, bytes.len());
    assert!(assumes_short_prefix(&assumptions), "{assumptions:?}");
}

#[test]
fn a_catalogue_prefix_with_zero_bytes_after_its_sentinel_stops_the_record() {
    for suffix in [&[0_u8; 1][..], &[0_u8; 4][..]] {
        let (bytes, _) = short_catalogue_hole(suffix);
        let (value, _, assumptions) = read_hole(&bytes);
        assert!(matches!(value, Err(Stop::Bad(_))), "{suffix:?}");
        assert!(!assumes_short_prefix(&assumptions), "{suffix:?}");
    }
}
