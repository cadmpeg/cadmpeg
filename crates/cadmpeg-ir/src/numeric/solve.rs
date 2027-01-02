// SPDX-License-Identifier: Apache-2.0
//! Scaled geometric least-squares solves and dense linear systems.

use crate::math::Vector3;
use crate::scalar::FiniteReal;
use crate::scalar::FiniteVector3;

/// Scalar least-squares step along a finite nonzero tangent. Exact products
/// retain the quotient when either squared norms or projections overflow or underflow.
pub fn projection_step(tangent: Vector3, residual: Vector3) -> Option<FiniteReal> {
    if !tangent.is_finite() || !residual.is_finite() {
        return None;
    }
    let mut numerator = crate::scalar::sum::ExactSignedSum::default();
    let mut denominator = crate::scalar::sum::ExactSignedSum::default();
    for (t, r) in [
        (tangent.x, residual.x),
        (tangent.y, residual.y),
        (tangent.z, residual.z),
    ] {
        numerator.add_product(t, r);
        denominator.add_product(t, t);
    }
    let denominator = denominator.finish()?;
    numerator.finish().map_or(Some(FiniteReal::ZERO), |value| {
        value.quotient(denominator).ok()
    })
}

/// Scalar least-squares step along a finite nonzero tangent, using guarded
/// plain `f64` arithmetic inside the normal-product range and falling back to
/// `exact_small_dot` on cancellation or [`projection_step`] outside the range
/// or on non-normal intermediate values.
pub fn projection_step_plain(tangent: Vector3, residual: Vector3) -> Option<FiniteReal> {
    if !tangent.is_finite() || !residual.is_finite() {
        return None;
    }
    let (tx, ty, tz) = (tangent.x, tangent.y, tangent.z);
    let (rx, ry, rz) = (residual.x, residual.y, residual.z);
    let max_t = max_finite(max_finite(tx.abs(), ty.abs()), tz.abs());
    if max_t == 0.0 {
        return None;
    }
    let max_r = max_finite(max_finite(rx.abs(), ry.abs()), rz.abs());
    if max_r == 0.0 {
        return Some(FiniteReal::ZERO);
    }
    if (1.0e-100..=1.0e100).contains(&max_t) && (1.0e-100..=1.0e100).contains(&max_r) {
        let t_sq = (tx * tx + ty * ty) + tz * tz;
        if t_sq.is_normal() {
            let p0 = tx * rx;
            let p1 = ty * ry;
            let p2 = tz * rz;
            let normal_product =
                |a: f64, b: f64, p: f64| a == 0.0 || b == 0.0 || p.abs() >= f64::MIN_POSITIVE;
            if normal_product(tx, rx, p0)
                && normal_product(ty, ry, p1)
                && normal_product(tz, rz, p2)
            {
                let sum = (p0 + p1) + p2;
                let scale = max_finite(max_finite(p0.abs(), p1.abs()), p2.abs());
                if scale == 0.0 {
                    return Some(FiniteReal::ZERO);
                }
                if sum.is_finite() && sum.abs() >= 1.0e-3 * scale {
                    if let Some(q) = FiniteReal::new(sum / t_sq).filter(|q| q.get().is_normal()) {
                        return Some(q);
                    }
                } else if let Some(exact_num) =
                    crate::scalar::sum::exact_small_dot([tx, ty, tz], [rx, ry, rz], [p0, p1, p2])
                {
                    if exact_num.get() == 0.0 {
                        return Some(FiniteReal::ZERO);
                    }
                    let q = exact_num.get() / t_sq;
                    if q.is_normal() {
                        return FiniteReal::new(q);
                    }
                }
            }
        }
    }
    projection_step(tangent, residual)
}

/// Pre-factored two-column normal-equation system for repeated solves against
/// the same surface partial derivatives `(du, dv)`.
#[derive(Clone, Copy, Debug)]
pub struct LeastSquares2x3 {
    du: Vector3,
    dv: Vector3,
    du_scale: f64,
    dv_scale: f64,
    du_squared: f64,
    mixed: f64,
    dv_squared: f64,
    determinant: f64,
}

impl LeastSquares2x3 {
    /// Factor the column-scaled Gram system for `(du, dv)`, returning `None`
    /// when either column vanishes or the columns are numerically rank-deficient.
    #[inline]
    #[must_use]
    pub fn new(du: FiniteVector3, dv: FiniteVector3) -> Option<Self> {
        let (du, dv) = (du.get(), dv.get());
        let du_scale = du.x.abs().max(du.y.abs()).max(du.z.abs());
        let dv_scale = dv.x.abs().max(dv.y.abs()).max(dv.z.abs());
        if du_scale == 0.0 || dv_scale == 0.0 {
            return None;
        }
        let du = Vector3::new(du.x / du_scale, du.y / du_scale, du.z / du_scale);
        let dv = Vector3::new(dv.x / dv_scale, dv.y / dv_scale, dv.z / dv_scale);
        let du_squared = unit_norm_sq(du);
        let dv_squared = unit_norm_sq(dv);
        let mixed = dot3_inline([du.x, du.y, du.z], [dv.x, dv.y, dv.z]);
        let determinant = du_squared.mul_add(dv_squared, -mixed * mixed);
        if determinant <= f64::EPSILON * du_squared * dv_squared {
            return None;
        }
        Some(Self {
            du,
            dv,
            du_scale,
            dv_scale,
            du_squared,
            mixed,
            dv_squared,
            determinant,
        })
    }

