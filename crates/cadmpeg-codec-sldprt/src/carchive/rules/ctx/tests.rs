use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::extfeature;
use crate::carchive::reader::{Reader, Stop};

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
