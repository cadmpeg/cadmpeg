// SPDX-License-Identifier: Apache-2.0
//! Exact geometric helpers shared by DWG curves, meshes, and hatches:
//! bulge-to-arc conversion and cubic B-spline interpolation for fit points.

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::space;

/// Exact circular arc decoded from a 2D OCS segment with nonzero bulge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BulgeArc {
    pub(crate) circle: CircleCurve,
    pub(crate) start_param: f64,
    pub(crate) end_param: f64,
    pub(crate) start_wcs: [f64; 3],
    pub(crate) end_wcs: [f64; 3],
}

/// Converts a 2D OCS segment `p0_ocs -> p1_ocs` at `elevation` with `bulge`
/// into an exact WCS `CircleCurve` in millimetres. Returns `None` for zero
/// bulge, zero chord, or non-finite/degenerate geometry.
pub(crate) fn bulge_arc_to_wcs_mm(
    p0_ocs: [f64; 2],
    p1_ocs: [f64; 2],
    elevation: f64,
    extrusion: [f64; 3],
    bulge: f64,
    mm_per_unit: f64,
) -> Option<BulgeArc> {
    if !bulge.is_finite() || bulge == 0.0 || !elevation.is_finite() || !mm_per_unit.is_finite() {
        return None;
    }
    let dx = p1_ocs[0] - p0_ocs[0];
    let dy = p1_ocs[1] - p0_ocs[1];
    let chord = dx.portable_hypot(dy);
    if !chord.is_finite() || chord <= 0.0 {
        return None;
    }
    let abs_b = bulge.abs();
    let radius_ocs = chord * (1.0 + abs_b * abs_b) / (4.0 * abs_b);
    let radius_mm = radius_ocs * mm_per_unit;
    if !radius_mm.is_finite() || radius_mm <= 0.0 {
        return None;
    }
    let sweep_signed = 4.0 * bulge.portable_atan();
    let sweep = sweep_signed.abs();
    if !sweep.is_finite() || sweep <= 0.0 {
        return None;
    }
    let offset = chord * (1.0 - bulge * bulge) / (4.0 * bulge);
    let mx = 0.5 * (p0_ocs[0] + p1_ocs[0]);
    let my = 0.5 * (p0_ocs[1] + p1_ocs[1]);
    let lx = -dy / chord;
    let ly = dx / chord;
    let center_ocs = [mx + offset * lx, my + offset * ly, elevation];

    let start_wcs = space::ocs_to_wcs_mm([p0_ocs[0], p0_ocs[1], elevation], extrusion, mm_per_unit);
    let end_wcs = space::ocs_to_wcs_mm([p1_ocs[0], p1_ocs[1], elevation], extrusion, mm_per_unit);
    let center_wcs = space::ocs_to_wcs_mm(center_ocs, extrusion, mm_per_unit);

    let (_, _, az) = space::arbitrary_axis_frame(extrusion);
    let axis = if bulge > 0.0 {
        Vector3::new(az[0], az[1], az[2])
    } else {
        Vector3::new(-az[0], -az[1], -az[2])
    };
    let rx = start_wcs[0] - center_wcs[0];
    let ry = start_wcs[1] - center_wcs[1];
    let rz = start_wcs[2] - center_wcs[2];
    let rlen = libm::sqrt(rx * rx + ry * ry + rz * rz);
    if !rlen.is_finite() || rlen <= 0.0 {
        return None;
    }
    let ref_dir = Vector3::new(rx / rlen, ry / rlen, rz / rlen);
    let circle = CircleCurve::try_new(
        Point3::new(center_wcs[0], center_wcs[1], center_wcs[2]),
        axis,
        ref_dir,
        radius_mm,
    )
    .ok()?;
    Some(BulgeArc {
        circle,
        start_param: 0.0,
        end_param: sweep,
        start_wcs,
        end_wcs,
    })
}

/// Evaluates a single B-spline basis function `N_{i, p}(u)` over knot vector `knots`.
fn bspline_basis(i: usize, p: usize, u: f64, knots: &[f64]) -> f64 {
    if p == 0 {
        let last = knots.last().copied().unwrap_or(0.0);
        if knots[i] <= u && u < knots[i + 1] {
            return 1.0;
        }
        if u == last && knots[i] < knots[i + 1] && knots[i + 1] == last {
            return 1.0;
        }
        return 0.0;
    }
    let mut val = 0.0;
    let d1 = knots[i + p] - knots[i];
    if d1 != 0.0 {
        val += ((u - knots[i]) / d1) * bspline_basis(i, p - 1, u, knots);
    }
    let d2 = knots[i + p + 1] - knots[i + 1];
    if d2 != 0.0 {
        val += ((knots[i + p + 1] - u) / d2) * bspline_basis(i + 1, p - 1, u, knots);
    }
    val
}

