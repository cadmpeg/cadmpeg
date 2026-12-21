//! Byte-level tests of an in-place mark record's GUID pairs.

use super::pairs_end;
use crate::test_support::carchive::{declaration, put_u32, reader_over};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// The lists word `pairs`, that many identifiers each with a two-character GUID, `zeros` zero
/// bytes and a declared object; returns the bytes and the offset of the object.
fn pairs(pairs: u32, zeros: usize) -> (Vec<u8>, usize) {
    let mut bytes = Vec::new();
    put_u32(&mut bytes, pairs);
    for id in 0..pairs {
        put_u32(&mut bytes, 0x71 + id);
        bytes.extend([0xff, 0xfe, 0xff, 2, b'A', 0, b'B', 0]);
    }
    bytes.extend(vec![0; zeros]);
    let at = bytes.len();
    bytes.extend(declaration("moEndSpec_c"));
    (bytes, at)
}

fn end_of(bytes: &[u8]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    pairs_end(&reader_over(&ctx, bytes), 0)
}

#[test]
fn an_in_place_mark_record_can_write_several_guid_pairs() {
    for n in [1, 2, 8] {
        let (bytes, at) = pairs(n, 14);
        assert_eq!(end_of(&bytes), Some(at), "{n}");
    }
    assert_eq!(end_of(&pairs(0, 14).0), None);
    assert_eq!(end_of(&pairs(9, 14).0), None);
    assert_eq!(end_of(&pairs(2, 12).0), None);
}
