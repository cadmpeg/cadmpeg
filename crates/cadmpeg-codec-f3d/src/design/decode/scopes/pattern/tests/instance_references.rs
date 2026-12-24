// SPDX-License-Identifier: Apache-2.0
//! The instance references of a rectangular-pattern payload.

use super::{distribution_inputs, distribution_payload, push_marked_reference};
use crate::test_support::indexed_header;

/// Record index of the first instance record.
const FIRST_INSTANCE: u32 = 200;
/// Record index of `distribution_payload`.
const PAYLOAD: u32 = 77;

/// `distribution_payload` with its first `count` instance references.
pub(super) fn payload_with_references(count: u32, distance_type: u8) -> Vec<u8> {
    const COUNT_AT: usize = 195;
    const REFERENCE_LEN: usize = 11;
    const STORED: usize = 15;
    let mut bytes = distribution_payload(0, None, distance_type);
    bytes[COUNT_AT..COUNT_AT + 4].copy_from_slice(&count.to_le_bytes());
    let references = COUNT_AT + 4;
    let kept = usize::try_from(count).unwrap() * REFERENCE_LEN;
    bytes.drain(references + kept..references + STORED * REFERENCE_LEN);
    bytes
}

/// The keys of the 5 by 3 grid without the seed.
fn keys_without_seed() -> Vec<u32> {
    (0..3)
        .flat_map(|v| (0..5).map(move |u| (u + v + 1) * (u + v + 2) / 2 - v))
        .skip(1)
        .collect()
}

/// A payload that references one instance record for each of `keys`.
fn payload_with_instances(keys: &[u32], payload: u32) -> Vec<u8> {
    let mut bytes = payload_with_references(u32::try_from(keys.len()).unwrap(), 1);
    for (record_index, key) in (FIRST_INSTANCE..).zip(keys) {
        indexed_header(&mut bytes, *b"291", record_index);
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&key.to_le_bytes());
        push_marked_reference(&mut bytes, payload);
    }
    indexed_header(&mut bytes, *b"307", 98);
    bytes
}

#[test]
fn a_payload_can_omit_the_reference_of_the_seed_instance() {
    let (scope, construction, direction) = distribution_inputs();
    let parse = |bytes: &[u8]| {
        super::super::exact_rectangular_pattern_distribution(
            bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(bytes),
            &scope,
            &construction,
            &[direction],
            &crate::design::decode::meta::StreamTypes::default(),
        )
    };
    let keys = keys_without_seed();
    assert_eq!(keys.len(), 14);
    let bytes = payload_with_instances(&keys, PAYLOAD);
    let distribution = parse(&bytes).expect("a payload without the seed reference");
    assert!(distribution.total_extent.value);

    // The seed, a repeated key, a position past direction one's count, a
    // position past direction two's count, and key zero.
    for key in [1, keys[1], 21, 7, 0] {
        let mut other = keys.clone();
        other[0] = key;
        assert!(
            parse(&payload_with_instances(&other, PAYLOAD)).is_none(),
            "key {key}"
        );
    }
    assert!(parse(&payload_with_instances(&keys[1..], PAYLOAD)).is_none());
    assert!(parse(&payload_with_instances(&keys, PAYLOAD + 1)).is_none());
    // No instance record states the keys.
    assert!(parse(&payload_with_references(14, 1)).is_none());

    let last_record = bytes.len() - 11 - 36;
    let mut nonzero = bytes.clone();
    nonzero[last_record + 11] = 1;
    assert!(parse(&nonzero).is_none());
    let mut longer = bytes;
    longer.insert(last_record + 36, 0);
    assert!(parse(&longer).is_none());
}

#[test]
fn a_grid_of_the_seed_alone_has_no_omitted_seed_reference() {
    let records = crate::design::test_support::indexed_record_offsets_for_test(&[]);
    assert!(!super::super::instance_references_omit_only_the_seed(
        &[],
        &records,
        PAYLOAD,
        &[],
        [1, 1]
    ));
}