    /// Solve the factored system for `residual`, bit-identical to
    /// [`least_squares_step`].
    #[inline]
    #[must_use]
    pub fn solve(&self, residual: Vector3) -> Option<(FiniteReal, FiniteReal)> {
        if !residual.is_finite() {
            return None;
        }
        if residual.x == 0.0 && residual.y == 0.0 && residual.z == 0.0 {
            return Some((FiniteReal::ZERO, FiniteReal::ZERO));
        }
        let &Self {
            du,
            dv,
            du_scale,
            dv_scale,
            du_squared,
            mixed,
            dv_squared,
            determinant,
        } = self;
        let r_a = [residual.x, residual.y, residual.z];
        let du_residual = plain_or_small_dot3([du.x, du.y, du.z], r_a);
        let dv_residual = plain_or_small_dot3([dv.x, dv.y, dv.z], r_a);
        let fast = (|| {
            let du_residual = du_residual?;
            let dv_residual = dv_residual?;
            let (u_numerator, v_numerator) = if mixed == 0.0 {
                let u = dv_squared * du_residual;
                let v = du_squared * dv_residual;
                if (u != 0.0 && !u.is_normal())
                    || (u == 0.0 && du_residual != 0.0)
                    || (v != 0.0 && !v.is_normal())
                    || (v == 0.0 && dv_residual != 0.0)
                {
                    return None;
                }
                (u, v)
            } else {
                let u = plain_or_small_dot2([dv_squared, -mixed], [du_residual, dv_residual])?;
                let v = plain_or_small_dot2([du_squared, -mixed], [dv_residual, du_residual])?;
                (u, v)
            };
            let u_denominator = determinant * du_scale;
            let v_denominator = determinant * dv_scale;
            if !u_denominator.is_normal() || !v_denominator.is_normal() {
                return None;
            }
            let admitted = |value: f64, numerator: f64| {
                FiniteReal::normal_or_zero(value)
                    .filter(|value| value.get() != 0.0 || numerator == 0.0)
            };
            Some((
                admitted(u_numerator / u_denominator, u_numerator)?,
                admitted(v_numerator / v_denominator, v_numerator)?,
            ))
        })();
        if let Some(step) = fast {
            return Some(step);
        }
        self.solve_exact(residual)
    }

    #[cold]
    #[inline(never)]
    fn solve_exact(&self, residual: Vector3) -> Option<(FiniteReal, FiniteReal)> {
        let &Self {
            du,
            dv,
            du_scale,
            dv_scale,
            du_squared,
            mixed,
            dv_squared,
            determinant,
        } = self;
        let mut u_numerator = crate::scalar::sum::ExactSignedSum::default();
        let mut v_numerator = crate::scalar::sum::ExactSignedSum::default();
        for (u, v, r) in [
            (du.x, dv.x, residual.x),
            (du.y, dv.y, residual.y),
            (du.z, dv.z, residual.z),
        ] {
            u_numerator.add_factors([dv_squared, u, r]);
            u_numerator.add_factors([-mixed, v, r]);
            v_numerator.add_factors([du_squared, v, r]);
            v_numerator.add_factors([-mixed, u, r]);
        }
        let mut u_denominator = crate::scalar::sum::ExactSignedSum::default();
        u_denominator.add_product(determinant, du_scale);
        let mut v_denominator = crate::scalar::sum::ExactSignedSum::default();
        v_denominator.add_product(determinant, dv_scale);
        let u_denominator = u_denominator.finish()?;
        let v_denominator = v_denominator.finish()?;
        let u = u_numerator
            .finish()
            .map_or(Some(FiniteReal::ZERO), |value| {
                value.quotient(u_denominator).ok()
            })?;
        let v = v_numerator
            .finish()
            .map_or(Some(FiniteReal::ZERO), |value| {
                value.quotient(v_denominator).ok()
            })?;
        Some((u, v))
    }
}

/// Solve a two-column least-squares step without imposing an absolute rank scale.
pub fn least_squares_step(
    du: FiniteVector3,
    dv: FiniteVector3,
    residual: Vector3,
) -> Option<(FiniteReal, FiniteReal)> {
    if !residual.is_finite() {
        return None;
    }
    LeastSquares2x3::new(du, dv)?.solve(residual)
}

enum PlainDot<const N: usize> {
    Exact(f64),
    Cancelled([f64; N]),
    Underflow,
}

