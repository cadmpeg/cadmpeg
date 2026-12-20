// SPDX-License-Identifier: Apache-2.0
//! Emitted attribute dictionary record tests.

use super::integer_lists;

/// The face identity family named by the test data.
const FACE_ID: &str = "FACE_ID_2001";

fn append_definition(out: &mut Vec<u8>, family: &str, name_node: u16, definition: u16) {
    out.extend([0x00, 0x4f]);
    out.extend(
        u32::try_from(family.len())
            .expect("family length fits u32")
            .to_be_bytes(),
    );
    out.extend(name_node.to_be_bytes());
    out.extend(family.as_bytes());
    out.extend([0x00, 0x50]);
    let fields: &[u8] = if family == FACE_ID {
        &[9, 9, 1, 1]
    } else {
        &[9, 1]
    };
    out.extend(
        u32::try_from(fields.len())
            .expect("field count")
            .to_be_bytes(),
    );
    out.extend(definition.to_be_bytes());
    out.extend(1_u16.to_be_bytes());
    out.extend(name_node.to_be_bytes());
    out.extend(9000_u32.to_be_bytes());
    out.extend([0; 8]);
    out.extend(1_u16.to_be_bytes());
    out.extend([0; 14]);
    out.extend(fields);
}

fn stream_with_list_node(payload: &[u32], face_attr: u16, list_node: u16) -> Vec<u8> {
    let mut out = Vec::new();
    append_definition(&mut out, FACE_ID, 15, 16);
    out.extend([0x00, 0x52]);
    out.extend(
        u32::try_from(payload.len())
            .expect("payload length fits u32")
            .to_be_bytes(),
    );
    out.extend(list_node.to_be_bytes());
    for value in payload {
        out.extend(value.to_be_bytes());
    }
    out.extend([0x00, 0x51]);
    out.extend(4_u32.to_be_bytes());
    out.extend(301_u16.to_be_bytes());
    out.extend(0_u16.to_be_bytes());
    out.extend(302_u16.to_be_bytes());
    out.extend(16_u16.to_be_bytes());
    out.extend(face_attr.to_be_bytes());
    for value in [1_u16, 1, 1, 1, 1, 1, list_node, 1] {
        out.extend(value.to_be_bytes());
    }
    out
}

fn stream(payload: &[u32], face_attr: u16) -> Vec<u8> {
    stream_with_list_node(payload, face_attr, 300)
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
