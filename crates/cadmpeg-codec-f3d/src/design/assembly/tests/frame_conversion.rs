// SPDX-License-Identifier: Apache-2.0

#[test]
fn affine_projection_rejects_nonfinite_cadir_coefficients() {
    let mut transform = cadmpeg_ir::transform::Transform::identity().rows();
    transform[0][0] = f64::NAN;
    assert!(matches!(
        crate::design::components::neutral_transform(transform),
        Err(cadmpeg_core::CodecError::NotImplemented(_))
    ));
}

#[test]
fn affine_projection_rejects_translation_overflow() {
    let mut transform = cadmpeg_ir::transform::Transform::identity().rows();
    transform[0][3] = f64::MAX;
    assert!(matches!(
        crate::design::components::neutral_transform(transform),
        Err(cadmpeg_core::CodecError::NotImplemented(_))
    ));
}

#[test]
fn assembly_frame_conversion_scales_only_translation() {
    let transform = [
        [0.0, -1.0, 0.0, 1.25],
        [1.0, 0.0, 0.0, -2.5],
        [0.0, 0.0, 1.0, 3.75],
        [0.0, 0.0, 0.0, 1.0],
    ];
    assert_eq!(
        crate::design::components::neutral_transform(transform)
            .unwrap()
            .rows(),
        [
            [0.0, -1.0, 0.0, 12.5],
            [1.0, 0.0, 0.0, -25.0],
            [0.0, 0.0, 1.0, 37.5],
            [0.0, 0.0, 0.0, 1.0],
        ]
    );
}
