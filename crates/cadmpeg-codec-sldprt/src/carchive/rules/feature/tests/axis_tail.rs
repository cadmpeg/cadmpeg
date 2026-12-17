//! Byte-level tests of the revolve axis tail.

use super::super::axis::axistail;
use crate::carchive::reader::{Reader, V};
use crate::test_support::carchive::axis_tail;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

#[test]
fn a_version_15000_axis_tail_holds_seven_f64_after_twenty_zero_bytes() {
    let (bytes, start) = axis_tail(15000);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, start, HashMap::new(), 0, None);
    let V::List(values) = axistail(&mut reader).expect("the tail reads") else {
        panic!("seven f64");
    };
    assert_eq!(
        values,
        [0.005, 0.0375, 0.0025, 0.0, 0.0, -1.0, 0.0].map(V::from)
    );
    assert_eq!(reader.p, start + 57);
    let (other, start) = axis_tail(16000);
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&other, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &other, start, HashMap::new(), 0, None);
    assert!(axistail(&mut reader).is_err());
}

#[test]
fn an_axis_tail_ends_at_the_next_object_after_its_handle_block() {
    let values = [1.0_f64, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let mut bytes = vec![0; 20];
    let start = bytes.len();
    for value in values {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0);
    let end = bytes.len();
    bytes.extend(super::LIST);
    bytes.extend([0; 2]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, start, HashMap::new(), 0, None);
    assert_eq!(
        axistail(&mut reader).unwrap(),
        V::List(values.map(V::from).to_vec())
    );
    assert_eq!(reader.p, end);
}

#[test]
fn an_object_after_an_axis_tail_does_not_validate_an_invalid_direction() {
    let mut bytes = vec![0; 20];
    let start = bytes.len();
    for value in [1.0_f64, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0);
    bytes.extend(super::LIST);
    bytes.extend([0; 2]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let reader = Reader::new(&ctx, &bytes, start, HashMap::new(), 0, None);
    assert!(!super::super::axis::framed_axis_tail(&reader));
}
