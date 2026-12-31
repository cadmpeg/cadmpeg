// SPDX-License-Identifier: Apache-2.0
//! Affine transform, frame, and parameterization helpers for PRC body lowering.

use cadmpeg_ir::math::Point2;
use cadmpeg_ir::transform::{Transform, Transform2};

use super::input::{
    Affine2, Affine3, BallRadius, CurveParam, SurfaceInput, SurfaceInputKind, UvParam,
};
use cadmpeg_core::CodecError;

/// Distance from the sentinel at which a domain bound still reads as open.
const SENTINEL_TOLERANCE: f64 = 1.0e-6;
/// Excess over a full turn that rounding leaves in an angle range.
pub(crate) const TURN_TOLERANCE: f64 = 1.0e-9;
/// Smallest half-angle tangent that places a cone apex.
const MIN_CONE_SLOPE: f64 = 1.0e-12;

/// Sentinel used in PRC domains to denote an unbounded parameter extent.
pub(crate) const DOMAIN_INFINITY_SENTINEL: f64 = 12_345.0;

/// Returns `true` when `value` matches the PRC unbounded-domain sentinel magnitude.
/// `a + b` as an index or ordinal.
pub(crate) fn index_sum(a: usize, b: usize) -> Result<usize, CodecError> {
    a.checked_add(b)
        .ok_or_else(|| CodecError::malformed("prc brep index overflow"))
}

#[must_use]
pub(crate) fn is_domain_sentinel(value: f64) -> bool {
    !value.is_finite() || (value.abs() - DOMAIN_INFINITY_SENTINEL).abs() <= SENTINEL_TOLERANCE
}

/// Identity 3x4 affine matrix.
#[must_use]
pub(crate) const fn identity_affine3() -> Affine3 {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]
}

/// Scales the translation column of `affine` by `scale`.
#[must_use]
pub(crate) fn scale_affine3_translation(mut affine: Affine3, scale: f64) -> Affine3 {
    affine[0][3] *= scale;
    affine[1][3] *= scale;
    affine[2][3] *= scale;
    affine
}

/// Applies `affine` to a 3D point.
#[must_use]
pub(crate) fn apply_affine3_point(affine: Affine3, p: [f64; 3]) -> [f64; 3] {
    [
        affine[0][0] * p[0] + affine[0][1] * p[1] + affine[0][2] * p[2] + affine[0][3],
        affine[1][0] * p[0] + affine[1][1] * p[1] + affine[1][2] * p[2] + affine[1][3],
        affine[2][0] * p[0] + affine[2][1] * p[1] + affine[2][2] * p[2] + affine[2][3],
    ]
}

/// Applies the linear 3x3 part of `affine` to a direction vector.
#[must_use]
pub(crate) fn apply_affine3_vector(affine: Affine3, v: [f64; 3]) -> [f64; 3] {
    [
        affine[0][0] * v[0] + affine[0][1] * v[1] + affine[0][2] * v[2],
        affine[1][0] * v[0] + affine[1][1] * v[1] + affine[1][2] * v[2],
        affine[2][0] * v[0] + affine[2][1] * v[1] + affine[2][2] * v[2],
    ]
}

/// Returns `true` when `affine` equals the identity within `tol`.
#[must_use]
pub(crate) fn is_identity_affine3(affine: Affine3, tol: f64) -> bool {
    let id = identity_affine3();
    for r in 0..3 {
        for c in 0..4 {
            if !affine[r][c].is_finite() || (affine[r][c] - id[r][c]).abs() > tol {
                return false;
            }
        }
    }
    true
}

/// Converts a finite `Affine3` into a CADIR `Transform`.
#[must_use]
pub(crate) fn to_ir_transform(affine: Affine3) -> Option<Transform> {
    Transform::affine(affine)
}

/// Converts a finite `Affine2` into a CADIR `Transform2`.
#[must_use]
pub(crate) fn to_ir_transform2(affine: Affine2) -> Option<Transform2> {
    Transform2::affine(affine)
}

/// Builds a 3x4 affine matrix from column-major 3x3 entries and a translation vector
/// (PRC `MATH_FCT_3D_Linear`).
#[must_use]
pub(crate) const fn affine3_from_col_major(m: [f64; 9], t: [f64; 3]) -> Affine3 {
    [
        [m[0], m[3], m[6], t[0]],
        [m[1], m[4], m[7], t[1]],
        [m[2], m[5], m[8], t[2]],
    ]
}

/// Computes `s = coeff_a * t + coeff_b` for a PRC `Parameterization`.
#[must_use]
pub(crate) fn map_curve_param(param: Option<CurveParam>, t: f64) -> f64 {
    match param {
        Some(p) if p.coeff_a.is_finite() && p.coeff_b.is_finite() && p.coeff_a != 0.0 => {
            p.coeff_a * t + p.coeff_b
        }
        _ => t,
    }
}

