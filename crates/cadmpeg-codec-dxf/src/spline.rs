// SPDX-License-Identifier: Apache-2.0
//! Fit-point B-spline interpolation and DXF `TEXT`/`MTEXT` formatting helpers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::Point3;

/// Minimum distance between consecutive fit points (mm) to avoid duplicates.
const FIT_POINT_COINCIDENCE_TOL: f64 = 1.0e-12;
/// Minimum non-singular denominator magnitude for basis/tridiagonal solves.
const PIVOT_TOL: f64 = 1.0e-18;
/// Minimum denominator for quadratic three-point interpolation.
const QUAD_PARAM_TOL: f64 = 1.0e-12;

/// Evaluates a rational or non-rational B-spline curve at parameter `u` using
/// Cox-de Boor recursion (used to place exact edge start/end vertices).
pub(crate) fn evaluate_nurbs_point(curve: &NurbsCurve, u: f64) -> Option<[f64; 3]> {
    let degree = usize::try_from(curve.degree()).ok()?;
    let knots = curve.knots().as_slice();
    let poles = curve.pole_rows().raw_points();
    let weights = curve.pole_rows().weights();
    let n = poles.len();
    if n == 0 {
        return None;
    }
    let mut num = [0.0_f64; 3];
    let mut den = 0.0_f64;
    for (i, pole) in poles.iter().enumerate() {
        let basis = bspline_basis(i, degree, u, knots);
        if basis == 0.0 {
            continue;
        }
        let w = weights
            .as_ref()
            .and_then(|ws| ws.get(i).copied())
            .unwrap_or(1.0);
        let bw = basis * w;
        num[0] += bw * pole.x;
        num[1] += bw * pole.y;
        num[2] += bw * pole.z;
        den += bw;
    }
    if !den.is_finite() || den.abs() <= PIVOT_TOL {
        return None;
    }
    let pt = [num[0] / den, num[1] / den, num[2] / den];
    (pt[0].is_finite() && pt[1].is_finite() && pt[2].is_finite()).then_some(pt)
}

