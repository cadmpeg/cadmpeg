// SPDX-License-Identifier: Apache-2.0
//! The zero run of a pattern distribution block, which has eight or four bytes.

use super::super::{
    distribution_blocks, exact_circular_pattern_payload, exact_rectangular_pattern_distribution,
    PayloadForm,
};
use super::rectangular_instance_caps::rectangular_instance_fixture;
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::test_support::{indexed_header, push_marked_reference};

const CURRENT: PayloadForm = PayloadForm {
    older: false,
    typed: false,
};
/// The length of the payload before the body count.
const BEFORE: usize = 44;
const REFERENCE_LEN: usize = 11;
const COUNT_LEN: usize = 4;
/// The index of a payload record that no scope names.
const PAYLOAD: u32 = 70;
/// A record of the reference table of the fixture scope.
const SEED_GROUP: u32 = 110;

/// A block from its body count on, with one entry. `controls` are the Compute
/// option, the seed kind, and the sentinel.
fn push_block(
    bytes: &mut Vec<u8>,
    bodies: u32,
    zero_run: usize,
    controls: [u32; 3],
    total: u8,
    instances: u32,
) {
    bytes.extend_from_slice(&bodies.to_le_bytes());
    for body in 0..bodies {
        push_marked_reference(bytes, 40 + body);
    }
    bytes.extend(std::iter::repeat_n(0, zero_run));
    for value in controls {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(total);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[7; 16]);
    bytes.extend_from_slice(&instances.to_le_bytes());
    for instance in 0..instances {
        push_marked_reference(bytes, 60 + instance);
    }
}

/// The payload suffix with one suppressed instance, and the next record.
fn push_suffix(bytes: &mut Vec<u8>, count_owner: u32, scope: u32, suppressed: u32) {
    for record in [count_owner, scope, SEED_GROUP] {
        push_marked_reference(bytes, record);
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&suppressed.to_le_bytes());
    indexed_header(bytes, *b"263", 99);
}

/// The number of blocks that a lone block with one body reference states.
fn readings(zero_run: usize, controls: [u32; 3]) -> usize {
    let mut bytes = vec![9; BEFORE];
    push_block(&mut bytes, 1, zero_run, controls, 0, 2);
    distribution_blocks(&bytes, BEFORE + REFERENCE_LEN, CURRENT).count()
}

