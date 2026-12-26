//! Frame-layout ownership regressions.

use super::explicit_reference_plane_frame;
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
