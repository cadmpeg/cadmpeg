// SPDX-License-Identifier: Apache-2.0

use super::{assert_three_canonical_fields, record};
use crate::om::direct_reference::{operation_reference_fields, ReferenceFieldKind};

fn tagged_field(index: &[u8]) -> Vec<u8> {
    [
        [0x01, 0x02, 0x17].as_slice(),
        index,
        [0xff, 0x80, 0x00, 0x00, 0x02].as_slice(),
    ]
    .concat()
}

#[test]
fn direct_tagged_references_retain_canonical_indices_and_bounds() {
    for frame in assert_three_canonical_fields(ReferenceFieldKind::Tagged17, tagged_field) {
        assert_eq!(frame.kind().tag(), Some(0x17));
    }
}

#[test]
fn direct_tagged_references_do_not_admit_nested_or_incomplete_frames() {
    let nested = [
        0x01, 0x02, 0x17, 0x81, 0x23, 0x97, 0x75, 0x01, 0x02, 0x11, 0x86, 0x45, 0xff,
    ];
    let incomplete = [0x01, 0x02, 0x17, 0x81, 0x23, 0xff, 0x80, 0x00, 0x00];
    let noncanonical = [0x01, 0x02, 0x17, 0x80, 0x45, 0xff, 0x80, 0x00, 0x00, 0x02];

    for payload in [&nested[..], &incomplete[..], &noncanonical[..]] {
        assert!(
            operation_reference_fields(record(payload, 500), ReferenceFieldKind::Tagged17)
                .is_empty()
        );
    }
}
