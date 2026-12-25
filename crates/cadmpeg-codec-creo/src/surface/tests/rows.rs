// SPDX-License-Identifier: Apache-2.0

use crate::surface::complete_surface_array_bounds;
use crate::surface::counted_row_bounds;
use crate::surface::rows;
use crate::surface::SurfaceKind;
use crate::surface::TabulatedCylinderFrame;
use crate::test_support::surface_row;

#[test]
fn rejects_duplicate_surface_ids() {
    let duplicate_ids = [
        7, 0x22, 4, 0x01, 0, 0, // first id 7
        7, 0x24, 4, 0x01, 0, 0, // second id 7
    ];
    assert!(rows(&duplicate_ids).is_empty());
}

#[test]
fn unique_surface_projection_excludes_every_collided_identity() {
    let row = |id, offset| surface_row(id, SurfaceKind::Plane, 4, offset);
    let rows = [row(7, 10), row(8, 20), row(7, 30)];

    assert_eq!(
        crate::identity::uniquely_identified_rows(&rows, |row| row.id)
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        [8]
    );
}

#[test]
fn a_surface_array_frame_withholds_more_rows_than_the_slots_it_declares() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(&[8, 0x24, 5, 0x01, 0, 0]);
    payload.extend_from_slice(b"crv_array\0\xf8\x00");

    // The frame declares one slot and two validated headers fall inside it.
    // More headers than slots is structurally invalid, so the frame holds no
    // row.
    assert!(rows(&payload).is_empty());
    assert!(counted_row_bounds(&payload).is_empty());
    assert!(complete_surface_array_bounds(&payload).is_empty());
}

#[test]
fn a_header_inside_a_prototype_parameter_does_not_repeat_the_id_of_a_row() {
    let payload = b"srf_array\0\xf8\x01srf_prim_ptr(torus)\0\xe3\
        \xe0\x02radius1\0\x07\x26\x04\x01\x00\x00\
        \xe0\x02radius2\0\xe4\xe3\x07\x26\x05\x01\x00\x00";

    let ids_and_features: Vec<_> = rows(payload)
        .iter()
        .map(|row| (row.id, row.feature_id))
        .collect();
    assert_eq!(ids_and_features, [(7, 5)]);
}

#[test]
fn tabulated_cylinder_frame_rejects_nonfinite_coordinates() {
    let prefixes = [0x18; 6];
    for index in 0..6 {
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut values = [0.0; 6];
            values[index] = invalid;
            assert!(TabulatedCylinderFrame::new(values, prefixes).is_none());
        }
    }
    let values = [-1.0, 0.0, 1.0, 2.0, 3.0, 4.0];
    let frame = TabulatedCylinderFrame::new(values, prefixes).unwrap();
    assert_eq!(frame.values(), values);
    assert_eq!(frame.prefixes(), prefixes);
}

#[test]
fn forward_find_answers_each_query_as_find_from_does() {
    let haystack = b"..crv_array\0..crv_array\0crv_array\0..";
    let needle = b"crv_array\0";
    let mut forward = crate::surface::ForwardFind::new(haystack, needle);
    for from in [0, 0, 3, 2, 14, 15, 24, 25, 1, 36, 37, 100, 13] {
        assert_eq!(
            forward.at_or_after(from),
            cadmpeg_core::bytes::find_from(haystack, needle, from),
            "query at {from}"
        );
    }
}
