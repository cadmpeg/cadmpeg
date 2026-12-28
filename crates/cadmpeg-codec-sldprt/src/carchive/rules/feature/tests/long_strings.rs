//! A framed string of 255 code units or more writes its count behind the byte `ff`. Each search
//! that steps over such a string lands behind its text.

use crate::carchive::rules::feature::{self, bbox, tailat};
use crate::test_support::carchive::{read_with, read_with_classes};
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;

const UNITS: u16 = 300;

fn long_string(first: u8) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xfe, 0xff, 0xff];
    bytes.extend(UNITS.to_le_bytes());
    bytes.extend([first, 0]);
    bytes.extend([b'a', 0].repeat(usize::from(UNITS) - 1));
    bytes
}

fn block_tail() -> Vec<u8> {
    let mut tail = vec![0; 64];
    tail[1..3].copy_from_slice(&[0xff; 2]);
    tail[54] = 2;
    tail
}

#[test]
fn a_block_tail_stands_behind_a_long_string() {
    let string = long_string(b'k');
    let bytes = [string.clone(), block_tail()].concat();
    let end = read_with(&bytes, None, |reader| tailat(reader, 0));
    assert_eq!(end, Some(string.len()));
}

#[test]
fn a_block_tail_stands_behind_a_long_rebuild_message() {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "u32:7 01");
    bytes.extend(long_string(b'm'));
    let message_end = bytes.len();
    push_fields(&mut bytes, "00*30 ff fe ff 00");
    bytes.extend(block_tail());
    let message = read_with(&bytes, None, |reader| {
        feature::feature_message(reader).expect("in bounds")
    });
    assert_eq!(message, Some((5, message_end)));
}

#[test]
fn the_values_of_a_named_frame_stand_behind_a_long_name() {
    let mut bytes = long_string(b'n');
    push_fields(&mut bytes, "u32:1 01 00*96 f64:1");
    let end = read_with(&bytes, None, |reader| {
        feature::named_frame_end(reader, 64, None)
    });
    assert_eq!(end, Some(bytes.len()));
}

#[test]
fn a_short_bounding_box_ends_behind_a_long_name() {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "u32:1 00*24 f64:1 00*8 00 00 01 00 00 00");
    bytes.extend(long_string(b'b'));
    bytes.extend([1, 0x80]);
    let classes = HashMap::from([(1, "suObList".into())]);
    let read = read_with_classes(&bytes, classes, 2, None, |reader| {
        bbox(reader).map(|value| (value.get("name").as_str().map(str::len), reader.p))
    });
    let expected = (Some(usize::from(UNITS)), bytes.len() - 2);
    assert_eq!(read.expect("the short form"), expected);
}

#[test]
fn a_relation_token_can_hold_a_long_quoted_name() {
    let mut bytes = vec![0, 0, 0xff, 0xfe, 0xff, 0];
    let name_at = bytes.len();
    bytes.extend(long_string(b'"'));
    bytes.extend([1, 0, 0, 0]);
    let read = read_with(&bytes, None, |reader| {
        crate::carchive::rules::config::relsharedparam(reader).map(|_| reader.p)
    });
    assert_eq!(read.expect("the name token"), name_at);
}

/// A mark record's zero form writes an object, a u16 and a string, and then its next object.
#[test]
fn an_object_of_a_mark_record_stands_behind_a_long_string() {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "00*12 00*4 u32:9 01 80 00*24 00 00");
    bytes.extend(long_string(b'g'));
    push_fields(&mut bytes, "01 80 00*24 00 00 u32:0 00*14 01 80");
    let classes = HashMap::from([(1, "moPointBackedUpData_c".into())]);
    let end = read_with_classes(&bytes, classes, 2, None, |reader| {
        feature::pmark_zero(reader, 0).map(|_| reader.p)
    });
    assert_eq!(end.expect("the mark record"), bytes.len() - 2);
}

/// Each class tag is a u16, or `ff 7f` and a u32.
#[test]
fn an_object_of_a_mark_record_can_have_a_long_tag() {
    for [first, second] in [
        ["01 80", "ff 7f 01 00 00 80"],
        ["ff 7f 01 00 00 80", "01 80"],
    ] {
        let mut bytes = Vec::new();
        push_fields(
            &mut bytes,
            &format!("00*12 00*4 u32:9 {first} 00*24 00 00 ff fe ff 01 67 00"),
        );
        push_fields(
            &mut bytes,
            &format!("{second} 00*24 00 00 u32:0 00*14 01 80"),
        );
        let classes = HashMap::from([(1, "moPointBackedUpData_c".into())]);
        let end = read_with_classes(&bytes, classes, 2, None, |reader| {
            feature::pmark_zero(reader, 0).map(|_| reader.p)
        });
        assert_eq!(end.expect("the mark record"), bytes.len() - 2);
    }
}
