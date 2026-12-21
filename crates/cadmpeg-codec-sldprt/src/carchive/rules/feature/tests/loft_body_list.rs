//! A loft's body head that lists bodies after its u32 `1`.

use crate::carchive::rules::feature::loft::{body_list_head_at, head_bodies, BODY_LIST_HEAD_ZEROS};
use crate::test_support::carchive::{inline_declaration, put_u32, reader_over};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// A `moSingleBendData_c` declaration and object, standing in for a body.
fn body() -> Vec<u8> {
    let mut bytes = inline_declaration("moSingleBendData_c");
    bytes.extend((-1.0_f64).to_le_bytes());
    put_u32(&mut bytes, 1);
    bytes
}

/// Ten zero bytes, u32 `1`, u32 `1`, u16 `2`, a body, a selector of one identifier and a body.
fn head() -> Vec<u8> {
    let mut bytes = vec![0; BODY_LIST_HEAD_ZEROS];
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 1);
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend(body());
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0x6b);
    bytes.extend([0; 12]);
    bytes.extend(body());
    bytes
}

#[test]
fn a_body_list_head_reads_its_bodies_and_the_selector_between_them() {
    let bytes = head();
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    assert!(body_list_head_at(&reader, 0));
    reader.p = BODY_LIST_HEAD_ZEROS + 4;
    let bodies = head_bodies(&mut reader).expect("bodies");
    assert_eq!(bodies.as_list().map(<[_]>::len), Some(2));
    assert_eq!(reader.p, bytes.len());
}

#[test]
fn a_body_list_head_needs_both_words_and_a_body() {
    let mut bytes = head();
    bytes[BODY_LIST_HEAD_ZEROS + 4] = 0;
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    assert!(!body_list_head_at(&reader_over(&ctx, &bytes), 0));
    let mut bytes = head();
    bytes[BODY_LIST_HEAD_ZEROS + 10] = 0;
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    assert!(!body_list_head_at(&reader_over(&ctx, &bytes), 0));
}
