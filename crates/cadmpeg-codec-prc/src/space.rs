// SPDX-License-Identifier: Apache-2.0
//! Unit conversion to millimetres and PRC-to-CADIR affine transform lowering.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::transform::{Transform, Transform2};

use crate::model::common::{
    MiscTransformation, Transform2d, Transform3d, TRANS_HOMOGENEOUS, TRANS_MIRROR, TRANS_NON_ORTHO,
    TRANS_NON_UNIFORM_SCALE, TRANS_ROTATE, TRANS_SCALE, TRANS_TRANSLATE,
};

/// Tolerance for accepting the bottom row of a homogeneous 4x4 matrix as affine.
const AFFINE_HOMOGENEOUS_TOL: f64 = 1e-12;

/// Scales a 3D point from source units to millimetres.
pub(crate) fn scale_point_mm(p: [f64; 3], mm_per_unit: f64) -> Result<Point3, CodecError> {
    let x = p[0] * mm_per_unit;
    let y = p[1] * mm_per_unit;
    let z = p[2] * mm_per_unit;
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return Err(CodecError::malformed("scaled PRC point is not finite"));
    }
    Ok(Point3 { x, y, z })
}

/// Converts a PRC [`MiscTransformation`] into a row-major CADIR [`Transform`]
/// with translation scaled by `mm_per_unit`.
///
/// PRC `GeneralTransformation` (`207`) stores 16 doubles in column-major order
/// (`m[12..15]` is translation). Reflection and non-uniform scale are kept
/// verbatim; projective homogeneous bottom rows other than `[0, 0, 0, 1]` are
/// rejected.
pub(crate) fn misc_transform_to_ir(
    xf: &MiscTransformation,
    mm_per_unit: f64,
) -> Result<Transform, CodecError> {
    match xf {
        MiscTransformation::Cartesian(t) => transform_3d_to_ir(t, mm_per_unit),
        MiscTransformation::General(m) => general_transform_to_ir(m, mm_per_unit),
    }
}

/// Converts a PRC [`Transform3d`] into a row-major CADIR [`Transform`] with
/// translation scaled by `mm_per_unit`.
pub(crate) fn transform_3d_to_ir(
    t: &Transform3d,
    mm_per_unit: f64,
) -> Result<Transform, CodecError> {
    let beh = t.behavior;
    let mut x = [1.0, 0.0, 0.0];
    let mut y = [0.0, 1.0, 0.0];
    let mut z = [0.0, 0.0, 1.0];

    if (beh & TRANS_NON_ORTHO) != 0 {
        let cols = t
            .non_ortho
            .ok_or_else(|| CodecError::malformed("CartesianTransformation missing non_ortho"))?;
        x = cols[0];
        y = cols[1];
        z = cols[2];
    } else if (beh & TRANS_ROTATE) != 0 {
        let rot = t
            .rotation
            .ok_or_else(|| CodecError::malformed("CartesianTransformation missing rotation"))?;
        x = rot[0];
        y = rot[1];
        z = if (beh & TRANS_MIRROR) != 0 {
            cross(y, x)
        } else {
            cross(x, y)
        };
    } else if (beh & TRANS_MIRROR) != 0 {
        z = [0.0, 0.0, -1.0];
    }

    if (beh & TRANS_NON_UNIFORM_SCALE) != 0 {
        let factor = t.non_uniform_scale.ok_or_else(|| {
            CodecError::malformed("CartesianTransformation missing non_uniform_scale")
        })?;
        x = vec_scale(x, factor[0]);
        y = vec_scale(y, factor[1]);
        z = vec_scale(z, factor[2]);
    } else if (beh & TRANS_SCALE) != 0 {
        let factor = t
            .scale
            .ok_or_else(|| CodecError::malformed("CartesianTransformation missing scale"))?;
        x = vec_scale(x, factor);
        y = vec_scale(y, factor);
        z = vec_scale(z, factor);
    }

    if (beh & TRANS_HOMOGENEOUS) != 0 {
        let row = t
            .homogeneous
            .ok_or_else(|| CodecError::malformed("CartesianTransformation missing homogeneous"))?;
        if row[0] != 0.0
            || row[1] != 0.0
            || row[2] != 0.0
            || (row[3] - 1.0).abs() > AFFINE_HOMOGENEOUS_TOL
        {
            return Err(CodecError::malformed(
                "PRC projective homogeneous transform is not affine",
            ));
        }
    }

    let tr = if (beh & TRANS_TRANSLATE) != 0 {
        t.translation
            .ok_or_else(|| CodecError::malformed("CartesianTransformation missing translation"))?
    } else {
        [0.0, 0.0, 0.0]
    };

    let rows = [
        [x[0], y[0], z[0], tr[0] * mm_per_unit],
        [x[1], y[1], z[1], tr[1] * mm_per_unit],
        [x[2], y[2], z[2], tr[2] * mm_per_unit],
    ];
    Transform::affine(rows)
        .ok_or_else(|| CodecError::malformed("PRC CartesianTransformation is not finite"))
}