/// Interpolates a clamped cubic B-spline (or degree-1/2 for 2–3 points) through
/// `fit_points` (already in mm) using chord-length parameterization.
pub(crate) fn interpolate_fit_points(fit_points: &[[f64; 3]]) -> Option<NurbsCurve> {
    let mut pts: Vec<[f64; 3]> = Vec::with_capacity(fit_points.len());
    for &p in fit_points {
        if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
            return None;
        }
        if let Some(&prev) = pts.last() {
            let d = dist3(prev, p);
            if d <= FIT_POINT_COINCIDENCE_TOL {
                continue;
            }
        }
        pts.push(p);
    }
    let n = pts.len();
    if n < 2 {
        return None;
    }
    if n == 2 {
        let poles = vec![
            Point3::new(pts[0][0], pts[0][1], pts[0][2]),
            Point3::new(pts[1][0], pts[1][1], pts[1][2]),
        ];
        return NurbsCurve::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0], poles, None, false).ok();
    }
    let params = chord_params(&pts)?;
    let last_p = *params.last()?;
    if !last_p.is_finite() || last_p <= 0.0 {
        return None;
    }
    if n == 3 {
        let poles = pts
            .iter()
            .map(|p| Point3::new(p[0], p[1], p[2]))
            .collect::<Vec<_>>();
        // Degree-2 curve through 3 points: solve midpoint control point for t = params[1].
        let t = params[1];
        let one_m = 1.0 - t;
        let denom = 2.0 * one_m * t;
        if denom.abs() <= QUAD_PARAM_TOL {
            return None;
        }
        let mid = [
            (pts[1][0] - one_m * one_m * pts[0][0] - t * t * pts[2][0]) / denom,
            (pts[1][1] - one_m * one_m * pts[0][1] - t * t * pts[2][1]) / denom,
            (pts[1][2] - one_m * one_m * pts[0][2] - t * t * pts[2][2]) / denom,
        ];
        if !mid[0].is_finite() || !mid[1].is_finite() || !mid[2].is_finite() {
            return None;
        }
        let exact_poles = vec![poles[0], Point3::new(mid[0], mid[1], mid[2]), poles[2]];
        return NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            exact_poles,
            None,
            false,
        )
        .ok();
    }

    // Natural clamped cubic B-spline interpolation with `n + 2` poles and
    // interior knots `params[1..n - 1]`. Every row is strictly tridiagonal.
    let degree = 3_usize;
    let last_pt = n.checked_sub(1)?;
    let t0 = params[0];
    let t_end = params[last_pt];
    let knot_count = n.checked_add(6)?;
    let mut knots = Vec::with_capacity(knot_count);
    knots.extend_from_slice(&[t0, t0, t0, t0]);
    knots.extend_from_slice(&params[1..last_pt]);
    knots.extend_from_slice(&[t_end, t_end, t_end, t_end]);

    let m = n.checked_add(2)?;
    let mut rows: Vec<[f64; 3]> = std::iter::repeat_n([0.0_f64; 3], m).collect();
    rows[0][1] = 1.0;
    let d1_start = knots[4] - knots[1];
    let d2_start = knots[5] - knots[2];
    if d1_start.abs() <= PIVOT_TOL || d2_start.abs() <= PIVOT_TOL {
        return None;
    }
    rows[1][0] = 1.0 / d1_start;
    rows[1][1] = -(1.0 / d1_start + 1.0 / d2_start);
    rows[1][2] = 1.0 / d2_start;

    for (row_offset, &u) in params.iter().enumerate().take(last_pt).skip(1) {
        let row = row_offset.checked_add(1)?;
        let c2 = row_offset.checked_add(2)?;
        rows[row][0] = bspline_basis(row_offset, degree, u, &knots);
        rows[row][1] = bspline_basis(row, degree, u, &knots);
        rows[row][2] = bspline_basis(c2, degree, u, &knots);
    }

    let m_minus_2 = m.checked_sub(2)?;
    let m_minus_1 = m.checked_sub(1)?;
    let m_plus_1 = m.checked_add(1)?;
    let m_plus_2 = m.checked_add(2)?;
    let d1_end = knots[m_plus_1] - knots[m_minus_2];
    let d2_end = knots[m_plus_2] - knots[m_minus_1];
    if d1_end.abs() <= PIVOT_TOL || d2_end.abs() <= PIVOT_TOL {
        return None;
    }
    rows[n][0] = 1.0 / d1_end;
    rows[n][1] = -(1.0 / d1_end + 1.0 / d2_end);
    rows[n][2] = 1.0 / d2_end;
    rows[m_minus_1][1] = 1.0;

    let factors = factor_tridiagonal(rows)?;
    let mut rx: Vec<f64> = std::iter::repeat_n(0.0_f64, m).collect();
    let mut ry: Vec<f64> = std::iter::repeat_n(0.0_f64, m).collect();
    let mut rz: Vec<f64> = std::iter::repeat_n(0.0_f64, m).collect();
    rx[0] = pts[0][0];
    ry[0] = pts[0][1];
    rz[0] = pts[0][2];
    for (i, p) in pts.iter().enumerate().take(last_pt).skip(1) {
        let row = i.checked_add(1)?;
        rx[row] = p[0];
        ry[row] = p[1];
        rz[row] = p[2];
    }
    rx[m_minus_1] = pts[last_pt][0];
    ry[m_minus_1] = pts[last_pt][1];
    rz[m_minus_1] = pts[last_pt][2];

    let cx = solve_tridiagonal(&factors, &mut rx)?;
    let cy = solve_tridiagonal(&factors, &mut ry)?;
    let cz = solve_tridiagonal(&factors, &mut rz)?;

    let mut poles = Vec::with_capacity(m);
    for ((&x, &y), &z) in cx.iter().zip(&cy).zip(&cz) {
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return None;
        }
        poles.push(Point3::new(x, y, z));
    }
    NurbsCurve::from_lanes(3, knots, poles, None, false).ok()
}

/// Cleans basic `AutoCAD` `TEXT` (`%%d`, `%%p`, `%%c`) and `MTEXT` (`\P`, `\\`,
/// `\{`, `\}`) formatting codes into plain Unicode display text.
pub(crate) fn clean_dxf_text(raw: &str, is_mtext: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%' && chars.peek() == Some(&'%') {
            chars.next();
            match chars.peek().copied() {
                Some('d' | 'D') => {
                    chars.next();
                    out.push('\u{00B0}');
                }
                Some('p' | 'P') => {
                    chars.next();
                    out.push('\u{00B1}');
                }
                Some('c' | 'C') => {
                    chars.next();
                    out.push('\u{2205}');
                }
                Some('%') => {
                    chars.next();
                    out.push('%');
                }
                Some('u' | 'U' | 'o' | 'O') => {
                    chars.next();
                }
                _ => out.push_str("%%"),
            }
            continue;
        }
        if is_mtext && ch == '\\' {
            match chars.peek().copied() {
                Some('P' | 'p') => {
                    chars.next();
                    out.push('\n');
                }
                Some('\\') => {
                    chars.next();
                    out.push('\\');
                }
                Some('{') => {
                    chars.next();
                    out.push('{');
                }
                Some('}') => {
                    chars.next();
                    out.push('}');
                }
                Some('~') => {
                    chars.next();
                    out.push(' ');
                }
                Some('L' | 'l' | 'O' | 'o' | 'K' | 'k') => {
                    chars.next();
                }
                Some('A' | 'C' | 'F' | 'f' | 'H' | 'Q' | 'T' | 'W' | 'S') => {
                    // Skip inline formatting code up to ';'.
                    chars.next();
                    for next in chars.by_ref() {
                        if next == ';' {
                            break;
                        }
                    }
                }
                _ => out.push(ch),
            }
            continue;
        }
        if is_mtext && (ch == '{' || ch == '}') {
            continue;
        }
        out.push(ch);
    }
    out
}

fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dz = b[2] - a[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn chord_params(pts: &[[f64; 3]]) -> Option<Vec<f64>> {
    let mut acc = Vec::with_capacity(pts.len());
    acc.push(0.0_f64);
    let mut total = 0.0_f64;
    for pair in pts.windows(2) {
        total += dist3(pair[0], pair[1]);
        acc.push(total);
    }
    if !total.is_finite() || total <= 0.0 {
        return None;
    }
    for v in &mut acc {
        *v /= total;
    }
    if let Some(last) = acc.last_mut() {
        *last = 1.0;
    }
    Some(acc)
}

fn bspline_basis(i: usize, p: usize, u: f64, knots: &[f64]) -> f64 {
    let Some(i1) = i.checked_add(1) else {
        return 0.0;
    };
    if p == 0 {
        let last = knots.last().copied().unwrap_or(0.0);
        let (Some(&k0), Some(&k1)) = (knots.get(i), knots.get(i1)) else {
            return 0.0;
        };
        if k0 <= u && u < k1 {
            return 1.0;
        }
        if u == last && k0 < k1 && k1 == last {
            return 1.0;
        }
        return 0.0;
    }
    let (Some(ip), Some(pm1)) = (i.checked_add(p), p.checked_sub(1)) else {
        return 0.0;
    };
    let Some(ip1) = ip.checked_add(1) else {
        return 0.0;
    };
    let (Some(&ki), Some(&kip), Some(&ki1), Some(&kip1)) =
        (knots.get(i), knots.get(ip), knots.get(i1), knots.get(ip1))
    else {
        return 0.0;
    };
    let mut val = 0.0;
    let d1 = kip - ki;
    if d1 != 0.0 {
        val += ((u - ki) / d1) * bspline_basis(i, pm1, u, knots);
    }
    let d2 = kip1 - ki1;
    if d2 != 0.0 {
        val += ((kip1 - u) / d2) * bspline_basis(i1, pm1, u, knots);
    }
    val
}

type TridiagFactors = (Vec<f64>, Vec<[f64; 3]>, Vec<bool>);

fn factor_tridiagonal(mut rows: Vec<[f64; 3]>) -> Option<TridiagFactors> {
    let n = rows.len();
    let mut l: Vec<f64> = std::iter::repeat_n(0.0_f64, n).collect();
    let mut u: Vec<[f64; 3]> = std::iter::repeat_n([0.0_f64; 3], n).collect();
    let mut swapped: Vec<bool> = std::iter::repeat_n(false, n).collect();
    for i in 0..n {
        let mut cur = if i == 0 {
            [rows[0][1], rows[0][2], 0.0]
        } else {
            u[i]
        };
        let next_i = i.checked_add(1)?;
        if next_i < n {
            let next = rows[next_i];
            if next[0].abs() > cur[0].abs() {
                swapped[i] = true;
                rows[next_i] = cur;
                cur = next;
            }
            if !cur[0].is_finite() || cur[0].abs() <= PIVOT_TOL {
                return None;
            }
            let mult = rows[next_i][0] / cur[0];
            l[i] = mult;
            u[next_i] = [
                rows[next_i][1] - mult * cur[1],
                rows[next_i][2] - mult * cur[2],
                0.0,
            ];
        } else if !cur[0].is_finite() || cur[0].abs() <= PIVOT_TOL {
            return None;
        }
        u[i] = cur;
    }
    Some((l, u, swapped))
}

fn solve_tridiagonal(factors: &TridiagFactors, rhs: &mut [f64]) -> Option<Vec<f64>> {
    let (l, u, swapped) = factors;
    let n = rhs.len();
    if n == 0 || l.len() != n || u.len() != n || swapped.len() != n {
        return None;
    }
    let last = n.checked_sub(1)?;
    for i in 0..last {
        let next_i = i.checked_add(1)?;
        if swapped[i] {
            rhs.swap(i, next_i);
        }
        rhs[next_i] -= l[i] * rhs[i];
    }
    let mut x: Vec<f64> = std::iter::repeat_n(0.0_f64, n).collect();
    for i in (0..n).rev() {
        let mut sum = rhs[i];
        if let Some(&xi1) = i.checked_add(1).and_then(|idx| x.get(idx)) {
            sum -= u[i][1] * xi1;
        }
        if let Some(&xi2) = i.checked_add(2).and_then(|idx| x.get(idx)) {
            sum -= u[i][2] * xi2;
        }
        let val = sum / u[i][0];
        if !val.is_finite() {
            return None;
        }
        x[i] = val;
    }
    Some(x)
}