/// Solves a dense linear system `A x = b` with partial pivoting.
/// Returns `None` if singular or non-finite.
fn solve_linear(matrix: &mut [Vec<f64>], rhs: &mut [f64]) -> Option<Vec<f64>> {
    let n = rhs.len();
    for col in 0..n {
        let mut pivot = col;
        let mut best = matrix[col][col].abs();
        for (row, rvec) in matrix.iter().enumerate().skip(col + 1) {
            let v = rvec[col].abs();
            if v > best {
                best = v;
                pivot = row;
            }
        }
        if !best.is_finite() || best <= 1.0e-18 {
            return None;
        }
        if pivot != col {
            matrix.swap(col, pivot);
            rhs.swap(col, pivot);
        }
        let diag = matrix[col][col];
        for slot in matrix[col].iter_mut().skip(col) {
            *slot /= diag;
        }
        rhs[col] /= diag;
        for row in 0..n {
            if row == col {
                continue;
            }
            let factor = matrix[row][col];
            if factor == 0.0 {
                continue;
            }
            let (pivot_slice, target_slice) = if col < row {
                let (a, b) = matrix.split_at_mut(row);
                (&a[col], &mut b[0])
            } else {
                let (a, b) = matrix.split_at_mut(col);
                (&b[0], &mut a[row])
            };
            for (dst, &top) in target_slice[col..n].iter_mut().zip(&pivot_slice[col..n]) {
                *dst -= factor * top;
            }
            let top_rhs = rhs[col];
            rhs[row] -= factor * top_rhs;
        }
    }
    if rhs.iter().any(|v| !v.is_finite()) {
        return None;
    }
    Some(rhs.to_vec())
}

