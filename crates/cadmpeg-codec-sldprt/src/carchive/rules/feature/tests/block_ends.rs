use crate::carchive::reader::Reader;
use crate::carchive::rules::feature::{block, fillet_end_len, geo_frame, short_block_behind};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// A declaration of a class.
const OBJECT: &[u8] = b"\xff\xff\x01\x00\x08\x00suObList";

/// The first word of a fillet's end block.
const FIRST_WORD: u32 = 0x5230;

/// A fillet's end block: its lead, the five words and `zeros` zero bytes.
fn fillet_end(words: [u32; 5], zeros: usize) -> Vec<u8> {
    let mut bytes = vec![6, 0, 0, 0, 0, 0];
    for word in words {
        bytes.extend(word.to_le_bytes());
    }
    bytes.resize(26 + zeros, 0);
    bytes
}

/// The length of the fillet end block at the start of `bytes`.
fn end_len(bytes: &[u8]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    fillet_end_len(&reader)
}

#[test]
fn a_fillet_end_block_has_fourteen_zero_bytes_or_thirteen() {
    let words = [FIRST_WORD, 5, 700, 801, 902];
    assert_eq!(end_len(&fillet_end(words, 14)), Some(40));
    assert_eq!(end_len(&fillet_end(words, 13)), Some(39));
    let mut next = fillet_end(words, 13);
    next.extend([7, 0x81]);
    assert_eq!(end_len(&next), Some(39));
    let mut next = fillet_end(words, 14);
    next.extend(OBJECT);
    assert_eq!(end_len(&next), Some(40));
}

#[test]
fn a_fillet_end_block_needs_its_lead_words_and_zero_bytes() {
    let words = [FIRST_WORD, 5, 700, 801, 902];
    assert_eq!(end_len(&fillet_end(words, 12)), None);
    let mut lead = fillet_end(words, 14);
    lead[0] = 7;
    assert_eq!(end_len(&lead), None);
    let mut pad = fillet_end(words, 14);
    pad[4] = 1;
    assert_eq!(end_len(&pad), None);
    assert_eq!(
        end_len(&fillet_end([FIRST_WORD + 1, 5, 700, 801, 902], 14)),
        None
    );
    for at in 1..5 {
        let mut other = words;
        other[at] = 0x1_0000;
        assert_eq!(end_len(&fillet_end(other, 14)), None, "{at}");
    }
}

