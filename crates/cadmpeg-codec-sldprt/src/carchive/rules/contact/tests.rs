//! Byte-level tests of the contact rules.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::test_support::carchive::{put_f64s, put_u32, reader_over};

#[test]
fn a_face_selection_with_three_runs_can_hold_a_minus_one_before_its_box() {
    let mut bytes = vec![0; 10];
    put_u32(&mut bytes, 0x65);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, u32::MAX);
    put_u32(&mut bytes, 0);
    for _ in 0..3 {
        put_u32(&mut bytes, 0xffff_cfc7);
    }
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 16000);
    bytes.extend_from_slice(&[0; 12]);
    put_u32(&mut bytes, u32::MAX);
    put_f64s(&mut bytes, &[-1.0, 1.0, 1.0, -1.0]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0x11d8);
    put_u32(&mut bytes, 0x31);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    let tail = super::face_selection_tail(&mut reader).expect("selection tail");
    assert_eq!(
        tail.get("id"),
        &super::super::super::reader::V::from(0x65_u32)
    );
    assert_eq!(reader.p, bytes.len());
}

#[test]
fn a_curve_contact_value_block_ends_at_the_next_object() {
    let mut bytes = vec![0; 20];
    put_f64s(&mut bytes, &[1.0]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, u32::MAX);
    put_u32(&mut bytes, 2);
    put_f64s(&mut bytes, &[-1.0]);
    let end = bytes.len();
    bytes.extend_from_slice(&crate::test_support::carchive::inline_declaration("moX_c"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = reader_over(&ctx, &bytes);
    assert_eq!(super::curve_contact_block_end(&reader), Some(end));
}

#[test]
fn a_long_face_selection_tail_is_found_by_its_zero_bytes_and_minus_12345_run() {
    let tail = |zeros: usize| {
        let mut bytes = vec![0; zeros];
        put_u32(&mut bytes, 0x65);
        put_u32(&mut bytes, 0);
        put_u32(&mut bytes, u32::MAX);
        put_u32(&mut bytes, 0);
        for _ in 0..3 {
            put_u32(&mut bytes, 0xffff_cfc7);
        }
        bytes.extend_from_slice(&[0; 24]);
        bytes
    };
    let follows = |bytes: &[u8]| {
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        super::selection_tail_follows(&reader_over(&ctx, bytes))
    };
    assert!(follows(&tail(10)));
    assert!(!follows(&tail(8)));
    assert!(!follows(&[0; 64]));
}