/// Exact left-to-right IEEE-754 dot product guard shared by 2- and 3-lane
/// callers. Reports whether every product is normal-or-exact-zero and whether
/// the sum cancels below `scale * EPSILON`.
#[inline]
fn try_plain_dot<const N: usize>(a: [f64; N], b: [f64; N]) -> PlainDot<N> {
    let mut products = [0.0; N];
    let mut scale = 0.0_f64;
    let mut sum = 0.0_f64;
    for i in 0..N {
        let p = a[i] * b[i];
        let abs = p.abs();
        if abs < f64::MIN_POSITIVE && a[i] != 0.0 && b[i] != 0.0 {
            return PlainDot::Underflow;
        }
        products[i] = p;
        scale = scale.max(abs);
        sum += p;
    }
    if sum.is_finite() && sum.abs() >= scale * f64::EPSILON {
        PlainDot::Exact(sum)
    } else {
        PlainDot::Cancelled(products)
    }
}

/// Exact left-to-right IEEE-754 dot product when every product is
/// normal-or-exact-zero and the sum does not cancel below `scale * EPSILON`,
/// falling back directly to [`crate::scalar::sum::exact_small_dot`] without re-running
/// the plain check.
#[inline]
fn plain_or_small_dot2(a: [f64; 2], b: [f64; 2]) -> Option<f64> {
    plain_or_small_dot(a, b)
}

#[inline]
fn plain_or_small_dot3(a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    plain_or_small_dot(a, b)
}

#[inline]
fn plain_or_small_dot<const N: usize>(a: [f64; N], b: [f64; N]) -> Option<f64> {
    match try_plain_dot(a, b) {
        PlainDot::Exact(sum) => Some(sum),
        PlainDot::Cancelled(products) => {
            crate::scalar::sum::exact_small_dot(a, b, products).map(FiniteReal::get)
        }
        PlainDot::Underflow => None,
    }
}

#[cfg(test)]
#[inline]
fn plain_dot3(a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    match try_plain_dot(a, b) {
        PlainDot::Exact(sum) => Some(sum),
        PlainDot::Cancelled(_) | PlainDot::Underflow => None,
    }
}

#[inline]
fn unit_norm_sq(v: Vector3) -> f64 {
    let (px, py, pz) = (v.x * v.x, v.y * v.y, v.z * v.z);
    if (px < f64::MIN_POSITIVE && v.x != 0.0)
        || (py < f64::MIN_POSITIVE && v.y != 0.0)
        || (pz < f64::MIN_POSITIVE && v.z != 0.0)
    {
        let a = [v.x, v.y, v.z];
        crate::scalar::sum::dot_after_plain(a, a, [px, py, pz])
    } else {
        ((0.0 + px) + py) + pz
    }
}

#[inline]
fn dot3_inline(a: [f64; 3], b: [f64; 3]) -> f64 {
    match try_plain_dot(a, b) {
        PlainDot::Exact(sum) => sum,
        PlainDot::Cancelled(products) => crate::scalar::sum::dot_after_plain(a, b, products),
        PlainDot::Underflow => {
            crate::scalar::sum::dot_after_plain(a, b, [a[0] * b[0], a[1] * b[1], a[2] * b[2]])
        }
    }
}

