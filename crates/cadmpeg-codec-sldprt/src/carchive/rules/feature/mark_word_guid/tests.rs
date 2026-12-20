//! Byte-level tests of a mark record's word and GUID form.

use super::{word_guid_at, WORD_GUID_LEAD};
use crate::test_support::carchive::reader_over;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// u16 `0`, `word`, `zeros` zero bytes and an empty GUID `CString`.
fn form(word: u32, zeros: usize) -> Vec<u8> {
    let mut bytes = vec![0, 0];
    bytes.extend_from_slice(&word.to_le_bytes());
    bytes.extend(vec![0; zeros]);
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0]);
    bytes
}

fn word_of(bytes: &[u8]) -> Option<u32> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    word_guid_at(&reader_over(&ctx, bytes), 0)
}

#[test]
fn a_mark_record_can_write_a_word_and_ten_zero_bytes_before_its_guid() {
    assert_eq!(WORD_GUID_LEAD, 16);
    assert_eq!(word_of(&form(7000, 10)), Some(7000));
    assert_eq!(word_of(&form(7000, 8)), None);
    let mut bytes = form(7000, 10);
    bytes[0] = 1;
    assert_eq!(word_of(&bytes), None);
}
