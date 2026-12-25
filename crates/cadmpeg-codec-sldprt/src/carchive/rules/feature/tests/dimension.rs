//! Display dimensions, dimension tolerances, feature dimension handles and their placement.

use super::super::dimension::{dimtol, displaydim, featdimhandle};
use super::super::ppdd;
use crate::carchive::reader::Stop;
use crate::test_support::carchive::read_object;
use crate::test_support::carchive::read_with;
use crate::test_support::carchive::read_with_classes;
use std::collections::HashMap;
use std::sync::Arc;

/// A display dimension with one identifier and `gap` bytes between the identifier and the string: 151 bytes
/// before the count, the identifier, the gap, an empty `CString`, 132 bytes and two null pointers.
fn display_dimension(gap: usize) -> Vec<u8> {
    let mut bytes = vec![0; 151];
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(7u32.to_le_bytes());
    bytes.resize(bytes.len() + gap, 0);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 132]);
    bytes.extend([0; 4]);
    bytes
}

#[test]
fn a_display_dimension_before_11000_writes_105_bytes_before_its_string() {
    for version in [9000, 10000] {
        let bytes = display_dimension(105);
        let (result, end) = read_object(&bytes, Some(version), displaydim);
        assert!(result.is_ok());
        assert_eq!(end, bytes.len());
    }
}

#[test]
fn a_display_dimension_from_11000_writes_109_bytes_before_its_string() {
    for version in [11000, 13000] {
        let bytes = display_dimension(109);
        let (result, end) = read_object(&bytes, Some(version), displaydim);
        assert!(result.is_ok());
        assert_eq!(end, bytes.len());
    }
}

#[test]
fn a_display_dimension_without_a_handle_value_shows_no_length() {
    let bytes = display_dimension(109);
    let (result, _) = read_object(&bytes, Some(11000), |r| {
        displaydim(r)?;
        assert_eq!(r.displayed, [(0, None)]);
        Ok(crate::carchive::reader::V::None)
    });
    assert!(result.is_ok());
}

#[test]
fn a_display_dimension_below_7000_writes_79_bytes_before_its_string() {
    for version in [4700, 5000, 6000] {
        let bytes = display_dimension(79);
        let (result, end) = read_object(&bytes, Some(version), displaydim);
        assert!(result.is_ok(), "{version}");
        assert_eq!(end, bytes.len(), "{version}");
    }
    let (at_7000, _) = read_object(&display_dimension(79), Some(7000), displaydim);
    assert!(at_7000.is_err());
}

#[test]
fn a_display_dimension_between_7000_and_8000_takes_the_gap_its_string_follows_and_charges_it() {
    for gap in [101, 105] {
        let bytes = display_dimension(gap);
        let (result, end) = read_object(&bytes, Some(7500), |r| {
            let value = displaydim(r)?;
            assert_eq!(r.layout_assumptions.len(), 1, "{gap}");
            Ok(value)
        });
        assert!(result.is_ok(), "{gap}");
        assert_eq!(end, bytes.len(), "{gap}");
    }
    let (at_7000, _) = read_object(&display_dimension(105), Some(7000), displaydim);
    assert!(at_7000.is_err());
}

#[test]
fn a_display_dimension_with_the_gap_of_the_other_layout_stops() {
    let (before, _) = read_object(&display_dimension(109), Some(10000), displaydim);
    assert!(before.is_err());
    let (after, _) = read_object(&display_dimension(105), Some(11000), displaydim);
    assert!(after.is_err());
}

/// A `moDimTolerance_c` body up to its zero bytes: two u32, two f64, a byte `1`, three f64, two
/// empty `CString` values, a byte, u32 `1`, a byte `1` and three f64.
fn tolerance_body() -> Vec<u8> {
    let mut bytes = vec![0; 8];
    bytes.extend(0.0_f64.to_le_bytes());
    bytes.extend(0.0_f64.to_le_bytes());
    bytes.push(1);
    for value in [1.0_f64, 1.0, 0.5] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0xff, 0xfe, 0xff, 0x00, 0xff, 0xfe, 0xff, 0x00]);
    bytes.push(0);
    bytes.extend(1u32.to_le_bytes());
    bytes.push(1);
    for value in [1.0_f64, 1.0, 0.5] {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

/// The identifier a parameter's trailer holds after its tolerance.
const TOLERANCE_NEXT: [u8; 4] = [0x14, 0, 0, 0];

#[test]
fn a_tolerance_before_10000_ends_in_two_zero_bytes() {
    let mut bytes = tolerance_body();
    bytes.extend([0; 2]);
    let body_end = bytes.len();
    bytes.extend(TOLERANCE_NEXT);
    let (result, end) = read_object(&bytes, Some(9000), dimtol);
    assert!(result.is_ok());
    assert_eq!(end, body_end);
}

#[test]
fn a_tolerance_from_10000_ends_in_six_zero_bytes() {
    for version in [10000, 11000] {
        let mut bytes = tolerance_body();
        bytes.extend([0; 6]);
        let body_end = bytes.len();
        bytes.extend(TOLERANCE_NEXT);
        let (result, end) = read_object(&bytes, Some(version), dimtol);
        assert!(result.is_ok(), "{version}");
        assert_eq!(end, body_end, "{version}");
    }
}

#[test]
fn a_tolerance_with_the_zero_run_of_the_other_layout_stops() {
    let mut short = tolerance_body();
    short.extend([0; 2]);
    short.extend(TOLERANCE_NEXT);
    let (result, _) = read_object(&short, Some(10000), dimtol);
    assert!(result.is_err());
    let mut long = tolerance_body();
    long.extend([0; 6]);
    long.extend(TOLERANCE_NEXT);
    let (result, end) = read_object(&long, Some(9000), dimtol);
    assert!(result.is_ok());
    assert_ne!(end, long.len() - TOLERANCE_NEXT.len());
}

#[test]
fn a_tolerance_followed_by_strings_reads_three_strings_and_a_u32() {
    let mut bytes = tolerance_body();
    bytes.extend([0; 6]);
    for _ in 0..3 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 4]);
    let body_end = bytes.len();
    bytes.extend(TOLERANCE_NEXT);
    let (result, end) = read_object(&bytes, Some(17000), dimtol);
    assert!(result.is_ok());
    assert_eq!(end, body_end);
}

