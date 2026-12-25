//! What a scan of a block takes as an object, and the map indices of the bytes a rule passes.

use super::super::{
    blob_around_next, compbody, next_object_within, objat, pmark_range, shell, wordarray, BLOB_MARK,
};
use super::{solid_body_folder_feature, LIST};
use crate::carchive::reader::{Reader, Stop, V};
use crate::carchive::rules::refs::selector_words_end;
use crate::test_support::carchive::{declaration, inline_declaration, put_f64s, put_u32};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;
use std::sync::Arc;

/// The map counter at which the reads of this file start.
const COUNTER: u32 = 0x9000;

/// Runs `check` on a reader over `bytes` of a file of `version` with the class map `known`.
fn with_known<T>(
    bytes: &[u8],
    known: &[(u32, &str)],
    version: u32,
    check: impl FnOnce(&mut Reader<'_>) -> T,
) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = known
        .iter()
        .map(|&(index, class)| (index, Arc::<str>::from(class)))
        .collect::<HashMap<_, _>>();
    check(&mut Reader::new(
        &ctx,
        bytes,
        0,
        known,
        COUNTER,
        Some(version),
    ))
}

#[test]
fn a_scan_passes_value_bytes_that_read_as_a_class_tag() {
    // The tag bytes and the bytes after them are parts of f64 values and identifiers.
    let after = [0x7a, 0xb5, 0x9d, 0xbf, 0x58, 0x3d, 0xdc, 0xa0];
    for class in [
        "moSilhEdgeRef_c",
        "moFaceRef_c",
        "moPointRef_w",
        "moLengthParameter_c",
        "moIntegerParameter_c",
        "moOneContour_c",
        "moGravityUnits_c",
    ] {
        let mut bytes = vec![0x5f, 0xa6];
        bytes.extend(0x9751_u16.to_le_bytes());
        bytes.extend(after);
        bytes.extend([0; 8]);
        let next = bytes.len();
        bytes.extend(LIST);
        bytes.extend([0; 8]);
        let found = with_known(&bytes, &[(0x1751, class)], 13000, |r| {
            next_object_within(r, 0, 64).expect("the scan reads")
        });
        assert_eq!(found, Some(next), "{class}");
    }
}

#[test]
fn a_scan_takes_a_reference_with_its_component_and_a_marked_face_reference() {
    let known = [(0x1751, "moPointRef_w"), (0x20, "moCompVertex_c")];
    let bytes = [&[0; 4][..], &[0x51, 0x97, 0x20, 0x80], &[0; 16]].concat();
    let found = with_known(&bytes, &known, 13000, |r| next_object_within(r, 0, 16));
    assert_eq!(found, Ok(Some(4)));

    let mut bytes = vec![0; 4];
    bytes.extend([0x51, 0x97]);
    for word in [1_u32, 0, 6, 0x300, 7] {
        put_u32(&mut bytes, word);
    }
    push_fields(
        &mut bytes,
        "7d c3 94 25 ad 49 b2 54 7d c3 94 25 ad 49 b2 54 00*8",
    );
    let known = [(0x1751, "moFaceRef_c")];
    let found = with_known(&bytes, &known, 13000, |r| next_object_within(r, 0, 16));
    assert_eq!(found, Ok(Some(4)));
}

#[test]
fn a_scan_takes_a_reference_whose_component_is_null_or_an_object_read_before() {
    // Objects 5 and 0x8abc are read; object 6 stands in bytes that a rule passed.
    for (pointer, found) in [
        (&[0, 0][..], Some(4)),
        (&[5, 0], Some(4)),
        (&[0xff, 0x7f, 0xbc, 0x8a, 0, 0], Some(4)),
        (&[6, 0], None),
        (&[0xff, 0x7f, 0xbd, 0x8a, 0, 0], None),
    ] {
        for class in ["moSolidRef_w", "moPlaneRef_w", "moLengthParameter_c"] {
            let mut bytes = vec![0xee, 0xee, 0xee, 0xee, 0x51, 0x97];
            bytes.extend(pointer);
            bytes.extend([0xee; 16]);
            let next = with_known(&bytes, &[(0x1751, class)], 13000, |r| {
                for index in [5, 0x8abc] {
                    r.objs.insert(index, "moCompFace_c".into());
                }
                next_object_within(r, 0, 16)
            });
            assert_eq!(next, Ok(found), "{class} {pointer:02x?}");
        }
    }
}

