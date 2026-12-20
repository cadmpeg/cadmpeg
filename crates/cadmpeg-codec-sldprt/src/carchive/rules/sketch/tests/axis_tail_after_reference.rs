// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::super::axis_tail_follows;
use crate::carchive::reader::Reader;

/// Eight zero bytes, the seven f64 `values` and the byte `end`.
fn tail(values: [f64; 7], end: u8) -> Vec<u8> {
    let mut bytes = vec![0; 8];
    for value in values {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(end);
    bytes.extend([0; 16]);
    bytes
}

fn follows(bytes: &[u8]) -> bool {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(19000));
    axis_tail_follows(&reader)
}

#[test]
fn an_axis_tail_is_eight_zero_bytes_seven_f64_and_a_zero_byte() {
    assert!(follows(&tail([0.01, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0], 0)));
    assert!(follows(&tail([0.01, 1.0, 2.0, 3.0, 1.0, 0.0, 0.0], 0)));
}

#[test]
fn a_tail_whose_direction_is_not_a_unit_vector_is_not_an_axis_tail() {
    assert!(!follows(&tail([0.01, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0], 0)));
}

#[test]
fn a_tail_with_a_nonzero_end_byte_or_a_nonfinite_value_is_not_an_axis_tail() {
    assert!(!follows(&tail([0.01, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0], 1)));
    assert!(!follows(&tail([f64::NAN, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0], 0)));
}

#[test]
fn eight_zero_bytes_that_no_values_follow_are_not_an_axis_tail() {
    assert!(!follows(&[0; 80]));
}

#[test]
fn a_settings_block_of_the_later_form_leads_with_six_zero_bytes() {
    let mut bytes = vec![0; 4];
    bytes.extend(vec![0; 6]);
    bytes.resize(4 + 82, 9);
    bytes[4..10].fill(0);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(20000));
    reader.p = 4;
    assert_eq!(super::super::settings_block_length(&reader), 82);
}
