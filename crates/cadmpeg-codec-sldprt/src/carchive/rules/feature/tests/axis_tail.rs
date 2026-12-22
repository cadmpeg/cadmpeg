//! Byte-level tests of the revolve axis tail.

use super::super::axis::axistail;
use super::super::M12345;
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

#[test]
fn a_two_handle_axis_block_can_hold_eight_zero_bytes_after_its_version() {
    // A scalar of 0.5 has four zero bytes first, so twelve zero bytes follow
    // the version.
    let values = [0.5_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut bytes = vec![1, 0, 0, 0, 0, 0, 0, 0];
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend(&M12345[..8]);
    bytes.extend([0; 4]);
    bytes.extend(11000_u32.to_le_bytes());
    bytes.extend([0; 8]);
    for value in values {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0);
    let end = bytes.len();
    bytes.extend([0xaa; 4]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    assert_eq!(
        axistail(&mut reader).unwrap(),
        V::List(values.map(V::from).to_vec())
    );
    assert_eq!(reader.p, end);
}

#[test]
fn an_axis_can_follow_the_last_four_zero_bytes_of_a_two_value_handle_block() {
    let mut bytes = M12345[..8].to_vec();
    bytes.extend([0; 4]);
    bytes.extend(11000_u32.to_le_bytes());
    bytes.extend([0; 12]);
    let start = bytes.len();
    bytes.extend([0; 4]);
    for value in [0.0755_f64, -0.05, 0.0213, 0.06, 0.0, 0.0, 1.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0);
    let end = bytes.len();
    bytes.extend([0, 0, 0]);
    let read = |bytes: &[u8]| {
        let arena = DecodeArena::new();
        let (ctx, _root) =
            DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let mut reader = Reader::new(&ctx, bytes, start, HashMap::new(), 0, Some(11000));
        axistail(&mut reader).map(|_| reader.p)
    };
    assert_eq!(read(&bytes), Ok(end));
    bytes[8] = 1;
    assert!(read(&bytes).is_err());
}
