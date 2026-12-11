//! Byte-level tests of the context rules.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::super::super::reader::{Reader, V};
use crate::test_support::carchive::{inline_declaration, put_empty_cstring, put_u32, reader_over};

/// A Unicode `CString` of `text`.
fn put_cstring(bytes: &mut Vec<u8>, text: &str) {
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, u8::try_from(text.len()).expect("short")]);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
}

#[test]
fn a_nested_external_feature_ends_with_its_minus_one() {
    let mut bytes = inline_declaration("moCStringHandle_c");
    put_cstring(&mut bytes, "path");
    bytes.extend_from_slice(&0x8000_u16.to_le_bytes());
    put_cstring(&mut bytes, "title");
    bytes.extend_from_slice(&[3, 0, 0]);
    put_u32(&mut bytes, 0x6a5e_4725);
    for _ in 0..3 {
        put_empty_cstring(&mut bytes);
    }
    bytes.push(0);
    put_empty_cstring(&mut bytes);
    put_u32(&mut bytes, u32::MAX);
    bytes.push(0);
    put_u32(&mut bytes, 0x18);
    bytes.extend_from_slice(&0x8000_u16.to_le_bytes());
    put_cstring(&mut bytes, "instance");
    put_u32(&mut bytes, u32::MAX);
    let end = bytes.len();
    put_u32(&mut bytes, 0xa6);
    put_cstring(&mut bytes, "Default");
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    let value = super::extfeature(&mut reader).expect("external feature");
    assert_eq!(value.get("b0"), &V::from(u32::MAX));
    assert_eq!(reader.p, end);
}
/// An inline class declaration: the new-class tag, the schema word and the
/// framed class name.
fn declare(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend_from_slice(
        &u16::try_from(name.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(name.as_bytes());
    bytes
}

/// The empty Unicode `CString`.
const EMPTY_STRING: [u8; 4] = [0xff, 0xfe, 0xff, 0];

/// A history item of `class` whose pointer opens a `moChainComponent_c` that
/// names a `moReferenceChain_c` holding an empty `moExtFeatureList_c`,
/// followed by `number`.
fn chain_item(class: &str, number: u32) -> Vec<u8> {
    let mut bytes = declare(class);
    bytes.extend_from_slice(&[0, 0]);
    for value in [1_u32, 0x4000_0000, 0xffff_ffff, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&EMPTY_STRING);
    bytes.extend(declare("moChainComponent_c"));
    bytes.extend_from_slice(&[2, 0]);
    bytes.extend(declare("moReferenceChain_c"));
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend(declare("moExtFeatureList_c"));
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    bytes.extend_from_slice(&EMPTY_STRING);
    bytes.extend_from_slice(&0xffff_ffff_u32.to_le_bytes());
    bytes.extend_from_slice(&number.to_le_bytes());
    bytes
}

/// The reader position after the object `class` at the start of `bytes`, or
/// the reader's error.
fn read_object(bytes: &[u8], class: &str) -> Result<usize, String> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(10000));
    reader
        .ptr(Some(&[class]))
        .map_err(|stop| format!("{stop:?}"))?;
    Ok(reader.p)
}

#[test]
fn a_history_component_item_reads_through_its_chain_component() {
    let bytes = chain_item("moHistoryCompItemData_c", 203);
    assert_eq!(
        read_object(&bytes, "moHistoryCompItemData_c"),
        Ok(bytes.len())
    );
}

#[test]
fn a_history_component_item_followed_by_another_object_stops_at_its_end() {
    let mut bytes = chain_item("moHistoryCompItemData_c", 260);
    let end = bytes.len();
    bytes.extend_from_slice(&[0xaa; 6]);
    assert_eq!(read_object(&bytes, "moHistoryCompItemData_c"), Ok(end));
}

#[test]
fn a_chain_component_that_does_not_open_with_u16_two_is_refused() {
    let mut bytes = chain_item("moHistoryCompItemData_c", 203);
    let at = declare("moHistoryCompItemData_c").len()
        + 2
        + 16
        + EMPTY_STRING.len()
        + declare("moChainComponent_c").len();
    bytes[at] = 3;
    assert!(read_object(&bytes, "moHistoryCompItemData_c").is_err());
}