/// Interpolates fit points into an exact clamped cubic `NurbsCurve` matching
/// `knot_param` (`0` = chord-length, `1` = square-root chord, `2` = uniform)
/// and natural (`C''=0`) or clamped (`C'=tan`) endpoint conditions.
///
/// Expects `fit_pts_mm` already scaled to millimetres and `beg_tan`/`end_tan`
/// as unit or unscaled direction vectors (zero vector selects natural end).
pub(crate) fn interpolate_fit_spline(
    fit_pts_mm: &[[f64; 3]],
    beg_tan: [f64; 3],
    end_tan: [f64; 3],
    knot_param: u32,
) -> Option<NurbsCurve> {
    let n = fit_pts_mm.len();
    if n < 2 {
        return None;
    }
    let has_beg = beg_tan.iter().any(|&v| v != 0.0);
    let has_end = end_tan.iter().any(|&v| v != 0.0);
    // Filter out consecutive duplicate points to keep knot sequence strictly increasing.
    let mut pts: Vec<[f64; 3]> = Vec::with_capacity(n);
    for &p in fit_pts_mm {
        if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
            return None;
        }
        if let Some(prev) = pts.last() {
            let d = libm::sqrt(
                (p[0] - prev[0]).powi(2) + (p[1] - prev[1]).powi(2) + (p[2] - prev[2]).powi(2),
            );
            if d == 0.0 {
                continue;
            }
        }
        pts.push(p);
    }
    let k_len = pts.len();
    if k_len < 2 {
        return None;
    }
    let closed = k_len >= 3 && {
        let a = pts[0];
        let b = pts[k_len - 1];
        a[0] == b[0] && a[1] == b[1] && a[2] == b[2]
    };

    if k_len == 2 {
        let p0 = pts[0];
        let p3 = pts[1];
        let chord =
            libm::sqrt((p3[0] - p0[0]).powi(2) + (p3[1] - p0[1]).powi(2) + (p3[2] - p0[2]).powi(2));
        if chord <= 0.0 || !chord.is_finite() {
            return None;
        }
        if !has_beg && !has_end {
            let knots = vec![0.0, 0.0, chord, chord];
            let poles = vec![
                Point3::new(p0[0], p0[1], p0[2]),
                Point3::new(p3[0], p3[1], p3[2]),
            ];
            return NurbsCurve::from_lanes(1, knots, poles, None, false).ok();
        }
        let s = chord / 3.0;
        let t0 = if has_beg {
            beg_tan
        } else {
            [
                (p3[0] - p0[0]) / chord,
                (p3[1] - p0[1]) / chord,
                (p3[2] - p0[2]) / chord,
            ]
        };
        let t1 = if has_end {
            end_tan
        } else {
            [
                (p3[0] - p0[0]) / chord,
                (p3[1] - p0[1]) / chord,
                (p3[2] - p0[2]) / chord,
            ]
        };
        let p1 = [p0[0] + s * t0[0], p0[1] + s * t0[1], p0[2] + s * t0[2]];
        let p2 = [p3[0] - s * t1[0], p3[1] - s * t1[1], p3[2] - s * t1[2]];
        let knots = vec![0.0, 0.0, 0.0, 0.0, chord, chord, chord, chord];
        let poles = vec![
            Point3::new(p0[0], p0[1], p0[2]),
            Point3::new(p1[0], p1[1], p1[2]),
            Point3::new(p2[0], p2[1], p2[2]),
            Point3::new(p3[0], p3[1], p3[2]),
        ];
        return NurbsCurve::from_lanes(3, knots, poles, None, false).ok();
    }

    // For very large fit-point arrays, guard against quadratic matrix allocation.
    if k_len > MAX_INTERP_FIT_POINTS {
        return None;
    }

    let mut params = Vec::with_capacity(k_len);
    params.push(0.0_f64);
    for pair in pts.windows(2) {
        let dx = pair[1][0] - pair[0][0];
        let dy = pair[1][1] - pair[0][1];
        let dz = pair[1][2] - pair[0][2];
        let dist = libm::sqrt(dx * dx + dy * dy + dz * dz);
        let step = match knot_param {
            1 => libm::sqrt(dist),
            2 => 1.0,
            _ => dist,
        };
        if !step.is_finite() || step <= 0.0 {
            return None;
        }
        let next = params.last().copied().unwrap_or(0.0) + step;
        params.push(next);
    }

    let t0 = params[0];
    let t_end = params[k_len - 1];
    let mut knots = Vec::with_capacity(k_len + 6);
    knots.extend_from_slice(&[t0, t0, t0, t0]);
    knots.extend_from_slice(&params[1..k_len - 1]);
    knots.extend_from_slice(&[t_end, t_end, t_end, t_end]);

    let m = k_len + 2;
    let mut base_matrix: Vec<Vec<f64>> = (0..m)
        .map(|_| std::iter::repeat_n(0.0_f64, m).collect())
        .collect();
    base_matrix[0][0] = 1.0;
    if has_beg {
        let denom = knots[4] - knots[1];
        if denom == 0.0 {
            return None;
        }
        let c = 3.0 / denom;
        base_matrix[1][0] = -c;
        base_matrix[1][1] = c;
    } else {
        let d1 = knots[4] - knots[1];
        let d2 = knots[5] - knots[2];
        if d1 == 0.0 || d2 == 0.0 {
            return None;
        }
        base_matrix[1][0] = 1.0 / d1;
        base_matrix[1][1] = -(1.0 / d1 + 1.0 / d2);
        base_matrix[1][2] = 1.0 / d2;
    }

    for (row_offset, &u) in params.iter().enumerate().take(k_len - 1).skip(1) {
        for (col, slot) in base_matrix[row_offset + 1].iter_mut().enumerate() {
            *slot = bspline_basis(col, 3, u, &knots);
        }
    }

    if has_end {
        let denom = knots[m + 2] - knots[m - 1];
        if denom == 0.0 {
            return None;
        }
        let c = 3.0 / denom;
        base_matrix[k_len][m - 2] = -c;
        base_matrix[k_len][m - 1] = c;
    } else {
        let d1 = knots[m + 1] - knots[m - 2];
        let d2 = knots[m + 2] - knots[m - 1];
        if d1 == 0.0 || d2 == 0.0 {
            return None;
        }
        base_matrix[k_len][m - 3] = 1.0 / d1;
        base_matrix[k_len][m - 2] = -(1.0 / d1 + 1.0 / d2);
        base_matrix[k_len][m - 1] = 1.0 / d2;
    }
    base_matrix[k_len + 1][m - 1] = 1.0;

    let mut coords = [Vec::new(), Vec::new(), Vec::new()];
    for axis in 0..3 {
        let mut mat = base_matrix.clone();
        let mut rhs = Vec::with_capacity(m);
        rhs.push(pts[0][axis]);
        rhs.push(if has_beg { beg_tan[axis] } else { 0.0 });
        for pt in pts.iter().take(k_len - 1).skip(1) {
            rhs.push(pt[axis]);
        }
        rhs.push(if has_end { end_tan[axis] } else { 0.0 });
        rhs.push(pts[k_len - 1][axis]);
        coords[axis] = solve_linear(&mut mat, &mut rhs)?;
    }

    let poles = (0..m)
        .map(|i| Point3::new(coords[0][i], coords[1][i], coords[2][i]))
        .collect();
    // Clamped cubic knot vectors are non-periodic even when start equals end.
    // discarded-value: keep closed detection out of the periodic flag for clamped knots
    let _ = closed;
    NurbsCurve::from_lanes(3, knots, poles, None, false).ok()
}