#[test]
fn a_block_reads_once_with_either_zero_run() {
    for zero_run in [4, 8] {
        for option in 0..=2 {
            for seed_kind in 0..=2 {
                for total in [0, 1] {
                    let mut bytes = vec![9; BEFORE];
                    push_block(
                        &mut bytes,
                        1,
                        zero_run,
                        [option, seed_kind, u32::MAX],
                        total,
                        2,
                    );
                    let at = BEFORE + REFERENCE_LEN;
                    let read = distribution_blocks(&bytes, at, CURRENT)
                        .map(|block| {
                            (
                                block.compute_option.value,
                                block.compute_option.offset,
                                block.seed_kind.value,
                                block.total_extent.value,
                                block.instances,
                                block.tail,
                            )
                        })
                        .collect::<Vec<_>>();
                    let option_at = u64::try_from(at + COUNT_LEN + zero_run).expect("offset");
                    assert_eq!(
                        read,
                        [(option, option_at, seed_kind, total == 1, 2, bytes.len())],
                        "{zero_run}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_block_with_another_zero_run_does_not_read() {
    for zero_run in [0, 3, 5, 7, 9, 12] {
        assert_eq!(readings(zero_run, [1, 1, u32::MAX]), 0, "{zero_run}");
    }
}

#[test]
fn a_block_without_its_sentinel_does_not_read() {
    for zero_run in [4, 8] {
        assert_eq!(readings(zero_run, [1, 1, u32::MAX]), 1, "{zero_run}");
        for sentinel in [0, 1, u32::MAX - 1] {
            assert_eq!(readings(zero_run, [1, 1, sentinel]), 0, "{zero_run}");
        }
    }
}

#[test]
fn a_rectangular_pattern_reads_both_zero_runs_after_either_leading_form() {
    let (_, _, scope, construction) = rectangular_instance_fixture();
    let [u_count, v_count, u_distance, v_distance] = construction.owner_record_indices;
    for v_direction in [false, true] {
        for bodies in [0, 1, 2] {
            for zero_run in [4, 8] {
                let mut bytes = Vec::new();
                indexed_header(&mut bytes, *b"440", PAYLOAD);
                bytes.extend_from_slice(&[0; 8]);
                bytes.push(1);
                bytes.extend_from_slice(&2_u32.to_le_bytes());
                push_marked_reference(&mut bytes, u_count);
                bytes.extend_from_slice(&[0; 4]);
                push_marked_reference(&mut bytes, v_count);
                bytes.extend_from_slice(&[0; 9]);
                bytes.extend_from_slice(&u32::MAX.to_le_bytes());
                bytes.extend_from_slice(&[0; 24]);
                push_marked_reference(&mut bytes, u_distance);
                push_marked_reference(&mut bytes, v_distance);
                bytes.extend_from_slice(&[1, 0]);
                push_marked_reference(&mut bytes, v_count);
                push_marked_reference(&mut bytes, 130);
                if v_direction {
                    push_marked_reference(&mut bytes, 140);
                } else {
                    bytes.push(0);
                }
                push_block(&mut bytes, bodies, zero_run, [2, 1, u32::MAX], 1, 3);
                push_suffix(&mut bytes, u_count, scope.record_index, 3);
                let case = (v_direction, bodies, zero_run);
                let read = exact_rectangular_pattern_distribution(
                    &bytes,
                    &indexed_record_offsets_for_test(&bytes),
                    &scope,
                    &construction,
                    &[],
                    &crate::design::decode::meta::StreamTypes::default(),
                )
                .unwrap_or_else(|| panic!("{case:?}"));
                assert_eq!(read.record_index, PAYLOAD, "{case:?}");
                assert_eq!(read.compute_option.value, 2, "{case:?}");
                assert_eq!(read.seed_kind.value, 1, "{case:?}");
                assert_eq!(read.body_references.value, bodies, "{case:?}");
                assert!(read.total_extent.value, "{case:?}");
                assert!(read.symmetric.value, "{case:?}");
                assert!(!read.symmetric_two.value, "{case:?}");
                assert_eq!(read.suppressed.value, [3], "{case:?}");
            }
        }
    }
}

#[test]
fn a_circular_pattern_reads_both_zero_runs() {
    const COUNT_OWNER: u32 = 50;
    const ANGLE_OWNER: u32 = 51;
    const AXIS: u32 = 130;
    let (_, _, scope, _) = rectangular_instance_fixture();
    for bodies in [0, 1, 2] {
        for zero_run in [4, 8] {
            let mut bytes = Vec::new();
            indexed_header(&mut bytes, *b"440", PAYLOAD);
            bytes.extend_from_slice(&[0; 10]);
            bytes.push(1);
            push_marked_reference(&mut bytes, ANGLE_OWNER);
            push_marked_reference(&mut bytes, AXIS);
            push_block(&mut bytes, bodies, zero_run, [1, 2, u32::MAX], 1, 4);
            push_suffix(&mut bytes, COUNT_OWNER, scope.record_index, 3);
            let case = (bodies, zero_run);
            let read = exact_circular_pattern_payload(
                &bytes,
                &indexed_record_offsets_for_test(&bytes),
                &scope,
                [COUNT_OWNER, ANGLE_OWNER, AXIS],
                4,
            )
            .unwrap_or_else(|| panic!("{case:?}"));
            assert!(read.symmetric.value, "{case:?}");
            assert_eq!(read.compute_option.value, 1, "{case:?}");
            assert_eq!(read.seed_kind.value, 2, "{case:?}");
            assert_eq!(read.suppressed.value, [3], "{case:?}");
        }
    }
}
