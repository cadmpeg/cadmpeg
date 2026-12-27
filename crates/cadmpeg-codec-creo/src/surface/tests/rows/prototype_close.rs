// SPDX-License-Identifier: Apache-2.0

use crate::surface::complete_surface_array_bounds;
use crate::surface::first_prototype_block_close;
use crate::surface::rows;

/// Three counted rows. The first owns a plane prototype whose last named field
/// is `local_sys`. Two positional rows follow the prototype close.
fn frame_with_plane_prototype(local_system: &[u8], reference: u8) -> Vec<u8> {
    [
        b"srf_array\0\xf8\x03\x81\x13\x22\x29\x01\x00\x81\x14\x18\xe6\x18\xe7\x05".as_slice(),
        b"\xe0\x00srf_prim_ptr(plane)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03",
        local_system,
        &[0xf1, 0xf7, reference, 0xe3],
        b"\x18\xe6\xe1\xf5\x96\x92\x62\xe3",
        b"\x81\x14\x24\x29\x01\x00\x81\x15\x18\xe6\xe1\xf5\x96\x92\x62\xe3",
        b"\x81\x15\x24\x29\x01\x00\x00\x18\xe6\xe1\xf5\x96\x92\x62",
        b"crv_array\0",
    ]
    .concat()
}

fn row_ids(payload: &[u8]) -> Vec<u32> {
    rows(payload).iter().map(|row| row.id).collect()
}

// The byte `e0` that ends the last scalar in these fields is also the head of a
// named record. A token walk from there passes the close and the next row head.

#[test]
fn rows_after_a_read_last_prototype_field_stay_rows() {
    let local_system = b"\x10\x18\xe5\x0f\x18\xe5\x10\x18\x48\x37\xc0\xa2\x0e\x56\x04\x18\x10\xe0";
    let payload = frame_with_plane_prototype(local_system, 0x0f);
    assert_eq!(row_ids(&payload), [0x113, 0x114, 0x115]);
    assert_eq!(complete_surface_array_bounds(&payload).len(), 1);
}

#[test]
fn rows_after_an_unread_last_prototype_field_stay_rows() {
    // The field declares twelve slots and states fewer before the block close.
    let payload = frame_with_plane_prototype(b"\x10\x18\xe0", 0x0f);
    assert_eq!(row_ids(&payload), [0x113, 0x114, 0x115]);
}

#[test]
fn a_zero_reference_does_not_close_a_prototype_block() {
    let body = b"\x10\xf1\xf7\x00\xe3\x18\xf1\xf7\x0f\xe3\x18";
    assert_eq!(first_prototype_block_close(body), Some(6));
    assert_eq!(first_prototype_block_close(&body[..6]), None);
}
