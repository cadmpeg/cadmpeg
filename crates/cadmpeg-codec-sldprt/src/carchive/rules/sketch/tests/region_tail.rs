//! The two readings of a sketch tail's start: the pointer to the second region
//! list and the slot map that stands in the same bytes.

use crate::carchive::reader::Stop;
use crate::carchive::rules::sketch::region_tail;
use crate::test_support::carchive::{inline_declaration, put_u32, reader_over};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// The assumption a tail charges when it reads at the position the second
/// region list's pointer would take (§2.3).
const NULL_POINTER_ASSUMPTION: &str =
    "sketch tail: assume the slot map follows the null region-list pointer";

/// The first identifier of a sketch tail's contour groups (§2.3).
const GROUP_ID: u32 = 100_000;

/// The bytes of an `sgSlot_c`'s 72-byte record block and its six null handles.
const SLOT_BODY: usize = 72 + 12;

/// An inline `sgSlot_c` object of key `0`: a zero u32, the identifier (its key
/// plus one), a zero record block and six null handles (§2.3).
fn slot_object() -> Vec<u8> {
    let mut bytes = inline_declaration("sgSlot_c");
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 1);
    bytes.extend_from_slice(&[0; SLOT_BODY]);
    bytes
}

/// A slot map of one entry whose key is `0`: the next free key `1`, the count
/// `1`, the key and the slot's object, at once and with no zero bytes before
/// them (§2.3).
fn slot_map() -> Vec<u8> {
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    bytes.extend(slot_object());
    bytes
}

/// The tail after a slot map, with no references and a contour group block of no
/// groups: the marker u32 `3`, a flag byte `1` (no compressed body), u32 `0`, a
/// zero u16 count of references, u32 `0`, the group identifier word, a zero u16
/// group count, a null object pointer and a null plane pointer (§2.3).
fn tail_after_map(word: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 3);
    bytes.push(1);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, word);
    bytes.extend_from_slice(&[0; 6]);
    bytes
}

/// The u16 word of a pointer to the second region list that refers to the
/// object of index `1`.
fn region_pointer() -> Vec<u8> {
    1_u16.to_le_bytes().to_vec()
}

/// Reads the tail of `bytes` and returns the outcome, the position the read
/// stops at and the assumptions it charged.
fn read_tail(bytes: &[u8]) -> (Result<(), Stop>, usize, Vec<String>) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, bytes);
    let outcome = region_tail(&mut reader).map(|_| ());
    (outcome, reader.p, reader.layout_assumptions)
}

#[test]
fn a_sketch_tail_reads_the_slot_map_that_follows_the_settings_block() {
    let mut bytes = slot_map();
    bytes.extend(tail_after_map(GROUP_ID));
    let (outcome, at, assumptions) = read_tail(&bytes);
    assert_eq!(outcome, Ok(()));
    assert_eq!(at, bytes.len(), "the tail reads to its plane");
    let [assumption] = assumptions.as_slice() else {
        panic!("one assumption: {assumptions:?}");
    };
    assert_eq!(assumption.as_str(), NULL_POINTER_ASSUMPTION);
}

#[test]
fn a_sketch_tail_reads_the_second_region_pointer_without_an_assumption() {
    let mut bytes = region_pointer();
    bytes.extend(tail_after_map(GROUP_ID));
    let (outcome, at, assumptions) = read_tail(&bytes);
    assert_eq!(outcome, Ok(()));
    assert_eq!(at, bytes.len(), "the tail reads to its plane");
    assert!(assumptions.is_empty(), "{assumptions:?}");
}

#[test]
fn a_sketch_tail_that_neither_reading_reads_keeps_the_pointer_reading_stop() {
    // A group identifier word of `0` names no contour group, so the tail after
    // the pointer refuses at that word; the same bytes read at the pointer's own
    // position refuse on the pointer's u16 and the marker word.
    let mut bytes = region_pointer();
    bytes.extend(tail_after_map(0));
    let (outcome, _, assumptions) = read_tail(&bytes);
    assert_eq!(outcome, Err(Stop::Bad("sketch tail 100000".to_owned())));
    assert!(assumptions.is_empty(), "{assumptions:?}");
}

#[test]
fn a_sketch_tail_body_above_the_expansion_allowance_is_not_read_again() {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"x").expect("encode");
    let compressed = encoder.finish().expect("finish");
    // A compressed body whose declared size is above the expansion allowance:
    // u8 `0`, u32 `a`, u8 `0`, u32 `B`, sixteen bytes, the two lengths and the
    // compressed bytes.
    let held = 24_usize.checked_add(compressed.len()).expect("length");
    let mut bytes = region_pointer();
    put_u32(&mut bytes, 3);
    bytes.push(0);
    put_u32(
        &mut bytes,
        u32::try_from(held.checked_add(5).expect("length")).expect("a fits u32"),
    );
    bytes.push(0);
    put_u32(&mut bytes, u32::try_from(held).expect("b fits u32"));
    bytes.extend_from_slice(&[0; 16]);
    put_u32(&mut bytes, 3_000_000_000);
    put_u32(
        &mut bytes,
        u32::try_from(compressed.len()).expect("cl fits u32"),
    );
    bytes.extend_from_slice(&compressed);
    let (outcome, _, assumptions) = read_tail(&bytes);
    assert!(matches!(&outcome, Err(Stop::Refused(_))), "{outcome:?}");
    assert!(assumptions.is_empty(), "{assumptions:?}");
}

/// Whether a sketch tail at the start of `bytes`, after its marker, ends as one that a
/// relation's dimension holds, with `owner` open.
fn relation_sketch_end(bytes: &[u8], owner: &str) -> bool {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, bytes);
    reader.open.push((owner.into(), 0));
    super::super::relation_sketch_ends(&reader)
}

#[test]
fn a_relation_dimension_sketch_ends_with_eight_zero_bytes_and_no_body() {
    let mut bytes = vec![0; 8];
    put_u32(&mut bytes, 0x5f5);
    assert!(relation_sketch_end(&bytes, "moRelDimension_c"));
    assert!(!relation_sketch_end(&bytes, "moProfileFeature_c"));
}

#[test]
fn a_relation_dimension_sketch_with_a_body_does_not_end_early() {
    let mut bytes = vec![0];
    put_u32(&mut bytes, 5);
    bytes.push(0);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0; 8]);
    assert!(!relation_sketch_end(&bytes, "moRelDimension_c"));
}
