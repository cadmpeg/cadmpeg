// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the lists of owned features and for the parts of a pattern.

use std::collections::BTreeMap;

use super::{instance_number, instance_places, mirror_seeds, owned_objects, pattern_seeds, Owned};
use crate::om::operation_record::OperationPayload;
use crate::om::pattern::tests::transform_lane;
use crate::om::pattern_payload_transform_lane;

const HOLDER: usize = 0x200;
const STATE: [u8; 15] = [2, 4, 4, 6, 2, 2, 1, 1, 0, 0, 1, 1, 0, 0, 1];

/// The lists of an operation that owns two inputs and one result.
fn lists() -> Vec<u8> {
    let input = |object: &[u8], number: u8| {
        [
            &[0x1e],
            object,
            &[0xff, 0x80, 0x00, 0x00, number],
            &STATE[..],
        ]
        .concat()
    };
    [
        &[0x33, 0x44][..],
        &[0xff; 9],
        &[0x01, 0x02, 0x80, 0x11, 0x00], // two lists of references
        &[0x01, 0x03],
        &input(&[0x00], 0x02),
        &input(&[0x86, 0x42], 0x03),
        &[0x01, 0x02, 0x1e, 0x43, 0x02],
        &STATE,
    ]
    .concat()
}

#[test]
fn the_lists_of_an_operation_name_what_it_owns() {
    assert_eq!(
        owned_objects(&lists(), HOLDER),
        Some(Owned {
            inputs: vec![HOLDER - 0x40, 0x642],
            results: vec![HOLDER + 3],
        })
    );
    let none = [&[0xff; 9][..], &[0x00; 5]].concat();
    assert_eq!(
        owned_objects(&none, HOLDER),
        Some(Owned {
            inputs: Vec::new(),
            results: Vec::new(),
        })
    );
}

#[test]
fn null_references_before_the_lists_do_not_hide_them() {
    let bytes = [&[0x33][..], &[0xff; 11], &[0x83, 0x3e], &lists()].concat();
    assert_eq!(
        owned_objects(&bytes, HOLDER),
        owned_objects(&lists(), HOLDER)
    );
    let longer = [&[0xff; 2][..], &lists()[2..]].concat();
    assert_eq!(
        owned_objects(&longer, HOLDER),
        owned_objects(&lists(), HOLDER)
    );
    let twice = [lists(), lists()].concat();
    assert_eq!(owned_objects(&twice, HOLDER), None);
}

#[test]
fn a_row_of_another_form_leaves_the_lists_unread() {
    let bytes = lists();
    for (at, value) in [(19, 0x81), (25, 0x10), (18, 0xff)] {
        let mut other = bytes.clone();
        other[at] = value;
        assert_eq!(owned_objects(&other, HOLDER), None, "{at}");
    }
    assert_eq!(owned_objects(&bytes[..bytes.len() - 1], HOLDER), None);
}

#[test]
fn the_head_of_a_pattern_lists_its_seeds() {
    let payload = [
        0x55, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x03, 0x86, 0x8d, 0x3f, 0x00,
    ];
    assert_eq!(
        pattern_seeds(&payload, HOLDER),
        Some(vec![0x68d, HOLDER - 1])
    );
    assert_eq!(pattern_seeds(&payload[..10], HOLDER), None);
}

#[test]
fn the_head_of_a_mirror_repeats_its_matching_seed_list() {
    let payload = [
        0x47, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x03, 0x86, 0x8d, 0x3f, 0x01, 0x03, 0x86, 0x8d,
        0x3f, 0x00,
    ];
    assert_eq!(
        mirror_seeds(&payload, HOLDER),
        Some(vec![0x68d, HOLDER - 1])
    );
    let mut mismatch = payload;
    mismatch[15] = 0x3e;
    assert_eq!(mirror_seeds(&mismatch, HOLDER), None);
    assert_eq!(mirror_seeds(&payload[..14], HOLDER), None);
}