/// The head of a compressed body of `len` bytes after its two lengths.
fn compressed_head(len: u32) -> Vec<u8> {
    let mut bytes = vec![0];
    put_u32(&mut bytes, len + 5);
    bytes.push(0);
    put_u32(&mut bytes, len);
    bytes.extend(BLOB_MARK);
    bytes.extend([0x11; 12]);
    put_u32(&mut bytes, 0x57d0);
    put_u32(&mut bytes, len - 24);
    bytes.extend([0x78, 0x01]);
    bytes
}

#[test]
fn a_block_scan_finds_a_compressed_body_where_no_object_is_in_reach() {
    let mut bytes = vec![1, 0, 0x23, 1];
    bytes.extend(compressed_head(4096));
    bytes.resize(bytes.len() + 800, 0x55);
    let at = with_known(&bytes, &[], 17000, |r| blob_around_next(r, 600));
    assert_eq!(at, Ok(Some(4)));
    // Without the body's mark, the lengths alone name no body.
    bytes[14] = 0;
    let at = with_known(&bytes, &[], 17000, |r| blob_around_next(r, 600));
    assert_eq!(at, Ok(None));
}

#[test]
fn a_selector_holds_no_long_class_tag() {
    let mut bytes = Vec::new();
    for word in [1_u32, 0x300] {
        put_u32(&mut bytes, word);
    }
    let selector = |tail: &[u8]| {
        let mut bytes = bytes.clone();
        bytes.extend(tail);
        bytes.extend([0; 4]);
        bytes.extend(LIST);
        bytes
    };
    let known = [(0xff3c, "su_CWordArray")];
    let tagged = selector(&[0xff, 0x7f, 0x3c, 0xff, 0, 0x80, 1, 0, 1, 0, 0, 0]);
    let words = selector(&[1, 0, 0x3c, 0x7f, 0, 0, 1, 0, 1, 0, 0, 0]);
    assert_eq!(
        with_known(&tagged, &known, 13000, |r| selector_words_end(r)),
        None
    );
    assert_eq!(
        with_known(&words, &known, 13000, |r| selector_words_end(r)),
        Some(words.len() - LIST.len())
    );
}

#[test]
fn a_word_array_counts_its_u16_values() {
    let bytes = [2, 0, 1, 0, 5, 0, 9, 9];
    with_known(&bytes, &[], 13000, |r| {
        assert_eq!(
            wordarray(r),
            Ok(V::List(vec![V::from(1_u16), V::from(5_u16)]))
        );
        assert_eq!(r.p, 6);
    });
}

#[test]
fn passed_bytes_count_hops_with_an_owner_and_long_class_tags_but_no_long_references() {
    let known = [
        (0x02ed, "moFilletSurfIdRep_c"),
        (0x44, "moFR_c"),
        (0xff3c, "su_CWordArray"),
        (0x0ab3, "moRefAxis_c"),
    ];
    // A hop whose owner is object 0x719e, and its identity.
    let mut hop = vec![0xed, 0x82, 0x9e, 0x71, 0x44, 0x80, 0, 0];
    put_u32(&mut hop, 0x8de);
    put_u32(&mut hop, 0x67a2);
    // A long tag of class 0xff3c, and a long reference to object 0x8ab3.
    let tag = [0xff, 0x7f, 0x3c, 0xff, 0, 0x80, 0, 0];
    let reference = [0xff, 0x7f, 0xb3, 0x8a, 0, 0, 0, 0];
    for (bytes, objects) in [(hop, 2), (tag.to_vec(), 1), (reference.to_vec(), 0)] {
        with_known(&bytes, &known, 17000, |r| {
            r.jump(bytes.len()).expect("the bytes are passed");
            assert_eq!(r.counter, COUNTER + objects, "{bytes:02x?}");
        });
    }
}

