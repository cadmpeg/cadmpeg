//! Byte-level tests of the flagged frame.

use super::{frame, frame_end};
use crate::carchive::reader::V;
use crate::test_support::carchive::read_with;

/// A frame with flag byte `flag`, `count` numbers and scale `scale`, between
/// two other bytes.
fn framed(flag: u8, count: usize, scale: f64) -> Vec<u8> {
    let mut bytes = vec![0xaa, flag];
    bytes.extend([0.25_f64.to_le_bytes()].repeat(count).concat());
    bytes.extend(scale.to_le_bytes());
    bytes.push(0xbb);
    bytes
}

#[test]
fn a_frame_holds_twelve_or_three_numbers_and_a_unit_scale() {
    for (flag, count) in [(0, 3), (1, 12)] {
        let bytes = framed(flag, count, 1.0);
        read_with(&bytes, None, |reader| {
            assert_eq!(frame_end(reader, 1), Some(bytes.len() - 1));
            reader.p = 1;
            let values = frame(reader, "test frame").expect("a frame");
            assert_eq!(values, vec![V::F(0.25); count]);
            assert_eq!(reader.p, bytes.len() - 1);
        });
    }
}

#[test]
fn another_flag_or_scale_is_no_frame() {
    for bytes in [framed(2, 12, 1.0), framed(0, 3, 2.0), framed(1, 3, 1.0)] {
        read_with(&bytes, None, |reader| {
            assert_eq!(frame_end(reader, 1), None);
            reader.p = 1;
            assert!(frame(reader, "test frame").is_err());
        });
    }
}
