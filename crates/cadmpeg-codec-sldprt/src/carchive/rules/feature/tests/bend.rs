use super::feature_bytes;
use crate::carchive::reader::{Ptr, Reader, Res, Stop, V};
use crate::test_support::carchive::AFTER_NAMED_OBJECT;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The class tag of `moBendSketchLineData_c` in the reader's class map.
const LINE_TAG: [u8; 2] = 0x8002_u16.to_le_bytes();

/// The class tag of `moUiBend_c` in the reader's class map.
const BEND_TAG: [u8; 2] = 0x8003_u16.to_le_bytes();

/// The class tag of a class that is not `moBendSketchLineData_c`.
const OTHER_TAG: [u8; 2] = 0x8004_u16.to_le_bytes();

/// The length of a bend's trailer.
const TRAILER_LEN: usize = 130;

/// The versions whose bend records write one form of the feature's block end and the line records' flag word.
const VERSIONS: [u32; 5] = [9000, 10000, 11000, 16000, 19000];

/// Reads the object at the start of `bytes` as a file of `version`, with the class map of the tests, and returns
/// the result with the offset the read ended at.
fn read_object(bytes: &[u8], version: u32, class: &str) -> (Res<Ptr>, usize) {
    let known = HashMap::from([
        (1, Arc::<str>::from("moNodeName_c")),
        (2, Arc::<str>::from("moBendSketchLineData_c")),
        (3, Arc::<str>::from("moUiBend_c")),
        (4, Arc::<str>::from("moThing")),
    ]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, known, 10, Some(version));
    let result = reader.ptr(Some(&[class]));
    (result, reader.p)
}

/// A bend's trailer with `word` at +64 and `reference` at +122.
fn trailer(word: u32, reference: u32) -> Vec<u8> {
    let mut bytes = vec![0; TRAILER_LEN];
    bytes[34..38].copy_from_slice(&1_u32.to_le_bytes());
    bytes[54..58].copy_from_slice(&1_u32.to_le_bytes());
    bytes[64..68].copy_from_slice(&word.to_le_bytes());
    bytes[122..126].copy_from_slice(&reference.to_le_bytes());
    bytes
}

/// The bytes of a line record after its tag: `value`, i32 `-1` and, from `swVersion` 18000, u32 `1`.
fn line_head(version: u32, value: u32) -> Vec<u8> {
    let mut bytes = value.to_le_bytes().to_vec();
    bytes.extend((-1_i32).to_le_bytes());
    if version >= 18000 {
        bytes.extend(1_u32.to_le_bytes());
    }
    bytes
}

/// A line record after its tag: its head, a count and that many nested objects with the values `nested`.
fn line_record(version: u32, value: u32, nested: &[u32]) -> Vec<u8> {
    let mut bytes = line_head(version, value);
    bytes.extend(u16::try_from(nested.len()).expect("count").to_le_bytes());
    for &inner in nested {
        bytes.extend(LINE_TAG);
        bytes.extend(line_head(version, inner));
    }
    bytes
}

/// A bend as a file of `version` writes it up to its trailer, with its tag and `after` behind the trailer.
fn bend(version: u32, word: u32, reference: u32, after: &[u8]) -> Vec<u8> {
    let mut bytes = BEND_TAG.to_vec();
    bytes.extend(feature_bytes(version));
    if version >= 11000 {
        bytes.extend([0; 4]);
    }
    bytes.extend(trailer(word, reference));
    bytes.extend(after);
    bytes.extend(AFTER_NAMED_OBJECT);
    bytes
}

/// The bytes of the declared line object that a bend holds: its tag and `record`.
fn line_object(record: &[u8]) -> Vec<u8> {
    let mut bytes = LINE_TAG.to_vec();
    bytes.extend(record);
    bytes
}

fn bend_value(result: Res<Ptr>) -> V {
    match result.expect("a bend") {
        Ptr::Obj { value, .. } => value,
        other => panic!("not an object: {other:?}"),
    }
}

#[test]
fn a_bend_holds_its_trailer_and_a_line_object() {
    for version in VERSIONS {
        for (word, reference) in [(0, 41), (0x1234_5678, 7)] {
            let after = line_object(&line_record(version, 5, &[9]));
            let bytes = bend(version, word, reference, &after);
            let (result, end) = read_object(&bytes, version, "moUiBend_c");
            assert_eq!(end, bytes.len() - AFTER_NAMED_OBJECT.len(), "{version}");
            let value = bend_value(result);
            assert_eq!(value.get("ref").as_int(), Some(i64::from(reference)));
            assert!(matches!(
                value.get("lines"),
                V::Ptr(ptr) if ptr.obj_class() == Some("moBendSketchLineData_c")
            ));
        }
    }
}

#[test]
fn a_line_object_holds_a_count_of_nested_objects_that_hold_no_count() {
    for version in VERSIONS {
        for nested in [&[][..], &[3][..], &[3, 4][..], &[8, 9, 2][..]] {
            let after = line_object(&line_record(version, 6, nested));
            let bytes = bend(version, 0, 21, &after);
            let (result, end) = read_object(&bytes, version, "moUiBend_c");
            assert_eq!(end, bytes.len() - AFTER_NAMED_OBJECT.len(), "{version}");
            let value = bend_value(result);
            let V::Ptr(lines) = value.get("lines") else {
                panic!("no line object");
            };
            let Some(line) = lines.value() else {
                panic!("no line value");
            };
            assert_eq!(line.get("value").as_int(), Some(6));
            let held = line.get("lines").as_list().expect("a list");
            assert_eq!(held.len(), nested.len(), "{version}");
            for (record, &inner) in held.iter().zip(nested) {
                let V::Ptr(ptr) = record else {
                    panic!("not a pointer");
                };
                let value = ptr.value().expect("a value");
                assert_eq!(value.get("value").as_int(), Some(i64::from(inner)));
                assert_eq!(*value.get("lines"), V::None);
            }
        }
    }
}