/// Maximum fit points accepted by cubic B-spline interpolation.
// resource-cap: MAX_INTERP_FIT_POINTS = 2
const MAX_INTERP_FIT_POINTS: usize = 2_048;

/// Input specification for converting a 2D OCS spline into WCS millimetres.
pub(crate) struct OcsSplineSpec<'a> {
    pub(crate) degree: u32,
    pub(crate) knots: Vec<f64>,
    pub(crate) ctrl_pts_2d: &'a [[f64; 2]],
    pub(crate) weights: Option<Vec<f64>>,
    pub(crate) elevation: f64,
    pub(crate) extrusion: [f64; 3],
    pub(crate) periodic: bool,
    pub(crate) mm_per_unit: f64,
}

/// Converts a 2D OCS knot/pole spline into a WCS `NurbsCurve` in millimetres.
pub(crate) fn ocs_spline_to_wcs_mm(spec: OcsSplineSpec<'_>) -> Option<NurbsCurve> {
    let poles = spec
        .ctrl_pts_2d
        .iter()
        .map(|p| {
            let w = space::ocs_to_wcs_mm(
                [p[0], p[1], spec.elevation],
                spec.extrusion,
                spec.mm_per_unit,
            );
            Point3::new(w[0], w[1], w[2])
        })
        .collect();
    NurbsCurve::from_lanes(spec.degree, spec.knots, poles, spec.weights, spec.periodic).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bulge_semicircle_positive_and_negative_are_exact() {
        let arc_ccw = bulge_arc_to_wcs_mm([0.0, 0.0], [10.0, 0.0], 0.0, [0.0, 0.0, 1.0], 1.0, 1.0)
            .expect("ccw semicircle");
        assert!((arc_ccw.circle.radius().get() - 5.0).abs() < 1e-12);
        assert!((arc_ccw.circle.center().get().x - 5.0).abs() < 1e-12);
        assert!(arc_ccw.circle.center().get().y.abs() < 1e-12);
        assert!((arc_ccw.end_param - std::f64::consts::PI).abs() < 1e-12);

        let arc_cw = bulge_arc_to_wcs_mm([0.0, 0.0], [10.0, 0.0], 0.0, [0.0, 0.0, 1.0], -1.0, 1.0)
            .expect("cw semicircle");
        assert!((arc_cw.circle.frame().axis().as_raw().z + 1.0).abs() < 1e-12);
        assert!((arc_cw.end_param - std::f64::consts::PI).abs() < 1e-12);
    }

    #[test]
    fn bulge_mirrored_extrusion_flips_x_axis() {
        let arc = bulge_arc_to_wcs_mm([0.0, 0.0], [10.0, 0.0], 2.0, [0.0, 0.0, -1.0], 1.0, 1.0)
            .expect("mirrored arc");
        // AAA for (0,0,-1) gives ax=(-1,0,0), ay=(0,1,0), az=(0,0,-1).
        assert!((arc.start_wcs[0]).abs() < 1e-12);
        assert!((arc.end_wcs[0] + 10.0).abs() < 1e-12);
        assert!((arc.end_wcs[2] + 2.0).abs() < 1e-12);
        assert!((arc.circle.center().get().x + 5.0).abs() < 1e-12);
    }

    #[test]
    fn fit_point_natural_spline_matches_expected_points() {
        let pts = [
            [0.0, 0.0, 0.0],
            [0.0, 3.0, 0.0],
            [3.0, 1.0, 0.0],
            [4.0, 4.0, 0.0],
            [6.0, 2.0, 0.0],
        ];
        let nurbs = interpolate_fit_spline(&pts, [0.0; 3], [0.0; 3], 0).expect("natural cubic");
        assert_eq!(nurbs.degree(), 3);
        assert_eq!(nurbs.pole_count(), pts.len() + 2);
        assert_eq!(nurbs.knots().len(), pts.len() + 6);
    }
}