#[test]
fn the_transforms_of_an_in_context_body_open_no_object() {
    let mut body = declaration("moContextUnitComponent_c");
    body.extend([2, 0, 4, 0, 1, 0, 0, 0, 0xff, 0xfe, 0xff, 0]);
    body.extend([0; 24]);
    put_u32(&mut body, 1);
    body.extend([0; 4]);
    put_u32(&mut body, 1);
    push_fields(&mut body, "00*8 ff*16 00*20");
    put_u32(&mut body, 18000);
    // The transforms: the f64 -2 ends with the bytes `00 c0`, a tag of class 0x4000.
    body.push(0);
    body.extend([0xff; 4]);
    body.extend([0; 32]);
    put_f64s(&mut body, &[-1.0, -1.0, 1.0, 1.0, -2.0]);
    body.extend([0; 32]);
    body.extend(compressed_head(64));
    let known = [(0x4000, "moRefAxis_c")];
    with_known(&body, &known, 17000, |r| {
        // The compressed body is not sound, so the read stops at it, after the transforms.
        assert!(compbody(r).is_err());
        assert_eq!(r.counter, COUNTER + 2);
    });
}

/// A mark record's range form with no hop, reference or list, and `zeros` zero bytes.
fn range(zeros: usize) -> Vec<u8> {
    let mut bytes = vec![0; 16 + 4 + 30 + 4 + 2];
    bytes.extend(vec![0; zeros]);
    bytes.extend(inline_declaration("moDisplayDistanceDim_c"));
    bytes
}

#[test]
fn a_mark_range_ends_with_six_two_or_no_zero_bytes_before_the_next_object() {
    for zeros in [0, 2, 6] {
        let bytes = range(zeros);
        let end = with_known(&bytes, &[], 13000, |r| pmark_range(r, 1, 1, 1).map(|_| r.p));
        let next = bytes.len() - inline_declaration("moDisplayDistanceDim_c").len();
        assert_eq!(end, Ok(next), "{zeros}");
    }
}

#[test]
fn a_shell_whose_face_list_stands_after_its_mark_record_is_read_as_a_block() {
    let mut bytes = solid_body_folder_feature();
    bytes.truncate(bytes.len() - 8);
    bytes.extend([0; 58]);
    bytes.extend([2, 0x80]);
    for word in [1_u32, 7, 1, 7] {
        put_u32(&mut bytes, word);
    }
    bytes.extend([0; 16 + 4 + 30]);
    let known = [(1, "moNodeName_c"), (2, "moPMarkRecord_c"), (3, "suObList")];
    bytes.extend([3, 0x80, 1, 0]);
    bytes.extend(declaration("moCompFace_c"));
    bytes.extend([0; 64]);
    let read = with_known(&bytes, &known, 10000, |r| shell(r).map(|_| ()));
    assert_eq!(
        read,
        Err(Stop::Bad(
            "shell: face list after the mark record".to_owned()
        ))
    );
}

/// An i32 `-1`, a u16 `0`, a u16 `1` and a class tag hold the bytes of a
/// declaration with a name of one byte. The object starts at the tag.
#[test]
fn a_marker_before_one_letter_opens_no_object() {
    let bytes = [0xff, 0xff, 0xff, 0xff, 0, 0, 1, 0, 0x4a, 0x80, 0, 0];
    with_known(&bytes, &[(0x4a, "moNodeName_c")], 13000, |reader| {
        let opens = (0..bytes.len())
            .filter(|&at| objat(reader, at))
            .collect::<Vec<_>>();
        assert_eq!(opens, [8]);
    });
    let named = inline_declaration("moA");
    assert!(with_known(&named, &[], 13000, |reader| objat(reader, 0)));
}
