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

fn matrix_body(origin: [f64; 3]) -> [u8; matrix_plane::LEN] {
    let mut body = [0_u8; matrix_plane::LEN];
    body[matrix_plane::FRAME_MARKER] = 1;
    let mut put = |at: usize, values: &[f64]| {
        for (index, value) in values.iter().enumerate() {
            body[at + index * 8..at + index * 8 + 8].copy_from_slice(&value.to_le_bytes());
        }
    };
    put(matrix_plane::ORIGIN, &origin);
    put(matrix_plane::NORMAL, &[0.0, -1.0, 0.0]);
    let rows = [0.0, 1.0, 0.0, 0.0, 0.0, -1.0, -1.0, 0.0, 0.0];
    put(matrix_plane::BASIS_MATRIX, &rows);
    body
}

#[test]
fn an_absolute_plane_object_states_its_frame_where_other_bytes_read_as_another_frame() {
    let mut payload = vec![0_u8; 8];
    payload.extend(0x81c1_u16.to_le_bytes());
    payload.extend(matrix_body([0.0; 3]));
    // The translation and the scale of the transform that follow the matrix.
    for value in [0.0_f64, 0.0, 0.0, 1.0] {
        payload.extend(value.to_le_bytes());
    }
    payload.extend(matrix_body([1.0, 0.0, 0.0]));
    assert!(super::explicit_reference_plane_frame(&payload).is_err());
    let tags = std::collections::HashMap::from([(0x01c1, "moAbsoluteRefPlnData_c".to_owned())]);
    let read = |classes| super::profile_absolute_plane_frame(&payload, [0, payload.len()], classes);
    let walked = super::WalkedClasses {
        tags: Some(&tags),
        stop: None,
    };
    let frame = (
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(0.0, 0.0, -1.0),
    );
    assert_eq!(read(walked), Some(frame));
    assert_eq!(read(super::WalkedClasses::default()), None);
}