#[test]
fn the_component_and_feature_items_share_one_layout() {
    let component = chain_item("moHistoryCompItemData_c", 1);
    let feature = chain_item("moHistoryFeatItemData_c", 1);
    assert_eq!(component.len(), feature.len());
    assert_eq!(
        read_object(&feature, "moHistoryFeatItemData_c"),
        Ok(feature.len())
    );
}

use super::extfeature;
use crate::carchive::reader::Stop;

/// A framed UTF-16 `CString` of `text`.
fn cstring(text: &str) -> Vec<u8> {
    let mut bytes = vec![
        0xff,
        0xfe,
        0xff,
        u8::try_from(text.len()).expect("short text"),
    ];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// A `moExtFeature_c` object with null path and title pointers: the three
/// bytes, the time stamp, three strings, `byte_and_string` (the zero byte and
/// the `CString` before the i32 `-1`, when a file writes them), i32 `-1`, a
/// zero byte, a u32, a null instance pointer, u16 `0` and `last`.
fn ext_feature_bytes(byte_and_string: bool, last: u32) -> Vec<u8> {
    let mut bytes = vec![0; 4];
    bytes.extend_from_slice(&[3, 0, 0]);
    bytes.extend_from_slice(&0x1234_5678_u32.to_le_bytes());
    for text in ["a", "", "b"] {
        bytes.extend(cstring(text));
    }
    if byte_and_string {
        bytes.push(0);
        bytes.extend(cstring("c"));
    }
    bytes.extend_from_slice(&[0xff; 4]);
    bytes.push(0);
    bytes.extend_from_slice(&24_u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&last.to_le_bytes());
    bytes
}

/// Reads the `moExtFeature_c` object at the start of `bytes`; returns its
/// last word and where the read ended.
fn read_ext_feature(bytes: &[u8]) -> Result<(i64, usize), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(11000));
    let object = extfeature(&mut reader)?;
    let last = object.get("b0").as_int().expect("a word");
    Ok((last, reader.p))
}

#[test]
fn an_ext_feature_holds_a_byte_and_a_string_before_its_minus_one() {
    let bytes = ext_feature_bytes(true, 7);
    assert_eq!(read_ext_feature(&bytes), Ok((7, bytes.len())));
}

#[test]
fn an_ext_feature_may_write_its_minus_one_after_the_three_strings() {
    let bytes = ext_feature_bytes(false, 7);
    assert_eq!(read_ext_feature(&bytes), Ok((7, bytes.len())));
}

#[test]
fn an_ext_feature_with_another_word_where_the_minus_one_stands_stops() {
    let mut bytes = ext_feature_bytes(false, 7);
    let at = bytes.len() - (4 + 1 + 4 + 2 + 2 + 4);
    bytes[at..at + 4].copy_from_slice(&5_u32.to_le_bytes());
    assert!(matches!(read_ext_feature(&bytes), Err(Stop::Bad(_))));
}

fn two_string_ext_feature(last: u32) -> Vec<u8> {
    let mut bytes = ext_feature_bytes(false, last);
    let third = 4 + 3 + 4 + cstring("a").len() + cstring("").len();
    drop(bytes.drain(third..third + cstring("b").len()));
    bytes
}

#[test]
fn an_ext_feature_can_end_its_string_fields_at_the_second_value() {
    let bytes = two_string_ext_feature(19);
    assert_eq!(read_ext_feature(&bytes), Ok((19, bytes.len())));
}

#[test]
fn a_two_string_ext_feature_requires_the_minus_one_sentinel() {
    let mut bytes = two_string_ext_feature(19);
    let sentinel = 4 + 3 + 4 + cstring("a").len() + cstring("").len();
    bytes[sentinel..sentinel + 4].copy_from_slice(&5_u32.to_le_bytes());
    assert!(matches!(read_ext_feature(&bytes), Err(Stop::Bad(_))));
}
