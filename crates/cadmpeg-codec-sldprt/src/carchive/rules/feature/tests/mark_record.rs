//! The zero form of a `moPMarkRecord_c` and its closing zero bytes.

use super::LIST;
use crate::test_support::carchive::read_object;

/// A `moPMarkRecord_c` body of the zero form with no identifier, entry or GUID: a u32, the zero flag word, twelve
/// bytes whose last eight are zero, two empty identifier lists, the lists word, the identifier, the entry count, the
/// GUID count and `close` zero bytes; then a declared `suObList`.
fn empty_zero_pmark(close: usize) -> Vec<u8> {
    let mut bytes = 0x20_u32.to_le_bytes().to_vec();
    bytes.extend([0; 4]);
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([0; 8 + 16 + 16]);
    bytes.extend(vec![0; close]);
    bytes.extend(LIST);
    bytes
}

#[test]
fn a_zero_form_mark_record_below_7000_closes_with_ten_zero_bytes() {
    let bytes = empty_zero_pmark(10);
    let end = bytes.len() - LIST.len();
    for version in [4700, 5000, 6000] {
        let (result, at) = read_object(&bytes, Some(version), super::super::pmark);
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, end, "{version}");
    }
    let (result, _) = read_object(&bytes, Some(7000), super::super::pmark);
    assert!(result.is_err());
    let bytes = empty_zero_pmark(14);
    let (result, at) = read_object(&bytes, Some(7000), super::super::pmark);
    assert!(result.is_ok());
    assert_eq!(at, bytes.len() - LIST.len());
}

#[test]
fn a_zero_form_mark_record_below_7000_takes_the_later_close_where_ten_end_at_no_object() {
    let bytes = empty_zero_pmark(14);
    let end = bytes.len() - LIST.len();
    for version in [4700, 5000, 6000] {
        let (result, at) = read_object(&bytes, Some(version), super::super::pmark);
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, end, "{version}");
    }
}

#[test]
fn a_zero_form_mark_record_close_is_the_ten_or_the_fourteen_zero_bytes_and_no_more() {
    // The close holds the ten zero bytes of the short form, or the fourteen of the later form. A
    // further zero byte of a longer run belongs to the object that holds the record.
    for close in [11, 12, 13] {
        let bytes = empty_zero_pmark(close);
        let (result, at) = read_object(&bytes, Some(5000), super::super::pmark);
        assert!(result.is_ok(), "{close}");
        assert_eq!(at, bytes.len() - LIST.len() - (close - 10), "{close}");
    }
    for close in [15, 16] {
        let bytes = empty_zero_pmark(close);
        let (result, at) = read_object(&bytes, Some(15000), super::super::pmark);
        assert!(result.is_ok(), "{close}");
        assert_eq!(at, bytes.len() - LIST.len() - (close - 14), "{close}");
    }
}