#[inline]
fn max_finite(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

#[inline]
fn min_finite(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

#[inline]
fn max3_abs_finite(v: Vector3) -> f64 {
    max_finite(max_finite(v.x.abs(), v.y.abs()), v.z.abs())
}

#[inline]
fn dot3_finite_bounded(a: [f64; 3], b: [f64; 3]) -> f64 {
    let p0 = a[0] * b[0];
    let p1 = a[1] * b[1];
    let p2 = a[2] * b[2];
    let abs0 = p0.abs();
    let abs1 = p1.abs();
    let abs2 = p2.abs();
    let maybe_subnormal = min_finite(min_finite(abs0, abs1), abs2) < f64::MIN_POSITIVE;
    if !maybe_subnormal
        || !((abs0 < f64::MIN_POSITIVE && a[0] != 0.0 && b[0] != 0.0)
            || (abs1 < f64::MIN_POSITIVE && a[1] != 0.0 && b[1] != 0.0)
            || (abs2 < f64::MIN_POSITIVE && a[2] != 0.0 && b[2] != 0.0))
    {
        let scale = max_finite(max_finite(abs0, abs1), abs2);
        let sum = ((0.0 + p0) + p1) + p2;
        if sum.abs() >= scale * f64::EPSILON {
            return sum;
        }
    }
    crate::scalar::sum::dot_after_plain(a, b, [p0, p1, p2])
}

#[inline]
fn normal_or_small_dot3(a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    let p0 = a[0] * b[0];
    let p1 = a[1] * b[1];
    let p2 = a[2] * b[2];
    let scale = max_finite(max_finite(p0.abs(), p1.abs()), p2.abs());
    if scale < 1.0e-250 {
        return None;
    }
    let sum = ((0.0 + p0) + p1) + p2;
    if sum.abs() >= scale * f64::EPSILON {
        return Some(sum);
    }
    crate::scalar::sum::exact_small_dot(a, b, [p0, p1, p2]).map(FiniteReal::get)
}

#[cold]
#[inline(never)]
fn fast_gauss_newton_step_slow(
    du: FiniteVector3,
    dv: FiniteVector3,
    residual: Vector3,
) -> Option<(FiniteReal, FiniteReal)> {
    let (du_v, dv_v) = (du.get(), dv.get());
    let du_s = max3_abs_finite(du_v);
    let dv_s = max3_abs_finite(dv_v);
    let res_s = max3_abs_finite(residual);
    if (1.0e-100..=1.0e100).contains(&du_s)
        && (1.0e-100..=1.0e100).contains(&dv_s)
        && res_s <= 1.0e100
    {
        let du_a = [du_v.x, du_v.y, du_v.z];
        let dv_a = [dv_v.x, dv_v.y, dv_v.z];
        let r_a = [residual.x, residual.y, residual.z];
        let juu = if (1.0e-70..=1.0e70).contains(&du_s) {
            (du_v.x * du_v.x + du_v.y * du_v.y) + du_v.z * du_v.z
        } else {
            dot3_finite_bounded(du_a, du_a)
        };
        let juv = dot3_finite_bounded(du_a, dv_a);
        let jvv = if (1.0e-70..=1.0e70).contains(&dv_s) {
            (dv_v.x * dv_v.x + dv_v.y * dv_v.y) + dv_v.z * dv_v.z
        } else {
            dot3_finite_bounded(dv_a, dv_a)
        };
        let j_det = juu * jvv - juv * juv;
        if j_det > 1.0e-14 * (juu * jvv) {
            let gu = dot3_finite_bounded(du_a, r_a);
            let gv = dot3_finite_bounded(dv_a, r_a);
            let step_u = (jvv * gu - juv * gv) / j_det;
            let step_v = (juu * gv - juv * gu) / j_det;
            if let (Some(step_u), Some(step_v)) = (FiniteReal::new(step_u), FiniteReal::new(step_v))
            {
                return Some((step_u, step_v));
            }
        }
    }
    least_squares_step(du, dv, residual)
}

/// Solve the normal-range 2×2 Gauss-Newton system directly in IEEE-754
/// binary64, avoiding `ExactSignedSum` stalls when `du · r ≈ 0` at
/// convergence. Falls back to [`least_squares_step`] for extreme scales or
/// ill-conditioned Jacobians.
#[inline]
#[must_use]
pub fn fast_gauss_newton_step(
    du: FiniteVector3,
    dv: FiniteVector3,
    residual: Vector3,
) -> Option<(FiniteReal, FiniteReal)> {
    if !residual.is_finite() {
        return None;
    }
    let (du_v, dv_v) = (du.get(), dv.get());
    let du_s = max3_abs_finite(du_v);
    let dv_s = max3_abs_finite(dv_v);
    let res_s = max3_abs_finite(residual);
    if (1.0e-70..=1.0e70).contains(&du_s) && (1.0e-70..=1.0e70).contains(&dv_s) && res_s <= 1.0e70 {
        if res_s == 0.0 {
            return Some((FiniteReal::ZERO, FiniteReal::ZERO));
        }
        let du_a = [du_v.x, du_v.y, du_v.z];
        let dv_a = [dv_v.x, dv_v.y, dv_v.z];
        let r_a = [residual.x, residual.y, residual.z];
        if let (Some(juv), Some(gu), Some(gv)) = (
            normal_or_small_dot3(du_a, dv_a),
            normal_or_small_dot3(du_a, r_a),
            normal_or_small_dot3(dv_a, r_a),
        ) {
            let juu = (du_v.x * du_v.x + du_v.y * du_v.y) + du_v.z * du_v.z;
            let jvv = (dv_v.x * dv_v.x + dv_v.y * dv_v.y) + dv_v.z * dv_v.z;
            let j_det = juu * jvv - juv * juv;
            if j_det > 1.0e-14 * (juu * jvv) {
                let step_u = (jvv * gu - juv * gv) / j_det;
                let step_v = (juu * gv - juv * gu) / j_det;
                if let (Some(step_u), Some(step_v)) =
                    (FiniteReal::new(step_u), FiniteReal::new(step_v))
                {
                    return Some((step_u, step_v));
                }
            }
        }
    }
    fast_gauss_newton_step_slow(du, dv, residual)
}

/// Fast plain IEEE-754 2×2 Gauss-Newton step for `cadmpeg-measure`'s
/// `FastNormFootJet` Newton loop. When `du · r` or `du · dv` cancels below
/// `1e-16 * scale`, the true Newton step is already far below `surface_foot`'s
/// stopping tolerance, so skipping compensated/exact-sum fallback avoids
/// stalling on converged/orthogonal steps without changing geometry callers.
#[inline]
#[must_use]
pub fn fast_gauss_newton_step_plain(
    du: FiniteVector3,
    dv: FiniteVector3,
    residual: Vector3,
) -> Option<(FiniteReal, FiniteReal)> {
    if !residual.is_finite() {
        return None;
    }
    let (du_v, dv_v) = (du.get(), dv.get());
    let du_s = max3_abs_finite(du_v);
    let dv_s = max3_abs_finite(dv_v);
    let res_s = max3_abs_finite(residual);
    if (1.0e-70..=1.0e70).contains(&du_s) && (1.0e-70..=1.0e70).contains(&dv_s) {
        if res_s == 0.0 {
            return Some((FiniteReal::ZERO, FiniteReal::ZERO));
        }
        if (1.0e-70..=1.0e70).contains(&res_s) {
            let juu = (du_v.x * du_v.x + du_v.y * du_v.y) + du_v.z * du_v.z;
            let juv = (du_v.x * dv_v.x + du_v.y * dv_v.y) + du_v.z * dv_v.z;
            let jvv = (dv_v.x * dv_v.x + dv_v.y * dv_v.y) + dv_v.z * dv_v.z;
            let j_det = juu * jvv - juv * juv;
            if j_det > 1.0e-14 * (juu * jvv) {
                let gu = (du_v.x * residual.x + du_v.y * residual.y) + du_v.z * residual.z;
                let gv = (dv_v.x * residual.x + dv_v.y * residual.y) + dv_v.z * residual.z;
                let step_u = (jvv * gu - juv * gv) / j_det;
                let step_v = (juu * gv - juv * gu) / j_det;
                if let (Some(step_u), Some(step_v)) =
                    (FiniteReal::new(step_u), FiniteReal::new(step_v))
                {
                    return Some((step_u, step_v));
                }
            }
        }
    }
    fast_gauss_newton_step_slow(du, dv, residual)
}

/// Solves `matrix · x = rhs` in place by elimination with partial pivoting.
/// Each row of `rhs` holds the right-hand sides of its equation, and the row of
/// an unknown holds its solutions after the call.
///
/// `None` for a system that is not square, for rows of unequal width, for a
/// pivot of magnitude `least_pivot` or less, and for a solution that is not
/// finite. `matrix` and `rhs` are then of no use.
pub fn solve_dense<M, R>(matrix: &mut [M], rhs: &mut [R], least_pivot: f64) -> Option<()>
where
    M: AsRef<[f64]> + AsMut<[f64]>,
    R: AsRef<[f64]> + AsMut<[f64]>,
{
    let size = matrix.len();
    let width = rhs.first().map_or(0, |row| row.as_ref().len());
    if rhs.len() != size
        || matrix.iter().any(|row| row.as_ref().len() != size)
        || rhs.iter().any(|row| row.as_ref().len() != width)
    {
        return None;
    }
    for column in 0..size {
        let pivot = (column..size).max_by(|&left, &right| {
            let magnitude = |row: usize| matrix[row].as_ref()[column].abs();
            magnitude(left).total_cmp(&magnitude(right))
        })?;
        let magnitude = matrix[pivot].as_ref()[column].abs();
        if !magnitude.is_finite() || magnitude <= least_pivot {
            return None;
        }
        matrix.swap(column, pivot);
        rhs.swap(column, pivot);
        let (solved, below) = matrix.split_at_mut(column + 1);
        let (solved_rhs, below_rhs) = rhs.split_at_mut(column + 1);
        let pivot_row = &solved[column].as_ref()[column..];
        let pivot_rhs = solved_rhs[column].as_ref();
        for (row, target) in below.iter_mut().zip(below_rhs) {
            let row = &mut row.as_mut()[column..];
            let factor = row[0] / pivot_row[0];
            for (value, pivot) in row.iter_mut().zip(pivot_row) {
                *value -= factor * pivot;
            }
            for (value, pivot) in target.as_mut().iter_mut().zip(pivot_rhs) {
                *value -= factor * pivot;
            }
        }
    }
    for row in (0..size).rev() {
        let coefficients = matrix[row].as_ref();
        let (unsolved, solved) = rhs.split_at_mut(row + 1);
        for (lane, value) in unsolved[row].as_mut().iter_mut().enumerate() {
            let known: f64 = coefficients[row + 1..]
                .iter()
                .zip(&*solved)
                .map(|(coefficient, solution)| coefficient * solution.as_ref()[lane])
                .sum();
            *value = (*value - known) / coefficients[row];
            if !value.is_finite() {
                return None;
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::Vector3;
    use crate::scalar::FiniteReal;

    fn step(du: Vector3, dv: Vector3, residual: Vector3) -> Option<(f64, f64)> {
        super::least_squares_step(
            super::FiniteVector3::new(du)?,
            super::FiniteVector3::new(dv)?,
            residual,
        )
        .map(|(u, v)| (u.get(), v.get()))
    }

    #[test]
    fn numerical_audit_least_squares_checks_rank_independent_of_column_scale() {
        let tiny = Vector3::new(1.0e-200, 0.0, 0.0);
        let huge = Vector3::new(0.0, 1.0e200, 0.0);
        assert_eq!(step(tiny, huge, huge), Some((0.0, 1.0)));
        for scale in [1.0e-200, 1.0e-9, 1.0, 1.0e200] {
            let du = Vector3::new(1.0, 0.0, 0.0);
            let dv = Vector3::new(0.0, scale, 0.0);
            assert_eq!(step(du, dv, dv), Some((0.0, 1.0)));
            assert_eq!(step(du, du, dv), None);
        }
    }

    #[test]
    fn least_squares_preserves_independent_residual_components() {
        let tiny = Vector3::new(1.0e-200, 0.0, 0.0);
        let huge = Vector3::new(0.0, 1.0e200, 0.0);
        let residual = Vector3::new(tiny.x, huge.y, 0.0);
        assert_eq!(step(tiny, huge, residual), Some((1.0, 1.0)));

        let smallest = Vector3::new(f64::from_bits(1), 0.0, 0.0);
        let unit = Vector3::new(0.0, 1.0, 0.0);
        let residual = Vector3::new(smallest.x, unit.y, 0.0);
        assert_eq!(step(smallest, unit, residual), Some((1.0, 1.0)));
    }

    #[test]
    fn numerical_audit_projection_step_preserves_tangent_units() {
        for scale in [1e-200, 1., 1e200] {
            let step =
                super::projection_step(Vector3::new(scale, 0., 0.), Vector3::new(0.25, 0., 0.))
                    .unwrap()
                    .get();
            assert!((step * scale - 0.25).abs() <= 8. * f64::EPSILON);
        }
        assert_eq!(
            super::projection_step(Vector3::new(0., 0., 0.), Vector3::new(1., 0., 0.))
                .map(FiniteReal::get),
            None
        );
    }

    #[test]
    fn projection_step_plain_matches_exact_across_range_edges_and_cancellation() {
        let edges = [
            1.0e-100_f64.next_down(),
            1.0e-100,
            1.0e-100_f64.next_up(),
            1.0e100_f64.next_down(),
            1.0e100,
            1.0e100_f64.next_up(),
        ];
        for t in edges {
            for r in edges {
                let tangent = Vector3::new(t, -0.5 * t, 0.25 * t);
                let residual = Vector3::new(0.75 * r, r, -0.25 * r);
                let exact = super::projection_step(tangent, residual).unwrap().get();
                let plain = super::projection_step_plain(tangent, residual)
                    .unwrap()
                    .get();
                assert!(
                    (plain - exact).abs() <= 1.0e-12 * exact.abs(),
                    "t={t:e} r={r:e}: exact={exact:e} plain={plain:e}"
                );
            }
        }
        let cases = [
            // Subnormal mixed product falls back to exact sum.
            (
                Vector3::new(1.0, 1.0e-200, 0.0),
                Vector3::new(0.0, 1.0e-120, 0.0),
            ),
            // Axis-orthogonal returns exact zero without fallback.
            (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
            // Cancelling orthogonal vectors return exact zero.
            (Vector3::new(0.6, 0.8, 0.0), Vector3::new(-0.8, 0.6, 0.0)),
            (Vector3::new(1.0, 2.0, 3.0), Vector3::new(4.0, -5.0, 2.0)),
            // Nearly orthogonal vectors across the cancellation guard boundary.
            (Vector3::new(0.6, 0.8, 0.0), Vector3::new(-0.8, 0.6, 1.0e-4)),
            (
                Vector3::new(1.0, 1.0, 1.0e-4),
                Vector3::new(1.0, -1.0, 1.0e-4),
            ),
            (
                Vector3::new(1.0, 1.0, 1.0e-8),
                Vector3::new(1.0, -1.0, 1.0e-8),
            ),
            (
                Vector3::new(1.0, 1.0, 1.0e-12),
                Vector3::new(1.0, -1.0, 1.0e-12),
            ),
            (
                Vector3::new(1.0, 1.0, 1.0e-15),
                Vector3::new(1.0, -1.0, 1.0e-15),
            ),
            // Exact zero residual.
            (Vector3::new(3.0, -4.0, 12.0), Vector3::new(0.0, 0.0, 0.0)),
        ];
        for (tangent, residual) in cases {
            let exact = super::projection_step(tangent, residual).unwrap().get();
            let plain = super::projection_step_plain(tangent, residual)
                .unwrap()
                .get();
            let tol = 1.0e-12 * exact.abs();
            assert!(
                (plain - exact).abs() <= tol,
                "t={tangent:?} r={residual:?}: exact={exact:e} plain={plain:e}"
            );
        }
        // Quotient overflow, zero tangent, and non-finite inputs return None.
        for (tangent, residual) in [
            (
                Vector3::new(1.0e-200, 0.0, 0.0),
                Vector3::new(1.0e200, 0.0, 0.0),
            ),
            (Vector3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
            (
                Vector3::new(f64::NAN, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            ),
            (
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(f64::INFINITY, 0.0, 0.0),
            ),
        ] {
            assert_eq!(super::projection_step(tangent, residual), None);
            assert_eq!(super::projection_step_plain(tangent, residual), None);
        }
    }

    #[test]
    fn plain_dot_helpers_match_vector_dot_and_least_squares_edges() {
        for (a, b) in [
            ([1.0, 2.0, 3.0], [4.0, -5.0, 6.0]),
            ([1.0, 1.0e-16, -1.0], [1.0, 1.0, 1.0]),
            ([1.0e-200, 0.0, 0.0], [1.0e-200, 0.0, 0.0]),
            ([f64::MAX, 0.0, 0.0], [2.0, 0.0, 0.0]),
        ] {
            if let Some(p) = super::plain_dot3(a, b) {
                let d = Vector3::new(a[0], a[1], a[2]).dot(Vector3::new(b[0], b[1], b[2]));
                assert_eq!(p.to_bits(), d.to_bits());
            }
        }
        // Nearly collinear tangent pair near epsilon boundary.
        let du = Vector3::new(1.0, 0.0, 0.0);
        let dv_ok = Vector3::new(1.0, 1.0e-6, 0.0);
        let dv_bad = Vector3::new(1.0, 1.0e-12, 0.0);
        assert!(step(du, dv_ok, Vector3::new(0.0, 1.0e-6, 0.0)).is_some());
        assert_eq!(step(du, dv_bad, Vector3::new(0.0, 1.0e-12, 0.0)), None);
        // Zero residual returns exact zero step.
        assert_eq!(
            step(du, dv_ok, Vector3::new(0.0, 0.0, 0.0)),
            Some((0.0, 0.0))
        );
    }

    #[test]
    fn least_squares_2x3_and_fast_gauss_newton_match_on_orthogonal_and_converged() {
        let cases = [
            // Rotated orthogonal tangents (triggers plain_dot3 cancellation on du·dv == 0)
            (
                Vector3::new(0.6, 0.8, 0.0),
                Vector3::new(-0.8, 0.6, 0.0),
                Vector3::new(0.0, 0.0, 1.5), // residual orthogonal to tangent plane (du·r == dv·r == 0)
            ),
            (
                Vector3::new(0.6, 0.8, 0.0),
                Vector3::new(-0.8, 0.6, 0.0),
                Vector3::new(0.3, -0.4, 2.0),
            ),
            // Skewed tangents at tiny scale and huge scale
            (
                Vector3::new(1.0e-85, 2.0e-85, -3.0e-85),
                Vector3::new(-1.0e-85, 3.0e-85, 1.0e-85),
                Vector3::new(5.0e-86, -2.0e-86, 4.0e-86),
            ),
            (
                Vector3::new(1.0e85, -2.0e85, 0.5e85),
                Vector3::new(0.5e85, 1.0e85, -1.5e85),
                Vector3::new(0.25e85, 0.75e85, -0.5e85),
            ),
            // Exact zero residual
            (
                Vector3::new(2.0, 1.0, -0.5),
                Vector3::new(-0.5, 3.0, 1.5),
                Vector3::new(0.0, 0.0, 0.0),
            ),
        ];
        for (du, dv, res) in cases {
            let fdu = super::FiniteVector3::new(du).unwrap();
            let fdv = super::FiniteVector3::new(dv).unwrap();
            let solver = super::LeastSquares2x3::new(fdu, fdv).unwrap();
            let via_solver = solver.solve(res).map(|(u, v)| (u.get(), v.get()));
            let via_fn = super::least_squares_step(fdu, fdv, res).map(|(u, v)| (u.get(), v.get()));
            assert_eq!(
                via_solver.map(|(u, v)| (u.to_bits(), v.to_bits())),
                via_fn.map(|(u, v)| (u.to_bits(), v.to_bits()))
            );
            let gn = super::fast_gauss_newton_step(fdu, fdv, res)
                .map(|(u, v)| (u.get(), v.get()))
                .unwrap();
            let (lu, lv) = via_fn.unwrap();
            assert!((gn.0 - lu).abs() <= 1.0e-12 * (1.0 + lu.abs()));
            assert!((gn.1 - lv).abs() <= 1.0e-12 * (1.0 + lv.abs()));
        }
        // Non-finite residuals (including paired with zero tangent lanes) must return None.
        let du_orth = super::FiniteVector3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap();
        let dv_orth = super::FiniteVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap();
        for bad in [
            Vector3::new(f64::NAN, 1.0, 1.0),
            Vector3::new(f64::INFINITY, 1.0, 1.0),
            Vector3::new(f64::NEG_INFINITY, 0.0, 1.0),
        ] {
            assert_eq!(super::fast_gauss_newton_step(du_orth, dv_orth, bad), None);
            assert_eq!(super::least_squares_step(du_orth, dv_orth, bad), None);
        }

        // Subnormal component square beside exact midpoint tie must match exact `Vector3::dot` bit-for-bit.
        let y = f64::from_bits(0x3fe8_0000_0000_0006);
        let du_sub = Vector3::new(1.0, y, 1.0e-200);
        assert_eq!(
            super::unit_norm_sq(du_sub).to_bits(),
            du_sub.dot(du_sub).to_bits()
        );
        let du_scaled = Vector3::new(
            2.0_f64.powi(-300),
            2.0_f64.powi(-300) * y,
            2.0_f64.powi(-600),
        );
        let dv_scaled = Vector3::new(-2.0_f64.powi(160) * y, 2.0_f64.powi(160), 0.0);
        let res_scaled = Vector3::new(1.0, 0.0, 0.0);
        let gn_scaled = super::fast_gauss_newton_step(
            super::FiniteVector3::new(du_scaled).unwrap(),
            super::FiniteVector3::new(dv_scaled).unwrap(),
            res_scaled,
        )
        .unwrap();
        let juu_exact = du_scaled.dot(du_scaled);
        let juv_exact = du_scaled.dot(dv_scaled);
        let jvv_exact = dv_scaled.dot(dv_scaled);
        let det_exact = juu_exact * jvv_exact - juv_exact * juv_exact;
        let gu_exact = du_scaled.dot(res_scaled);
        let gv_exact = dv_scaled.dot(res_scaled);
        assert_eq!(
            gn_scaled.0.get().to_bits(),
            ((jvv_exact * gu_exact - juv_exact * gv_exact) / det_exact).to_bits()
        );
        assert_eq!(
            gn_scaled.1.get().to_bits(),
            ((juu_exact * gv_exact - juv_exact * gu_exact) / det_exact).to_bits()
        );
    }

    #[test]
    fn dot3_finite_bounded_matches_dot3_inline_bit_exact() {
        let pairs = [
            ([1.0, 2.0, 3.0], [4.0, -5.0, 6.0]),
            ([0.0, 1.0, -2.0], [3.0, 0.0, 4.0]),
            ([0.0, 0.0, 0.0], [1.0, -2.0, 3.0]),
            ([1.0, 1.0, 1.0e-16], [1.0, -1.0, 1.0]),
            ([1.0e-160, 1.0, 0.0], [1.0e-160, 2.0, 3.0]),
            ([1.0e100, -1.0e100, 1.0], [1.0e100, 1.0e100, 1.0]),
        ];
        for (a, b) in pairs {
            assert_eq!(
                super::dot3_finite_bounded(a, b).to_bits(),
                super::dot3_inline(a, b).to_bits(),
                "mismatch for {a:?} · {b:?}"
            );
        }
    }

    #[test]
    fn a_dense_system_solves_every_right_hand_side_with_row_exchange() {
        let expected = [[1.0, 2.0], [-1.0, 0.5], [3.0, -2.0]];
        let mut matrix = vec![
            vec![0.0, 2.0, 1.0],
            vec![1.0, -2.0, -3.0],
            vec![2.0, 3.0, 1.0],
        ];
        let mut rhs = [[1.0, -1.0], [-6.0, 7.0], [2.0, 3.5]];
        assert_eq!(super::solve_dense(&mut matrix, &mut rhs, 0.0), Some(()));
        for (actual, expected) in rhs.iter().flatten().zip(expected.iter().flatten()) {
            assert!((actual - expected).abs() < 1.0e-14);
        }
    }

    #[test]
    fn a_dense_system_refuses_a_small_pivot_and_a_shape_that_is_not_square() {
        let solve = |mut matrix: Vec<Vec<f64>>, mut rhs: Vec<Vec<f64>>, least_pivot| {
            super::solve_dense(&mut matrix, &mut rhs, least_pivot).map(|()| rhs)
        };
        let one = || vec![vec![1.0], vec![1.0]];
        assert_eq!(
            solve(vec![vec![1.0, 2.0], vec![2.0, 4.0]], one(), 0.0),
            None
        );
        let diagonal = |last: f64| vec![vec![1.0, 0.0], vec![0.0, last]];
        assert_eq!(solve(diagonal(1.0e-12), one(), 1.0e-12), None);
        assert_eq!(
            solve(diagonal(0.5), one(), 1.0e-12),
            Some(vec![vec![1.0], vec![2.0]])
        );
        assert_eq!(solve(diagonal(f64::NAN), one(), 0.0), None);
        assert_eq!(solve(diagonal(f64::MIN_POSITIVE / 4.0), one(), 0.0), None);
        assert_eq!(solve(vec![vec![1.0, 0.0]], one(), 0.0), None);
        assert_eq!(solve(vec![vec![1.0], vec![1.0]], one(), 0.0), None);
        let uneven = vec![vec![1.0], vec![1.0, 2.0]];
        assert_eq!(solve(diagonal(1.0), uneven, 0.0), None);
    }
}
