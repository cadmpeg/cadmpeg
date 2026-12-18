use crate::carchive::reader::Reader;
use crate::carchive::rules::feature::{
    block, fillet_end_len, geo_frame, head_end_len, short_block_behind, zero_block_end,
};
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

/// The zero block that a fillet of a file below `swVersion` 6000 writes in place of its end
/// block: `lead` zero bytes, `word` twice and `tail` zero bytes, then a declared class.
fn zero_block(word: u32, lead: usize, tail: usize) -> Vec<u8> {
    let mut bytes = vec![0; lead];
    bytes.extend(word.to_le_bytes());
    bytes.extend(word.to_le_bytes());
    bytes.resize(lead + 8 + tail, 0);
    bytes.extend(OBJECT);
    bytes
}

/// The length of the zero block at the start of `bytes` and the u32 it states, in a file of
/// `version`.
fn zero_block_end_at(bytes: &[u8], version: Option<u32>) -> Option<(usize, u32)> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, version);
    zero_block_end(&reader)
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

#[test]
fn a_fillet_end_below_6000_is_five_zero_bytes_a_u32_twice_and_twenty_nine() {
    let bytes = zero_block(107, 5, 29);
    for version in [Some(4700), Some(5000)] {
        assert_eq!(
            zero_block_end_at(&bytes, version),
            Some((42, 107)),
            "{version:?}"
        );
    }
    assert_eq!(zero_block_end_at(&bytes, Some(6000)), None);
    assert_eq!(zero_block_end_at(&bytes, None), None);
}

#[test]
fn a_fillet_end_below_6000_keeps_both_the_length_and_the_u32_it_states() {
    for word in [0, 105, 0xffff] {
        let bytes = zero_block(word, 5, 29);
        assert_eq!(
            zero_block_end_at(&bytes, Some(5000)),
            Some((42, word)),
            "{word}"
        );
    }
}

#[test]
fn a_fillet_end_below_6000_needs_its_lead_the_same_u32_twice_and_zero_bytes() {
    assert_eq!(zero_block_end_at(&zero_block(107, 4, 29), Some(5000)), None);
    assert_eq!(zero_block_end_at(&zero_block(107, 6, 29), Some(5000)), None);
    assert_eq!(zero_block_end_at(&zero_block(107, 5, 28), Some(5000)), None);
    let mut other = zero_block(107, 5, 29);
    other[9] = 0x6c;
    assert_eq!(zero_block_end_at(&other, Some(5000)), None);
    assert_eq!(
        zero_block_end_at(&zero_block(0x1_0000, 5, 29), Some(5000)),
        None
    );
    let mut bare = zero_block(107, 5, 29);
    bare.truncate(42);
    assert_eq!(zero_block_end_at(&bare, Some(5000)), None);
}

/// The end that a fillet writes as `lead` zero bytes, the head of its end block and `rest` zero
/// bytes, then a declared class.
fn head_end(lead: usize, rest: usize) -> Vec<u8> {
    let mut bytes = vec![0; lead];
    bytes.extend(fillet_end([FIRST_WORD, 16, 0x5b2d, 0x58b7, 0x59d1], 0));
    bytes.extend(vec![0; rest]);
    bytes.extend(OBJECT);
    bytes
}

/// The length of the end with the zero lead at the start of `bytes`.
fn head_end_bytes(bytes: &[u8]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(5000));
    head_end_len(&reader)
}

#[test]
fn a_fillet_end_takes_zero_bytes_before_its_head_and_the_next_object_after_it() {
    assert_eq!(head_end_bytes(&head_end(0, 0)), Some(26));
    assert_eq!(head_end_bytes(&head_end(58, 0)), Some(84));
}

#[test]
fn a_fillet_end_takes_the_zero_bytes_that_end_the_stream_after_its_head() {
    let mut bytes = head_end(0, 4);
    bytes.truncate(bytes.len() - OBJECT.len());
    assert_eq!(head_end_bytes(&bytes), Some(30));
    let mut bytes = head_end(0, 0);
    bytes.truncate(bytes.len() - OBJECT.len());
    assert_eq!(head_end_bytes(&bytes), Some(26));
}

#[test]
fn a_fillet_end_needs_its_head_words_and_zero_bytes() {
    assert_eq!(head_end_bytes(&head_end(65, 0)), None);
    let mut lead = head_end(3, 0);
    lead[3] = 1;
    assert_eq!(head_end_bytes(&lead), None);
    let mut word = head_end(0, 0);
    word[6] = 0x31;
    assert_eq!(head_end_bytes(&word), None);
    let mut rest = head_end(0, 4);
    let last = rest.len() - OBJECT.len() - 1;
    rest[last] = 1;
    assert_eq!(head_end_bytes(&rest), None);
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

#[test]
fn the_children_of_a_hole_wizard_block_end_at_its_block_tail() {
    assert_eq!(
        crate::carchive::rules::feature::block_owner("moHoleWzd_c").as_deref(),
        Some("moHoleWzd_c")
    );
}
