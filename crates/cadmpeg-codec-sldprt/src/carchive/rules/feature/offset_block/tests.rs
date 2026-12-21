//! Byte-level tests of the extrusion end block with an offset and three words.

use super::{offset_block_at, LEN};
use crate::test_support::carchive::{declaration, put_f64s, reader_over};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

fn block(offset: f64, word: u8) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0, 0, 1, 0, 0];
    put_f64s(&mut bytes, &[offset]);
    bytes.extend([0; 48]);
    bytes.extend([1, 0, 0, 0, 1, 0, 0, 0, word, 0, 0, 0]);
    bytes.extend(declaration("moFromEndSpec_c"));
    bytes
}

fn at(bytes: &[u8]) -> bool {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    offset_block_at(&reader_over(&ctx, bytes))
}

#[test]
fn an_extrusion_end_block_can_hold_an_offset_and_three_words() {
    assert_eq!(LEN, 76);
    assert!(at(&block(0.003, 1)));
    assert!(!at(&block(0.0, 1)));
    assert!(!at(&block(0.003, 0)));
}
