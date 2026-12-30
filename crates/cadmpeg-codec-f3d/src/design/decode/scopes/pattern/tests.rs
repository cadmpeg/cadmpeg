// SPDX-License-Identifier: Apache-2.0

use crate::test_support::{indexed_header, push_marked_reference};

mod circular_axis_frame;
mod direction_entity;
mod distribution_blocks;
fn append_header(bytes: &mut Vec<u8>, record_index: u32) {
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(b"999");
    bytes.extend_from_slice(&record_index.to_le_bytes());
}
fn append_transform_record(bytes: &mut Vec<u8>, record_index: u32, translation: [f64; 3]) {
    append_header(bytes, record_index);
    for value in [
        1.0,
        0.0,
        0.0,
        translation[0],
        0.0,
        1.0,
        0.0,
        translation[1],
        0.0,
        0.0,
        1.0,
        translation[2],
        0.0,
        0.0,
        0.0,
        1.0,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

fn rectangular_pattern_direction_frame(selection_kind: u32, displacement: [f64; 3]) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"439", 20);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&selection_kind.to_le_bytes());
    for value in [-2.0, 1.0, 0.5].into_iter().chain(displacement) {
        bytes.extend_from_slice(&f64::to_le_bytes(value));
    }
    bytes.extend_from_slice(&[0; 16]);
    bytes.extend_from_slice(&8u32.to_le_bytes());
    for _ in 0..3 {
        bytes.extend_from_slice(&f64::to_le_bytes(-1.0));
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    push_marked_reference(&mut bytes, 23);
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    push_marked_reference(&mut bytes, 40);
    bytes.extend_from_slice(&0x0000_0004_0000_0000u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&245u32.to_le_bytes());
    bytes.extend_from_slice(&f64::to_le_bytes(1.5e-5));
    bytes.extend_from_slice(&245u32.to_le_bytes());
    push_marked_reference(&mut bytes, 22);
    bytes.push(1);
    bytes.extend_from_slice(&[0; 2]);
    push_marked_reference(&mut bytes, 21);
    bytes.push(0);
    push_marked_reference(&mut bytes, 10);
    assert_eq!(bytes.len(), 220);
    indexed_header(&mut bytes, *b"263", 20);
    bytes
}

/// `bytes` with a type GUID in each of the references at `references`.
fn typed_references(mut bytes: Vec<u8>, mut references: Vec<usize>) -> Vec<u8> {
    let mut type_guid = 36_u32.to_le_bytes().to_vec();
    type_guid.extend_from_slice(b"5A1BF548-241F-46FD-9FB5-E4B05126EB9D");
    references.sort_unstable();
    for at in references.into_iter().rev() {
        assert_eq!(bytes[at], 1, "reference at {at}");
        bytes.splice(at + 9..at + 9, type_guid.iter().copied());
    }
    bytes
}

#[test]
fn instance_records_state_a_typed_payload_reference() {
    const PAYLOAD_RECORD: u32 = 70;
    const INSTANCE: u32 = 71;
    for typed in [false, true] {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"440", INSTANCE);
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        if typed {
            crate::test_support::typed_local_reference(
                &mut bytes,
                u64::from(PAYLOAD_RECORD),
                "5A1BF548-241F-46FD-9FB5-E4B05126EB9D",
            );
        } else {
            push_marked_reference(&mut bytes, PAYLOAD_RECORD);
        }
        indexed_header(&mut bytes, *b"263", 99);
        let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
        assert!(
            super::instance_references_omit_only_the_seed(
                &bytes,
                &records,
                (PAYLOAD_RECORD, super::PayloadForm { older: true, typed },),
                &[INSTANCE],
                [2, 1],
            ),
            "typed: {typed}"
        );
    }
}

mod rectangular_direction_forms;
mod rectangular_instance_caps;
