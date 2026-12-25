// SPDX-License-Identifier: Apache-2.0

use crate::curve::topology_rows_with_face_ids;
use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::bytes::push_fields;
use std::collections::BTreeSet;
use std::num::NonZeroU32;

/// A two-chart endpoint row whose first face reference `81 2a` also reads as
/// the one-byte reference `2a`, with both faces materialized.
fn aliased_seam_row(body: &[u8]) -> Vec<u8> {
    let mut payload = b"topol_ref_data\0\xe1\xe3".to_vec();
    payload.extend_from_slice(&[0x81, 0x2b, 0x01, 0x28, 0x01, 0xf6]);
    payload.extend_from_slice(body);
    push_fields(
        &mut payload,
        "81 2a 81 28 81 27 81 24 00 00 e3 80 a2 e1 f5 05 f6 e3",
    );
    payload
}

#[test]
fn complete_endpoint_frame_resolves_an_aliased_face_reference() {
    let body = [
        0x11, 0x18, 0x11, 0x18, 0x11, 0x2f, 0x14, 0x00, 0x11, 0x2f, 0x14, 0x00,
    ];
    let payload = aliased_seam_row(&body);
    let face_ids = BTreeSet::from([42, 296, 298]);

    let rows = topology_rows_with_face_ids(&payload, Some(&face_ids));

    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, 299);
    assert_eq!(rows[0].faces, [298, 296].map(NonZeroU32::new));
    assert_eq!(rows[0].next_edges, [295, 292]);
}

#[test]
fn aliased_face_reference_without_an_endpoint_frame_stays_unread() {
    let payload = aliased_seam_row(&[0x11, 0x18, 0x11, 0x18]);
    let face_ids = BTreeSet::from([42, 296, 298]);

    assert!(topology_rows_with_face_ids(&payload, Some(&face_ids)).is_empty());
}

#[test]
fn an_endpoint_frame_does_not_pick_a_suffix_with_an_absent_face() {
    let body = [
        0x11, 0x18, 0x11, 0x18, 0x11, 0x2f, 0x14, 0x00, 0x11, 0x2f, 0x14, 0x00,
    ];
    let payload = aliased_seam_row(&body);
    let face_ids = BTreeSet::from([42, 298]);

    assert!(topology_rows_with_face_ids(&payload, Some(&face_ids)).is_empty());
}
