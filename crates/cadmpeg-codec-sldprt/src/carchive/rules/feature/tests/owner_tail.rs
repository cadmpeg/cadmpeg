//! Byte-level tests of where a child's framed block meets its owner's block tail.

use crate::carchive::reader::Reader;
use crate::carchive::rules::feature::owner_block_tail;
use crate::test_support::carchive::{named_feature_object, reader_over};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// The tail record of a feature block, from the block's fixed bytes on: the 35 fixed bytes and
/// what `named_feature_object` writes after them.
fn fixed_and_tail() -> Vec<u8> {
    let object = named_feature_object(false, false);
    let tail = object
        .windows(7)
        .position(|w| w == [0xff, 0xfe, 0xff, 0x00, 0x00, 0xff, 0xff])
        .expect("tail record");
    object[tail - 35..].to_vec()
}

fn owner_tail(bytes: &[u8]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader: Reader<'_> = reader_over(&ctx, bytes);
    owner_block_tail(&reader, "moSMMiteredFlange_c", 64).expect("search")
}

#[test]
fn an_owner_block_tail_can_follow_u32_one_and_four_zero_bytes() {
    let mut bytes = vec![0xaa; 6];
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(fixed_and_tail());
    assert_eq!(owner_tail(&bytes), Some(6));
    let mut bytes = vec![0xaa; 6];
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 9]);
    bytes.extend(fixed_and_tail());
    assert_eq!(owner_tail(&bytes), None);
}
