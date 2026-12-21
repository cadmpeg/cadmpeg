//! Byte-level tests of a feature block's short head.

use super::lead;
use crate::test_support::carchive::{named_feature_object, reader_over};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// `zeros` zero bytes, u32 `1`, four zero bytes, the fixed bytes and the tail record of a block.
fn head(zeros: usize) -> Vec<u8> {
    let object = named_feature_object(false, false);
    let tail = object
        .windows(7)
        .position(|w| w == [0xff, 0xfe, 0xff, 0x00, 0x00, 0xff, 0xff])
        .expect("tail record");
    let mut bytes = vec![0; zeros];
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(&object[tail - 35..]);
    bytes
}

fn lead_of(bytes: &[u8]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    lead(&reader_over(&ctx, bytes), 35).expect("search")
}

#[test]
fn a_block_short_head_can_stand_after_four_zero_bytes() {
    assert_eq!(lead_of(&head(0)), Some(0));
    assert_eq!(lead_of(&head(4)), Some(4));
    assert_eq!(lead_of(&head(2)), None);
}