#[test]
fn mirror_copies_require_one_owned_instance_feature() {
    let ops = [
        (0usize, "EXTRUDE"),
        (100, "Mirror Feature"),
        (200, "Instance Feature"),
        (300, "EXTRUDE"),
    ];
    let owned_bytes = |results: &[u8]| -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&[0xff; 9]);
        out.extend_from_slice(&[0x00, 0x00, 0x00]); // empty ref lists + inputs
        if results.is_empty() {
            out.extend_from_slice(&[0x00, 0x00]);
        } else {
            out.push(0x01);
            out.push(u8::try_from(results.len() + 1).unwrap());
            for &rel in results {
                out.push(0x1e);
                out.push(rel);
                out.push(0x02);
                out.extend_from_slice(&STATE);
            }
        }
        out
    };
    let seed_payload = owned_bytes(&[]);
    let mirror_payload = [
        &[
            0x47, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x02, 0x3f, 0x01, 0x02, 0x3f, 0x00,
        ][..],
        &owned_bytes(&[0x41]),
    ]
    .concat();
    let instance_payload = owned_bytes(&[0x41]);
    let copy_payload = owned_bytes(&[]);

    let payloads = [
        OperationPayload::new(&seed_payload, 0, ops[0].1).unwrap(),
        OperationPayload::new(&mirror_payload, 100, ops[1].1).unwrap(),
        OperationPayload::new(&instance_payload, 200, ops[2].1).unwrap(),
        OperationPayload::new(&copy_payload, 300, ops[3].1).unwrap(),
    ];
    let operations = [
        (0, payloads[0]),
        (100, payloads[1]),
        (200, payloads[2]),
        (300, payloads[3]),
    ];
    let history = super::History {
        operations: &operations,
        holders: vec![Some(0), Some(1), Some(2), Some(3)],
        places: BTreeMap::from([(0, 0), (1, 1), (2, 2), (3, 3)]),
        state_len: super::STATE_LEN,
    };
    let members = history.mirror_members(1).expect("mirror members");
    assert_eq!(members.seeds, vec![0]);
    let copies = members.copies.expect("mirror copies");
    assert_eq!(copies.originals, [0].into_iter().collect());
    assert_eq!(copies.members.len(), 1);
    assert_eq!(copies.members[0].place, [1, 0]);
    assert_eq!(copies.members[0].instances, [2].into_iter().collect());
    assert_eq!(copies.members[0].copies, [3].into_iter().collect());

    // If object 2 is not an Instance Feature, copies must stay None while seeds survive.
    let non_instance_payloads = [
        OperationPayload::new(&seed_payload, 0, "EXTRUDE").unwrap(),
        OperationPayload::new(&mirror_payload, 100, "Mirror Feature").unwrap(),
        OperationPayload::new(&instance_payload, 200, "EXTRUDE").unwrap(),
        OperationPayload::new(&copy_payload, 300, "EXTRUDE").unwrap(),
    ];
    let non_instance_ops = [
        (0, non_instance_payloads[0]),
        (100, non_instance_payloads[1]),
        (200, non_instance_payloads[2]),
        (300, non_instance_payloads[3]),
    ];
    let bad_history = super::History {
        operations: &non_instance_ops,
        holders: vec![Some(0), Some(1), Some(2), Some(3)],
        places: BTreeMap::from([(0, 0), (1, 1), (2, 2), (3, 3)]),
        state_len: super::STATE_LEN,
    };
    let bad_members = bad_history.mirror_members(1).expect("seeds still read");
    assert_eq!(bad_members.seeds, vec![0]);
    assert_eq!(bad_members.copies, None);
}