/// Maps a curve parameter range `[t0, t1]` through `param`, returning sorted finite bounds.
#[must_use]
pub(crate) fn map_curve_interval(
    param: Option<CurveParam>,
    trim: Option<[f64; 2]>,
) -> Option<[f64; 2]> {
    let raw = trim.or_else(|| param.map(|p| p.interval))?;
    let a = map_curve_param(param, raw[0]);
    let b = map_curve_param(param, raw[1]);
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    if a <= b {
        Some([a, b])
    } else {
        Some([b, a])
    }
}

/// The identity 2x3 affine matrix.
pub(crate) const IDENTITY_AFFINE2: Affine2 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

/// Composes `outer` after `inner`.
#[must_use]
pub(crate) fn compose_affine2(outer: Affine2, inner: Affine2) -> Affine2 {
    let row = |r: [f64; 3]| {
        [
            r[0] * inner[0][0] + r[1] * inner[1][0],
            r[0] * inner[0][1] + r[1] * inner[1][1],
            r[0] * inner[0][2] + r[1] * inner[1][2] + r[2],
        ]
    };
    [row(outer[0]), row(outer[1])]
}

/// Applies `affine` to a 2D point.
#[must_use]
pub(crate) fn apply_affine2(affine: Affine2, p: [f64; 2]) -> Point2 {
    Point2::new(
        affine[0][0] * p[0] + affine[0][1] * p[1] + affine[0][2],
        affine[1][0] * p[0] + affine[1][1] * p[1] + affine[1][2],
    )
}

/// The map from a surface's declared PRC parameters to its implicit ones: the
/// axis exchange first, then `a * p + b` on each axis.
#[must_use]
pub(crate) fn implicit_uv_map(uv_param: Option<UvParam>) -> Affine2 {
    let Some(uv) = uv_param else {
        return IDENTITY_AFFINE2;
    };
    let coefficient = |a: f64| if a.is_finite() && a != 0.0 { a } else { 1.0 };
    let offset = |b: f64| if b.is_finite() { b } else { 0.0 };
    let exchange = if uv.swap_uv {
        [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
    } else {
        IDENTITY_AFFINE2
    };
    compose_affine2(
        [
            [coefficient(uv.u_coeff_a), 0.0, offset(uv.u_coeff_b)],
            [0.0, coefficient(uv.v_coeff_a), offset(uv.v_coeff_b)],
        ],
        exchange,
    )
}

/// The height a cone of negative radius is moved by, so that the CADIR cone
/// has radius zero at its origin.
#[must_use]
pub(crate) fn cone_origin_shift(radius: f64, semi_angle: f64) -> f64 {
    if radius < 0.0 && semi_angle.tan().abs() > MIN_CONE_SLOPE {
        -radius / semi_angle.tan()
    } else {
        0.0
    }
}

/// The map from a surface's declared PRC parameters to the parameters of its
/// CADIR carrier, whose lengths are millimetres.
#[must_use]
pub(crate) fn carrier_uv_map(surface: &SurfaceInput, scale: f64) -> Affine2 {
    let carrier = match &surface.kind {
        SurfaceInputKind::Plane => [[scale, 0.0, 0.0], [0.0, scale, 0.0]],
        SurfaceInputKind::Cylinder { .. } => [[1.0, 0.0, 0.0], [0.0, scale, 0.0]],
        SurfaceInputKind::Cone {
            radius_at_origin,
            semi_angle,
        } => {
            let shift = cone_origin_shift(*radius_at_origin * scale, *semi_angle);
            [[1.0, 0.0, 0.0], [0.0, scale, -shift]]
        }
        SurfaceInputKind::Blend03 { v_span, .. } if v_span.is_finite() && *v_span > 0.0 => {
            [[1.0, 0.0, 0.0], [0.0, v_span.recip(), 0.0]]
        }
        // A `SURF_Blend02` runs `u` along its spine and `v` across; the
        // neutral blend runs the other way round.
        SurfaceInputKind::RollingBall {
            radius: BallRadius::Stated(_),
            ..
        } => [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
        _ => IDENTITY_AFFINE2,
    };
    compose_affine2(carrier, implicit_uv_map(surface.uv_param))
}

/// Scales a 3D point by `scale`.
#[must_use]
pub(crate) fn scale_point3(p: [f64; 3], scale: f64) -> [f64; 3] {
    [p[0] * scale, p[1] * scale, p[2] * scale]
}

/// Euclidean distance between two 3D points.
#[must_use]
pub(crate) fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// Normalizes a 3D vector, returning `None` when degenerate or non-finite.
#[must_use]
pub(crate) fn normalize3(v: [f64; 3]) -> Option<[f64; 3]> {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !n.is_finite() || n <= 1.0e-15 {
        return None;
    }
    Some([v[0] / n, v[1] / n, v[2] / n])
}
