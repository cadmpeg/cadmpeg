// SPDX-License-Identifier: Apache-2.0
//! Emitted attribute dictionary record tests.

use super::integer_lists;
use crate::test_support::emitted_records::append_definition;
use crate::test_support::emitted_records::append_list_instance;

/// The face identity family named by the test data.
const FACE_ID: &str = "FACE_ID_2001";

fn stream(payload: &[u32], face_attr: u16) -> Vec<u8> {
    let mut out = Vec::new();
    append_definition(&mut out, FACE_ID, 15, 16);
    append_list_instance(&mut out, payload, face_attr, 300);
    out
}

#[test]
fn parasolid_attribute_values_decode_a_five_value_list() {
    let bytes = stream(&[74, 75, 1_390_698_820, 0, 3], 333);
    assert_eq!(integer_lists(&bytes).get(&300).map(Vec::len), Some(5));
}

#[test]
fn unsupported_and_truncated_integer_lists_are_not_candidates() {
    let mut body = Vec::new();
    body.extend([0x00, 0x52]);
    body.extend(2_u32.to_be_bytes());
    body.extend(300_u16.to_be_bytes());
    body.extend(1_u32.to_be_bytes());
    body.extend(2_u32.to_be_bytes());
    body.extend([0x00, 0x52]);
    body.extend(5_u32.to_be_bytes());
    body.extend(301_u16.to_be_bytes());
    body.extend(1_u32.to_be_bytes());
    assert!(integer_lists(&body).is_empty());
}

#[test]
fn conflicting_integer_list_identity_is_withheld() {
    let mut body = Vec::new();
    for value in [2_u32, 3] {
        body.extend([0x00, 0x52]);
        body.extend(1_u32.to_be_bytes());
        body.extend(300_u16.to_be_bytes());
        body.extend(value.to_be_bytes());
    }
    assert!(!integer_lists(&body).contains_key(&300));
}