/// A `moFeatureDimHandle_c` body in a file of `swVersion` `version`: 42 bytes, the middle bytes of the version,
/// the bytes before the i32 `-1`, six zero bytes and a null pointer.
fn feature_dimension_handle(version: u32) -> Vec<u8> {
    let mut bytes = vec![0x07; 42];
    if version < 11000 {
        bytes.extend([0; 14]);
    } else {
        bytes.extend([0xff; 16]);
        bytes.extend([0; 20]);
        bytes.extend([0; 2]);
    }
    bytes.extend([0x00, 0xff, 0xff, 0xff, 0xff]);
    bytes.extend([0; 6]);
    bytes.extend([0, 0]);
    bytes
}

#[test]
fn a_dimension_handle_before_11000_writes_fourteen_zero_bytes_after_its_first_42() {
    for version in [9000, 10000] {
        let bytes = feature_dimension_handle(version);
        let (result, end) = read_object(&bytes, Some(version), featdimhandle);
        assert!(result.is_ok(), "{version}");
        assert_eq!(end, bytes.len(), "{version}");
    }
}

#[test]
fn a_dimension_handle_below_5000_writes_two_zero_bytes_after_its_i32_minus_one() {
    let mut bytes = feature_dimension_handle(9000);
    let six_zeros = bytes.len() - 2 - 6;
    bytes.drain(six_zeros..six_zeros + 4);
    let (result, end) = read_object(&bytes, Some(4700), featdimhandle);
    assert!(result.is_ok());
    assert_eq!(end, bytes.len());
    let (later, _) = read_object(&bytes, Some(5000), featdimhandle);
    assert!(later.is_err());
    let (six_zeros, _) = read_object(&feature_dimension_handle(9000), Some(4700), featdimhandle);
    assert!(six_zeros.is_err());
}

#[test]
fn a_dimension_handle_from_11000_writes_sixteen_ff_bytes_after_its_first_42() {
    let bytes = feature_dimension_handle(11000);
    let (result, end) = read_object(&bytes, Some(11000), featdimhandle);
    assert!(result.is_ok());
    assert_eq!(end, bytes.len());
}

#[test]
fn a_dimension_handle_of_the_other_layout_stops() {
    let (before, _) = read_object(&feature_dimension_handle(11000), Some(10000), featdimhandle);
    assert!(matches!(before, Err(Stop::Bad(_))));
    let (after, _) = read_object(&feature_dimension_handle(10000), Some(11000), featdimhandle);
    assert!(matches!(after, Err(Stop::Bad(_))));
}

/// The placement block of a dimension that shows a back-referenced parameter: four empty `CString` values, 262 bytes,
/// an empty value, 40 bytes and an empty value.
fn feature_dimension_placement() -> Vec<u8> {
    let mut bytes = Vec::new();
    for _ in 0..4 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 262]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 40]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes
}

#[test]
fn a_class_tag_lookalike_before_the_placement_block_of_a_feature_dimension_takes_no_map_index() {
    let mut bytes = vec![0; 4];
    bytes.extend(7_u16.to_le_bytes());
    bytes.extend([0x11; 20]);
    bytes.extend(0x8001_u16.to_le_bytes());
    bytes.extend([0; 2]);
    bytes.extend([0x22; 20]);
    let placement = bytes.len();
    bytes.extend(feature_dimension_placement());
    let known = HashMap::from([(1, Arc::<str>::from("moNodeName_c"))]);
    read_with_classes(&bytes, known, 9, Some(10000), |reader| {
        assert!(ppdd(reader).is_ok());
        assert_eq!(reader.p, bytes.len());
        assert_eq!(reader.counter, 9);
        assert!(placement < reader.p);
    });
}

/// Runs `late_unit_words_end` over `bytes`.
fn late_end(bytes: &[u8]) -> Option<usize> {
    read_with(bytes, None, |reader| {
        super::super::dimension::late_unit_words_end(reader)
    })
}

/// `zeros` zero bytes, the three u16 `words`, ten zero bytes and an empty `CString`.
fn late_words(zeros: usize, words: [u16; 3]) -> Vec<u8> {
    let mut bytes = vec![0; zeros];
    for word in words {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0; 10]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes
}

#[test]
fn an_entity_handle_list_can_end_with_late_unit_words_before_the_strings() {
    for zeros in [0, 2, 56, 64] {
        let bytes = late_words(zeros, [1, 1, 1]);
        assert_eq!(late_end(&bytes), Some(zeros + 16), "{zeros}");
    }
}

#[test]
fn late_unit_words_are_non_zero_flags_within_the_reach() {
    assert_eq!(late_end(&late_words(4, [1, 0, 1])), None);
    assert_eq!(late_end(&late_words(4, [1, 17, 1])), None);
    assert_eq!(late_end(&late_words(66, [1, 1, 1])), None);
}
