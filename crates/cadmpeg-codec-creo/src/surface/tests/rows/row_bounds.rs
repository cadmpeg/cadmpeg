// SPDX-License-Identifier: Apache-2.0

use crate::surface::row_prefix::positional_body_start;
use crate::surface::rows;

const FRAME: [u8; 16] = [
    0x10, 0x18, 0xe6, 0x10, 0x18, 0x10, 0x18, 0x2f, 0x20, 0, 0x48, 0x18, 0, 0x48, 0, 0,
];

#[test]
fn rows_follow_the_block_close_of_a_cylinder_prototype() {
    for close in [&b"\xf1\xf7\x0e\xe3"[..], b"\xf1\xf7\x81\x0e\xe3"] {
        let mut payload = b"srf_array\0\xf8\x03".to_vec();
        payload.extend([9, 0x24, 4, 0x01, 0, 11, 0x18, 0xe7, 9]);
        payload.extend(b"\xe0\x00srf_prim_ptr(cylinder)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03");
        payload.extend(FRAME);
        payload.extend(close);
        payload.extend([11, 0x24, 4, 0xf6, 0, 13, 0x18, 0xe7, 9, 0xe3]);
        payload.extend([13, 0x22, 4, 0x01, 0, 0, 0x18, 0xe7, 9, 0xe3]);
        payload.extend(b"crv_array\0\xf8\x00");

        let ids: Vec<_> = rows(&payload).iter().map(|row| row.id).collect();
        assert_eq!(ids, [9, 11, 13]);
        let mut refusals = crate::lane_refusal::LaneRefusals::default();
        let prototypes = super::super::with_decode_ctx(&payload, |ctx| {
            crate::surface::named_prototype_records(ctx, &payload, &mut refusals)
        });
        let local_system = prototypes
            .first()
            .expect("one prototype")
            .field("local_sys")
            .expect("cylinder frame");
        assert_eq!(local_system.body, [&[0xf9, 4, 3][..], &FRAME].concat());
    }
}

#[test]
fn a_packed_next_pointer_can_end_in_the_named_record_byte() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend([0xc0, 0x40, 0xdf, 0x24, 0xc0, 0x40, 0xda, 0xf6, 0]);
    payload.extend([0xc0, 0x40, 0xe0]);
    let body = payload.len();
    payload.extend([0x18, 0x46, 0x39, 0xc9, 0x11, 0, 0, 0, 0, 0xe3]);
    payload.extend(b"crv_array\0\xf8\x00");
    let rows = rows(&payload);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows.first().expect("one row").id, 0x40df);
    assert_eq!(rows.first().expect("one row").next_surface, 0x40e0);
    assert_eq!(
        positional_body_start(&payload, rows.first().expect("one row")),
        Some(body)
    );
}

#[test]
fn a_packed_row_id_can_end_in_the_compound_close_byte() {
    let mut payload = b"srf_array\0\xf8\x02".to_vec();
    payload.extend([0xc0, 0x40, 0xe0, 0x22, 0xc0, 0x40, 0xda, 0xf6, 0xf6]);
    payload.extend([0xc0, 0x40, 0xe3, 0x18, 0xe3]);
    payload.extend([0xc0, 0x40, 0xe3, 0x22, 0xc0, 0x40, 0xda, 0xf6, 0xf6]);
    payload.extend([0xc0, 0x40, 0xe6]);
    let second_body = payload.len();
    payload.extend([0x18, 0xe3]);
    payload.extend(b"crv_array\0\xf8\x00");
    let decoded = rows(&payload);
    assert_eq!(decoded.len(), 2);
    assert_eq!(decoded[0].id, 0x40e0);
    assert_eq!(decoded[0].next_surface, 0x40e3);
    assert_eq!(decoded[1].id, 0x40e3);
    assert_eq!(decoded[1].next_surface, 0x40e6);
    assert_eq!(
        positional_body_start(&payload, &decoded[1]),
        Some(second_body)
    );
    assert_eq!(crate::surface::counted_row_bounds(&payload).len(), 2);
}
