// SPDX-License-Identifier: Apache-2.0

use super::{assert_three_canonical_fields, record};
use crate::om::direct_reference::{operation_reference_fields, ReferenceFieldKind};

fn data_block_field(index: &[u8]) -> Vec<u8> {
    [
        [0x01, 0x02, 0x03].as_slice(),
        index,
        [0x01, 0x00, 0x00, 0x00, 0x00, 0x00].as_slice(),
    ]
    .concat()
}

#[test]
fn operation_data_block_references_retain_canonical_indices_and_bounds() {
    assert_three_canonical_fields(ReferenceFieldKind::DataBlock03, data_block_field);
}

#[test]
fn operation_data_block_references_reject_noncanonical_and_incomplete_frames() {
    let noncanonical = data_block_field(&[0x80, 0x45]);
    let incomplete = [0x01, 0x02, 0x03, 0x81, 0x23, 0x01, 0x00, 0x00];
    let wrong_suffix = [
        0x01, 0x02, 0x03, 0x81, 0x23, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    let null_index = [0x01, 0x02, 0x03, 0xff, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00];

    for payload in [
        &noncanonical[..],
        &incomplete[..],
        &wrong_suffix[..],
        &null_index[..],
    ] {
        assert!(
            operation_reference_fields(record(payload, 500), ReferenceFieldKind::DataBlock03)
                .is_empty()
        );
    }
}
