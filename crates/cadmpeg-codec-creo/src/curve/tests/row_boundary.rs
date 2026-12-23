// SPDX-License-Identifier: Apache-2.0

use crate::curve::{row_terminator, topology_rows, CurveTopologyRow};

#[test]
fn row_before_a_named_field_omits_the_final_e3() {
    let payload = b"topol_ref_data\0\x0a\x08\x04\x01\xf6\xff\
\x0b\x0c\x0a\x0a\0\0\xe3\x84\x3f\xe1\xf5\x05\xf6\xe0\x00body_array\0\xe3\xf8\x01\xf7\x03\xfb\xe3";
    let marker = b"\xe1\xf5\x05\xf6\xe0\x00body_array";
    let marker_at = payload
        .windows(marker.len())
        .position(|window| window == marker)
        .expect("named field boundary");
    assert_eq!(
        row_terminator(payload, 15, payload.len()),
        Some((marker_at, 4))
    );
    assert_eq!(
        topology_rows(payload),
        vec![CurveTopologyRow {
            id: 10,
            type_byte: 8,
            feature_id: 4,
            directions: [1, 0xf6],
            faces: [std::num::NonZeroU32::new(11), std::num::NonZeroU32::new(12)],
            next_edges: [10, 10],
            offset: 15,
        }]
    );
}
