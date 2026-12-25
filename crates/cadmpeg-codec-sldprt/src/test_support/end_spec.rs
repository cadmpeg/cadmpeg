// SPDX-License-Identifier: Apache-2.0
//! Compact extrusion end-spec records.

/// Appends the 16-byte block of a dimension child and the end of the child, and
/// returns the offset of the block.
use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::bytes::push_fields;

pub(crate) fn push_child_block(payload: &mut Vec<u8>) -> usize {
    let block = payload.len();
    payload.resize(block + 16, 0);
    payload[block + 9] = 0x20;
    push_fields(
        payload,
        "ff ff 00 00 03 ff ff ff ff 00 00 00 00 00 00 80 bf",
    );
    block
}

/// A compact end spec at `anchor` whose head holds each `(offset, byte)` of
/// `head` and whose declared display dimension holds its child.
pub(crate) fn dimensioned_end_spec(anchor: usize, head: &[(usize, u8)]) -> Vec<u8> {
    let mut spec = vec![0; anchor + 26];
    spec[anchor..anchor + 2].copy_from_slice(&[0x0c, 0x8e]);
    for &(offset, byte) in head {
        spec[anchor + offset] = byte;
    }
    spec.extend_from_slice(b"\xff\xff\x01\x00\x16\x00moDisplayDistanceDim_c");
    push_child_block(&mut spec);
    spec
}
