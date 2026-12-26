//! Frame-layout ownership regressions.

use super::explicit_reference_plane_frame;
use crate::layout::component_mirror_plane;
use crate::layout::constructed_reference_plane_matrix_frame as matrix_plane;
use crate::test_support::put_f64_fields;
use cadmpeg_ir::math::{Point3, Vector3};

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
fn a_matrix_whose_trailing_scale_is_not_one_is_no_plane_frame() {
    let frame = |x: f64, scale: f64| {
        let mut bytes = [0_u8; component_mirror_plane::SCALE + 8];
        bytes[matrix_plane::FRAME_MARKER] = 1;
        put_f64_fields(
            &mut bytes,
            0,
            &[
                (0, x),
                (40, 1.0),
                (49, 1.0),
                (81, 1.0),
                (113, 1.0),
                (component_mirror_plane::SCALE, scale),
            ],
        );
        bytes
    };
    let stored = |second_scale: f64| {
        let mut payload = frame(0.25, 1.0).to_vec();
        payload.extend([0; 4]);
        payload.extend(frame(0.5, second_scale));
        explicit_reference_plane_frame(&payload)
    };
    assert_eq!(
        stored(2.0),
        Ok(Some((
            Point3::new(250.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )))
    );
    assert_eq!(stored(1.0), Err(()));
}