#[test]
fn a_bend_with_no_line_data_ends_with_four_zero_bytes() {
    for version in VERSIONS {
        let bytes = bend(version, 0, 33, &[0; 4]);
        let (result, end) = read_object(&bytes, version, "moUiBend_c");
        assert_eq!(end, bytes.len() - AFTER_NAMED_OBJECT.len(), "{version}");
        let value = bend_value(result);
        assert_eq!(value.get("ref").as_int(), Some(33));
        assert_eq!(*value.get("lines"), V::None);
    }
}

#[test]
fn a_bend_refuses_a_changed_trailer() {
    for version in VERSIONS {
        let after = line_object(&line_record(version, 5, &[9]));
        let good = bend(version, 0, 41, &after);
        let start = good.len() - after.len() - AFTER_NAMED_OBJECT.len() - TRAILER_LEN;
        for offset in [0, 33, 34, 38, 53, 54, 58, 63, 68, 121, 126, 129] {
            let mut bytes = good.clone();
            bytes[start + offset] ^= 0x01;
            let (result, _) = read_object(&bytes, version, "moUiBend_c");
            assert!(
                matches!(result, Err(Stop::Bad(ref message)) if message == "bend trailer"),
                "{version} {offset}"
            );
        }
    }
}

#[test]
fn a_bend_with_a_short_trailer_is_refused() {
    let version = 16000;
    let good = bend(version, 0, 41, &[0; 4]);
    let cut = good.len() - AFTER_NAMED_OBJECT.len() - 4 - 1;
    let (result, _) = read_object(&good[..cut], version, "moUiBend_c");
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn a_bend_followed_by_another_class_is_refused() {
    let version = 16000;
    let mut other = OTHER_TAG.to_vec();
    other.extend(line_record(version, 5, &[]));
    let bytes = bend(version, 0, 41, &other);
    let (result, _) = read_object(&bytes, version, "moUiBend_c");
    assert!(matches!(result, Err(Stop::Bad(ref message)) if message.contains("moThing")));
}

#[test]
fn line_records_refuse_a_changed_head() {
    for version in VERSIONS {
        let record = line_record(version, 5, &[9]);
        let mut bytes = LINE_TAG.to_vec();
        bytes.extend(&record);
        let (result, end) = read_object(&bytes, version, "moBendSketchLineData_c");
        assert!(result.is_ok(), "{version}");
        assert_eq!(end, bytes.len(), "{version}");
        let nested_at = bytes.len() - line_head(version, 9).len();
        for offset in [2 + 4, 2 + 7, nested_at + 4] {
            let mut changed = bytes.clone();
            changed[offset] ^= 0x01;
            let (result, _) = read_object(&changed, version, "moBendSketchLineData_c");
            assert!(matches!(result, Err(Stop::Bad(_))), "{version} {offset}");
        }
    }
}

#[test]
fn line_records_from_18000_write_a_flag_word_and_older_ones_do_not() {
    assert_eq!(line_head(19000, 5).len(), line_head(16000, 5).len() + 4);
    let mut bytes = LINE_TAG.to_vec();
    bytes.extend(line_record(16000, 5, &[9]));
    let (result, _) = read_object(&bytes, 19000, "moBendSketchLineData_c");
    assert!(matches!(result, Err(Stop::Bad(_))));
    let mut bytes = LINE_TAG.to_vec();
    bytes.extend(line_record(19000, 5, &[9]));
    let (_, end) = read_object(&bytes, 16000, "moBendSketchLineData_c");
    assert!(end < bytes.len());
}

#[test]
fn a_line_object_holds_only_line_objects() {
    let version = 16000;
    let mut bytes = LINE_TAG.to_vec();
    bytes.extend(line_head(version, 5));
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(OTHER_TAG);
    bytes.extend(line_head(version, 9));
    let (result, _) = read_object(&bytes, version, "moBendSketchLineData_c");
    assert!(matches!(result, Err(Stop::Bad(ref message)) if message.contains("moThing")));
}

#[test]
fn bend_classes_have_rules() {
    for class in ["moUiBend_c", "moBendSketchLineData_c"] {
        assert!(crate::carchive::rules::rule(class).is_some(), "{class}");
    }
}

/// Zero bytes, then a bend's 67-byte block trailer.
fn trailer_after_zeros(zeros: usize) -> Vec<u8> {
    let mut bytes = vec![0; zeros];
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.push(0);
    bytes.extend([0xff; 8]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 26]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0xff; 12]);
    bytes
}

/// The end that a bend under `parent` takes at the start of `bytes`.
fn conversion_end(bytes: &[u8], parent: &str) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(18000));
    reader.open.push((parent.into(), 0));
    reader.open.push(("moOneBend_c".into(), 0));
    super::super::conversion_bend_end(&reader)
}

#[test]
fn a_bend_of_a_converted_solid_ends_with_its_block_trailer() {
    let bytes = trailer_after_zeros(40);
    assert_eq!(
        conversion_end(&bytes, "moSolidToSheetMetal_c"),
        Some(bytes.len())
    );
}

#[test]
fn a_bend_of_another_feature_does_not_end_at_its_trailer() {
    let bytes = trailer_after_zeros(40);
    assert_eq!(conversion_end(&bytes, "moSheetMetal_c"), None);
}
