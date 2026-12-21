//! Byte-level tests of a body mirror's face list.

use super::{face_count_at, face_list_tail_at};
use crate::test_support::carchive::{declaration, reader_over};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

const BLOCK: [u8; 10] = [0, 0, 1, 0, 0, 0, 1, 0, 0, 0];

fn check<T>(bytes: &[u8], read: impl FnOnce(&crate::carchive::reader::Reader<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    read(&reader_over(&ctx, bytes))
}

/// `zeros` zero bytes, `count` and a declaration of `class`.
fn head(zeros: usize, count: u32, class: &str) -> Vec<u8> {
    let mut bytes = vec![0; zeros];
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.extend(declaration(class));
    bytes
}

#[test]
fn a_mirror_face_list_opens_with_40_zero_bytes_a_count_and_a_face() {
    assert_eq!(check(&head(40, 4, "moCompFace_c"), face_count_at), Some(4));
    assert_eq!(check(&head(36, 4, "moCompFace_c"), face_count_at), None);
    assert_eq!(check(&head(40, 0, "moCompFace_c"), face_count_at), None);
    assert_eq!(check(&head(40, 65, "moCompFace_c"), face_count_at), None);
    assert_eq!(check(&head(40, 4, "moCompEdge_c"), face_count_at), None);
}

#[test]
fn a_mirror_face_list_ends_with_18_zero_bytes_before_the_body_block() {
    let tail = |zeros: usize| [vec![0; zeros], BLOCK.to_vec()].concat();
    assert!(check(&tail(18), |r| face_list_tail_at(r, &BLOCK)));
    assert!(!check(&tail(16), |r| face_list_tail_at(r, &BLOCK)));
}