/// Converts a column-major 4x4 PRC `GeneralTransformation` (`207`) into a
/// row-major CADIR [`Transform`] with translation scaled by `mm_per_unit`.
pub(crate) fn general_transform_to_ir(
    m: &[f64; 16],
    mm_per_unit: f64,
) -> Result<Transform, CodecError> {
    if [m[3], m[7], m[11], m[15] - 1.0]
        .iter()
        .any(|off| off.abs() > AFFINE_HOMOGENEOUS_TOL)
    {
        return Err(CodecError::malformed(
            "PRC GeneralTransformation bottom row is not affine",
        ));
    }
    let rows = [
        [m[0], m[4], m[8], m[12] * mm_per_unit],
        [m[1], m[5], m[9], m[13] * mm_per_unit],
        [m[2], m[6], m[10], m[14] * mm_per_unit],
    ];
    Transform::affine(rows)
        .ok_or_else(|| CodecError::malformed("PRC GeneralTransformation is not finite"))
}

/// Converts a PRC [`Transform2d`] into a row-major CADIR [`Transform2`].
pub(crate) fn transform_2d_to_ir(t: &Transform2d) -> Result<Transform2, CodecError> {
    let beh = t.behavior;
    let mut x = [1.0, 0.0];
    let mut y = [0.0, 1.0];

    if (beh & TRANS_NON_ORTHO) != 0 {
        let cols = t
            .non_ortho
            .ok_or_else(|| CodecError::malformed("Transform2d missing non_ortho"))?;
        x = cols[0];
        y = cols[1];
    } else if (beh & TRANS_ROTATE) != 0 {
        let rot = t
            .rotation
            .ok_or_else(|| CodecError::malformed("Transform2d missing rotation"))?;
        x = rot[0];
        y = if (beh & TRANS_MIRROR) != 0 {
            [rot[0][1], -rot[0][0]]
        } else {
            [-rot[0][1], rot[0][0]]
        };
    } else if (beh & TRANS_MIRROR) != 0 {
        y = [0.0, -1.0];
    }

    if (beh & TRANS_NON_UNIFORM_SCALE) != 0 {
        let s = t
            .non_uniform_scale
            .ok_or_else(|| CodecError::malformed("Transform2d missing non_uniform_scale"))?;
        x = [x[0] * s[0], x[1] * s[0]];
        y = [y[0] * s[1], y[1] * s[1]];
    } else if (beh & TRANS_SCALE) != 0 {
        let s = t
            .scale
            .ok_or_else(|| CodecError::malformed("Transform2d missing scale"))?;
        x = [x[0] * s, x[1] * s];
        y = [y[0] * s, y[1] * s];
    }

    let tr = if (beh & TRANS_TRANSLATE) != 0 {
        t.translation
            .ok_or_else(|| CodecError::malformed("Transform2d missing translation"))?
    } else {
        [0.0, 0.0]
    };

    Transform2::affine([[x[0], y[0], tr[0]], [x[1], y[1], tr[1]]])
        .ok_or_else(|| CodecError::malformed("PRC Transform2d is not finite"))
}

pub(crate) fn vec_add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn vec_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn vec_scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub(crate) fn vec_len(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn general_transform_reads_column_major_and_scales_translation() {
        let m = [
            1.0, 0.0, 0.0, 0.0, // col 0 (X)
            0.0, 0.0, -1.0, 0.0, // col 1 (Y)
            0.0, 1.0, 0.0, 0.0, // col 2 (Z)
            2.0, 3.0, 4.0, 1.0, // col 3 (translation)
        ];
        let xf = general_transform_to_ir(&m, 10.0).expect("valid transform");
        let p = xf
            .apply_point(Point3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            })
            .expect("point");
        assert!((p.x - 20.0).abs() < 1e-12);
        assert!((p.y - 30.0).abs() < 1e-12);
        assert!((p.z - 39.0).abs() < 1e-12);
        assert!((xf.orientation().unwrap() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn cartesian_mirror_and_non_uniform_scale_preserve_negative_determinant() {
        let t = Transform3d {
            behavior: TRANS_TRANSLATE | TRANS_ROTATE | TRANS_MIRROR | TRANS_NON_UNIFORM_SCALE,
            translation: Some([1.0, 2.0, 3.0]),
            non_ortho: None,
            rotation: Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
            non_uniform_scale: Some([2.0, 3.0, 4.0]),
            scale: None,
            homogeneous: None,
        };
        let xf = transform_3d_to_ir(&t, 1.0).expect("valid transform");
        assert!(xf.orientation().unwrap() < 0.0);
        let p = xf
            .apply_point(Point3 {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            })
            .expect("point");
        assert!((p.x - 3.0).abs() < 1e-12);
        assert!((p.y - 5.0).abs() < 1e-12);
        assert!((p.z - (-1.0)).abs() < 1e-12);
    }

    #[test]
    fn rejects_non_affine_homogeneous_transform() {
        let mut m = [0.0; 16];
        m[0] = 1.0;
        m[5] = 1.0;
        m[10] = 1.0;
        m[15] = 1.0;
        m[3] = 0.5;
        assert!(matches!(
            general_transform_to_ir(&m, 1.0),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn a_general_transform_bottom_row_off_by_rounding_is_affine() {
        let mut m = [0.0; 16];
        for i in [0, 5, 10, 15] {
            m[i] = 1.0;
        }
        m[3] = 3.0e-19;
        assert!(general_transform_to_ir(&m, 1.0).is_ok());
        m[3] = 1.0e-3;
        assert!(matches!(
            general_transform_to_ir(&m, 1.0),
            Err(CodecError::Malformed(_))
        ));
    }
}