#[test]
fn detects_legacy_14_byte_owned_row_state() {
    let legacy_state: [u8; 14] = [3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 1, 0, 0];
    let multi_row_14 = [
        &[0xff; 9][..],
        &[0x00, 0x00, 0x00],
        &[0x01, 0x03],
        &[0x33, 0x41, 0x02],
        &legacy_state,
        &[0x33, 0x42, 0x03],
        &legacy_state,
        &[0x00; 8],
        &[0x0f],
    ]
    .concat();
    let multi_row_15 = [
        &[0xff; 9][..],
        &[0x00, 0x00, 0x00],
        &[0x01, 0x03],
        &[0x18, 0x41, 0x02],
        &STATE,
        &[0x18, 0x42, 0x03],
        &STATE,
        &[0x00; 8],
        &[0x0d],
    ]
    .concat();
    assert_eq!(
        super::owned_objects_with_len(&multi_row_14, HOLDER, super::STATE_LEN),
        None
    );
    assert_eq!(
        super::owned_objects_with_len(&multi_row_14, HOLDER, super::LEGACY_STATE_LEN),
        Some(Owned {
            inputs: Vec::new(),
            results: vec![HOLDER + 1, HOLDER + 2],
        })
    );
    let ops_14 = [(
        0,
        OperationPayload::new(&multi_row_14, 0, "Pattern Feature").unwrap(),
    )];
    assert_eq!(
        super::detect_state_len(&ops_14, &[Some(HOLDER)]),
        super::LEGACY_STATE_LEN
    );
    let ops_15 = [(
        0,
        OperationPayload::new(&multi_row_15, 0, "Pattern Feature").unwrap(),
    )];
    assert_eq!(
        super::detect_state_len(&ops_15, &[Some(HOLDER)]),
        super::STATE_LEN
    );
    let mixed = [ops_14[0], ops_15[0]];
    assert_eq!(
        super::detect_state_len(&mixed, &[Some(HOLDER), Some(HOLDER)]),
        super::STATE_LEN
    );
}

#[test]
fn the_rows_of_a_pattern_give_the_place_of_each_instance() {
    let row = |first: u8, second: u8, key: u8| {
        [
            0x47, 0x01, 0x01, 0x03, first, second, key, 0x00, 0x00, 0xff, 0x00, 0x00,
        ]
    };
    let rows = [row(2, 1, 1), row(1, 2, 4), row(2, 2, 5)].concat();
    assert_eq!(
        instance_places(&rows),
        Some(BTreeMap::from([(0, [1, 0]), (3, [0, 1]), (4, [1, 1])]))
    );
    assert_eq!(
        instance_places(&[row(2, 1, 1), row(3, 1, 1)].concat()),
        None
    );
}

#[test]
fn the_places_and_the_transform_lane_read_the_same_rows() {
    let payload = transform_lane(&[&[0x80, 0x80, 0x02, 0x81, 0x2c], &[0x02, 0x02, 0x05]]);
    let record = OperationPayload::new(&payload, 0, "Pattern Feature").unwrap();
    let lane = pattern_payload_transform_lane(record).unwrap();
    let rows = lane.rows.instances();
    assert_eq!(
        instance_places(&payload),
        Some(
            rows.iter()
                .map(|end| (end.instance.key(), end.instance.place()))
                .collect()
        )
    );
}

#[test]
fn an_instance_states_its_number() {
    let mut payload = vec![0x62, 0x00, 0x00, 0x01, 0x00];
    payload.extend_from_slice(&[0xff, 0x44, 0x86, 0x01, 0xff, 0xff, 0x00]);
    payload.extend_from_slice(&[0x01, 0x02, 0x63, 0x86, 0x43]);
    payload.extend_from_slice(&[0x01, 0x03, 0x41, 0x42, 0x00, 0x00, 0x00, 0x00]);
    payload.extend_from_slice(&[0x05, 0x02, 0x00]);
    payload.extend_from_slice(&[0xff; 9]);
    assert_eq!(instance_number(&payload, HOLDER), Some(4));
    payload.pop();
    assert_eq!(instance_number(&payload, HOLDER), None);
}
