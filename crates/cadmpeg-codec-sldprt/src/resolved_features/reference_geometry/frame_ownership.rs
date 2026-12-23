//! Frame-layout ownership regressions.

use super::{
    angled_reference_plane_frame_candidates, compact_reference_plane_frame_candidates,
    explicit_reference_plane_frame,
};
use crate::layout::constructed_reference_plane_matrix_frame as matrix_plane;
use crate::test_support::put_f64_fields;
use cadmpeg_ir::math::{Point3, Vector3};

#[test]
fn matrix_reference_plane_owns_overlapping_compact_scan_window() {
    let mut payload = [0_u8; matrix_plane::LEN].to_vec();
    put_f64_fields(
        &mut payload,
        0,
        &[
            (24, 1.0_f64),
            (49, 0.0),
            (57, 0.0),
            (65, 1.0),
            (73, -1.0),
            (81, 0.0),
            (89, 0.0),
            (97, 0.0),
            (105, -1.0),
            (113, 0.0),
        ],
    );
    payload[48] = 1;

    assert!(compact_reference_plane_frame_candidates(&payload).any(|candidate| candidate.0 == 33));
    assert_eq!(
        explicit_reference_plane_frame(&payload),
        Ok(Some((
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
        )))
    );
}

#[test]
fn matrix_reference_plane_owns_overlapping_angled_scan_window() {
    let mut payload = [0_u8; 226].to_vec();
    put_f64_fields(
        &mut payload,
        0,
        &[
            (24, 1.0_f64),
            (32, 0.0),
            (40, 0.0),
            (49, 0.0),
            (57, 0.0),
            (65, 1.0),
            (73, 1.0),
            (81, 0.0),
            (89, 0.0),
            (97, 0.0),
            (105, 1.0),
            (113, 0.0),
        ],
    );
    payload[48] = 1;
    payload[121] = 1;
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    put_f64_fields(
        &mut payload,
        0,
        &[
            (122, diagonal),
            (130, diagonal),
            (138, 0.0),
            (146, 0.0),
            (154, 0.0),
            (162, 1.0),
            (170, -diagonal),
            (178, diagonal),
            (186, 0.0),
            (218, 1.0),
        ],
    );

    assert!(angled_reference_plane_frame_candidates(&payload).any(|(offset, _)| offset == 105));
    assert_eq!(
        explicit_reference_plane_frame(&payload),
        Ok(Some((
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        )))
    );
}

#[test]
fn a_unicode_string_is_not_a_scanned_plane_origin() {
    let mut payload = [0_u8; matrix_plane::LEN];
    payload[1..5].copy_from_slice(&[0xff, 0xfe, 0xff, 4]);
    for (index, unit) in "Axis".encode_utf16().enumerate() {
        payload[5 + index * 2..7 + index * 2].copy_from_slice(&unit.to_le_bytes());
    }
    payload[matrix_plane::FRAME_MARKER] = 1;
    for offset in [24, 65] {
        payload[offset..offset + 8].copy_from_slice(&1.0_f64.to_le_bytes());
    }
    for offset in [73, 105] {
        payload[offset..offset + 8].copy_from_slice(&(-1.0_f64).to_le_bytes());
    }
    assert_eq!(explicit_reference_plane_frame(&payload), Ok(None));
}

#[test]
fn a_large_numeric_origin_keeps_its_plane_frame() {
    let mut payload = [0_u8; matrix_plane::LEN];
    payload[matrix_plane::FRAME_MARKER] = 1;
    put_f64_fields(
        &mut payload,
        0,
        &[(0, 1.0e20_f64), (40, 1.0), (49, 1.0), (81, 1.0), (113, 1.0)],
    );
    assert_eq!(
        explicit_reference_plane_frame(&payload),
        Ok(Some((
            Point3::new(1.0e23, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )))
    );
}

#[test]
fn a_unicode_string_is_not_a_compact_plane_origin() {
    let mut payload = [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0]
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect::<Vec<_>>();
    payload.extend_from_slice(&[0; 18]);
    payload[1..5].copy_from_slice(&[0xff, 0xfe, 0xff, 4]);
    for (index, unit) in "Axis".encode_utf16().enumerate() {
        payload[5 + index * 2..7 + index * 2].copy_from_slice(&unit.to_le_bytes());
    }
    assert_eq!(explicit_reference_plane_frame(&payload), Ok(None));
}
