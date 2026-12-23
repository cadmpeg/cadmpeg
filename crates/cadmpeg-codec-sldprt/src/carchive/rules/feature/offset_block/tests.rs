//! Byte-level tests of the extrusion end block with an offset and three words.

use super::{offset_block_at, LEN};
use crate::test_support::carchive::read_with;
use crate::test_support::carchive::{declaration, put_f64s};

fn block(offset: f64, word: u8) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0, 0, 1, 0, 0];
    put_f64s(&mut bytes, &[offset]);
    bytes.extend([0; 48]);
    bytes.extend([1, 0, 0, 0, 1, 0, 0, 0, word, 0, 0, 0]);
    bytes.extend(declaration("moFromEndSpec_c"));
    bytes
}

fn at(bytes: &[u8]) -> bool {
    read_with(bytes, None, |reader| offset_block_at(reader))
}

#[test]
fn an_extrusion_end_block_can_hold_an_offset_and_three_words() {
    assert_eq!(LEN, 76);
    assert!(at(&block(0.003, 1)));
    assert!(!at(&block(0.0, 1)));
    assert!(!at(&block(0.003, 0)));
}
