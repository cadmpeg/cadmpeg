// SPDX-License-Identifier: Apache-2.0
//! The zero run of a pattern distribution block, which has eight or four bytes.

use super::super::{distribution_blocks, PayloadForm};
use crate::test_support::push_marked_reference;

const CURRENT: PayloadForm = PayloadForm {
    older: false,
    typed: false,
};
/// The length of the payload before the body count.
const BEFORE: usize = 44;
const REFERENCE_LEN: usize = 11;

/// A block after [`BEFORE`] bytes, with one entry and two instances, and the
/// offset of the end of its instance run.
fn block(bodies: u32, zero_run: usize, option: u32, seed_kind: u32, total: u8) -> (Vec<u8>, usize) {
    let mut bytes = vec![9; BEFORE];
    bytes.extend_from_slice(&bodies.to_le_bytes());
    for body in 0..bodies {
        push_marked_reference(&mut bytes, 40 + body);
    }
    bytes.extend(std::iter::repeat_n(0, zero_run));
    for value in [option, seed_kind, u32::MAX] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(total);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[7; 16]);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    push_marked_reference(&mut bytes, 60);
    push_marked_reference(&mut bytes, 61);
    let tail = bytes.len();
    push_marked_reference(&mut bytes, 62);
    (bytes, tail)
}

#[test]
fn a_block_reads_with_either_zero_run_and_any_body_count() {
    for bodies in [0, 1, 3] {
        for zero_run in [4, 8] {
            for option in 0..=2 {
                for seed_kind in 0..=2 {
                    for total in [0, 1] {
                        let case = (bodies, zero_run, option, seed_kind, total);
                        let (bytes, tail) = block(bodies, zero_run, option, seed_kind, total);
                        let at = BEFORE + usize::try_from(bodies).expect("count") * REFERENCE_LEN;
                        let read = distribution_blocks(&bytes, at, CURRENT)
                            .map(|block| {
                                assert_eq!(
                                    block.compute_option.offset,
                                    u64::try_from(at + 4 + zero_run).expect("offset")
                                );
                                (
                                    block.compute_option.value,
                                    block.seed_kind.value,
                                    block.total_extent.value,
                                    block.instances,
                                    block.tail,
                                )
                            })
                            .collect::<Vec<_>>();
                        assert_eq!(read, [(option, seed_kind, total == 1, 2, tail)], "{case:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_block_with_another_zero_run_does_not_read() {
    for zero_run in [0, 3, 5, 7, 9, 12] {
        let (bytes, _) = block(1, zero_run, 1, 1, 0);
        assert_eq!(
            distribution_blocks(&bytes, BEFORE + REFERENCE_LEN, CURRENT).count(),
            0,
            "{zero_run}"
        );
    }
    let (mut bytes, _) = block(1, 4, 1, 1, 0);
    bytes[BEFORE + 4 + REFERENCE_LEN] = 1;
    assert_eq!(
        distribution_blocks(&bytes, BEFORE + REFERENCE_LEN, CURRENT).count(),
        0
    );
}
