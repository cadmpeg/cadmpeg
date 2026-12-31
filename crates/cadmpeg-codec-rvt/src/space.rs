// SPDX-License-Identifier: Apache-2.0
//! Shared unit conversion and rigid/mirrored transform helpers for Revit.
//!
//! Revit stores internal lengths in feet and internal angles in radians.
//! CADIR stores lengths in millimetres and angles in radians. Every module uses
//! this module instead of writing its own scale factor or transform builder.

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;

/// Exact conversion factor from international feet to millimetres.
pub(crate) const FEET_TO_MM: f64 = cadmpeg_ir::design::units::UnitSymbol::Ft.canonical().0;

/// Converts a scalar length in feet to millimetres.
#[inline]
pub(crate) fn feet_to_mm(feet: f64) -> f64 {
    feet * FEET_TO_MM
}

/// Converts a 3D point in feet to millimetres.
#[inline]
pub(crate) fn point_ft_to_mm(p: [f64; 3]) -> Point3 {
    Point3::new(p[0] * FEET_TO_MM, p[1] * FEET_TO_MM, p[2] * FEET_TO_MM)
}

/// Converts a 3D coordinate array in feet to a millimetre array.
#[inline]
pub(crate) fn xyz_ft_to_mm(p: [f64; 3]) -> [f64; 3] {
    [p[0] * FEET_TO_MM, p[1] * FEET_TO_MM, p[2] * FEET_TO_MM]
}

/// Normalizes a 3D direction vector using `libm::sqrt`. Returns `None` for
/// non-finite or zero-length inputs.
pub(crate) fn unit_dir(v: [f64; 3]) -> Option<Vector3> {
    if !v.iter().all(|c| c.is_finite()) {
        return None;
    }
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if !len_sq.is_finite() || len_sq <= 1.0e-24 {
        return None;
    }
    let inv = 1.0 / libm::sqrt(len_sq);
    Some(Vector3::new(v[0] * inv, v[1] * inv, v[2] * inv))
}

/// Builds a CADIR affine [`Transform`] from a Revit basis (`basis_x`, `basis_y`,
/// `basis_z` as columns) and an `origin` in **feet** (converted to millimetres).
///
/// Mirroring (negative determinant) is preserved verbatim. Returns `None` if
/// any coefficient is non-finite or the linear 3x3 is singular.
pub(crate) fn transform_from_basis_ft(
    basis_x: [f64; 3],
    basis_y: [f64; 3],
    basis_z: [f64; 3],
    origin_ft: [f64; 3],
) -> Option<Transform> {
    let tx = origin_ft[0] * FEET_TO_MM;
    let ty = origin_ft[1] * FEET_TO_MM;
    let tz = origin_ft[2] * FEET_TO_MM;
    let rows = [
        [basis_x[0], basis_y[0], basis_z[0], tx],
        [basis_x[1], basis_y[1], basis_z[1], ty],
        [basis_x[2], basis_y[2], basis_z[2], tz],
    ];
    let xf = Transform::affine(rows)?;
    let det = linear_det_rows(&rows);
    if !det.is_finite() || det.abs() <= 1.0e-18 {
        return None;
    }
    Some(xf)
}

/// Builds a CADIR [`Transform`] from a Revit `Trf` row-major 3x3 (`m_3x3`) and
/// origin in feet (`m_or`). Preserves mirroring (negative determinant).
pub(crate) fn transform_from_rows_ft(
    m3x3: [[f64; 3]; 3],
    origin_ft: [f64; 3],
) -> Option<Transform> {
    let rows = [
        [
            m3x3[0][0],
            m3x3[0][1],
            m3x3[0][2],
            origin_ft[0] * FEET_TO_MM,
        ],
        [
            m3x3[1][0],
            m3x3[1][1],
            m3x3[1][2],
            origin_ft[1] * FEET_TO_MM,
        ],
        [
            m3x3[2][0],
            m3x3[2][1],
            m3x3[2][2],
            origin_ft[2] * FEET_TO_MM,
        ],
    ];
    let xf = Transform::affine(rows)?;
    let det = linear_det_rows(&rows);
    if !det.is_finite() || det.abs() <= 1.0e-18 {
        return None;
    }
    Some(xf)
}

/// Builds a pure translation [`Transform`] from feet.
#[cfg(test)]
#[inline]
pub(crate) fn translation_ft(origin_ft: [f64; 3]) -> Option<Transform> {
    transform_from_rows_ft(
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        origin_ft,
    )
}

/// Returns `true` when `xf`'s linear part reverses handedness (mirroring).
pub(crate) fn is_mirrored(xf: Transform) -> bool {
    let r = xf.rows();
    let rows = [
        [r[0][0], r[0][1], r[0][2], 0.0],
        [r[1][0], r[1][1], r[1][2], 0.0],
        [r[2][0], r[2][1], r[2][2], 0.0],
    ];
    linear_det_rows(&rows) < 0.0
}

/// Returns the determinant of the linear 3x3 part of `rows`.
pub(crate) fn linear_det_rows(r: &[[f64; 4]; 3]) -> f64 {
    r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
        - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
        + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0])
}

/// Composes `parent * child` as column-vector affine transforms.
pub(crate) fn compose(parent: Transform, child: Transform) -> Option<Transform> {
    parent.compose(child).ok()
}

/// Returns the inverse of a non-singular affine [`Transform`].
pub(crate) fn inverse(xf: Transform) -> Option<Transform> {
    xf.try_inverse_affine().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_feet_to_mm_and_preserves_mirroring() {
        assert!((feet_to_mm(1.0) - 304.8).abs() < 1.0e-12);
        let p = point_ft_to_mm([1.0, 2.0, -0.5]);
        assert!((p.x - 304.8).abs() < 1.0e-9);
        assert!((p.y - 609.6).abs() < 1.0e-9);
        assert!((p.z + 152.4).abs() < 1.0e-9);

        let mirrored = transform_from_basis_ft(
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [10.0, 0.0, 0.0],
        )
        .expect("mirrored transform");
        assert!(is_mirrored(mirrored));
        let inv = inverse(mirrored).expect("invertible");
        let id = compose(mirrored, inv).expect("compose");
        assert!(!is_mirrored(id));
        let pt = mirrored
            .apply_point(Point3::new(100.0, 20.0, 30.0))
            .expect("finite point");
        assert!((pt.x - 2948.0).abs() < 1.0e-9);
        assert!((pt.y - 20.0).abs() < 1.0e-9);
    }

    #[test]
    fn rejects_singular_and_non_finite_transforms() {
        assert!(transform_from_basis_ft(
            [1.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0],
        )
        .is_none());
        assert!(translation_ft([f64::NAN, 0.0, 0.0]).is_none());
        assert!(unit_dir([0.0, 0.0, 0.0]).is_none());
    }
}