/// `lead` filler bytes, the 72-byte short extrusion block (u32 `0x10000`, `00 01 00 00`, zero
/// bytes and u32 `1` at +64) and a declared class.
fn short_block(lead: usize) -> Vec<u8> {
    let mut bytes = vec![7; lead];
    bytes.extend([0, 0, 1, 0, 0, 1, 0, 0]);
    bytes.resize(lead + 64, 0);
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(OBJECT);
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
fn a_short_extrusion_block_can_start_at_the_reader() {
    let bytes = short_block(6);
    assert_eq!(short_block_end(&bytes, 6), (true, 6 + 72));
    assert_eq!(short_block_end(&bytes, 10), (true, 6 + 72));
    assert_eq!(short_block_end(&bytes, 7), (false, 7));
}

#[test]
fn a_short_extrusion_block_at_the_reader_needs_its_head_zeros_and_object() {
    let mut head = short_block(6);
    head[11] = 0;
    assert_eq!(short_block_end(&head, 6), (false, 6));
    let mut middle = short_block(6);
    middle[40] = 1;
    assert_eq!(short_block_end(&middle, 6), (false, 6));
    let mut tail = short_block(6);
    tail[6 + 70] = 1;
    assert_eq!(short_block_end(&tail, 6), (false, 6));
    let mut object = short_block(6);
    object[6 + 72] = 0;
    assert_eq!(short_block_end(&object, 6), (false, 6));
}

/// A face plane's geometry trailer that ends in `zeros` zero bytes and then `after`: the
/// `f64 1.0` run, the kind byte, the ends marker, a word `0x66` and zero bytes.
fn geometry_trailer(zeros: usize, after: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0, 0, 0, 0, 0xf0, 0x3f, 0, 3, 0, 0, 0];
    bytes.extend([0xff; 4]);
    bytes.extend([0; 4]);
    bytes.extend(0x66_u32.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend(vec![0; zeros]);
    bytes.extend(after);
    bytes
}

/// The reader's position after `geo_frame` over `bytes`, or `None` where it refuses.
fn geometry_end(bytes: &[u8]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    geo_frame(&mut reader, 700).ok().map(|()| reader.p)
}

#[test]
fn a_geometry_trailer_may_end_at_the_end_of_the_stream() {
    for zeros in [4, 8] {
        let bytes = geometry_trailer(zeros, &[]);
        assert_eq!(geometry_end(&bytes), Some(bytes.len()), "{zeros}");
    }
}

#[test]
fn a_geometry_trailer_before_the_end_of_the_stream_needs_an_object_or_six_zero_bytes() {
    let bytes = geometry_trailer(4, &[1, 2]);
    assert_eq!(geometry_end(&bytes), None);
    let bytes = geometry_trailer(4, OBJECT);
    assert_eq!(geometry_end(&bytes), Some(bytes.len() - OBJECT.len()));
}

/// The class a trailer's lists tag: `suObList` at index 3.
fn trailer_classes() -> HashMap<u32, Arc<str>> {
    HashMap::from([(3, Arc::<str>::from("suObList"))])
}

/// A geometry trailer behind the box: f64 `1`'s head, kind `2`, `-1`, an identifier, a word, two lists of
/// one empty `suObList` each and `after`.
fn hop_list_trailer(after: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0, 0, 0, 0, 0xf0, 0x3f, 0];
    bytes.extend([2, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
    bytes.extend(7_u32.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend([1, 0, 3, 0x80, 0, 0]);
    bytes.extend([1, 0, 3, 0x80, 0, 0]);
    bytes.extend(after);
    bytes
}

/// The reader's position after `geo_frame` over `bytes` as a part of `swVersion` 10000, or `None` where it
/// refuses.
fn hop_list_end(bytes: &[u8]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, trailer_classes(), 20, Some(10000));
    geo_frame(&mut reader, 700).ok().map(|()| reader.p)
}

#[test]
fn a_geometry_trailer_ends_its_lists_at_the_next_object_or_at_four_zero_bytes() {
    let next = [3, 0x80, 0, 0];
    let at_once = hop_list_trailer(&next);
    assert_eq!(hop_list_end(&at_once), Some(at_once.len() - next.len()));
    let mut zeros = vec![0; 4];
    zeros.extend(next);
    let with_zeros = hop_list_trailer(&zeros);
    assert_eq!(
        hop_list_end(&with_zeros),
        Some(with_zeros.len() - next.len())
    );
}

#[test]
fn a_geometry_trailer_with_neither_four_zero_bytes_nor_an_object_is_refused() {
    let bytes = hop_list_trailer(&[0, 0, 9, 9]);
    assert_eq!(hop_list_end(&bytes), None);
}

/// A feature-object block with no inputs and its tail up to tail +`end`, then u16 `0` and an
/// object of class index 1. Returns the bytes and the object's offset.
fn block_then_lead_and_object(end: usize) -> (Vec<u8>, usize) {
    let mut bytes = vec![0; 8 + 12 + 35];
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    let mut tail = vec![0; end];
    tail[..5].copy_from_slice(&[0x00, 0xff, 0xff, 0x00, 0x00]);
    tail[54..56].copy_from_slice(&[0x02, 0x00]);
    bytes.extend(tail);
    bytes.extend([0, 0]);
    let object = bytes.len();
    bytes.extend([0x01, 0x80, 0xff, 0xfe, 0xff, 0x01, b'A', 0x00]);
    bytes.extend([0; 16]);
    (bytes, object)
}

/// The reader position after `block` reads the block of `class` at the start of `bytes` in a
/// file of `version`, with `object_class` at class index 1.
fn block_end(bytes: &[u8], class: &str, version: u32, object_class: &str) -> usize {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, Arc::from(object_class))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 2, Some(version));
    block(&mut reader, class, false).expect("the block reads");
    reader.p
}

#[test]
fn a_cosmetic_thread_block_ends_before_u16_zero_and_its_first_edge() {
    for (version, end) in [(10000, 64), (9000, 60)] {
        let (bytes, object) = block_then_lead_and_object(end);
        assert_eq!(
            block_end(&bytes, "moCosmeticThread_c", version, "moCompEdge_c"),
            object,
            "{version}"
        );
    }
}

#[test]
fn another_class_keeps_the_u16_zero_after_its_block_tail() {
    let (bytes, object) = block_then_lead_and_object(64);
    assert_eq!(
        block_end(&bytes, "moSolidToSheetMetal_c", 10000, "moCompEdge_c"),
        object - 2
    );
}

#[test]
fn a_cosmetic_thread_keeps_the_u16_zero_before_an_object_other_than_an_edge() {
    let (bytes, object) = block_then_lead_and_object(64);
    assert_eq!(
        block_end(&bytes, "moCosmeticThread_c", 10000, "moNodeName_c"),
        object - 2
    );
}
