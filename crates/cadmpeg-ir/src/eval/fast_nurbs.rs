// SPDX-License-Identifier: Apache-2.0
//! Separable binary64 evaluation of NURBS surface and curve points and
//! partials.
//!
//! The basis values and derivative bases are the ones [`super::basis`] forms,
//! bit for bit. The poles, less one reference pole, are contracted one
//! parameter direction at a time in plain binary64 (`v`, then `u` for a
//! surface), so each pole is read once for the point and every partial. The
//! reference pole is
//! the one with the largest blend, so the terms scale with the size of the
//! local patch and not with its distance from the origin. Every operation is
//! a plain `+`, `-`, `*` or `/` in a fixed order, so the result is the same
//! on every target.
//!
//! The point and each first partial or tangent are accepted only where the rounding
//! bound of this pass stays below `2^-40` of the vector's largest
//! coordinate: that coordinate must be at least `n * 2^-13` times the
//! largest sum of term magnitudes, with `n` the rounding count of the pass.
//! The three second partials are accepted together, against the largest
//! coordinate of any of them, so a partial that vanishes beside the others,
//! such as the mixed partial of a ruled patch, does not refuse them. An
//! accepted vector is then within `2^-40` of that coordinate of the rational
//! evaluation over the same basis in exact arithmetic.
//! Otherwise the evaluation states no value here, and the caller takes the
//! exact path.
//!
//! An evaluation reports the steps of its span search and its bases, and
//! [`TERM_WORK`] for each term of each sum. A curve sum of at most two terms
//! reports no terms.

use super::basis::{bspline_span_counting, bspline_span_hinted};
use super::decode::INLINE_SUPPORT;
use crate::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, WeightedPole3};
use crate::scalar::FiniteReal;
use crate::units::FinitePoint3;
use cadmpeg_core::convert::f64_from_index;

#[cfg(test)]
pub(super) fn enabled() -> bool {
    !tests::EXACT_ONLY.get()
}

#[cfg(not(test))]
pub(super) const fn enabled() -> bool {
    true
}

const CUBIC_SUPPORT: usize = 4;
const QUINTIC_SUPPORT: usize = 6;

const BASIS_RANGE: [f64; 2] = [
    f64::from_bits((1023 - 250) << 52),
    f64::from_bits((1023 + 100) << 52),
];
const WEIGHT_RANGE: [f64; 2] = [
    f64::from_bits((1023 - 200) << 52),
    f64::from_bits((1023 + 200) << 52),
];
const COORDINATE_RANGE: [f64; 2] = [
    f64::from_bits((1023 - 200) << 52),
    f64::from_bits((1023 + 400) << 52),
];

const TERM_WORK: usize = 5;

/// The unit of the acceptance ratio: one rounding count's share of a
/// `2^-40` relative bound.
const ACCEPTANCE_UNIT: f64 = f64::from_bits((1023 - 13) << 52);

/// Factor relaxing the `2^-40` relative bound to `2^-13` (~`1.2e-4`) for
/// rational second partials used only to form a Newton Hessian.
const SECOND_SANITY_FACTOR: f64 = f64::from_bits((1023 - 27) << 52);

const POINT: usize = 0;
const DU: usize = 1;
const DV: usize = 2;
const DUU: usize = 3;
const DUV: usize = 4;
const DVV: usize = 5;
const SUMS: usize = 6;

const LEVELS: [[usize; 2]; SUMS] = [[0, 0], [1, 0], [0, 1], [2, 0], [1, 1], [0, 2]];

/// A pole of either grid form, read as a homogeneous point.
trait GridPole: Copy {
    fn point(self) -> FinitePoint3;
    fn weight(self) -> f64;
}

impl GridPole for FinitePoint3 {
    #[inline]
    fn point(self) -> FinitePoint3 {
        self
    }

    #[inline]
    fn weight(self) -> f64 {
        1.0
    }
}

impl GridPole for WeightedPole3<FinitePoint3> {
    #[inline]
    fn point(self) -> FinitePoint3 {
        self.point
    }

    #[inline]
    fn weight(self) -> f64 {
        self.weight.get()
    }
}

#[derive(Clone, Copy)]
struct AxisBasis<const N: usize, const LEVELS: usize = 3> {
    span: usize,
    degree: usize,
    steps: usize,
    levels: [[f64; N]; LEVELS],
}

const BASIS_MIN_BITS: u64 = BASIS_RANGE[0].to_bits();
const BASIS_MAX_BITS: u64 = BASIS_RANGE[1].to_bits();

const WEIGHT_MIN_BITS: u64 = WEIGHT_RANGE[0].to_bits();
const WEIGHT_MAX_BITS: u64 = WEIGHT_RANGE[1].to_bits();
const COORD_MIN_BITS: u64 = COORDINATE_RANGE[0].to_bits();
const COORD_MAX_BITS: u64 = COORDINATE_RANGE[1].to_bits();

const ACCEPTANCE_LUT: [f64; 11] = [
    30.0 * ACCEPTANCE_UNIT,
    32.0 * ACCEPTANCE_UNIT,
    34.0 * ACCEPTANCE_UNIT,
    36.0 * ACCEPTANCE_UNIT,
    38.0 * ACCEPTANCE_UNIT,
    40.0 * ACCEPTANCE_UNIT,
    42.0 * ACCEPTANCE_UNIT,
    44.0 * ACCEPTANCE_UNIT,
    46.0 * ACCEPTANCE_UNIT,
    48.0 * ACCEPTANCE_UNIT,
    50.0 * ACCEPTANCE_UNIT,
];

#[inline]
fn in_weight_range(value: f64) -> bool {
    (WEIGHT_MIN_BITS..=WEIGHT_MAX_BITS).contains(&value.to_bits())
}

#[inline]
fn in_coord_range_or_zero(value: f64) -> bool {
    let abs_bits = value.to_bits() & 0x7fff_ffff_ffff_ffff;
    abs_bits == 0 || (COORD_MIN_BITS..=COORD_MAX_BITS).contains(&abs_bits)
}

#[inline]
fn acceptance_for(u_degree: usize, v_degree: usize) -> Option<f64> {
    let sum = u_degree + v_degree;
    if let Some(&value) = ACCEPTANCE_LUT.get(sum) {
        Some(value)
    } else {
        Some(f64_from_index(2 * sum + 30)? * ACCEPTANCE_UNIT)
    }
}

#[inline]
fn in_basis_range_or_zero(value: f64) -> bool {
    let abs_bits = value.to_bits() & 0x7fff_ffff_ffff_ffff;
    abs_bits == 0 || (BASIS_MIN_BITS..=BASIS_MAX_BITS).contains(&abs_bits)
}

#[inline]
fn levels_in_range<const ORDER: usize, const SUP: usize, const N: usize, const LEVELS: usize>(
    levels: &[[f64; N]; LEVELS],
) -> bool {
    let mut ok = true;
    for &value in &levels[0][..SUP] {
        ok &= in_basis_range_or_zero(value);
    }
    if ORDER >= 1 && LEVELS >= 2 {
        for &value in &levels[1][..SUP] {
            ok &= in_basis_range_or_zero(value);
        }
    }
    if ORDER >= 2 && LEVELS >= 3 {
        for &value in &levels[2][..SUP] {
            ok &= in_basis_range_or_zero(value);
        }
    }
    ok
}

/// Fill a fresh basis at `t` with derivatives through `ORDER`, or `None`
/// without space for its support, without a span, or with a recurrence
/// term outside the normal range.
impl<const N: usize, const LEVELS: usize> AxisBasis<N, LEVELS> {
    const EMPTY: Self = Self {
        span: 0,
        degree: 0,
        steps: 0,
        levels: [[0.0; N]; LEVELS],
    };

    /// Fast basis evaluation using closed-form Bernstein polynomials on Bézier
    /// spans and parallel-reciprocal Cox-de Boor on general degree 2/3 spans.
    /// Falls back to [`Self::fill`] on degenerate or extreme-range spans.
    #[inline]
    fn fill_fast<const ORDER: usize, const SAVE_LOWER: bool>(
        &mut self,
        knots: &[f64],
        degree: usize,
        count: usize,
        t: f64,
        span_hint: Option<usize>,
        charged: bool,
    ) -> Option<()> {
        if degree >= N {
            return None;
        }
        let mut steps = 0;
        let span = if charged {
            bspline_span_counting(knots, degree, count, t, &mut steps)?
        } else {
            bspline_span_hinted(knots, degree, count, t, span_hint)?
        };
        let window = knots.get(span.checked_sub(degree)?..=span.checked_add(degree + 1)?)?;
        if (degree == 2 || degree == 3)
            && self.try_fill_bezier::<ORDER, SAVE_LOWER>(window, span, degree, t, steps)
        {
            return Some(());
        }
        self.fill_from_window::<ORDER, SAVE_LOWER>(window, span, degree, t, steps)
    }

    #[inline]
    fn try_fill_bezier<const ORDER: usize, const SAVE_LOWER: bool>(
        &mut self,
        window: &[f64],
        span: usize,
        degree: usize,
        t: f64,
        steps: usize,
    ) -> bool {
        let (low, high) = match degree {
            2 => {
                let Ok(w): Result<&[f64; 6], _> = window.try_into() else {
                    return false;
                };
                if w[1] != w[2] || w[3] != w[4] {
                    return false;
                }
                (w[2], w[3])
            }
            3 => {
                let Ok(w): Result<&[f64; 8], _> = window.try_into() else {
                    return false;
                };
                if w[1] != w[2] || w[2] != w[3] || w[4] != w[5] || w[5] != w[6] {
                    return false;
                }
                (w[3], w[4])
            }
            _ => return false,
        };
        if !low.is_finite() || !high.is_finite() || low >= high {
            return false;
        }
        let width = high - low;
        // Restrict to unit and exact power-of-two spans so `1.0 / width` is
        // exact and every basis/derivative bit matches Cox-de Boor.
        if !width.is_normal() || width.to_bits().trailing_zeros() < 52 {
            return false;
        }
        let right = high - t;
        let left = t - low;
        let denom = right + left;
        if !right.is_finite() || !left.is_finite() || denom != width {
            return false;
        }
        let (rem, param, inv) = if width == 1.0 {
            (right, left, 1.0)
        } else {
            let inv = 1.0 / width;
            if !inv.is_normal() {
                return false;
            }
            (right * inv, left * inv, inv)
        };
        if !(0.0..=1.0).contains(&rem) || !(0.0..=1.0).contains(&param) {
            return false;
        }
        let Some((values, rest)) = self.levels.split_first_mut() else {
            return false;
        };
        match degree {
            2 => {
                let r2 = rem * rem;
                let rs = rem * param;
                let rs2 = rs + rs;
                let s2 = param * param;
                values[0] = r2;
                values[1] = rs2;
                values[2] = s2;
                if ORDER >= 1 && LEVELS >= 2 {
                    let slopes = &mut rest[0];
                    let f0 = 2.0 * rem * inv;
                    let f1 = 2.0 * param * inv;
                    slopes[0] = -f0;
                    slopes[1] = f0 - f1;
                    slopes[2] = f1;
                } else if SAVE_LOWER && LEVELS >= 2 {
                    let slopes = &mut rest[0];
                    slopes[0] = rem;
                    slopes[1] = param;
                }
                if ORDER >= 2 && LEVELS >= 3 {
                    let curvatures = &mut rest[1];
                    let inv2 = inv * inv;
                    let curv = 2.0 * inv2;
                    curvatures[0] = curv;
                    curvatures[1] = -curv - curv;
                    curvatures[2] = curv;
                }
            }
            3 => {
                let r2 = rem * rem;
                let rs = rem * param;
                let rs2 = rs + rs;
                let s2 = param * param;
                values[0] = r2 * rem;
                values[1] = r2 * param + rs2 * rem;
                values[2] = rs2 * param + s2 * rem;
                values[3] = s2 * param;
                if ORDER >= 1 && LEVELS >= 2 {
                    let slopes = &mut rest[0];
                    let f0 = 3.0 * r2 * inv;
                    let f1 = 3.0 * rs2 * inv;
                    let f2 = 3.0 * s2 * inv;
                    slopes[0] = -f0;
                    slopes[1] = f0 - f1;
                    slopes[2] = f1 - f2;
                    slopes[3] = f2;
                } else if SAVE_LOWER && LEVELS >= 2 {
                    let slopes = &mut rest[0];
                    slopes[0] = r2;
                    slopes[1] = rs2;
                    slopes[2] = s2;
                }
                if ORDER >= 2 && LEVELS >= 3 {
                    let curvatures = &mut rest[1];
                    let d0 = 2.0 * rem * inv;
                    let d1 = 2.0 * param * inv;
                    let c0 = 3.0 * (-d0) * inv;
                    let c1 = 3.0 * (d0 - d1) * inv;
                    let c2 = 3.0 * d1 * inv;
                    curvatures[0] = -c0;
                    curvatures[1] = c0 - c1;
                    curvatures[2] = c1 - c2;
                    curvatures[3] = c2;
                }
            }
            _ => return false,
        }
        let max_level = if ORDER >= 2 { 2 } else { ORDER };
        for level in &self.levels[..=max_level] {
            for &value in &level[..=degree] {
                if !in_basis_range_or_zero(value) {
                    return false;
                }
            }
        }
        if ORDER == 0 && SAVE_LOWER && LEVELS >= 2 {
            for &value in &self.levels[1][..degree] {
                if !in_basis_range_or_zero(value) {
                    return false;
                }
            }
        }
        self.span = span;
        self.degree = degree;
        self.steps = steps;
        true
    }

    #[cfg(test)]
    #[inline]
    fn fill<const ORDER: usize>(
        &mut self,
        knots: &[f64],
        degree: usize,
        count: usize,
        t: f64,
        span_hint: Option<usize>,
        charged: bool,
    ) -> Option<()> {
        if degree >= N {
            return None;
        }
        let mut steps = 0;
        let span = if charged {
            bspline_span_counting(knots, degree, count, t, &mut steps)?
        } else {
            bspline_span_hinted(knots, degree, count, t, span_hint)?
        };
        let window = knots.get(span.checked_sub(degree)?..=span.checked_add(degree + 1)?)?;
        self.fill_from_window::<ORDER, true>(window, span, degree, t, steps)
    }

    #[inline]
    fn fill_from_window<const ORDER: usize, const SAVE_LOWER: bool>(
        &mut self,
        window: &[f64],
        span: usize,
        degree: usize,
        t: f64,
        steps: usize,
    ) -> Option<()> {
        let (values, rest) = self.levels.split_first_mut()?;
        match degree {
            0 => {
                values[0] = 1.0;
                if ORDER >= 1 && LEVELS >= 2 {
                    rest[0][0] = 0.0;
                }
                if ORDER >= 2 && LEVELS >= 3 {
                    rest[1][0] = 0.0;
                }
                self.span = span;
                self.degree = 0;
                self.steps = steps;
                return Some(());
            }
            1 => {
                let w: &[f64; 4] = window.try_into().ok()?;
                let right0 = w[2] - t;
                let left0 = t - w[1];
                let denom = right0 + left0;
                if !right0.is_finite() || !left0.is_finite() || !denom.is_finite() {
                    return None;
                }
                if (ORDER >= 1 || (SAVE_LOWER && N == CUBIC_SUPPORT)) && LEVELS >= 2 {
                    rest[0][0] = 1.0;
                }
                if ORDER >= 2 && LEVELS >= 3 {
                    rest[1][0] = 0.0;
                    rest[1][1] = 0.0;
                }
                let [right_term, left_term] = if denom == 0.0 {
                    [0.0; 2]
                } else {
                    let ratio = 1.0 / denom;
                    if !ratio.is_finite() || ratio.abs() <= f64::MIN_POSITIVE {
                        return None;
                    }
                    [
                        normal_product(ratio, right0)?,
                        normal_product(ratio, left0)?,
                    ]
                };
                values[0] = right_term;
                values[1] = left_term;
                if ORDER >= 1 && LEVELS >= 2 {
                    differentiate_window_parallel::<1>(w, &mut rest[0])?;
                }
                if !levels_in_range::<ORDER, 2, N, LEVELS>(&self.levels) {
                    return None;
                }
            }
            2 => {
                let w: &[f64; 6] = window.try_into().ok()?;
                let right_d = [w[3] - t, w[4] - t];
                let left_d = [t - w[2], t - w[1]];
                if !right_d[0].is_finite()
                    || !right_d[1].is_finite()
                    || !left_d[0].is_finite()
                    || !left_d[1].is_finite()
                {
                    return None;
                }
                values[0] = 1.0;
                if ORDER >= 2 && LEVELS >= 3 {
                    rest[1][0] = 1.0;
                }
                cox_de_boor_step_const::<1, N, 2>(values, &right_d, &left_d)?;
                if (ORDER >= 1 || (SAVE_LOWER && N == CUBIC_SUPPORT)) && LEVELS >= 2 {
                    rest[0][0] = values[0];
                    rest[0][1] = values[1];
                }
                cox_de_boor_step_const::<2, N, 2>(values, &right_d, &left_d)?;
                if ORDER >= 1 && LEVELS >= 2 {
                    differentiate_window_parallel::<2>(w, &mut rest[0])?;
                }
                if ORDER >= 2 && LEVELS >= 3 {
                    differentiate_window_parallel::<1>(&w[1..], &mut rest[1])?;
                    differentiate_window_parallel::<2>(w, &mut rest[1])?;
                }
                if !levels_in_range::<ORDER, 3, N, LEVELS>(&self.levels) {
                    return None;
                }
            }
            3 => {
                let w: &[f64; 8] = window.try_into().ok()?;
                let right_d = [w[4] - t, w[5] - t, w[6] - t];
                let left_d = [t - w[3], t - w[2], t - w[1]];
                if !right_d[0].is_finite()
                    || !right_d[1].is_finite()
                    || !right_d[2].is_finite()
                    || !left_d[0].is_finite()
                    || !left_d[1].is_finite()
                    || !left_d[2].is_finite()
                {
                    return None;
                }
                values[0] = 1.0;
                cox_de_boor_step_const::<1, N, 3>(values, &right_d, &left_d)?;
                if ORDER >= 2 && LEVELS >= 3 {
                    rest[1][0] = values[0];
                    rest[1][1] = values[1];
                }
                cox_de_boor_step_const::<2, N, 3>(values, &right_d, &left_d)?;
                if (ORDER >= 1 || (SAVE_LOWER && N == CUBIC_SUPPORT)) && LEVELS >= 2 {
                    rest[0][0] = values[0];
                    rest[0][1] = values[1];
                    rest[0][2] = values[2];
                }
                cox_de_boor_step_const::<3, N, 3>(values, &right_d, &left_d)?;
                if ORDER >= 1 && LEVELS >= 2 {
                    differentiate_window_parallel::<3>(w, &mut rest[0])?;
                }
                if ORDER >= 2 && LEVELS >= 3 {
                    differentiate_window_parallel::<2>(&w[1..], &mut rest[1])?;
                    differentiate_window_parallel::<3>(w, &mut rest[1])?;
                }
                if !levels_in_range::<ORDER, 4, N, LEVELS>(&self.levels) {
                    return None;
                }
            }
            4 if N > 4 => {
                let w: &[f64; 10] = window.try_into().ok()?;
                let right_d = [w[5] - t, w[6] - t, w[7] - t, w[8] - t];
                let left_d = [t - w[4], t - w[3], t - w[2], t - w[1]];
                if !right_d[0].is_finite()
                    || !right_d[1].is_finite()
                    || !right_d[2].is_finite()
                    || !right_d[3].is_finite()
                    || !left_d[0].is_finite()
                    || !left_d[1].is_finite()
                    || !left_d[2].is_finite()
                    || !left_d[3].is_finite()
                {
                    return None;
                }
                values[0] = 1.0;
                cox_de_boor_step_const::<1, N, 4>(values, &right_d, &left_d)?;
                cox_de_boor_step_const::<2, N, 4>(values, &right_d, &left_d)?;
                if ORDER >= 2 && LEVELS >= 3 {
                    rest[1][..3].copy_from_slice(&values[..3]);
                }
                cox_de_boor_step_const::<3, N, 4>(values, &right_d, &left_d)?;
                if ORDER >= 1 && LEVELS >= 2 {
                    rest[0][..4].copy_from_slice(&values[..4]);
                }
                cox_de_boor_step_const::<4, N, 4>(values, &right_d, &left_d)?;
                if ORDER >= 1 && LEVELS >= 2 {
                    differentiate_window_parallel::<4>(w, &mut rest[0])?;
                }
                if ORDER >= 2 && LEVELS >= 3 {
                    differentiate_window_parallel::<3>(&w[1..], &mut rest[1])?;
                    differentiate_window_parallel::<4>(w, &mut rest[1])?;
                }
                if !levels_in_range::<ORDER, 5, N, LEVELS>(&self.levels) {
                    return None;
                }
            }
            5 if N > 5 => {
                let w: &[f64; 12] = window.try_into().ok()?;
                let right_d = [w[6] - t, w[7] - t, w[8] - t, w[9] - t, w[10] - t];
                let left_d = [t - w[5], t - w[4], t - w[3], t - w[2], t - w[1]];
                if !right_d[0].is_finite()
                    || !right_d[1].is_finite()
                    || !right_d[2].is_finite()
                    || !right_d[3].is_finite()
                    || !right_d[4].is_finite()
                    || !left_d[0].is_finite()
                    || !left_d[1].is_finite()
                    || !left_d[2].is_finite()
                    || !left_d[3].is_finite()
                    || !left_d[4].is_finite()
                {
                    return None;
                }
                values[0] = 1.0;
                cox_de_boor_step_const::<1, N, 5>(values, &right_d, &left_d)?;
                cox_de_boor_step_const::<2, N, 5>(values, &right_d, &left_d)?;
                cox_de_boor_step_const::<3, N, 5>(values, &right_d, &left_d)?;
                if ORDER >= 2 && LEVELS >= 3 {
                    rest[1][..4].copy_from_slice(&values[..4]);
                }
                cox_de_boor_step_const::<4, N, 5>(values, &right_d, &left_d)?;
                if ORDER >= 1 && LEVELS >= 2 {
                    rest[0][..5].copy_from_slice(&values[..5]);
                }
                cox_de_boor_step_const::<5, N, 5>(values, &right_d, &left_d)?;
                if ORDER >= 1 && LEVELS >= 2 {
                    differentiate_window_parallel::<5>(w, &mut rest[0])?;
                }
                if ORDER >= 2 && LEVELS >= 3 {
                    differentiate_window_parallel::<4>(&w[1..], &mut rest[1])?;
                    differentiate_window_parallel::<5>(w, &mut rest[1])?;
                }
                if !levels_in_range::<ORDER, 6, N, LEVELS>(&self.levels) {
                    return None;
                }
            }
            _ => {
                let mut right_d = [0.0; N];
                let mut left_d = [0.0; N];
                for r in 0..degree {
                    let right = window[degree + 1 + r] - t;
                    let left = t - window[degree - r];
                    if !right.is_finite() || !left.is_finite() {
                        return None;
                    }
                    right_d[r] = right;
                    left_d[r] = left;
                }
                values[0] = 1.0;
                for j in 1..=degree {
                    if ORDER >= 1 && LEVELS >= 2 && j == degree {
                        rest[0] = *values;
                    }
                    if ORDER >= 2 && LEVELS >= 3 && j + 1 == degree {
                        rest[1] = *values;
                    }
                    cox_de_boor_step(values, &right_d, &left_d, j)?;
                }
                if ORDER >= 1 && LEVELS >= 2 {
                    differentiate_window(window, degree, &mut rest[0])?;
                }
                if ORDER >= 2 && LEVELS >= 3 {
                    differentiate_window(&window[1..], degree - 1, &mut rest[1])?;
                    differentiate_window(window, degree, &mut rest[1])?;
                }
                let max_level = if ORDER >= 2 { 2 } else { ORDER };
                for level in &self.levels[..=max_level] {
                    for &value in &level[..=degree] {
                        if !in_basis_range_or_zero(value) {
                            return None;
                        }
                    }
                }
            }
        }
        self.span = span;
        self.degree = degree;
        self.steps = steps;
        Some(())
    }

    fn values(&self) -> &[f64] {
        self.level(0)
    }

    fn level(&self, level: usize) -> &[f64] {
        &self.levels[level][..=self.degree]
    }

    fn first(&self) -> usize {
        self.span - self.degree
    }

    fn largest(&self) -> usize {
        let values = self.values();
        (1..values.len()).fold(0, |largest, local| {
            if values[local].abs() > values[largest].abs() {
                local
            } else {
                largest
            }
        })
    }

    fn value_work(&self) -> usize {
        let support = self.degree + 1;
        self.steps + basis_work(self.degree) + if support > 2 { support } else { 0 }
    }

    fn slope_work(&self) -> usize {
        slope_work(self.degree)
    }

    fn curvature_work(&self) -> usize {
        match self.degree {
            0 | 1 => 0,
            degree => slope_work(degree - 1) + degree + 1,
        }
    }
}

#[inline]
fn differentiate_window_parallel<const DEGREE: usize>(
    window: &[f64],
    level: &mut [f64],
) -> Option<()> {
    const DEGREE_F64: [f64; 6] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
    const INF_BITS: u64 = f64::INFINITY.to_bits();
    let degree_real = if DEGREE < DEGREE_F64.len() {
        DEGREE_F64[DEGREE]
    } else {
        f64_from_index(DEGREE)?
    };
    let w = &window[..2 * DEGREE + 2];
    let lv = &mut level[..=DEGREE];
    let mut ok = ((w[DEGREE] - w[0]).to_bits() & 0x7fff_ffff_ffff_ffff) < INF_BITS
        && ((w[2 * DEGREE + 1] - w[DEGREE + 1]).to_bits() & 0x7fff_ffff_ffff_ffff) < INF_BITS;
    let mut denoms = [0.0_f64; DEGREE];
    for local in 0..DEGREE {
        let d = w[DEGREE + 1 + local] - w[local + 1];
        denoms[local] = d;
        ok &= (d.to_bits() & 0x7fff_ffff_ffff_ffff) < INF_BITS;
    }
    if !ok {
        return None;
    }
    let mut rights = [0.0_f64; DEGREE];
    for local in 0..DEGREE {
        let d = denoms[local];
        rights[local] = if d == 0.0 {
            0.0
        } else {
            degree_real * lv[local] / d
        };
    }
    let mut left = 0.0;
    for local in 0..DEGREE {
        let right = rights[local];
        lv[local] = left - right;
        left = right;
    }
    lv[DEGREE] = left;
    Some(())
}

#[inline]
fn cox_de_boor_step_const<const J: usize, const N: usize, const M: usize>(
    values: &mut [f64; N],
    right_d: &[f64; M],
    left_d: &[f64; M],
) -> Option<()> {
    const MIN_POS_BITS: u64 = f64::MIN_POSITIVE.to_bits();
    const INF_BITS: u64 = f64::INFINITY.to_bits();
    if J >= N || J > M {
        return None;
    }
    let mut denoms = [0.0_f64; J];
    let mut ok = true;
    for r in 0..J {
        let d = right_d[r] + left_d[J - 1 - r];
        denoms[r] = d;
        ok &= (d.to_bits() & 0x7fff_ffff_ffff_ffff) < INF_BITS;
    }
    if !ok {
        return None;
    }
    let mut ratios = [0.0_f64; J];
    for r in 0..J {
        let value = values[r];
        let d = denoms[r];
        if value != 0.0 && d != 0.0 {
            let ratio = value / d;
            let rb = ratio.to_bits() & 0x7fff_ffff_ffff_ffff;
            ok &= rb > MIN_POS_BITS && rb < INF_BITS;
            ratios[r] = ratio;
        }
    }
    if !ok {
        return None;
    }
    let mut saved = 0.0;
    for r in 0..J {
        let ratio = ratios[r];
        let right = right_d[r];
        let left = left_d[J - 1 - r];
        let right_prod = ratio * right;
        let left_prod = ratio * left;
        let nonzero = ratio != 0.0;
        let right_zero = !nonzero || right == 0.0;
        let left_zero = !nonzero || left == 0.0;
        let rp_bits = right_prod.to_bits() & 0x7fff_ffff_ffff_ffff;
        let lp_bits = left_prod.to_bits() & 0x7fff_ffff_ffff_ffff;
        ok &= right_zero || (MIN_POS_BITS..INF_BITS).contains(&rp_bits);
        ok &= left_zero || (MIN_POS_BITS..INF_BITS).contains(&lp_bits);
        let right_term = if right_zero { 0.0 } else { right_prod };
        let left_term = if left_zero { 0.0 } else { left_prod };
        values[r] = saved + right_term;
        saved = left_term;
    }
    if !ok {
        return None;
    }
    values[J] = saved;
    Some(())
}

#[inline]
fn cox_de_boor_step(values: &mut [f64], right_d: &[f64], left_d: &[f64], j: usize) -> Option<()> {
    let mut saved = 0.0;
    for r in 0..j {
        let value = values[r];
        let right = right_d[r];
        let left = left_d[j - 1 - r];
        let denominator = right + left;
        if !denominator.is_finite() {
            return None;
        }
        let [right_term, left_term] = if value == 0.0 || denominator == 0.0 {
            [0.0; 2]
        } else {
            let ratio = value / denominator;
            if !ratio.is_finite() || ratio.abs() <= f64::MIN_POSITIVE {
                return None;
            }
            [normal_product(ratio, right)?, normal_product(ratio, left)?]
        };
        values[r] = saved + right_term;
        saved = left_term;
    }
    values[j] = saved;
    Some(())
}

#[inline]
fn differentiate_window(window: &[f64], degree: usize, level: &mut [f64]) -> Option<()> {
    let degree_real = f64_from_index(degree)?;
    if !(window[degree] - window[0]).is_finite()
        || !(window[2 * degree + 1] - window[degree + 1]).is_finite()
    {
        return None;
    }
    let mut left = 0.0;
    for local in 0..degree {
        let denominator = window[degree + 1 + local] - window[local + 1];
        if !denominator.is_finite() {
            return None;
        }
        let right = if denominator == 0.0 {
            0.0
        } else {
            degree_real * level[local] / denominator
        };
        level[local] = left - right;
        left = right;
    }
    level[degree] = left;
    Some(())
}

fn basis_work(degree: usize) -> usize {
    let support = degree + 1;
    let storage = if support > 4 { support } else { 0 };
    let recurrence = if degree > 1 {
        degree * (degree + 3) / 2 + 1
    } else {
        0
    };
    storage + recurrence
}

fn slope_work(degree: usize) -> usize {
    match degree {
        0 => 1,
        degree => basis_work(degree - 1) + degree + 1,
    }
}

#[inline]
fn normal_product(ratio: f64, factor: f64) -> Option<f64> {
    if factor == 0.0 {
        return Some(0.0);
    }
    let product = ratio * factor;
    product.is_normal().then_some(product)
}

#[derive(Clone, Copy)]
pub(super) struct FastPointCache {
    pub(super) spans: [usize; 2],
    pub(super) degrees: [usize; 2],
    pub(super) u_values: [f64; CUBIC_SUPPORT],
    pub(super) v_values: [f64; CUBIC_SUPPORT],
    pub(super) u_lower: [f64; CUBIC_SUPPORT],
    pub(super) v_lower: [f64; CUBIC_SUPPORT],
    pub(super) point_sum: Lanes,
    pub(super) reference: [f64; 3],
}

pub(super) struct WideBasisLevels {
    pub(super) u_levels: [[f64; INLINE_SUPPORT]; 3],
    pub(super) v_levels: [[f64; INLINE_SUPPORT]; 3],
}

pub(super) struct FastBasisPair {
    pub(super) degrees: [usize; 2],
    pub(super) spans: [usize; 2],
    pub(super) curvature_work: usize,
    u_cubic: [[f64; CUBIC_SUPPORT]; 3],
    v_cubic: [[f64; CUBIC_SUPPORT]; 3],
    wide: Option<Box<WideBasisLevels>>,
}

impl FastBasisPair {
    fn from_bases<const N: usize, const LEVELS: usize>(bases: &[AxisBasis<N, LEVELS>; 2]) -> Self {
        let [u, v] = bases;
        let curvature_work = u.curvature_work() + v.curvature_work();
        let copy_levels = LEVELS.min(3);
        if N == CUBIC_SUPPORT {
            let mut u_cubic = [[0.0; CUBIC_SUPPORT]; 3];
            let mut v_cubic = [[0.0; CUBIC_SUPPORT]; 3];
            for level in 0..copy_levels {
                u_cubic[level][..=u.degree].copy_from_slice(&u.levels[level][..=u.degree]);
                v_cubic[level][..=v.degree].copy_from_slice(&v.levels[level][..=v.degree]);
            }
            Self {
                degrees: [u.degree, v.degree],
                spans: [u.span, v.span],
                curvature_work,
                u_cubic,
                v_cubic,
                wide: None,
            }
        } else {
            let mut u_levels = [[0.0; INLINE_SUPPORT]; 3];
            let mut v_levels = [[0.0; INLINE_SUPPORT]; 3];
            for level in 0..copy_levels {
                u_levels[level][..=u.degree].copy_from_slice(&u.levels[level][..=u.degree]);
                v_levels[level][..=v.degree].copy_from_slice(&v.levels[level][..=v.degree]);
            }
            Self {
                degrees: [u.degree, v.degree],
                spans: [u.span, v.span],
                curvature_work,
                u_cubic: [[0.0; CUBIC_SUPPORT]; 3],
                v_cubic: [[0.0; CUBIC_SUPPORT]; 3],
                wide: Some(Box::new(WideBasisLevels { u_levels, v_levels })),
            }
        }
    }

    #[inline]
    pub(super) fn degrees(&self) -> [usize; 2] {
        self.degrees
    }

    #[inline]
    pub(super) fn spans(&self) -> [usize; 2] {
        self.spans
    }

    #[inline]
    pub(super) fn curvature_work(&self) -> usize {
        self.curvature_work
    }

    #[inline]
    pub(super) fn u_level(&self, level: usize) -> &[f64] {
        match self.wide.as_deref() {
            None => &self.u_cubic[level][..=self.degrees[0]],
            Some(wide) => &wide.u_levels[level][..=self.degrees[0]],
        }
    }

    #[inline]
    pub(super) fn v_level(&self, level: usize) -> &[f64] {
        match self.wide.as_deref() {
            None => &self.v_cubic[level][..=self.degrees[1]],
            Some(wide) => &wide.v_levels[level][..=self.degrees[1]],
        }
    }
}

pub(super) struct SurfacePointLanes {
    pub(super) spans: [usize; 2],
    pub(super) point: [FiniteReal; 3],
    pub(super) point_work: usize,
    pub(super) point_cache: Option<FastPointCache>,
}

pub(super) struct SurfaceFirstLanes {
    pub(super) spans: [usize; 2],
    pub(super) point: [FiniteReal; 3],
    pub(super) point_work: usize,
    pub(super) first: Option<([[FiniteReal; 3]; 2], usize)>,
}

pub(super) struct SurfaceJetLanes {
    pub(super) spans: [usize; 2],
    pub(super) point: [FiniteReal; 3],
    pub(super) point_work: usize,
    pub(super) first: Option<([[FiniteReal; 3]; 2], usize)>,
    pub(super) second: Option<([[FiniteReal; 3]; 3], usize)>,
}

trait GridOutput: Sized {
    fn build(
        spans: [usize; 2],
        point: [FiniteReal; 3],
        point_work: usize,
        first: Option<([[FiniteReal; 3]; 2], usize)>,
        second: Option<([[FiniteReal; 3]; 3], usize)>,
        point_cache: Option<FastPointCache>,
    ) -> Self;
}

impl GridOutput for SurfacePointLanes {
    #[inline]
    fn build(
        spans: [usize; 2],
        point: [FiniteReal; 3],
        point_work: usize,
        _first: Option<([[FiniteReal; 3]; 2], usize)>,
        _second: Option<([[FiniteReal; 3]; 3], usize)>,
        point_cache: Option<FastPointCache>,
    ) -> Self {
        Self {
            spans,
            point,
            point_work,
            point_cache,
        }
    }
}

impl GridOutput for SurfaceFirstLanes {
    #[inline]
    fn build(
        spans: [usize; 2],
        point: [FiniteReal; 3],
        point_work: usize,
        first: Option<([[FiniteReal; 3]; 2], usize)>,
        _second: Option<([[FiniteReal; 3]; 3], usize)>,
        _point_cache: Option<FastPointCache>,
    ) -> Self {
        Self {
            spans,
            point,
            point_work,
            first,
        }
    }
}

impl GridOutput for SurfaceJetLanes {
    #[inline]
    fn build(
        spans: [usize; 2],
        point: [FiniteReal; 3],
        point_work: usize,
        first: Option<([[FiniteReal; 3]; 2], usize)>,
        second: Option<([[FiniteReal; 3]; 3], usize)>,
        _point_cache: Option<FastPointCache>,
    ) -> Self {
        Self {
            spans,
            point,
            point_work,
            first,
            second,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Lanes {
    sum: [f64; 4],
    magnitude: [f64; 4],
}

impl Lanes {
    #[inline]
    fn add_with_mag<const RATIONAL: bool>(&mut self, blend: f64, magnitude: f64, lanes: &Self) {
        for lane in 0..if RATIONAL { 4 } else { 3 } {
            self.sum[lane] += blend * lanes.sum[lane];
            self.magnitude[lane] += magnitude * lanes.magnitude[lane];
        }
    }

    #[inline]
    fn add<const RATIONAL: bool>(&mut self, blend: f64, lanes: &Self) {
        self.add_with_mag::<RATIONAL>(blend, blend.abs(), lanes);
    }
}

#[inline(never)]
fn contract_fixed<
    P: GridPole,
    const RATIONAL: bool,
    const S: usize,
    const L: usize,
    const N: usize,
    const M: usize,
    const U_SUP: usize,
    const V_SUP: usize,
>(
    rows: &[Vec<P>],
    bases: &[AxisBasis<N, M>; 2],
) -> Option<([Lanes; S], [f64; 3])> {
    if U_SUP > N || V_SUP > N {
        return None;
    }
    let [u_basis, v_basis] = bases;
    let u_first = u_basis.first();
    let v_first = v_basis.first();
    let rows: &[Vec<P>; U_SUP] = rows.get(u_first..u_first + U_SUP)?.try_into().ok()?;
    for row in rows {
        if row.len() < v_first + V_SUP {
            return None;
        }
    }
    let reference = rows[u_basis.largest()][v_first + v_basis.largest()].point();
    let reference = [reference.x, reference.y, reference.z];
    let mut v_lv = [[0.0_f64; V_SUP]; L];
    let mut v_ab = [[0.0_f64; V_SUP]; L];
    for level in 0..L {
        let src = &v_basis.levels[level][..V_SUP];
        v_lv[level].copy_from_slice(src);
        if !(S == 1 && L == 1) {
            for (dst, &val) in v_ab[level].iter_mut().zip(src) {
                *dst = val.abs();
            }
        }
    }
    let mut sums = [Lanes::default(); S];
    let mut admitted = true;
    if RATIONAL {
        for (a, row) in rows.iter().enumerate() {
            let cols: &[P; V_SUP] = row[v_first..v_first + V_SUP].try_into().ok()?;
            let mut along = [Lanes::default(); L];
            for (b, pole) in cols.iter().enumerate() {
                let point = pole.point();
                let weight = pole.weight();
                admitted &= in_weight_range(weight)
                    & in_coord_range_or_zero(point.x)
                    & in_coord_range_or_zero(point.y)
                    & in_coord_range_or_zero(point.z);
                let sx = (point.x - reference[0]) * weight;
                let sy = (point.y - reference[1]) * weight;
                let sz = (point.z - reference[2]) * weight;
                let s = [sx, sy, sz, weight];
                let m = [sx.abs(), sy.abs(), sz.abs(), weight];
                if S == 1 && L == 1 {
                    let blend = v_lv[0][b];
                    for (dst, &val) in along[0].sum.iter_mut().zip(&s) {
                        *dst += blend * val;
                    }
                    for (dst, &val) in along[0].magnitude[..3].iter_mut().zip(&m[..3]) {
                        *dst += blend * val;
                    }
                } else {
                    for level in 0..L {
                        let blend = v_lv[level][b];
                        let mag = v_ab[level][b];
                        let dst = &mut along[level];
                        for lane in 0..4 {
                            dst.sum[lane] += blend * s[lane];
                            dst.magnitude[lane] += mag * m[lane];
                        }
                    }
                }
            }
            if S == 1 && L == 1 {
                let blend = u_basis.levels[0][a];
                for (dst, &val) in sums[0].sum.iter_mut().zip(&along[0].sum) {
                    *dst += blend * val;
                }
                for (dst, &val) in sums[0].magnitude[..3]
                    .iter_mut()
                    .zip(&along[0].magnitude[..3])
                {
                    *dst += blend * val;
                }
            } else if S == 6 && L == 3 {
                let u0 = u_basis.levels[0][a];
                let u1 = u_basis.levels[1][a];
                let u2 = u_basis.levels[2][a];
                let au0 = u0.abs();
                let au1 = u1.abs();
                let au2 = u2.abs();
                sums[0].add_with_mag::<true>(u0, au0, &along[0]);
                sums[1].add_with_mag::<true>(u1, au1, &along[0]);
                sums[2].add_with_mag::<true>(u0, au0, &along[1]);
                sums[3].add_with_mag::<true>(u2, au2, &along[0]);
                sums[4].add_with_mag::<true>(u1, au1, &along[1]);
                sums[5].add_with_mag::<true>(u0, au0, &along[2]);
            } else {
                let mut u_lv = [0.0_f64; L];
                let mut u_ab = [0.0_f64; L];
                for level in 0..L {
                    let val = u_basis.levels[level][a];
                    u_lv[level] = val;
                    u_ab[level] = val.abs();
                }
                for (sum, [u_level, v_level]) in sums.iter_mut().zip(LEVELS) {
                    sum.add_with_mag::<true>(u_lv[u_level], u_ab[u_level], &along[v_level]);
                }
            }
        }
        if S == 1 && L == 1 {
            sums[0].magnitude[3] = sums[0].sum[3];
        }
    } else {
        let mut unit_sum = [0.0_f64; L];
        let mut unit_mag = [0.0_f64; L];
        for level in 0..L {
            let mut s = 0.0_f64;
            let mut m = 0.0_f64;
            for (&val, &ab) in v_lv[level].iter().zip(&v_ab[level]) {
                s += val;
                if !(S == 1 && L == 1) {
                    m += ab;
                }
            }
            unit_sum[level] = s;
            unit_mag[level] = if S == 1 && L == 1 { s } else { m };
        }
        for (a, row) in rows.iter().enumerate() {
            let cols: &[P; V_SUP] = row[v_first..v_first + V_SUP].try_into().ok()?;
            let mut along_sum = [[0.0_f64; 3]; L];
            let mut along_mag = [[0.0_f64; 3]; L];
            for (b, pole) in cols.iter().enumerate() {
                let point = pole.point();
                admitted &= in_coord_range_or_zero(point.x)
                    & in_coord_range_or_zero(point.y)
                    & in_coord_range_or_zero(point.z);
                let dx = point.x - reference[0];
                let dy = point.y - reference[1];
                let dz = point.z - reference[2];
                let adx = dx.abs();
                let ady = dy.abs();
                let adz = dz.abs();
                if S == 1 && L == 1 {
                    let blend = v_lv[0][b];
                    along_sum[0][0] += blend * dx;
                    along_sum[0][1] += blend * dy;
                    along_sum[0][2] += blend * dz;
                    along_mag[0][0] += blend * adx;
                    along_mag[0][1] += blend * ady;
                    along_mag[0][2] += blend * adz;
                } else {
                    for level in 0..L {
                        let blend = v_lv[level][b];
                        let mag = v_ab[level][b];
                        along_sum[level][0] += blend * dx;
                        along_sum[level][1] += blend * dy;
                        along_sum[level][2] += blend * dz;
                        along_mag[level][0] += mag * adx;
                        along_mag[level][1] += mag * ady;
                        along_mag[level][2] += mag * adz;
                    }
                }
            }
            if S == 1 && L == 1 {
                let blend = u_basis.levels[0][a];
                sums[0].sum[0] += blend * along_sum[0][0];
                sums[0].sum[1] += blend * along_sum[0][1];
                sums[0].sum[2] += blend * along_sum[0][2];
                sums[0].sum[3] += blend * unit_sum[0];
                sums[0].magnitude[0] += blend * along_mag[0][0];
                sums[0].magnitude[1] += blend * along_mag[0][1];
                sums[0].magnitude[2] += blend * along_mag[0][2];
            } else {
                let mut u_lv = [0.0_f64; L];
                let mut u_ab = [0.0_f64; L];
                for level in 0..L {
                    let val = u_basis.levels[level][a];
                    u_lv[level] = val;
                    u_ab[level] = val.abs();
                }
                for (sum, [u_level, v_level]) in sums.iter_mut().zip(LEVELS) {
                    let blend = u_lv[u_level];
                    let mag = u_ab[u_level];
                    sum.sum[0] += blend * along_sum[v_level][0];
                    sum.sum[1] += blend * along_sum[v_level][1];
                    sum.sum[2] += blend * along_sum[v_level][2];
                    sum.sum[3] += blend * unit_sum[v_level];
                    sum.magnitude[0] += mag * along_mag[v_level][0];
                    sum.magnitude[1] += mag * along_mag[v_level][1];
                    sum.magnitude[2] += mag * along_mag[v_level][2];
                    sum.magnitude[3] += mag * unit_mag[v_level];
                }
            }
        }
        if S == 1 && L == 1 {
            sums[0].magnitude[3] = sums[0].sum[3];
        }
    }
    admitted.then_some((sums, reference))
}

/// Stack-allocated local control net for a single `(u_span, v_span)` on
/// degree `<= 3` surfaces, reused across Newton iterates and line-search
/// trials so row-pointer fetches and coordinate/weight range checks run once
/// per span instead of once per iterate.
#[derive(Clone, Copy)]
pub(super) struct LocalSpanPatch {
    spans: [usize; 2],
    degrees: [usize; 2],
    rational: bool,
    valid: bool,
    poles: [[[f64; 3]; CUBIC_SUPPORT]; CUBIC_SUPPORT],
    weights: [[f64; CUBIC_SUPPORT]; CUBIC_SUPPORT],
}

impl LocalSpanPatch {
    #[inline]
    fn matches(&self, spans: [usize; 2], degrees: [usize; 2], rational: bool) -> bool {
        self.spans == spans && self.degrees == degrees && self.rational == rational
    }

    #[cfg(test)]
    fn populate<P: GridPole, const RATIONAL: bool>(
        rows: &[Vec<P>],
        spans: [usize; 2],
        degrees: [usize; 2],
    ) -> Option<Self> {
        let mut slot = None;
        Self::populate_into::<P, RATIONAL>(&mut slot, rows, spans, degrees).copied()
    }

    fn populate_into<'a, P: GridPole, const RATIONAL: bool>(
        slot: &'a mut Option<Self>,
        rows: &[Vec<P>],
        spans: [usize; 2],
        degrees: [usize; 2],
    ) -> Option<&'a Self> {
        let u_first = spans[0].checked_sub(degrees[0])?;
        let v_first = spans[1].checked_sub(degrees[1])?;
        let u_sup = degrees[0] + 1;
        let v_sup = degrees[1] + 1;
        if u_sup > CUBIC_SUPPORT || v_sup > CUBIC_SUPPORT {
            return None;
        }
        let rows = rows.get(u_first..u_first + u_sup)?;
        for row in rows {
            if row.len() < v_first + v_sup {
                return None;
            }
        }
        let patch = slot.get_or_insert(Self {
            spans,
            degrees,
            rational: RATIONAL,
            valid: false,
            poles: [[[0.0; 3]; CUBIC_SUPPORT]; CUBIC_SUPPORT],
            weights: [[1.0; CUBIC_SUPPORT]; CUBIC_SUPPORT],
        });
        patch.spans = spans;
        patch.degrees = degrees;
        patch.rational = RATIONAL;
        let mut valid = true;
        for (a, row) in rows.iter().enumerate() {
            let cols = &row[v_first..v_first + v_sup];
            for (b, pole) in cols.iter().enumerate() {
                let point = pole.point();
                patch.poles[a][b] = [point.x, point.y, point.z];
                valid &= in_coord_range_or_zero(point.x)
                    & in_coord_range_or_zero(point.y)
                    & in_coord_range_or_zero(point.z);
                if RATIONAL {
                    let weight = pole.weight();
                    patch.weights[a][b] = weight;
                    valid &= in_weight_range(weight);
                }
            }
        }
        patch.valid = valid;
        Some(patch)
    }
}

#[inline]
fn contract_from_patch_fixed<
    const RATIONAL: bool,
    const S: usize,
    const L: usize,
    const M: usize,
    const U_SUP: usize,
    const V_SUP: usize,
>(
    patch: &LocalSpanPatch,
    bases: &[AxisBasis<CUBIC_SUPPORT, M>; 2],
) -> Option<([Lanes; S], [f64; 3])> {
    if !patch.valid {
        return None;
    }
    let [u_basis, v_basis] = bases;
    let reference = patch.poles[u_basis.largest()][v_basis.largest()];
    let mut sums = [Lanes::default(); S];
    if RATIONAL {
        for a in 0..U_SUP {
            let mut along = [Lanes::default(); L];
            for b in 0..V_SUP {
                let point = patch.poles[a][b];
                let weight = patch.weights[a][b];
                let sx = (point[0] - reference[0]) * weight;
                let sy = (point[1] - reference[1]) * weight;
                let sz = (point[2] - reference[2]) * weight;
                let mx = sx.abs();
                let my = sy.abs();
                let mz = sz.abs();
                if S == 1 && L == 1 {
                    let blend = v_basis.levels[0][b];
                    along[0].sum[0] += blend * sx;
                    along[0].sum[1] += blend * sy;
                    along[0].sum[2] += blend * sz;
                    along[0].sum[3] += blend * weight;
                    along[0].magnitude[0] += blend * mx;
                    along[0].magnitude[1] += blend * my;
                    along[0].magnitude[2] += blend * mz;
                } else {
                    for (level, along) in along.iter_mut().enumerate() {
                        let blend = v_basis.levels[level][b];
                        let mag = blend.abs();
                        along.sum[0] += blend * sx;
                        along.sum[1] += blend * sy;
                        along.sum[2] += blend * sz;
                        along.sum[3] += blend * weight;
                        along.magnitude[0] += mag * mx;
                        along.magnitude[1] += mag * my;
                        along.magnitude[2] += mag * mz;
                        along.magnitude[3] += mag * weight;
                    }
                }
            }
            if S == 1 && L == 1 {
                let blend = u_basis.levels[0][a];
                sums[0].sum[0] += blend * along[0].sum[0];
                sums[0].sum[1] += blend * along[0].sum[1];
                sums[0].sum[2] += blend * along[0].sum[2];
                sums[0].sum[3] += blend * along[0].sum[3];
                sums[0].magnitude[0] += blend * along[0].magnitude[0];
                sums[0].magnitude[1] += blend * along[0].magnitude[1];
                sums[0].magnitude[2] += blend * along[0].magnitude[2];
            } else {
                for (sum, [u_level, v_level]) in sums.iter_mut().zip(LEVELS) {
                    sum.add::<true>(u_basis.levels[u_level][a], &along[v_level]);
                }
            }
        }
        if S == 1 && L == 1 {
            sums[0].magnitude[3] = sums[0].sum[3];
        }
    } else {
        let mut unit_sum = [0.0_f64; L];
        let mut unit_mag = [0.0_f64; L];
        for level in 0..L {
            let mut s = 0.0_f64;
            let mut m = 0.0_f64;
            for &value in &v_basis.levels[level][..V_SUP] {
                s += value;
                if !(S == 1 && L == 1) {
                    m += value.abs();
                }
            }
            unit_sum[level] = s;
            unit_mag[level] = if S == 1 && L == 1 { s } else { m };
        }
        for a in 0..U_SUP {
            let mut along_sum = [[0.0_f64; 3]; L];
            let mut along_mag = [[0.0_f64; 3]; L];
            for b in 0..V_SUP {
                let point = patch.poles[a][b];
                let dx = point[0] - reference[0];
                let dy = point[1] - reference[1];
                let dz = point[2] - reference[2];
                let adx = dx.abs();
                let ady = dy.abs();
                let adz = dz.abs();
                if S == 1 && L == 1 {
                    let blend = v_basis.levels[0][b];
                    along_sum[0][0] += blend * dx;
                    along_sum[0][1] += blend * dy;
                    along_sum[0][2] += blend * dz;
                    along_mag[0][0] += blend * adx;
                    along_mag[0][1] += blend * ady;
                    along_mag[0][2] += blend * adz;
                } else {
                    for level in 0..L {
                        let blend = v_basis.levels[level][b];
                        let mag = blend.abs();
                        along_sum[level][0] += blend * dx;
                        along_sum[level][1] += blend * dy;
                        along_sum[level][2] += blend * dz;
                        along_mag[level][0] += mag * adx;
                        along_mag[level][1] += mag * ady;
                        along_mag[level][2] += mag * adz;
                    }
                }
            }
            if S == 1 && L == 1 {
                let blend = u_basis.levels[0][a];
                sums[0].sum[0] += blend * along_sum[0][0];
                sums[0].sum[1] += blend * along_sum[0][1];
                sums[0].sum[2] += blend * along_sum[0][2];
                sums[0].sum[3] += blend * unit_sum[0];
                sums[0].magnitude[0] += blend * along_mag[0][0];
                sums[0].magnitude[1] += blend * along_mag[0][1];
                sums[0].magnitude[2] += blend * along_mag[0][2];
            } else {
                for (sum, [u_level, v_level]) in sums.iter_mut().zip(LEVELS) {
                    let blend = u_basis.levels[u_level][a];
                    let mag = blend.abs();
                    sum.sum[0] += blend * along_sum[v_level][0];
                    sum.sum[1] += blend * along_sum[v_level][1];
                    sum.sum[2] += blend * along_sum[v_level][2];
                    sum.sum[3] += blend * unit_sum[v_level];
                    sum.magnitude[0] += mag * along_mag[v_level][0];
                    sum.magnitude[1] += mag * along_mag[v_level][1];
                    sum.magnitude[2] += mag * along_mag[v_level][2];
                    sum.magnitude[3] += mag * unit_mag[v_level];
                }
            }
        }
        if S == 1 && L == 1 {
            sums[0].magnitude[3] = sums[0].sum[3];
        }
    }
    Some((sums, reference))
}

#[inline]
fn contract_from_patch<const RATIONAL: bool, const S: usize, const L: usize, const M: usize>(
    patch: &LocalSpanPatch,
    bases: &[AxisBasis<CUBIC_SUPPORT, M>; 2],
) -> Option<([Lanes; S], [f64; 3])> {
    let [u_basis, v_basis] = bases;
    match (u_basis.degree, v_basis.degree) {
        (3, 3) => contract_from_patch_fixed::<RATIONAL, S, L, M, 4, 4>(patch, bases),
        (3, 2) => contract_from_patch_fixed::<RATIONAL, S, L, M, 4, 3>(patch, bases),
        (2, 3) => contract_from_patch_fixed::<RATIONAL, S, L, M, 3, 4>(patch, bases),
        (2, 2) => contract_from_patch_fixed::<RATIONAL, S, L, M, 3, 3>(patch, bases),
        (3, 1) => contract_from_patch_fixed::<RATIONAL, S, L, M, 4, 2>(patch, bases),
        (1, 3) => contract_from_patch_fixed::<RATIONAL, S, L, M, 2, 4>(patch, bases),
        (2, 1) => contract_from_patch_fixed::<RATIONAL, S, L, M, 3, 2>(patch, bases),
        (1, 2) => contract_from_patch_fixed::<RATIONAL, S, L, M, 2, 3>(patch, bases),
        (1, 1) => contract_from_patch_fixed::<RATIONAL, S, L, M, 2, 2>(patch, bases),
        _ => None,
    }
}

#[inline]
fn contract<
    P: GridPole,
    const RATIONAL: bool,
    const S: usize,
    const L: usize,
    const N: usize,
    const M: usize,
>(
    rows: &[Vec<P>],
    bases: &[AxisBasis<N, M>; 2],
) -> Option<([Lanes; S], [f64; 3])> {
    let [u_basis, v_basis] = bases;
    if N >= 5 {
        match (u_basis.degree, v_basis.degree) {
            (4, 3) => return contract_fixed::<P, RATIONAL, S, L, N, M, 5, 4>(rows, bases),
            (3, 4) => return contract_fixed::<P, RATIONAL, S, L, N, M, 4, 5>(rows, bases),
            (4, 4) => return contract_fixed::<P, RATIONAL, S, L, N, M, 5, 5>(rows, bases),
            (4, 2) => return contract_fixed::<P, RATIONAL, S, L, N, M, 5, 3>(rows, bases),
            (2, 4) => return contract_fixed::<P, RATIONAL, S, L, N, M, 3, 5>(rows, bases),
            (4, 1) => return contract_fixed::<P, RATIONAL, S, L, N, M, 5, 2>(rows, bases),
            (1, 4) => return contract_fixed::<P, RATIONAL, S, L, N, M, 2, 5>(rows, bases),
            (5, 5) if N >= 6 => {
                return contract_fixed::<P, RATIONAL, S, L, N, M, 6, 6>(rows, bases);
            }
            (5, 4) if N >= 6 => {
                return contract_fixed::<P, RATIONAL, S, L, N, M, 6, 5>(rows, bases);
            }
            (4, 5) if N >= 6 => {
                return contract_fixed::<P, RATIONAL, S, L, N, M, 5, 6>(rows, bases);
            }
            (5, 3) if N >= 6 => {
                return contract_fixed::<P, RATIONAL, S, L, N, M, 6, 4>(rows, bases);
            }
            (3, 5) if N >= 6 => {
                return contract_fixed::<P, RATIONAL, S, L, N, M, 4, 6>(rows, bases);
            }
            (5, 2) if N >= 6 => {
                return contract_fixed::<P, RATIONAL, S, L, N, M, 6, 3>(rows, bases);
            }
            (2, 5) if N >= 6 => {
                return contract_fixed::<P, RATIONAL, S, L, N, M, 3, 6>(rows, bases);
            }
            (5, 1) if N >= 6 => {
                return contract_fixed::<P, RATIONAL, S, L, N, M, 6, 2>(rows, bases);
            }
            (1, 5) if N >= 6 => {
                return contract_fixed::<P, RATIONAL, S, L, N, M, 2, 6>(rows, bases);
            }
            _ => {}
        }
    }
    match (u_basis.degree, v_basis.degree) {
        (3, 3) => return contract_fixed::<P, RATIONAL, S, L, N, M, 4, 4>(rows, bases),
        (3, 2) => return contract_fixed::<P, RATIONAL, S, L, N, M, 4, 3>(rows, bases),
        (2, 3) => return contract_fixed::<P, RATIONAL, S, L, N, M, 3, 4>(rows, bases),
        (2, 2) => return contract_fixed::<P, RATIONAL, S, L, N, M, 3, 3>(rows, bases),
        (3, 1) => return contract_fixed::<P, RATIONAL, S, L, N, M, 4, 2>(rows, bases),
        (1, 3) => return contract_fixed::<P, RATIONAL, S, L, N, M, 2, 4>(rows, bases),
        (2, 1) => return contract_fixed::<P, RATIONAL, S, L, N, M, 3, 2>(rows, bases),
        (1, 2) => return contract_fixed::<P, RATIONAL, S, L, N, M, 2, 3>(rows, bases),
        (1, 1) => return contract_fixed::<P, RATIONAL, S, L, N, M, 2, 2>(rows, bases),
        _ => {}
    }
    contract_generic::<P, RATIONAL, S, L, N, M>(rows, bases)
}

fn contract_generic<
    P: GridPole,
    const RATIONAL: bool,
    const S: usize,
    const L: usize,
    const N: usize,
    const M: usize,
>(
    rows: &[Vec<P>],
    bases: &[AxisBasis<N, M>; 2],
) -> Option<([Lanes; S], [f64; 3])> {
    let [u_basis, v_basis] = bases;
    let columns = v_basis.first()..v_basis.first() + v_basis.degree + 1;
    let rows = rows.get(u_basis.first()..u_basis.first() + u_basis.degree + 1)?;
    let reference = rows
        .get(u_basis.largest())?
        .get(columns.start + v_basis.largest())?
        .point();
    let reference = [reference.x, reference.y, reference.z];
    let mut sums = [Lanes::default(); S];
    let mut admitted = true;
    if RATIONAL {
        for (a, row) in rows.iter().enumerate() {
            let mut along = [Lanes::default(); L];
            for (b, pole) in row.get(columns.clone())?.iter().enumerate() {
                let point = pole.point();
                let weight = pole.weight();
                admitted &= in_weight_range(weight)
                    & in_coord_range_or_zero(point.x)
                    & in_coord_range_or_zero(point.y)
                    & in_coord_range_or_zero(point.z);
                let sx = (point.x - reference[0]) * weight;
                let sy = (point.y - reference[1]) * weight;
                let sz = (point.z - reference[2]) * weight;
                let mx = sx.abs();
                let my = sy.abs();
                let mz = sz.abs();
                for (level, along) in along.iter_mut().enumerate() {
                    let blend = v_basis.levels[level][b];
                    let mag = blend.abs();
                    along.sum[0] += blend * sx;
                    along.sum[1] += blend * sy;
                    along.sum[2] += blend * sz;
                    along.sum[3] += blend * weight;
                    along.magnitude[0] += mag * mx;
                    along.magnitude[1] += mag * my;
                    along.magnitude[2] += mag * mz;
                    along.magnitude[3] += mag * weight;
                }
            }
            for (sum, [u_level, v_level]) in sums.iter_mut().zip(LEVELS) {
                sum.add::<true>(u_basis.levels[u_level][a], &along[v_level]);
            }
        }
    } else {
        let mut unit_sum = [0.0_f64; L];
        let mut unit_mag = [0.0_f64; L];
        for level in 0..L {
            let mut s = 0.0_f64;
            let mut m = 0.0_f64;
            for &value in v_basis.level(level) {
                s += value;
                m += value.abs();
            }
            unit_sum[level] = s;
            unit_mag[level] = m;
        }
        for (a, row) in rows.iter().enumerate() {
            let mut along_sum = [[0.0_f64; 3]; L];
            let mut along_mag = [[0.0_f64; 3]; L];
            for (b, pole) in row.get(columns.clone())?.iter().enumerate() {
                let point = pole.point();
                admitted &= in_coord_range_or_zero(point.x)
                    & in_coord_range_or_zero(point.y)
                    & in_coord_range_or_zero(point.z);
                let dx = point.x - reference[0];
                let dy = point.y - reference[1];
                let dz = point.z - reference[2];
                let adx = dx.abs();
                let ady = dy.abs();
                let adz = dz.abs();
                for level in 0..L {
                    let blend = v_basis.levels[level][b];
                    let mag = blend.abs();
                    along_sum[level][0] += blend * dx;
                    along_sum[level][1] += blend * dy;
                    along_sum[level][2] += blend * dz;
                    along_mag[level][0] += mag * adx;
                    along_mag[level][1] += mag * ady;
                    along_mag[level][2] += mag * adz;
                }
            }
            for (sum, [u_level, v_level]) in sums.iter_mut().zip(LEVELS) {
                let blend = u_basis.levels[u_level][a];
                let mag = blend.abs();
                sum.sum[0] += blend * along_sum[v_level][0];
                sum.sum[1] += blend * along_sum[v_level][1];
                sum.sum[2] += blend * along_sum[v_level][2];
                sum.sum[3] += blend * unit_sum[v_level];
                sum.magnitude[0] += mag * along_mag[v_level][0];
                sum.magnitude[1] += mag * along_mag[v_level][1];
                sum.magnitude[2] += mag * along_mag[v_level][2];
                sum.magnitude[3] += mag * unit_mag[v_level];
            }
        }
    }
    admitted.then_some((sums, reference))
}

#[inline]
pub(super) fn surface_point_only_hinted(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
) -> Option<([FiniteReal; 3], usize, [usize; 2])> {
    let lanes = if surface.u_degree() <= 3 && surface.v_degree() <= 3 {
        surface_point_with_support::<CUBIC_SUPPORT, 1, false>(surface, at, span_hints, charged)?
    } else if surface.u_degree() <= 5 && surface.v_degree() <= 5 {
        surface_point_with_support::<QUINTIC_SUPPORT, 1, false>(surface, at, span_hints, charged)?
    } else {
        surface_point_with_support::<INLINE_SUPPORT, 1, false>(surface, at, span_hints, charged)?
    };
    Some((lanes.point, lanes.point_work, lanes.spans))
}

#[inline]
pub(super) fn surface_point_lanes_hinted(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
) -> Option<SurfacePointLanes> {
    if surface.u_degree() <= 3 && surface.v_degree() <= 3 {
        surface_point_with_support::<CUBIC_SUPPORT, 2, true>(surface, at, span_hints, charged)
    } else if surface.u_degree() <= 5 && surface.v_degree() <= 5 {
        surface_point_with_support::<QUINTIC_SUPPORT, 2, true>(surface, at, span_hints, charged)
    } else {
        surface_point_with_support::<INLINE_SUPPORT, 2, true>(surface, at, span_hints, charged)
    }
}

#[inline]
pub(super) fn surface_first_lanes_hinted(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
) -> Option<SurfaceFirstLanes> {
    surface_first_lanes_patched(surface, at, span_hints, None, charged)
}

#[inline]
pub(super) fn surface_first_lanes_patched(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    patch: Option<&mut Option<LocalSpanPatch>>,
    charged: bool,
) -> Option<SurfaceFirstLanes> {
    if surface.u_degree() <= 3 && surface.v_degree() <= 3 {
        if let Some(patch_slot) = patch {
            return surface_first_cubic_patched(surface, at, span_hints, patch_slot, charged);
        }
        surface_first_with_support::<CUBIC_SUPPORT>(surface, at, span_hints, charged)
    } else if surface.u_degree() <= 5 && surface.v_degree() <= 5 {
        surface_first_with_support::<QUINTIC_SUPPORT>(surface, at, span_hints, charged)
    } else {
        surface_first_with_support::<INLINE_SUPPORT>(surface, at, span_hints, charged)
    }
}

fn surface_first_cubic_patched(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    patch_slot: &mut Option<LocalSpanPatch>,
    charged: bool,
) -> Option<SurfaceFirstLanes> {
    let mut bases = [AxisBasis::<CUBIC_SUPPORT, 2>::EMPTY; 2];
    surface_bases_fast::<1, CUBIC_SUPPORT, 2, false>(surface, at, &mut bases, span_hints, charged)?;
    let spans = [bases[0].span, bases[1].span];
    let degrees = [bases[0].degree, bases[1].degree];
    if degrees[0] == 0 || degrees[1] == 0 {
        return match surface.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => {
                grid_lanes::<_, false, 1, 3, 2, CUBIC_SUPPORT, 2, false, SurfaceFirstLanes>(
                    rows,
                    surface.u_knots(),
                    surface.v_knots(),
                    &bases,
                    charged,
                    None,
                )
            }
            NurbsPoleGrid::Rational { rows } => {
                grid_lanes::<_, true, 1, 3, 2, CUBIC_SUPPORT, 2, false, SurfaceFirstLanes>(
                    rows,
                    surface.u_knots(),
                    surface.v_knots(),
                    &bases,
                    charged,
                    None,
                )
            }
        };
    }
    let (sums, reference) = match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            let patch = if patch_slot
                .as_ref()
                .is_some_and(|p| p.matches(spans, degrees, false))
            {
                patch_slot.as_ref()?
            } else {
                LocalSpanPatch::populate_into::<_, false>(patch_slot, rows, spans, degrees)?
            };
            contract_from_patch::<false, 3, 2, 2>(patch, &bases)?
        }
        NurbsPoleGrid::Rational { rows } => {
            let patch = if patch_slot
                .as_ref()
                .is_some_and(|p| p.matches(spans, degrees, true))
            {
                patch_slot.as_ref()?
            } else {
                LocalSpanPatch::populate_into::<_, true>(patch_slot, rows, spans, degrees)?
            };
            contract_from_patch::<true, 3, 2, 2>(patch, &bases)?
        }
    };
    let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });
    if rational {
        finish_first_lanes::<true>(sums, reference, &bases, charged)
    } else {
        finish_first_lanes::<false>(sums, reference, &bases, charged)
    }
}

#[inline]
fn finish_first_lanes<const RATIONAL: bool>(
    sums: [Lanes; 3],
    reference: [f64; 3],
    bases: &[AxisBasis<CUBIC_SUPPORT, 2>; 2],
    charged: bool,
) -> Option<SurfaceFirstLanes> {
    if !sums[POINT].sum[3].is_normal() {
        return None;
    }
    let [u_basis, v_basis] = bases;
    let terms = (u_basis.degree + 1) * (v_basis.degree + 1);
    let acceptance = acceptance_for(u_basis.degree, v_basis.degree)?;
    let sum_work = terms * TERM_WORK;
    let partials = Partials::of::<RATIONAL, 1>(&sums);
    let point = accepted_point(reference, &partials, acceptance)?;
    let point_work = if charged {
        u_basis.value_work() + v_basis.value_work() + sum_work
    } else {
        0
    };
    let first = partials
        .accepted([DU], acceptance)
        .zip(partials.accepted([DV], acceptance))
        .map(|([du], [dv])| {
            let work = if charged {
                u_basis.slope_work() + v_basis.slope_work() + 2 * sum_work
            } else {
                0
            };
            ([du, dv], work)
        });
    Some(SurfaceFirstLanes {
        spans: [u_basis.span, v_basis.span],
        point,
        point_work,
        first,
    })
}

#[inline]
pub(super) fn surface_first_lanes(
    surface: &NurbsSurface,
    at: [f64; 2],
    charged: bool,
) -> Option<SurfaceFirstLanes> {
    surface_first_lanes_hinted(surface, at, None, charged)
}

#[inline]
pub(super) fn surface_foot_jet_lanes_patched(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    patch: Option<&mut Option<LocalSpanPatch>>,
    charged: bool,
) -> Option<SurfaceJetLanes> {
    if surface.u_degree() <= 3 && surface.v_degree() <= 3 {
        if let Some(patch_slot) = patch {
            return surface_foot_jet_cubic_patched(surface, at, span_hints, patch_slot, charged);
        }
        surface_foot_jet_with_support::<CUBIC_SUPPORT>(surface, at, span_hints, charged)
    } else if surface.u_degree() <= 5 && surface.v_degree() <= 5 {
        surface_foot_jet_with_support::<QUINTIC_SUPPORT>(surface, at, span_hints, charged)
    } else {
        surface_foot_jet_with_support::<INLINE_SUPPORT>(surface, at, span_hints, charged)
    }
}

fn surface_foot_jet_cubic_patched(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    patch_slot: &mut Option<LocalSpanPatch>,
    charged: bool,
) -> Option<SurfaceJetLanes> {
    let mut bases = [AxisBasis::<CUBIC_SUPPORT, 3>::EMPTY; 2];
    surface_bases_fast::<2, CUBIC_SUPPORT, 3, false>(surface, at, &mut bases, span_hints, charged)?;
    let spans = [bases[0].span, bases[1].span];
    let degrees = [bases[0].degree, bases[1].degree];
    if degrees[0] == 0 || degrees[1] == 0 {
        return match surface.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => {
                grid_lanes_with::<_, false, 2, 6, 3, CUBIC_SUPPORT, 3, false, true, SurfaceJetLanes>(
                    rows,
                    surface.u_knots(),
                    surface.v_knots(),
                    &bases,
                    charged,
                    None,
                )
            }
            NurbsPoleGrid::Rational { rows } => {
                grid_lanes_with::<_, true, 2, 6, 3, CUBIC_SUPPORT, 3, false, true, SurfaceJetLanes>(
                    rows,
                    surface.u_knots(),
                    surface.v_knots(),
                    &bases,
                    charged,
                    None,
                )
            }
        };
    }
    let (sums, reference, rational) = match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            let patch = if patch_slot
                .as_ref()
                .is_some_and(|p| p.matches(spans, degrees, false))
            {
                patch_slot.as_ref()?
            } else {
                LocalSpanPatch::populate_into::<_, false>(patch_slot, rows, spans, degrees)?
            };
            let (sums, reference) = contract_from_patch::<false, 6, 3, 3>(patch, &bases)?;
            (sums, reference, false)
        }
        NurbsPoleGrid::Rational { rows } => {
            let patch = if patch_slot
                .as_ref()
                .is_some_and(|p| p.matches(spans, degrees, true))
            {
                patch_slot.as_ref()?
            } else {
                LocalSpanPatch::populate_into::<_, true>(patch_slot, rows, spans, degrees)?
            };
            let (sums, reference) = contract_from_patch::<true, 6, 3, 3>(patch, &bases)?;
            (sums, reference, true)
        }
    };
    if !sums[POINT].sum[3].is_normal() {
        return None;
    }
    let [u_basis, v_basis] = &bases;
    let terms = (u_basis.degree + 1) * (v_basis.degree + 1);
    let acceptance = acceptance_for(u_basis.degree, v_basis.degree)?;
    let sum_work = terms * TERM_WORK;
    let mut partials = if rational {
        Partials::of::<true, 2>(&sums)
    } else {
        Partials::of::<false, 2>(&sums)
    };
    if !rational {
        let patch = patch_slot.as_ref()?;
        apply_polynomial_zero_second_patch(
            &mut partials,
            patch,
            surface.u_knots(),
            surface.v_knots(),
            u_basis,
            v_basis,
            acceptance,
        );
    }
    let point = accepted_point(reference, &partials, acceptance)?;
    let point_work = if charged {
        u_basis.value_work() + v_basis.value_work() + sum_work
    } else {
        0
    };
    let first = partials
        .accepted([DU], acceptance)
        .zip(partials.accepted([DV], acceptance))
        .map(|([du], [dv])| {
            let work = if charged {
                u_basis.slope_work() + v_basis.slope_work() + 2 * sum_work
            } else {
                0
            };
            ([du, dv], work)
        });
    let second = first.as_ref().and_then(|_| {
        let accepted = if rational {
            partials.accepted([DUU, DUV, DVV], acceptance * SECOND_SANITY_FACTOR)
        } else {
            partials.accepted_relaxed([DUU, DUV, DVV])
        };
        accepted.map(|lanes| {
            let work = if charged {
                u_basis.curvature_work() + v_basis.curvature_work() + 3 * sum_work
            } else {
                0
            };
            (lanes, work)
        })
    });
    Some(SurfaceJetLanes {
        spans,
        point,
        point_work,
        first,
        second,
    })
}

#[inline]
pub(super) fn surface_jet_lanes_hinted(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
    basis_out: &mut Option<FastBasisPair>,
) -> Option<SurfaceJetLanes> {
    if surface.u_degree() <= 3 && surface.v_degree() <= 3 {
        surface_jet_with_support::<CUBIC_SUPPORT>(surface, at, span_hints, charged, basis_out)
    } else if surface.u_degree() <= 5 && surface.v_degree() <= 5 {
        surface_jet_with_support::<QUINTIC_SUPPORT>(surface, at, span_hints, charged, basis_out)
    } else {
        surface_jet_with_support::<INLINE_SUPPORT>(surface, at, span_hints, charged, basis_out)
    }
}

#[inline]
fn surface_bases_fast<
    const ORDER: usize,
    const N: usize,
    const LEVELS: usize,
    const SAVE_LOWER: bool,
>(
    surface: &NurbsSurface,
    at: [f64; 2],
    bases: &mut [AxisBasis<N, LEVELS>; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
) -> Option<()> {
    bases[0].fill_fast::<ORDER, SAVE_LOWER>(
        surface.u_knots(),
        usize::try_from(surface.u_degree()).ok()?,
        surface.u_count(),
        at[0],
        span_hints.map(|h| h[0]),
        charged,
    )?;
    bases[1].fill_fast::<ORDER, SAVE_LOWER>(
        surface.v_knots(),
        usize::try_from(surface.v_degree()).ok()?,
        surface.v_count(),
        at[1],
        span_hints.map(|h| h[1]),
        charged,
    )
}

#[cfg(test)]
#[inline]
fn surface_bases<const ORDER: usize, const N: usize>(
    surface: &NurbsSurface,
    at: [f64; 2],
    bases: &mut [AxisBasis<N>; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
) -> Option<()> {
    bases[0].fill::<ORDER>(
        surface.u_knots(),
        usize::try_from(surface.u_degree()).ok()?,
        surface.u_count(),
        at[0],
        span_hints.map(|h| h[0]),
        charged,
    )?;
    bases[1].fill::<ORDER>(
        surface.v_knots(),
        usize::try_from(surface.v_degree()).ok()?,
        surface.v_count(),
        at[1],
        span_hints.map(|h| h[1]),
        charged,
    )
}

fn surface_point_with_support<const N: usize, const LEVELS: usize, const WANT_CACHE: bool>(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
) -> Option<SurfacePointLanes> {
    let mut bases = [AxisBasis::<N, LEVELS>::EMPTY; 2];
    surface_bases_fast::<0, N, LEVELS, WANT_CACHE>(surface, at, &mut bases, span_hints, charged)?;
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            grid_lanes::<_, false, 0, 1, 1, N, LEVELS, WANT_CACHE, SurfacePointLanes>(
                rows,
                surface.u_knots(),
                surface.v_knots(),
                &bases,
                charged,
                None,
            )
        }
        NurbsPoleGrid::Rational { rows } => {
            grid_lanes::<_, true, 0, 1, 1, N, LEVELS, WANT_CACHE, SurfacePointLanes>(
                rows,
                surface.u_knots(),
                surface.v_knots(),
                &bases,
                charged,
                None,
            )
        }
    }
}

fn surface_first_with_support<const N: usize>(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
) -> Option<SurfaceFirstLanes> {
    let mut bases = [AxisBasis::<N, 2>::EMPTY; 2];
    surface_bases_fast::<1, N, 2, false>(surface, at, &mut bases, span_hints, charged)?;
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            grid_lanes::<_, false, 1, 3, 2, N, 2, false, SurfaceFirstLanes>(
                rows,
                surface.u_knots(),
                surface.v_knots(),
                &bases,
                charged,
                None,
            )
        }
        NurbsPoleGrid::Rational { rows } => {
            grid_lanes::<_, true, 1, 3, 2, N, 2, false, SurfaceFirstLanes>(
                rows,
                surface.u_knots(),
                surface.v_knots(),
                &bases,
                charged,
                None,
            )
        }
    }
}

fn surface_foot_jet_with_support<const N: usize>(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
) -> Option<SurfaceJetLanes> {
    let mut bases = [AxisBasis::<N, 3>::EMPTY; 2];
    surface_bases_fast::<2, N, 3, false>(surface, at, &mut bases, span_hints, charged)?;
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            grid_lanes_with::<_, false, 2, 6, 3, N, 3, false, true, SurfaceJetLanes>(
                rows,
                surface.u_knots(),
                surface.v_knots(),
                &bases,
                charged,
                None,
            )
        }
        NurbsPoleGrid::Rational { rows } => {
            grid_lanes_with::<_, true, 2, 6, 3, N, 3, false, true, SurfaceJetLanes>(
                rows,
                surface.u_knots(),
                surface.v_knots(),
                &bases,
                charged,
                None,
            )
        }
    }
}

fn surface_jet_with_support<const N: usize>(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
    basis_out: &mut Option<FastBasisPair>,
) -> Option<SurfaceJetLanes> {
    let mut bases = [AxisBasis::<N, 3>::EMPTY; 2];
    surface_bases_fast::<2, N, 3, false>(surface, at, &mut bases, span_hints, charged)?;
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            grid_lanes::<_, false, 2, 6, 3, N, 3, false, SurfaceJetLanes>(
                rows,
                surface.u_knots(),
                surface.v_knots(),
                &bases,
                charged,
                Some(basis_out),
            )
        }
        NurbsPoleGrid::Rational { rows } => {
            grid_lanes::<_, true, 2, 6, 3, N, 3, false, SurfaceJetLanes>(
                rows,
                surface.u_knots(),
                surface.v_knots(),
                &bases,
                charged,
                Some(basis_out),
            )
        }
    }
}

struct Partials<const S: usize> {
    values: [[f64; 3]; S],
    scales: [[f64; 3]; S],
}

impl<const S: usize> Partials<S> {
    #[inline]
    fn of<const RATIONAL: bool, const ORDER: usize>(sums: &[Lanes; S]) -> Self {
        let weight = sums[POINT].sum[3];
        let abs_weight = weight.abs();
        let w0_scale = sums[POINT].magnitude[3];
        let unit = !RATIONAL && weight == 1.0 && sums[1..].iter().all(|lanes| lanes.sum[3] == 0.0);
        let mut values = [[0.0; 3]; S];
        let mut scales = [[0.0; 3]; S];
        let mut quotient = |sum: usize, axis: usize, numerator: f64, scale: f64| {
            let value = if unit { numerator } else { numerator / weight };
            values[sum][axis] = value;
            let bound = scale + value.abs() * w0_scale;
            let out_scale = if unit { bound } else { bound / abs_weight };
            scales[sum][axis] = out_scale;
            (value, out_scale)
        };
        if ORDER == 0 {
            for axis in 0..3 {
                quotient(
                    POINT,
                    axis,
                    sums[POINT].sum[axis],
                    sums[POINT].magnitude[axis],
                );
            }
            return Self { values, scales };
        }
        let w_du = sums[DU].sum[3];
        let aw_du = w_du.abs();
        let ws_du = sums[DU].magnitude[3];
        let w_dv = sums[DV].sum[3];
        let aw_dv = w_dv.abs();
        let ws_dv = sums[DV].magnitude[3];
        if ORDER == 1 {
            for axis in 0..3 {
                let point = quotient(
                    POINT,
                    axis,
                    sums[POINT].sum[axis],
                    sums[POINT].magnitude[axis],
                );
                let ap0 = point.0.abs();
                quotient(
                    DU,
                    axis,
                    sums[DU].sum[axis] - w_du * point.0,
                    sums[DU].magnitude[axis] + aw_du * point.1 + ws_du * ap0,
                );
                quotient(
                    DV,
                    axis,
                    sums[DV].sum[axis] - w_dv * point.0,
                    sums[DV].magnitude[axis] + aw_dv * point.1 + ws_dv * ap0,
                );
            }
            return Self { values, scales };
        }
        let w_duu = sums[DUU].sum[3];
        let aw_duu = w_duu.abs();
        let ws_duu = sums[DUU].magnitude[3];
        let w_duv = sums[DUV].sum[3];
        let aw_duv = w_duv.abs();
        let ws_duv = sums[DUV].magnitude[3];
        let w_dvv = sums[DVV].sum[3];
        let aw_dvv = w_dvv.abs();
        let ws_dvv = sums[DVV].magnitude[3];
        for axis in 0..3 {
            let point = quotient(
                POINT,
                axis,
                sums[POINT].sum[axis],
                sums[POINT].magnitude[axis],
            );
            let ap0 = point.0.abs();
            let first_du = quotient(
                DU,
                axis,
                sums[DU].sum[axis] - w_du * point.0,
                sums[DU].magnitude[axis] + aw_du * point.1 + ws_du * ap0,
            );
            let first_dv = quotient(
                DV,
                axis,
                sums[DV].sum[axis] - w_dv * point.0,
                sums[DV].magnitude[axis] + aw_dv * point.1 + ws_dv * ap0,
            );
            let adu0 = first_du.0.abs();
            let adv0 = first_dv.0.abs();
            quotient(
                DUU,
                axis,
                sums[DUU].sum[axis] - w_duu * point.0 - w_du * first_du.0 - w_du * first_du.0,
                sums[DUU].magnitude[axis]
                    + aw_duu * point.1
                    + ws_duu * ap0
                    + aw_du * first_du.1
                    + ws_du * adu0
                    + aw_du * first_du.1
                    + ws_du * adu0,
            );
            quotient(
                DUV,
                axis,
                sums[DUV].sum[axis] - w_duv * point.0 - w_du * first_dv.0 - w_dv * first_du.0,
                sums[DUV].magnitude[axis]
                    + aw_duv * point.1
                    + ws_duv * ap0
                    + aw_du * first_dv.1
                    + ws_du * adv0
                    + aw_dv * first_du.1
                    + ws_dv * adu0,
            );
            quotient(
                DVV,
                axis,
                sums[DVV].sum[axis] - w_dvv * point.0 - w_dv * first_dv.0 - w_dv * first_dv.0,
                sums[DVV].magnitude[axis]
                    + aw_dvv * point.1
                    + ws_dvv * ap0
                    + aw_dv * first_dv.1
                    + ws_dv * adv0
                    + aw_dv * first_dv.1
                    + ws_dv * adv0,
            );
        }
        Self { values, scales }
    }

    fn accepted<const N: usize>(
        &self,
        sums: [usize; N],
        acceptance: f64,
    ) -> Option<[[FiniteReal; 3]; N]> {
        let values = sums.map(|sum| self.values[sum]);
        if !accepted(&values, &sums.map(|sum| self.scales[sum]), acceptance) {
            return None;
        }
        let mut vectors = [[FiniteReal::ZERO; 3]; N];
        for (vector, values) in vectors.iter_mut().zip(values) {
            *vector = FiniteReal::array(values)?;
        }
        Some(vectors)
    }

    /// The vectors of `sums` accepted for Newton Hessian formation when every
    /// component and error scale is finite, including zero/flat curvature.
    fn accepted_relaxed<const N: usize>(&self, sums: [usize; N]) -> Option<[[FiniteReal; 3]; N]> {
        let mut vectors = [[FiniteReal::ZERO; 3]; N];
        for (vector, sum) in vectors.iter_mut().zip(sums) {
            if !self.scales[sum].iter().all(|s| s.is_finite()) {
                return None;
            }
            *vector = FiniteReal::array(self.values[sum])?;
        }
        Some(vectors)
    }
}

#[inline]
fn two_sum(left: f64, right: f64) -> (f64, f64) {
    let sum = left + right;
    let virtual_right = sum - left;
    let err = (left - (sum - virtual_right)) + (right - virtual_right);
    (sum, err)
}

#[inline]
fn two_sum_eq(a: f64, d: f64, b: f64, c: f64) -> bool {
    let (s0, e0) = two_sum(a, d);
    let (s1, e1) = two_sum(b, c);
    s0.is_finite() && s1.is_finite() && e0.is_finite() && e1.is_finite() && s0 == s1 && e0 == e1
}

#[inline]
fn second_diff_knots_uniform(knots: &[f64], span: usize, degree: usize) -> bool {
    let (Some(start), Some(end)) = (span.checked_sub(degree), span.checked_add(degree + 1)) else {
        return false;
    };
    let Some(w) = knots.get(start..=end) else {
        return false;
    };
    match degree {
        2 => two_sum_eq(w[3], w[2], w[4], w[1]),
        3 => {
            (w[1] == w[2] && w[2] == w[3] && w[4] == w[5] && w[5] == w[6])
                || (two_sum_eq(w[4], w[2], w[5], w[1])
                    && two_sum_eq(w[5], w[3], w[6], w[2])
                    && two_sum_eq(w[4], w[3], w[5], w[2]))
        }
        _ => false,
    }
}

fn curve_second_is_zero(degree: usize, knots: &[f64], span: usize, points: &[[f64; 3]]) -> bool {
    if !second_diff_knots_uniform(knots, span, degree) {
        return false;
    }
    match degree {
        2 if points.len() >= 3 => (0..3).all(|axis| {
            two_sum_eq(
                points[0][axis],
                points[2][axis],
                points[1][axis],
                points[1][axis],
            )
        }),
        3 if points.len() >= 4 => (0..3).all(|axis| {
            two_sum_eq(
                points[0][axis],
                points[2][axis],
                points[1][axis],
                points[1][axis],
            ) && two_sum_eq(
                points[1][axis],
                points[3][axis],
                points[2][axis],
                points[2][axis],
            )
        }),
        _ => false,
    }
}

fn quad_twist_is_zero(p00: [f64; 3], p01: [f64; 3], p10: [f64; 3], p11: [f64; 3]) -> bool {
    two_sum_eq(p00[0], p11[0], p01[0], p10[0])
        && two_sum_eq(p00[1], p11[1], p01[1], p10[1])
        && two_sum_eq(p00[2], p11[2], p01[2], p10[2])
}

fn bilinear_twist_is_zero<P: GridPole>(rows: &[Vec<P>], first_pole: [usize; 2]) -> bool {
    let (Some(r0), Some(r1)) = (rows.get(first_pole[0]), rows.get(first_pole[0] + 1)) else {
        return false;
    };
    let (Some(&p00), Some(&p01), Some(&p10), Some(&p11)) = (
        r0.get(first_pole[1]),
        r0.get(first_pole[1] + 1),
        r1.get(first_pole[1]),
        r1.get(first_pole[1] + 1),
    ) else {
        return false;
    };
    let (p00, p01, p10, p11) = (p00.point(), p01.point(), p10.point(), p11.point());
    quad_twist_is_zero(
        [p00.x, p00.y, p00.z],
        [p01.x, p01.y, p01.z],
        [p10.x, p10.y, p10.z],
        [p11.x, p11.y, p11.z],
    )
}

fn grid_twist_is_zero<P: GridPole>(
    rows: &[Vec<P>],
    first_pole: [usize; 2],
    u_degree: usize,
    v_degree: usize,
) -> bool {
    if u_degree == 0 || v_degree == 0 {
        return true;
    }
    let Some(active_rows) = rows.get(first_pole[0]..=first_pole[0] + u_degree) else {
        return false;
    };
    let v0 = first_pole[1];
    for a in 0..u_degree {
        let (r0, r1) = (&active_rows[a], &active_rows[a + 1]);
        if r0.len() <= v0 + v_degree || r1.len() <= v0 + v_degree {
            return false;
        }
        for b in 0..v_degree {
            let p00 = r0[v0 + b].point();
            let p01 = r0[v0 + b + 1].point();
            let p10 = r1[v0 + b].point();
            let p11 = r1[v0 + b + 1].point();
            if !quad_twist_is_zero(
                [p00.x, p00.y, p00.z],
                [p01.x, p01.y, p01.z],
                [p10.x, p10.y, p10.z],
                [p11.x, p11.y, p11.z],
            ) {
                return false;
            }
        }
    }
    true
}

fn grid_duu_is_zero<P: GridPole>(
    rows: &[Vec<P>],
    u_knots: &[f64],
    first_pole: [usize; 2],
    u_span: usize,
    u_degree: usize,
    v_degree: usize,
) -> bool {
    if !matches!(u_degree, 2 | 3) || !second_diff_knots_uniform(u_knots, u_span, u_degree) {
        return false;
    }
    let Some(active_rows) = rows.get(first_pole[0]..=first_pole[0] + u_degree) else {
        return false;
    };
    let v0 = first_pole[1];
    for row in active_rows {
        if row.len() <= v0 + v_degree {
            return false;
        }
    }
    for b in 0..=v_degree {
        let p0 = active_rows[0][v0 + b].point();
        let p1 = active_rows[1][v0 + b].point();
        let p2 = active_rows[2][v0 + b].point();
        if !two_sum_eq(p0.x, p2.x, p1.x, p1.x)
            || !two_sum_eq(p0.y, p2.y, p1.y, p1.y)
            || !two_sum_eq(p0.z, p2.z, p1.z, p1.z)
        {
            return false;
        }
        if u_degree == 3 {
            let p3 = active_rows[3][v0 + b].point();
            if !two_sum_eq(p1.x, p3.x, p2.x, p2.x)
                || !two_sum_eq(p1.y, p3.y, p2.y, p2.y)
                || !two_sum_eq(p1.z, p3.z, p2.z, p2.z)
            {
                return false;
            }
        }
    }
    true
}

fn grid_dvv_is_zero<P: GridPole>(
    rows: &[Vec<P>],
    v_knots: &[f64],
    first_pole: [usize; 2],
    v_span: usize,
    u_degree: usize,
    v_degree: usize,
) -> bool {
    if !matches!(v_degree, 2 | 3) || !second_diff_knots_uniform(v_knots, v_span, v_degree) {
        return false;
    }
    let Some(active_rows) = rows.get(first_pole[0]..=first_pole[0] + u_degree) else {
        return false;
    };
    let v0 = first_pole[1];
    for row in active_rows {
        if row.len() <= v0 + v_degree {
            return false;
        }
        let p0 = row[v0].point();
        let p1 = row[v0 + 1].point();
        let p2 = row[v0 + 2].point();
        if !two_sum_eq(p0.x, p2.x, p1.x, p1.x)
            || !two_sum_eq(p0.y, p2.y, p1.y, p1.y)
            || !two_sum_eq(p0.z, p2.z, p1.z, p1.z)
        {
            return false;
        }
        if v_degree == 3 {
            let p3 = row[v0 + 3].point();
            if !two_sum_eq(p1.x, p3.x, p2.x, p2.x)
                || !two_sum_eq(p1.y, p3.y, p2.y, p2.y)
                || !two_sum_eq(p1.z, p3.z, p2.z, p2.z)
            {
                return false;
            }
        }
    }
    true
}

fn apply_polynomial_zero_second_patch(
    partials: &mut Partials<6>,
    patch: &LocalSpanPatch,
    u_knots: &[f64],
    v_knots: &[f64],
    u_basis: &AxisBasis<CUBIC_SUPPORT, 3>,
    v_basis: &AxisBasis<CUBIC_SUPPORT, 3>,
    acceptance: f64,
) {
    let zero_u_slopes = u_basis.degree == 0
        || (u_basis.degree == 1 && u_basis.levels[1][0] == -u_basis.levels[1][1]);
    if zero_u_slopes
        || (matches!(u_basis.degree, 2 | 3)
            && !accepted(&[partials.values[DUU]], &[partials.scales[DUU]], acceptance)
            && second_diff_knots_uniform(u_knots, u_basis.span, u_basis.degree)
            && (0..=v_basis.degree).all(|b| {
                let p0 = patch.poles[0][b];
                let p1 = patch.poles[1][b];
                let p2 = patch.poles[2][b];
                (0..3).all(|axis| {
                    two_sum_eq(p0[axis], p2[axis], p1[axis], p1[axis])
                        && (u_basis.degree < 3
                            || two_sum_eq(p1[axis], patch.poles[3][b][axis], p2[axis], p2[axis]))
                })
            }))
    {
        partials.values[DUU] = [0.0; 3];
        partials.scales[DUU] = [0.0; 3];
    }
    let zero_v_slopes = v_basis.degree == 0
        || (v_basis.degree == 1 && v_basis.levels[1][0] == -v_basis.levels[1][1]);
    if zero_v_slopes
        || (matches!(v_basis.degree, 2 | 3)
            && !accepted(&[partials.values[DVV]], &[partials.scales[DVV]], acceptance)
            && second_diff_knots_uniform(v_knots, v_basis.span, v_basis.degree)
            && (0..=u_basis.degree).all(|a| {
                let p0 = patch.poles[a][0];
                let p1 = patch.poles[a][1];
                let p2 = patch.poles[a][2];
                (0..3).all(|axis| {
                    two_sum_eq(p0[axis], p2[axis], p1[axis], p1[axis])
                        && (v_basis.degree < 3
                            || two_sum_eq(p1[axis], patch.poles[a][3][axis], p2[axis], p2[axis]))
                })
            }))
    {
        partials.values[DVV] = [0.0; 3];
        partials.scales[DVV] = [0.0; 3];
    }
    if u_basis.degree == 1 && v_basis.degree == 1 && zero_u_slopes && zero_v_slopes {
        if quad_twist_is_zero(
            patch.poles[0][0],
            patch.poles[0][1],
            patch.poles[1][0],
            patch.poles[1][1],
        ) {
            partials.values[DUV] = [0.0; 3];
            partials.scales[DUV] = [0.0; 3];
        }
    } else if u_basis.degree >= 1
        && v_basis.degree >= 1
        && !accepted(&[partials.values[DUV]], &[partials.scales[DUV]], acceptance)
        && (0..u_basis.degree).all(|a| {
            (0..v_basis.degree).all(|b| {
                quad_twist_is_zero(
                    patch.poles[a][b],
                    patch.poles[a][b + 1],
                    patch.poles[a + 1][b],
                    patch.poles[a + 1][b + 1],
                )
            })
        })
    {
        partials.values[DUV] = [0.0; 3];
        partials.scales[DUV] = [0.0; 3];
    }
}

/// Whether the rounding bounds of `vectors`, `scales` before the acceptance
/// ratio, stay below `2^-40` of the largest coordinate of any of them.
fn accepted(vectors: &[[f64; 3]], scales: &[[f64; 3]], acceptance: f64) -> bool {
    let largest = vectors
        .iter()
        .flatten()
        .fold(0.0_f64, |largest, value| largest.max(value.abs()));
    let scale = scales
        .iter()
        .flatten()
        .fold(0.0_f64, |scale, value| scale.max(*value));
    largest >= acceptance * scale
}

fn accepted_point<const S: usize>(
    reference: [f64; 3],
    partials: &Partials<S>,
    acceptance: f64,
) -> Option<[FiniteReal; 3]> {
    let offset = partials.values[POINT];
    let point = [0, 1, 2].map(|axis| reference[axis] + offset[axis]);
    accepted(&[point], &[partials.scales[POINT]], acceptance).then_some(())?;
    FiniteReal::array(point)
}

#[inline]
fn grid_lanes<
    P: GridPole,
    const RATIONAL: bool,
    const ORDER: usize,
    const S: usize,
    const L: usize,
    const N: usize,
    const LEVELS: usize,
    const WANT_CACHE: bool,
    Out: GridOutput,
>(
    rows: &[Vec<P>],
    u_knots: &[f64],
    v_knots: &[f64],
    bases: &[AxisBasis<N, LEVELS>; 2],
    charged: bool,
    basis_out: Option<&mut Option<FastBasisPair>>,
) -> Option<Out> {
    grid_lanes_with::<P, RATIONAL, ORDER, S, L, N, LEVELS, WANT_CACHE, false, Out>(
        rows, u_knots, v_knots, bases, charged, basis_out,
    )
}

#[inline]
fn grid_lanes_with<
    P: GridPole,
    const RATIONAL: bool,
    const ORDER: usize,
    const S: usize,
    const L: usize,
    const N: usize,
    const LEVELS: usize,
    const WANT_CACHE: bool,
    const RELAXED_SECOND: bool,
    Out: GridOutput,
>(
    rows: &[Vec<P>],
    u_knots: &[f64],
    v_knots: &[f64],
    bases: &[AxisBasis<N, LEVELS>; 2],
    charged: bool,
    basis_out: Option<&mut Option<FastBasisPair>>,
) -> Option<Out> {
    let (sums, reference) = contract::<P, RATIONAL, S, L, N, LEVELS>(rows, bases)?;
    if !sums[POINT].sum[3].is_normal() {
        return None;
    }
    let [u_basis, v_basis] = bases;
    let terms = (u_basis.degree + 1) * (v_basis.degree + 1);
    let acceptance = acceptance_for(u_basis.degree, v_basis.degree)?;
    let first_pole = [u_basis.first(), v_basis.first()];
    let sum_work = terms * TERM_WORK;
    let mut partials = Partials::of::<RATIONAL, ORDER>(&sums);
    if !RATIONAL && ORDER >= 2 {
        let zero_u_slopes = u_basis.degree == 0
            || (u_basis.degree == 1 && u_basis.levels[1][0] == -u_basis.levels[1][1]);
        if zero_u_slopes
            || (matches!(u_basis.degree, 2 | 3)
                && !accepted(&[partials.values[DUU]], &[partials.scales[DUU]], acceptance)
                && grid_duu_is_zero(
                    rows,
                    u_knots,
                    first_pole,
                    u_basis.span,
                    u_basis.degree,
                    v_basis.degree,
                ))
        {
            partials.values[DUU] = [0.0; 3];
            partials.scales[DUU] = [0.0; 3];
        }
        let zero_v_slopes = v_basis.degree == 0
            || (v_basis.degree == 1 && v_basis.levels[1][0] == -v_basis.levels[1][1]);
        if zero_v_slopes
            || (matches!(v_basis.degree, 2 | 3)
                && !accepted(&[partials.values[DVV]], &[partials.scales[DVV]], acceptance)
                && grid_dvv_is_zero(
                    rows,
                    v_knots,
                    first_pole,
                    v_basis.span,
                    u_basis.degree,
                    v_basis.degree,
                ))
        {
            partials.values[DVV] = [0.0; 3];
            partials.scales[DVV] = [0.0; 3];
        }
        let bilinear_zero_twist = u_basis.degree == 1
            && v_basis.degree == 1
            && zero_u_slopes
            && zero_v_slopes
            && bilinear_twist_is_zero(rows, first_pole);
        let higher_zero_twist = u_basis.degree >= 1
            && v_basis.degree >= 1
            && (u_basis.degree > 1 || v_basis.degree > 1)
            && !accepted(&[partials.values[DUV]], &[partials.scales[DUV]], acceptance)
            && grid_twist_is_zero(rows, first_pole, u_basis.degree, v_basis.degree);
        if bilinear_zero_twist || higher_zero_twist {
            partials.values[DUV] = [0.0; 3];
            partials.scales[DUV] = [0.0; 3];
        }
    }
    let point = accepted_point(reference, &partials, acceptance)?;
    let point_work = if charged {
        u_basis.value_work() + v_basis.value_work() + sum_work
    } else {
        0
    };
    let first = if ORDER >= 1 {
        partials
            .accepted([DU], acceptance)
            .zip(partials.accepted([DV], acceptance))
            .map(|([du], [dv])| {
                let work = if charged {
                    u_basis.slope_work() + v_basis.slope_work() + 2 * sum_work
                } else {
                    0
                };
                ([du, dv], work)
            })
    } else {
        None
    };
    let second = match (ORDER >= 2, &first) {
        (true, Some(_)) => {
            let accepted = if RELAXED_SECOND && !RATIONAL {
                partials.accepted_relaxed([DUU, DUV, DVV])
            } else if RELAXED_SECOND {
                partials.accepted([DUU, DUV, DVV], acceptance * SECOND_SANITY_FACTOR)
            } else {
                partials.accepted([DUU, DUV, DVV], acceptance)
            };
            accepted.map(|lanes| {
                let work = if charged {
                    u_basis.curvature_work() + v_basis.curvature_work() + 3 * sum_work
                } else {
                    0
                };
                (lanes, work)
            })
        }
        _ => None,
    };
    let point_cache = if WANT_CACHE && ORDER == 0 && N == CUBIC_SUPPORT {
        let mut u_values = [0.0; CUBIC_SUPPORT];
        let mut v_values = [0.0; CUBIC_SUPPORT];
        let mut u_lower = [0.0; CUBIC_SUPPORT];
        let mut v_lower = [0.0; CUBIC_SUPPORT];
        u_values[..=u_basis.degree].copy_from_slice(&u_basis.levels[0][..=u_basis.degree]);
        v_values[..=v_basis.degree].copy_from_slice(&v_basis.levels[0][..=v_basis.degree]);
        u_lower[..=u_basis.degree].copy_from_slice(&u_basis.levels[1][..=u_basis.degree]);
        v_lower[..=v_basis.degree].copy_from_slice(&v_basis.levels[1][..=v_basis.degree]);
        Some(FastPointCache {
            spans: [u_basis.span, v_basis.span],
            degrees: [u_basis.degree, v_basis.degree],
            u_values,
            v_values,
            u_lower,
            v_lower,
            point_sum: sums[POINT],
            reference,
        })
    } else {
        None
    };
    if ORDER >= 2 && first.is_some() && second.is_none() {
        if let Some(out) = basis_out {
            *out = Some(FastBasisPair::from_bases(bases));
        }
    }
    Some(Out::build(
        [u_basis.span, v_basis.span],
        point,
        point_work,
        first,
        second,
        point_cache,
    ))
}

#[inline]
fn differentiate_cached_axis(window: &[f64], degree: usize, level: &mut [f64]) -> Option<()> {
    let (low, high) = match degree {
        2 if window[1] == window[2] && window[3] == window[4] => (window[2], window[3]),
        3 if window[1] == window[2]
            && window[2] == window[3]
            && window[4] == window[5]
            && window[5] == window[6] =>
        {
            (window[3], window[4])
        }
        _ => {
            return match degree {
                1 => differentiate_window_parallel::<1>(window, level),
                2 => differentiate_window_parallel::<2>(window, level),
                3 => differentiate_window_parallel::<3>(window, level),
                _ => None,
            };
        }
    };
    if low.is_finite() && high.is_finite() && low < high {
        let width = high - low;
        if width.is_normal() && width.to_bits().trailing_zeros() >= 52 {
            let inv = 1.0 / width;
            if inv.is_normal() {
                match degree {
                    2 => {
                        let f0 = 2.0 * level[0] * inv;
                        let f1 = 2.0 * level[1] * inv;
                        level[0] = -f0;
                        level[1] = f0 - f1;
                        level[2] = f1;
                    }
                    3 => {
                        let f0 = 3.0 * level[0] * inv;
                        let f1 = 3.0 * level[1] * inv;
                        let f2 = 3.0 * level[2] * inv;
                        level[0] = -f0;
                        level[1] = f0 - f1;
                        level[2] = f1 - f2;
                        level[3] = f2;
                    }
                    _ => return None,
                }
                return Some(());
            }
        }
    }
    match degree {
        2 => differentiate_window_parallel::<2>(window, level),
        3 => differentiate_window_parallel::<3>(window, level),
        _ => None,
    }
}

/// Evaluate first partials at the cached `FastPointCache` parameters without
/// repeating span search, Cox-de Boor, or `POINT` contraction.
pub(super) fn surface_first_from_cached(
    surface: &NurbsSurface,
    cache: &FastPointCache,
    charged: bool,
) -> Option<([[FiniteReal; 3]; 2], usize)> {
    let [u_deg, v_deg] = cache.degrees;
    let [u_span, v_span] = cache.spans;
    let mut u_slopes = cache.u_lower;
    if u_deg == 0 {
        u_slopes[0] = 0.0;
    } else {
        let u_window = surface
            .u_knots()
            .get(u_span.checked_sub(u_deg)?..=u_span.checked_add(u_deg + 1)?)?;
        differentiate_cached_axis(u_window, u_deg, &mut u_slopes)?;
        for &value in &u_slopes[..=u_deg] {
            if !in_basis_range_or_zero(value) {
                return None;
            }
        }
    }
    let mut v_slopes = cache.v_lower;
    if v_deg == 0 {
        v_slopes[0] = 0.0;
    } else {
        let v_window = surface
            .v_knots()
            .get(v_span.checked_sub(v_deg)?..=v_span.checked_add(v_deg + 1)?)?;
        differentiate_cached_axis(v_window, v_deg, &mut v_slopes)?;
        for &value in &v_slopes[..=v_deg] {
            if !in_basis_range_or_zero(value) {
                return None;
            }
        }
    }
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            grid_first_from_cached::<_, false>(rows, cache, &u_slopes, &v_slopes, charged)
        }
        NurbsPoleGrid::Rational { rows } => {
            grid_first_from_cached::<_, true>(rows, cache, &u_slopes, &v_slopes, charged)
        }
    }
}

fn grid_first_from_cached<P: GridPole, const RATIONAL: bool>(
    rows: &[Vec<P>],
    cache: &FastPointCache,
    u_slopes: &[f64; CUBIC_SUPPORT],
    v_slopes: &[f64; CUBIC_SUPPORT],
    charged: bool,
) -> Option<([[FiniteReal; 3]; 2], usize)> {
    let [u_deg, v_deg] = cache.degrees;
    let [u_span, v_span] = cache.spans;
    let u_first = u_span - u_deg;
    let v_first = v_span - v_deg;
    let columns = v_first..v_first + v_deg + 1;
    let support_rows = rows.get(u_first..u_first + u_deg + 1)?;
    let mut sums = [cache.point_sum, Lanes::default(), Lanes::default()];
    if RATIONAL {
        for (a, row) in support_rows.iter().enumerate() {
            let mut along = [Lanes::default(); 2];
            for (b, pole) in row.get(columns.clone())?.iter().enumerate() {
                let point = pole.point();
                let weight = pole.weight();
                let sx = (point.x - cache.reference[0]) * weight;
                let sy = (point.y - cache.reference[1]) * weight;
                let sz = (point.z - cache.reference[2]) * weight;
                let mx = sx.abs();
                let my = sy.abs();
                let mz = sz.abs();
                for (level, &blend) in [&cache.v_values[b], &v_slopes[b]].into_iter().enumerate() {
                    let mag = blend.abs();
                    along[level].sum[0] += blend * sx;
                    along[level].sum[1] += blend * sy;
                    along[level].sum[2] += blend * sz;
                    along[level].sum[3] += blend * weight;
                    along[level].magnitude[0] += mag * mx;
                    along[level].magnitude[1] += mag * my;
                    along[level].magnitude[2] += mag * mz;
                    along[level].magnitude[3] += mag * weight;
                }
            }
            sums[DU].add::<true>(u_slopes[a], &along[0]);
            sums[DV].add::<true>(cache.u_values[a], &along[1]);
        }
    } else {
        let mut unit_sum_0 = 0.0_f64;
        let mut unit_mag_0 = 0.0_f64;
        for &val in &cache.v_values[..=v_deg] {
            unit_sum_0 += val;
            unit_mag_0 += val.abs();
        }
        let mut unit_sum_1 = 0.0_f64;
        let mut unit_mag_1 = 0.0_f64;
        for &val in &v_slopes[..=v_deg] {
            unit_sum_1 += val;
            unit_mag_1 += val.abs();
        }
        for (a, row) in support_rows.iter().enumerate() {
            let mut along_sum = [[0.0_f64; 3]; 2];
            let mut along_mag = [[0.0_f64; 3]; 2];
            for (b, pole) in row.get(columns.clone())?.iter().enumerate() {
                let point = pole.point();
                let dx = point.x - cache.reference[0];
                let dy = point.y - cache.reference[1];
                let dz = point.z - cache.reference[2];
                let adx = dx.abs();
                let ady = dy.abs();
                let adz = dz.abs();
                let bv0 = cache.v_values[b];
                let av0 = bv0.abs();
                along_sum[0][0] += bv0 * dx;
                along_sum[0][1] += bv0 * dy;
                along_sum[0][2] += bv0 * dz;
                along_mag[0][0] += av0 * adx;
                along_mag[0][1] += av0 * ady;
                along_mag[0][2] += av0 * adz;
                let bv1 = v_slopes[b];
                let av1 = bv1.abs();
                along_sum[1][0] += bv1 * dx;
                along_sum[1][1] += bv1 * dy;
                along_sum[1][2] += bv1 * dz;
                along_mag[1][0] += av1 * adx;
                along_mag[1][1] += av1 * ady;
                along_mag[1][2] += av1 * adz;
            }
            let u_s = u_slopes[a];
            let u_sm = u_s.abs();
            sums[DU].sum[0] += u_s * along_sum[0][0];
            sums[DU].sum[1] += u_s * along_sum[0][1];
            sums[DU].sum[2] += u_s * along_sum[0][2];
            sums[DU].sum[3] += u_s * unit_sum_0;
            sums[DU].magnitude[0] += u_sm * along_mag[0][0];
            sums[DU].magnitude[1] += u_sm * along_mag[0][1];
            sums[DU].magnitude[2] += u_sm * along_mag[0][2];
            sums[DU].magnitude[3] += u_sm * unit_mag_0;

            let u_v = cache.u_values[a];
            let u_vm = u_v.abs();
            sums[DV].sum[0] += u_v * along_sum[1][0];
            sums[DV].sum[1] += u_v * along_sum[1][1];
            sums[DV].sum[2] += u_v * along_sum[1][2];
            sums[DV].sum[3] += u_v * unit_sum_1;
            sums[DV].magnitude[0] += u_vm * along_mag[1][0];
            sums[DV].magnitude[1] += u_vm * along_mag[1][1];
            sums[DV].magnitude[2] += u_vm * along_mag[1][2];
            sums[DV].magnitude[3] += u_vm * unit_mag_1;
        }
    }
    let acceptance = acceptance_for(u_deg, v_deg)?;
    let partials = Partials::of::<RATIONAL, 1>(&sums);
    accepted_point(cache.reference, &partials, acceptance)?;
    let [du] = partials.accepted([DU], acceptance)?;
    let [dv] = partials.accepted([DV], acceptance)?;
    let work = if charged {
        slope_work(u_deg) + slope_work(v_deg) + 2 * (u_deg + 1) * (v_deg + 1) * TERM_WORK
    } else {
        0
    };
    Some(([du, dv], work))
}

pub(super) struct CurveLanes {
    pub(super) point: [FiniteReal; 3],
    pub(super) point_work: usize,
    pub(super) tangent: Option<([FiniteReal; 3], usize)>,
}

/// Second derivative of a possibly-rational B-spline curve at `t` in plain
/// binary64, returning `None` when outside normal ranges or when the `2^-40`
/// relative bound rejects the result (leaving it to the exact path).
#[inline]
pub(super) fn curve_second_derivative_fast<const RATIONAL: bool>(
    degree: usize,
    knots: &[f64],
    count: usize,
    pole: impl Fn(usize) -> Option<FinitePoint3>,
    weight: impl Fn(usize) -> Option<f64>,
    t: f64,
    charged: bool,
) -> Option<([FiniteReal; 3], usize)> {
    if degree < CUBIC_SUPPORT {
        curve_second_with_support::<CUBIC_SUPPORT, RATIONAL>(
            degree, knots, count, pole, weight, t, charged,
        )
    } else {
        curve_second_with_support::<INLINE_SUPPORT, RATIONAL>(
            degree, knots, count, pole, weight, t, charged,
        )
    }
}

fn curve_second_with_support<const N: usize, const RATIONAL: bool>(
    degree: usize,
    knots: &[f64],
    count: usize,
    pole: impl Fn(usize) -> Option<FinitePoint3>,
    weight: impl Fn(usize) -> Option<f64>,
    t: f64,
    charged: bool,
) -> Option<([FiniteReal; 3], usize)> {
    let mut basis = AxisBasis::<N>::EMPTY;
    basis.fill_fast::<2, false>(knots, degree, count, t, None, charged)?;
    let support = degree + 1;
    let mut points = [[0.0; 3]; N];
    let mut weights = [1.0; N];
    let mut admitted = true;
    for local in 0..support {
        let point = pole(basis.first() + local)?;
        points[local] = [point.x, point.y, point.z];
        admitted &= in_coord_range_or_zero(point.x)
            & in_coord_range_or_zero(point.y)
            & in_coord_range_or_zero(point.z);
        if RATIONAL {
            let w = weight(basis.first() + local).unwrap_or(1.0);
            admitted &= w > 0.0 && in_weight_range(w);
            weights[local] = w;
        }
    }
    if !admitted {
        return None;
    }
    if !RATIONAL && degree <= 1 {
        let work = if charged {
            basis.value_work() + basis.slope_work() + basis.curvature_work()
        } else {
            0
        };
        return Some(([FiniteReal::ZERO; 3], work));
    }
    let reference = points[basis.largest()];
    let mut sums = [Lanes::default(); 3];
    for local in 0..support {
        if RATIONAL {
            let w = weights[local];
            let sx = (points[local][0] - reference[0]) * w;
            let sy = (points[local][1] - reference[1]) * w;
            let sz = (points[local][2] - reference[2]) * w;
            let mx = sx.abs();
            let my = sy.abs();
            let mz = sz.abs();
            for (level, sum) in sums.iter_mut().enumerate() {
                let blend = basis.levels[level][local];
                let ab = blend.abs();
                sum.sum[0] += blend * sx;
                sum.sum[1] += blend * sy;
                sum.sum[2] += blend * sz;
                sum.sum[3] += blend * w;
                sum.magnitude[0] += ab * mx;
                sum.magnitude[1] += ab * my;
                sum.magnitude[2] += ab * mz;
                sum.magnitude[3] += ab * w;
            }
        } else {
            let dx = points[local][0] - reference[0];
            let dy = points[local][1] - reference[1];
            let dz = points[local][2] - reference[2];
            let adx = dx.abs();
            let ady = dy.abs();
            let adz = dz.abs();
            let blend = basis.levels[2][local];
            let ab = blend.abs();
            sums[2].sum[0] += blend * dx;
            sums[2].sum[1] += blend * dy;
            sums[2].sum[2] += blend * dz;
            sums[2].magnitude[0] += ab * adx;
            sums[2].magnitude[1] += ab * ady;
            sums[2].magnitude[2] += ab * adz;
        }
    }
    let acceptance = ACCEPTANCE_LUT
        .get(degree)
        .copied()
        .or_else(|| Some(f64_from_index(2 * degree + 30)? * ACCEPTANCE_UNIT))?;
    let d2_vals = if RATIONAL {
        let w0 = sums[0].sum[3];
        if !w0.is_normal() {
            return None;
        }
        let ws0 = sums[0].magnitude[3];
        let w1 = sums[1].sum[3];
        let ws1 = sums[1].magnitude[3];
        let w2 = sums[2].sum[3];
        let ws2 = sums[2].magnitude[3];
        let w0_abs = w0.abs();
        let mut p_vals = [0.0; 3];
        let mut p_scales = [0.0; 3];
        let mut d1_vals = [0.0; 3];
        let mut d1_scales = [0.0; 3];
        let mut d2_vals = [0.0; 3];
        let mut d2_scales = [0.0; 3];
        for axis in 0..3 {
            let p_val = sums[0].sum[axis] / w0;
            let p_scale = (sums[0].magnitude[axis] + p_val.abs() * ws0) / w0_abs;
            p_vals[axis] = reference[axis] + p_val;
            p_scales[axis] = p_scale;

            let d1_num = sums[1].sum[axis] - w1 * p_val;
            let d1_val = d1_num / w0;
            let d1_scale = (sums[1].magnitude[axis]
                + w1.abs() * p_scale
                + ws1 * p_val.abs()
                + d1_val.abs() * ws0)
                / w0_abs;
            d1_vals[axis] = d1_val;
            d1_scales[axis] = d1_scale;

            let d2_num = sums[2].sum[axis] - w2 * p_val - w1 * d1_val - w1 * d1_val;
            let d2_val = d2_num / w0;
            let d2_scale = (sums[2].magnitude[axis]
                + w2.abs() * p_scale
                + ws2 * p_val.abs()
                + w1.abs() * d1_scale
                + ws1 * d1_val.abs()
                + w1.abs() * d1_scale
                + ws1 * d1_val.abs()
                + d2_val.abs() * ws0)
                / w0_abs;
            d2_vals[axis] = d2_val;
            d2_scales[axis] = d2_scale;
        }
        if !accepted(&[p_vals], &[p_scales], acceptance)
            || !accepted(&[d1_vals], &[d1_scales], acceptance)
            || !accepted(&[d2_vals], &[d2_scales], acceptance)
        {
            return None;
        }
        d2_vals
    } else {
        let d2_vals = [sums[2].sum[0], sums[2].sum[1], sums[2].sum[2]];
        let d2_scales = [
            sums[2].magnitude[0],
            sums[2].magnitude[1],
            sums[2].magnitude[2],
        ];
        if accepted(&[d2_vals], &[d2_scales], acceptance) {
            d2_vals
        } else if curve_second_is_zero(degree, knots, basis.span, &points[..support]) {
            [0.0; 3]
        } else {
            return None;
        }
    };
    let second = FiniteReal::array(d2_vals)?;
    let sized = if support > 2 { support } else { 0 };
    let work = if charged {
        basis.value_work()
            + basis.slope_work()
            + basis.curvature_work()
            + 2 * sized
            + 3 * sized * TERM_WORK
    } else {
        0
    };
    Some((second, work))
}

/// Fast point-only evaluation for a [`crate::geometry::nurbs::NurbsCurve`],
/// specializing on degree and polynomial vs rational poles directly over the
/// contiguous slice without closures or stack pole copies.
#[inline]
pub(super) fn curve_point_fast(
    curve: &crate::geometry::nurbs::NurbsCurve,
    t: f64,
    charged: bool,
) -> Option<([FiniteReal; 3], usize)> {
    use crate::geometry::nurbs::NurbsPoles3;
    let degree = usize::try_from(curve.degree()).ok()?;
    let knots = curve.knots();
    match curve.pole_rows() {
        NurbsPoles3::Polynomial { points } => match degree {
            1 => curve_point_slice_fixed::<_, 2, false>(points, knots, 1, t, charged),
            2 => curve_point_slice_fixed::<_, 3, false>(points, knots, 2, t, charged),
            3 => curve_point_slice_fixed::<_, 4, false>(points, knots, 3, t, charged),
            _ => {
                let lanes = curve_with_support::<0, INLINE_SUPPORT, false, 1, true>(
                    degree,
                    knots,
                    points.len(),
                    |i| points.get(i).copied(),
                    |_| None,
                    t,
                    charged,
                )?;
                Some((lanes.point, lanes.point_work))
            }
        },
        NurbsPoles3::Rational { points } => match degree {
            1 => curve_point_slice_fixed::<_, 2, true>(points, knots, 1, t, charged),
            2 => curve_point_slice_fixed::<_, 3, true>(points, knots, 2, t, charged),
            3 => curve_point_slice_fixed::<_, 4, true>(points, knots, 3, t, charged),
            _ => {
                let lanes = curve_with_support::<0, INLINE_SUPPORT, true, 1, true>(
                    degree,
                    knots,
                    points.len(),
                    |i| points.get(i).map(|p| p.point),
                    |i| points.get(i).map(|p| p.weight.get()),
                    t,
                    charged,
                )?;
                Some((lanes.point, lanes.point_work))
            }
        },
    }
}

#[inline]
fn curve_point_slice_fixed<P: GridPole, const SUP: usize, const RATIONAL: bool>(
    points: &[P],
    knots: &[f64],
    degree: usize,
    t: f64,
    charged: bool,
) -> Option<([FiniteReal; 3], usize)> {
    let mut basis = AxisBasis::<CUBIC_SUPPORT, 1>::EMPTY;
    basis.fill_fast::<0, false>(knots, degree, points.len(), t, None, charged)?;
    let first = basis.first();
    let cols = points.get(first..first + SUP)?;
    let mut admitted = true;
    let reference = cols[basis.largest()].point();
    let reference = [reference.x, reference.y, reference.z];
    let mut sum = Lanes::default();
    for (local, &pole) in cols.iter().enumerate().take(SUP) {
        let point = pole.point();
        let b0 = basis.levels[0][local];
        if RATIONAL {
            let w = pole.weight();
            admitted &= (w > 0.0)
                & in_weight_range(w)
                & in_coord_range_or_zero(point.x)
                & in_coord_range_or_zero(point.y)
                & in_coord_range_or_zero(point.z);
            let sx = (point.x - reference[0]) * w;
            let sy = (point.y - reference[1]) * w;
            let sz = (point.z - reference[2]) * w;
            let ab0 = b0.abs();
            sum.sum[0] += b0 * sx;
            sum.sum[1] += b0 * sy;
            sum.sum[2] += b0 * sz;
            sum.sum[3] += b0 * w;
            sum.magnitude[0] += ab0 * sx.abs();
            sum.magnitude[1] += ab0 * sy.abs();
            sum.magnitude[2] += ab0 * sz.abs();
            sum.magnitude[3] += ab0 * w;
        } else {
            admitted &= in_coord_range_or_zero(point.x)
                & in_coord_range_or_zero(point.y)
                & in_coord_range_or_zero(point.z);
            let dx = point.x - reference[0];
            let dy = point.y - reference[1];
            let dz = point.z - reference[2];
            sum.sum[0] += b0 * dx;
            sum.sum[1] += b0 * dy;
            sum.sum[2] += b0 * dz;
            sum.sum[3] += b0;
            sum.magnitude[0] += b0 * dx.abs();
            sum.magnitude[1] += b0 * dy.abs();
            sum.magnitude[2] += b0 * dz.abs();
            sum.magnitude[3] += b0;
        }
    }
    if !admitted || !sum.sum[3].is_normal() {
        return None;
    }
    let acceptance = acceptance_for(degree, 0)?;
    let weight = sum.sum[3];
    let weight_scale = sum.magnitude[3];
    let unit = !RATIONAL && weight == 1.0;
    let mut point_values = [0.0; 3];
    let mut point_scales = [0.0; 3];
    for axis in 0..3 {
        let p_num = sum.sum[axis];
        let p_val = if unit { p_num } else { p_num / weight };
        let p_bound = sum.magnitude[axis] + p_val.abs() * weight_scale;
        point_values[axis] = reference[axis] + p_val;
        point_scales[axis] = if unit {
            p_bound
        } else {
            p_bound / weight.abs()
        };
    }
    if !accepted(&[point_values], &[point_scales], acceptance) {
        return None;
    }
    let point = FiniteReal::array(point_values)?;
    let sized = if SUP > 2 { SUP } else { 0 };
    let point_work = if charged {
        basis.value_work() + sized * TERM_WORK
    } else {
        0
    };
    Some((point, point_work))
}

pub(super) struct PcurveDifferentialFast {
    pub(super) point: [FiniteReal; 2],
    pub(super) tangent: Option<[FiniteReal; 2]>,
    pub(super) accel: Option<[FiniteReal; 2]>,
    pub(super) work: usize,
}

fn pcurve_lanes<const ORDER: usize, const S: usize>(
    nurbs: &crate::geometry::pcurve::PcurveNurbs,
    t: f64,
    charged: bool,
) -> Option<PcurveDifferentialFast> {
    use crate::geometry::pcurve::PcurveNurbsPoles;
    let degree = usize::try_from(nurbs.degree()).ok()?;
    let knots = nurbs.knots();
    let cubic = degree < CUBIC_SUPPORT;
    match (nurbs.pole_rows(), cubic) {
        (PcurveNurbsPoles::Polynomial { points }, true) => {
            pcurve_with_support::<ORDER, CUBIC_SUPPORT, false, S>(
                degree,
                knots,
                points.len(),
                |i| points.get(i).map(|p| p.coordinates().map(FiniteReal::get)),
                |_| None,
                t,
                charged,
            )
        }
        (PcurveNurbsPoles::Polynomial { points }, false) => {
            pcurve_with_support::<ORDER, INLINE_SUPPORT, false, S>(
                degree,
                knots,
                points.len(),
                |i| points.get(i).map(|p| p.coordinates().map(FiniteReal::get)),
                |_| None,
                t,
                charged,
            )
        }
        (PcurveNurbsPoles::Rational { points }, true) => {
            pcurve_with_support::<ORDER, CUBIC_SUPPORT, true, S>(
                degree,
                knots,
                points.len(),
                |i| {
                    points
                        .get(i)
                        .map(|p| p.point.coordinates().map(FiniteReal::get))
                },
                |i| points.get(i).map(|p| p.weight.get()),
                t,
                charged,
            )
        }
        (PcurveNurbsPoles::Rational { points }, false) => {
            pcurve_with_support::<ORDER, INLINE_SUPPORT, true, S>(
                degree,
                knots,
                points.len(),
                |i| {
                    points
                        .get(i)
                        .map(|p| p.point.coordinates().map(FiniteReal::get))
                },
                |i| points.get(i).map(|p| p.weight.get()),
                t,
                charged,
            )
        }
    }
}

#[inline]
pub(super) fn pcurve_point_fast(
    nurbs: &crate::geometry::pcurve::PcurveNurbs,
    t: f64,
    charged: bool,
) -> Option<([FiniteReal; 2], usize)> {
    let fast = pcurve_lanes::<0, 1>(nurbs, t, charged)?;
    Some((fast.point, fast.work))
}

#[inline]
pub(super) fn pcurve_differential_fast(
    nurbs: &crate::geometry::pcurve::PcurveNurbs,
    t: f64,
    charged: bool,
) -> Option<PcurveDifferentialFast> {
    let fast = pcurve_lanes::<2, 3>(nurbs, t, charged)?;
    fast.tangent?;
    Some(fast)
}

fn pcurve_with_support<const ORDER: usize, const N: usize, const RATIONAL: bool, const S: usize>(
    degree: usize,
    knots: &[f64],
    count: usize,
    pole: impl Fn(usize) -> Option<[f64; 2]>,
    weight: impl Fn(usize) -> Option<f64>,
    t: f64,
    charged: bool,
) -> Option<PcurveDifferentialFast> {
    let mut basis = AxisBasis::<N, S>::EMPTY;
    basis.fill_fast::<ORDER, false>(knots, degree, count, t, None, charged)?;
    let support = degree + 1;
    let mut points = [[0.0; 2]; N];
    let mut weights = [1.0; N];
    let mut admitted = true;
    for local in 0..support {
        let pt = pole(basis.first() + local)?;
        points[local] = pt;
        admitted &= in_coord_range_or_zero(pt[0]) & in_coord_range_or_zero(pt[1]);
        if RATIONAL {
            let w = weight(basis.first() + local).unwrap_or(1.0);
            admitted &= w > 0.0 && in_weight_range(w);
            weights[local] = w;
        }
    }
    if !admitted {
        return None;
    }
    let reference = points[basis.largest()];
    let mut sums = [Lanes::default(); S];
    for local in 0..support {
        let w = if RATIONAL { weights[local] } else { 1.0 };
        let sx = (points[local][0] - reference[0]) * w;
        let sy = (points[local][1] - reference[1]) * w;
        let mx = sx.abs();
        let my = sy.abs();
        for (level, sum) in sums.iter_mut().enumerate() {
            let blend = basis.levels[level][local];
            let ab = blend.abs();
            sum.sum[0] += blend * sx;
            sum.sum[1] += blend * sy;
            sum.sum[3] += blend * w;
            sum.magnitude[0] += ab * mx;
            sum.magnitude[1] += ab * my;
            sum.magnitude[3] += ab * w;
        }
    }
    let w0 = sums[0].sum[3];
    if !w0.is_normal() {
        return None;
    }
    let ws0 = sums[0].magnitude[3];
    let w0_abs = w0.abs();
    let unit = !RATIONAL && w0 == 1.0;
    let mut p_off = [0.0; 2];
    let mut p_vals = [0.0; 3];
    let mut p_scales = [0.0; 3];
    for axis in 0..2 {
        let val = if unit {
            sums[0].sum[axis]
        } else {
            sums[0].sum[axis] / w0
        };
        let bound = sums[0].magnitude[axis] + val.abs() * ws0;
        p_off[axis] = val;
        p_vals[axis] = reference[axis] + val;
        p_scales[axis] = if unit { bound } else { bound / w0_abs };
    }
    let acceptance = ACCEPTANCE_LUT
        .get(degree)
        .copied()
        .or_else(|| Some(f64_from_index(2 * degree + 30)? * ACCEPTANCE_UNIT))?;
    if !accepted(&[p_vals], &[p_scales], acceptance) {
        return None;
    }
    let point = [FiniteReal::new(p_vals[0])?, FiniteReal::new(p_vals[1])?];
    let sized = if support > 2 { support } else { 0 };
    let sum_work = sized * TERM_WORK;
    let mut work = if charged {
        basis.value_work() + sum_work
    } else {
        0
    };
    if ORDER == 0 {
        return Some(PcurveDifferentialFast {
            point,
            tangent: None,
            accel: None,
            work,
        });
    }
    let w1 = sums[1].sum[3];
    let ws1 = sums[1].magnitude[3];
    let (d1_vals, d1_scales) = if RATIONAL {
        let mut vals = [0.0; 3];
        let mut scales = [0.0; 3];
        for axis in 0..2 {
            let num = sums[1].sum[axis] - w1 * p_off[axis];
            let val = num / w0;
            let bound = sums[1].magnitude[axis]
                + w1.abs() * p_scales[axis]
                + ws1 * p_off[axis].abs()
                + val.abs() * ws0;
            vals[axis] = val;
            scales[axis] = bound / w0_abs;
        }
        (vals, scales)
    } else {
        (
            [sums[1].sum[0], sums[1].sum[1], 0.0],
            [sums[1].magnitude[0], sums[1].magnitude[1], 0.0],
        )
    };
    if !accepted(&[d1_vals], &[d1_scales], acceptance) {
        return None;
    }
    let tangent = [FiniteReal::new(d1_vals[0])?, FiniteReal::new(d1_vals[1])?];
    if charged {
        work += basis.slope_work() + sized + sum_work;
    }
    let accel = if !RATIONAL && degree <= 1 {
        if charged {
            work += basis.curvature_work() + sized;
        }
        Some([FiniteReal::ZERO; 2])
    } else if ORDER >= 2 {
        let (d2_vals, d2_scales) = if RATIONAL {
            let w2 = sums[2].sum[3];
            let ws2 = sums[2].magnitude[3];
            let mut vals = [0.0; 3];
            let mut scales = [0.0; 3];
            for axis in 0..2 {
                let num =
                    sums[2].sum[axis] - w2 * p_off[axis] - w1 * d1_vals[axis] - w1 * d1_vals[axis];
                let val = num / w0;
                let bound = sums[2].magnitude[axis]
                    + w2.abs() * p_scales[axis]
                    + ws2 * p_off[axis].abs()
                    + w1.abs() * d1_scales[axis]
                    + ws1 * d1_vals[axis].abs()
                    + w1.abs() * d1_scales[axis]
                    + ws1 * d1_vals[axis].abs()
                    + val.abs() * ws0;
                vals[axis] = val;
                scales[axis] = bound / w0_abs;
            }
            (vals, scales)
        } else {
            (
                [sums[2].sum[0], sums[2].sum[1], 0.0],
                [sums[2].magnitude[0], sums[2].magnitude[1], 0.0],
            )
        };
        if accepted(&[d2_vals], &[d2_scales], acceptance) {
            if let (Some(au), Some(av)) = (FiniteReal::new(d2_vals[0]), FiniteReal::new(d2_vals[1]))
            {
                if charged {
                    work += basis.curvature_work() + sized + sum_work;
                }
                Some([au, av])
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };
    Some(PcurveDifferentialFast {
        point,
        tangent: Some(tangent),
        accel,
        work,
    })
}

/// Fast slice-direct point + tangent (or tangent-only when `NEED_POINT == false`)
/// evaluation over a contiguous pole slice for degrees `1..=3`.
#[inline]
fn curve_first_slice_fixed<
    P: GridPole,
    const SUP: usize,
    const RATIONAL: bool,
    const NEED_POINT: bool,
>(
    points: &[P],
    knots: &[f64],
    degree: usize,
    t: f64,
    charged: bool,
) -> Option<CurveLanes> {
    let mut basis = AxisBasis::<CUBIC_SUPPORT, 2>::EMPTY;
    basis.fill_fast::<1, false>(knots, degree, points.len(), t, None, charged)?;
    let first = basis.first();
    let cols = points.get(first..first + SUP)?;
    let mut admitted = true;
    let reference = cols[basis.largest()].point();
    let reference = [reference.x, reference.y, reference.z];
    let mut sums = [Lanes::default(); 2];
    for (local, &pole) in cols.iter().enumerate().take(SUP) {
        let point = pole.point();
        let b0 = basis.levels[0][local];
        let b1 = basis.levels[1][local];
        let ab1 = b1.abs();
        if RATIONAL {
            let w = pole.weight();
            admitted &= (w > 0.0)
                & in_weight_range(w)
                & in_coord_range_or_zero(point.x)
                & in_coord_range_or_zero(point.y)
                & in_coord_range_or_zero(point.z);
            let sx = (point.x - reference[0]) * w;
            let sy = (point.y - reference[1]) * w;
            let sz = (point.z - reference[2]) * w;
            let mx = sx.abs();
            let my = sy.abs();
            let mz = sz.abs();
            let ab0 = b0.abs();
            sums[POINT].sum[0] += b0 * sx;
            sums[POINT].sum[1] += b0 * sy;
            sums[POINT].sum[2] += b0 * sz;
            sums[POINT].sum[3] += b0 * w;
            sums[POINT].magnitude[0] += ab0 * mx;
            sums[POINT].magnitude[1] += ab0 * my;
            sums[POINT].magnitude[2] += ab0 * mz;
            sums[POINT].magnitude[3] += ab0 * w;
            sums[DU].sum[0] += b1 * sx;
            sums[DU].sum[1] += b1 * sy;
            sums[DU].sum[2] += b1 * sz;
            sums[DU].sum[3] += b1 * w;
            sums[DU].magnitude[0] += ab1 * mx;
            sums[DU].magnitude[1] += ab1 * my;
            sums[DU].magnitude[2] += ab1 * mz;
            sums[DU].magnitude[3] += ab1 * w;
        } else {
            admitted &= in_coord_range_or_zero(point.x)
                & in_coord_range_or_zero(point.y)
                & in_coord_range_or_zero(point.z);
            let dx = point.x - reference[0];
            let dy = point.y - reference[1];
            let dz = point.z - reference[2];
            let adx = dx.abs();
            let ady = dy.abs();
            let adz = dz.abs();
            sums[POINT].sum[0] += b0 * dx;
            sums[POINT].sum[1] += b0 * dy;
            sums[POINT].sum[2] += b0 * dz;
            sums[POINT].sum[3] += b0;
            sums[POINT].magnitude[0] += b0 * adx;
            sums[POINT].magnitude[1] += b0 * ady;
            sums[POINT].magnitude[2] += b0 * adz;
            sums[POINT].magnitude[3] += b0;
            sums[DU].sum[0] += b1 * dx;
            sums[DU].sum[1] += b1 * dy;
            sums[DU].sum[2] += b1 * dz;
            sums[DU].sum[3] += b1;
            sums[DU].magnitude[0] += ab1 * adx;
            sums[DU].magnitude[1] += ab1 * ady;
            sums[DU].magnitude[2] += ab1 * adz;
            sums[DU].magnitude[3] += ab1;
        }
    }
    if !admitted || !sums[POINT].sum[3].is_normal() {
        return None;
    }
    let acceptance = ACCEPTANCE_LUT
        .get(degree)
        .copied()
        .or_else(|| Some(f64_from_index(2 * degree + 30)? * ACCEPTANCE_UNIT))?;
    let sized = if SUP > 2 { SUP } else { 0 };
    let sum_work = sized * TERM_WORK;
    let weight = sums[POINT].sum[3];
    let weight_scale = sums[POINT].magnitude[3];
    let du_weight = sums[DU].sum[3];
    let du_weight_scale = sums[DU].magnitude[3];
    let unit = !RATIONAL && weight == 1.0 && du_weight == 0.0;
    let mut point_values = [0.0; 3];
    let mut point_scales = [0.0; 3];
    let mut du_values = [0.0; 3];
    let mut du_scales = [0.0; 3];
    for axis in 0..3 {
        let p_num = sums[POINT].sum[axis];
        let p_val = if unit { p_num } else { p_num / weight };
        let p_bound = sums[POINT].magnitude[axis] + p_val.abs() * weight_scale;
        let p_scale = if unit {
            p_bound
        } else {
            p_bound / weight.abs()
        };
        if NEED_POINT {
            point_values[axis] = reference[axis] + p_val;
            point_scales[axis] = p_scale;
        }
        let d_num = sums[DU].sum[axis] - du_weight * p_val;
        let d_val = if unit { d_num } else { d_num / weight };
        let d_bound = sums[DU].magnitude[axis]
            + du_weight.abs() * p_scale
            + du_weight_scale * p_val.abs()
            + d_val.abs() * weight_scale;
        du_values[axis] = d_val;
        du_scales[axis] = if unit {
            d_bound
        } else {
            d_bound / weight.abs()
        };
    }
    let point = if NEED_POINT {
        if !accepted(&[point_values], &[point_scales], acceptance) {
            return None;
        }
        FiniteReal::array(point_values)?
    } else {
        [FiniteReal::ZERO; 3]
    };
    let point_work = basis.value_work() + sum_work;
    let tangent = if accepted(&[du_values], &[du_scales], acceptance) {
        FiniteReal::array(du_values).map(|tangent| (tangent, basis.slope_work() + sized + sum_work))
    } else {
        None
    };
    if !NEED_POINT && tangent.is_none() {
        return None;
    }
    Some(CurveLanes {
        point,
        point_work,
        tangent,
    })
}

/// Fast slice-direct point + tangent (or tangent-only when `NEED_POINT == false`)
/// over [`crate::geometry::nurbs::NurbsPoles3`].
#[inline]
pub(super) fn curve_first_rows_fast<const NEED_POINT: bool>(
    degree: usize,
    knots: &[f64],
    rows: &crate::geometry::nurbs::NurbsPoles3<FinitePoint3>,
    t: f64,
    charged: bool,
) -> Option<CurveLanes> {
    use crate::geometry::nurbs::NurbsPoles3;
    match rows {
        NurbsPoles3::Polynomial { points } => match degree {
            1 => curve_first_slice_fixed::<_, 2, false, NEED_POINT>(points, knots, 1, t, charged),
            2 => curve_first_slice_fixed::<_, 3, false, NEED_POINT>(points, knots, 2, t, charged),
            3 => curve_first_slice_fixed::<_, 4, false, NEED_POINT>(points, knots, 3, t, charged),
            _ => curve_with_support::<1, INLINE_SUPPORT, false, 2, NEED_POINT>(
                degree,
                knots,
                points.len(),
                |i| points.get(i).copied(),
                |_| None,
                t,
                charged,
            ),
        },
        NurbsPoles3::Rational { points } => match degree {
            1 => curve_first_slice_fixed::<_, 2, true, NEED_POINT>(points, knots, 1, t, charged),
            2 => curve_first_slice_fixed::<_, 3, true, NEED_POINT>(points, knots, 2, t, charged),
            3 => curve_first_slice_fixed::<_, 4, true, NEED_POINT>(points, knots, 3, t, charged),
            _ => curve_with_support::<1, INLINE_SUPPORT, true, 2, NEED_POINT>(
                degree,
                knots,
                points.len(),
                |i| points.get(i).map(|p| p.point),
                |i| points.get(i).map(|p| p.weight.get()),
                t,
                charged,
            ),
        },
    }
}

/// Fast slice-direct point + tangent (or tangent-only when `NEED_POINT == false`)
/// over polynomial `&[FinitePoint3]`.
#[inline]
pub(super) fn curve_first_poly_slice_fast<const NEED_POINT: bool>(
    degree: usize,
    knots: &[f64],
    points: &[FinitePoint3],
    t: f64,
    charged: bool,
) -> Option<CurveLanes> {
    match degree {
        1 => curve_first_slice_fixed::<_, 2, false, NEED_POINT>(points, knots, 1, t, charged),
        2 => curve_first_slice_fixed::<_, 3, false, NEED_POINT>(points, knots, 2, t, charged),
        3 => curve_first_slice_fixed::<_, 4, false, NEED_POINT>(points, knots, 3, t, charged),
        _ => curve_with_support::<1, INLINE_SUPPORT, false, 2, NEED_POINT>(
            degree,
            knots,
            points.len(),
            |i| points.get(i).copied(),
            |_| None,
            t,
            charged,
        ),
    }
}

#[inline]
pub(super) fn curve_lanes<const ORDER: usize, const RATIONAL: bool>(
    degree: usize,
    knots: &[f64],
    count: usize,
    pole: impl Fn(usize) -> Option<FinitePoint3>,
    weight: impl Fn(usize) -> Option<f64>,
    t: f64,
    charged: bool,
) -> Option<CurveLanes> {
    curve_lanes_with::<ORDER, RATIONAL, true>(degree, knots, count, pole, weight, t, charged)
}

#[inline]
pub(super) fn curve_lanes_with<const ORDER: usize, const RATIONAL: bool, const NEED_POINT: bool>(
    degree: usize,
    knots: &[f64],
    count: usize,
    pole: impl Fn(usize) -> Option<FinitePoint3>,
    weight: impl Fn(usize) -> Option<f64>,
    t: f64,
    charged: bool,
) -> Option<CurveLanes> {
    if ORDER == 0 {
        if degree < CUBIC_SUPPORT {
            curve_with_support::<0, CUBIC_SUPPORT, RATIONAL, 1, NEED_POINT>(
                degree, knots, count, pole, weight, t, charged,
            )
        } else {
            curve_with_support::<0, INLINE_SUPPORT, RATIONAL, 1, NEED_POINT>(
                degree, knots, count, pole, weight, t, charged,
            )
        }
    } else if degree < CUBIC_SUPPORT {
        curve_with_support::<ORDER, CUBIC_SUPPORT, RATIONAL, 2, NEED_POINT>(
            degree, knots, count, pole, weight, t, charged,
        )
    } else {
        curve_with_support::<ORDER, INLINE_SUPPORT, RATIONAL, 2, NEED_POINT>(
            degree, knots, count, pole, weight, t, charged,
        )
    }
}

fn curve_with_support<
    const ORDER: usize,
    const N: usize,
    const RATIONAL: bool,
    const S: usize,
    const NEED_POINT: bool,
>(
    degree: usize,
    knots: &[f64],
    count: usize,
    pole: impl Fn(usize) -> Option<FinitePoint3>,
    weight: impl Fn(usize) -> Option<f64>,
    t: f64,
    charged: bool,
) -> Option<CurveLanes> {
    let mut basis = AxisBasis::<N, S>::EMPTY;
    basis.fill_fast::<ORDER, false>(knots, degree, count, t, None, charged)?;
    let support = degree + 1;
    let mut points = [[0.0; 3]; N];
    let mut weights = [1.0; N];
    let mut admitted = true;
    for local in 0..support {
        let point = pole(basis.first() + local)?;
        points[local] = [point.x, point.y, point.z];
        admitted &= in_coord_range_or_zero(point.x)
            & in_coord_range_or_zero(point.y)
            & in_coord_range_or_zero(point.z);
        if RATIONAL {
            let w = weight(basis.first() + local).unwrap_or(1.0);
            admitted &= w > 0.0 && in_weight_range(w);
            weights[local] = w;
        }
    }
    if !admitted {
        return None;
    }
    let reference = points[basis.largest()];
    let mut sums = [Lanes::default(); S];
    for local in 0..support {
        let b0 = basis.levels[0][local];
        if RATIONAL {
            let w = weights[local];
            let sx = (points[local][0] - reference[0]) * w;
            let sy = (points[local][1] - reference[1]) * w;
            let sz = (points[local][2] - reference[2]) * w;
            let mx = sx.abs();
            let my = sy.abs();
            let mz = sz.abs();
            let ab0 = b0.abs();
            sums[POINT].sum[0] += b0 * sx;
            sums[POINT].sum[1] += b0 * sy;
            sums[POINT].sum[2] += b0 * sz;
            sums[POINT].sum[3] += b0 * w;
            sums[POINT].magnitude[0] += ab0 * mx;
            sums[POINT].magnitude[1] += ab0 * my;
            sums[POINT].magnitude[2] += ab0 * mz;
            sums[POINT].magnitude[3] += ab0 * w;
            if ORDER >= 1 {
                let b1 = basis.levels[1][local];
                let ab1 = b1.abs();
                sums[DU].sum[0] += b1 * sx;
                sums[DU].sum[1] += b1 * sy;
                sums[DU].sum[2] += b1 * sz;
                sums[DU].sum[3] += b1 * w;
                sums[DU].magnitude[0] += ab1 * mx;
                sums[DU].magnitude[1] += ab1 * my;
                sums[DU].magnitude[2] += ab1 * mz;
                sums[DU].magnitude[3] += ab1 * w;
            }
        } else {
            let dx = points[local][0] - reference[0];
            let dy = points[local][1] - reference[1];
            let dz = points[local][2] - reference[2];
            let adx = dx.abs();
            let ady = dy.abs();
            let adz = dz.abs();
            sums[POINT].sum[0] += b0 * dx;
            sums[POINT].sum[1] += b0 * dy;
            sums[POINT].sum[2] += b0 * dz;
            sums[POINT].sum[3] += b0;
            sums[POINT].magnitude[0] += b0 * adx;
            sums[POINT].magnitude[1] += b0 * ady;
            sums[POINT].magnitude[2] += b0 * adz;
            sums[POINT].magnitude[3] += b0;
            if ORDER >= 1 {
                let b1 = basis.levels[1][local];
                let ab1 = b1.abs();
                sums[DU].sum[0] += b1 * dx;
                sums[DU].sum[1] += b1 * dy;
                sums[DU].sum[2] += b1 * dz;
                sums[DU].sum[3] += b1;
                sums[DU].magnitude[0] += ab1 * adx;
                sums[DU].magnitude[1] += ab1 * ady;
                sums[DU].magnitude[2] += ab1 * adz;
                sums[DU].magnitude[3] += ab1;
            }
        }
    }
    if !sums[POINT].sum[3].is_normal() {
        return None;
    }
    let acceptance = ACCEPTANCE_LUT
        .get(degree)
        .copied()
        .or_else(|| Some(f64_from_index(2 * degree + 30)? * ACCEPTANCE_UNIT))?;
    let sized = if support > 2 { support } else { 0 };
    let sum_work = sized * TERM_WORK;
    let weight = sums[POINT].sum[3];
    let weight_scale = sums[POINT].magnitude[3];
    let du_weight = if ORDER >= 1 { sums[DU].sum[3] } else { 0.0 };
    let du_weight_scale = if ORDER >= 1 {
        sums[DU].magnitude[3]
    } else {
        0.0
    };
    let unit = !RATIONAL && weight == 1.0 && (ORDER == 0 || du_weight == 0.0);
    let mut point_values = [0.0; 3];
    let mut point_scales = [0.0; 3];
    let mut du_values = [0.0; 3];
    let mut du_scales = [0.0; 3];
    for axis in 0..3 {
        let p_num = sums[POINT].sum[axis];
        let p_val = if unit { p_num } else { p_num / weight };
        let p_bound = sums[POINT].magnitude[axis] + p_val.abs() * weight_scale;
        let p_scale = if unit {
            p_bound
        } else {
            p_bound / weight.abs()
        };
        point_values[axis] = reference[axis] + p_val;
        point_scales[axis] = p_scale;
        if ORDER >= 1 {
            let d_num = sums[DU].sum[axis] - du_weight * p_val;
            let d_val = if unit { d_num } else { d_num / weight };
            let d_bound = sums[DU].magnitude[axis]
                + du_weight.abs() * p_scale
                + du_weight_scale * p_val.abs()
                + d_val.abs() * weight_scale;
            du_values[axis] = d_val;
            du_scales[axis] = if unit {
                d_bound
            } else {
                d_bound / weight.abs()
            };
        }
    }
    let point = if NEED_POINT {
        if !accepted(&[point_values], &[point_scales], acceptance) {
            return None;
        }
        FiniteReal::array(point_values)?
    } else {
        [FiniteReal::ZERO; 3]
    };
    let point_work = basis.value_work() + sum_work;
    let tangent = if ORDER >= 1 && accepted(&[du_values], &[du_scales], acceptance) {
        FiniteReal::array(du_values).map(|tangent| (tangent, basis.slope_work() + sized + sum_work))
    } else {
        None
    };
    if !NEED_POINT && tangent.is_none() {
        return None;
    }
    Some(CurveLanes {
        point,
        point_work,
        tangent,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod h15c_tests {
    use super::*;
    use crate::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    use crate::math::Point3;

    fn surface_of_degree(
        u_deg: usize,
        v_deg: usize,
        rational: bool,
        scale: f64,
        offset: f64,
        subnormal_inject: bool,
    ) -> NurbsSurface {
        let u_count = u_deg + 2;
        let v_count = v_deg + 2;
        let mut u_knots = vec![0.0; u_deg + 1];
        u_knots.push(0.45);
        u_knots.extend(std::iter::repeat_n(1.0, u_deg + 1));
        let mut v_knots = vec![0.0; v_deg + 1];
        v_knots.push(0.55);
        v_knots.extend(std::iter::repeat_n(1.0, v_deg + 1));
        let mut rows = Vec::with_capacity(u_count);
        let mut weights = rational.then(|| Vec::with_capacity(u_count));
        for i in 0..u_count {
            let mut row = Vec::with_capacity(v_count);
            let mut wrow = Vec::with_capacity(v_count);
            for j in 0..v_count {
                let fi = f64::from(u32::try_from(i).unwrap());
                let fj = f64::from(u32::try_from(j).unwrap());
                let mut x = offset + scale * (fi * 1.3 + fj * 0.4);
                let y = offset + scale * (fj * 1.7 - fi * 0.25);
                let z = offset + scale * (0.3 * fi * fj + 0.1 * fi * fi);
                if subnormal_inject && i == 1 && j == 1 {
                    x = f64::from_bits(1);
                }
                row.push(Point3::new(x, y, z));
                wrow.push(1.0 + 0.2 * fi + 0.15 * fj);
            }
            rows.push(row);
            if let Some(w) = weights.as_mut() {
                w.push(wrow);
            }
        }
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(u32::try_from(u_deg).unwrap(), u_knots, false),
            NurbsSurfaceAxis::new(u32::try_from(v_deg).unwrap(), v_knots, false),
            NurbsSurfaceLanes::new(rows, weights),
            false,
        )
        .unwrap()
    }

    type LaneBits = ([[u64; 3]; 1], Option<[[u64; 3]; 2]>, [usize; 2]);

    fn lanes_bits(l: &SurfaceFirstLanes) -> LaneBits {
        (
            [l.point.map(|x| x.get().to_bits())],
            l.first
                .map(|(f, _)| f.map(|v| v.map(|x| x.get().to_bits()))),
            l.spans,
        )
    }

    #[test]
    fn contract_fixed_low_degrees_and_local_span_patch_are_bit_exact() {
        let degrees = [
            (1, 1),
            (1, 2),
            (2, 1),
            (2, 2),
            (3, 1),
            (1, 3),
            (3, 2),
            (2, 3),
            (3, 3),
        ];
        for (u_deg, v_deg) in degrees {
            for rational in [false, true] {
                for (scale, offset, subnormal) in [
                    (1.0, 0.0, false),
                    (1.0e-5, 100.0, false),
                    (1.0, 0.0, true),
                    (f64::from_bits((1023 - 200) << 52), 0.0, false),
                ] {
                    let surface =
                        surface_of_degree(u_deg, v_deg, rational, scale, offset, subnormal);
                    let mut patch = None;
                    let mut span_hint = None;
                    for [u, v] in [
                        [0.1, 0.2],
                        [0.25, 0.3],
                        [0.4, 0.5],
                        [0.7, 0.65],
                        [0.85, 0.9],
                    ] {
                        let unpatched = surface_first_lanes_hinted(&surface, [u, v], None, true);
                        let patched = surface_first_lanes_patched(
                            &surface,
                            [u, v],
                            span_hint,
                            Some(&mut patch),
                            true,
                        );
                        assert_eq!(
                            unpatched.as_ref().map(lanes_bits),
                            patched.as_ref().map(lanes_bits),
                            "mismatch deg=({u_deg},{v_deg}) rational={rational} sub={subnormal} at ({u},{v})"
                        );
                        if let Some(p) = &patched {
                            span_hint = Some(p.spans);
                        }
                        // Also check raw contract_from_patch against contract for ORDER=0 and ORDER=1.
                        let mut bases0 = [AxisBasis::<CUBIC_SUPPORT, 1>::EMPTY; 2];
                        let mut bases1 = [AxisBasis::<CUBIC_SUPPORT, 2>::EMPTY; 2];
                        if surface_bases_fast::<0, CUBIC_SUPPORT, 1, false>(
                            &surface,
                            [u, v],
                            &mut bases0,
                            None,
                            false,
                        )
                        .is_some()
                        {
                            let want = match surface.pole_grid() {
                                NurbsPoleGrid::Polynomial { rows } => {
                                    contract::<_, false, 1, 1, CUBIC_SUPPORT, 1>(rows, &bases0)
                                }
                                NurbsPoleGrid::Rational { rows } => {
                                    contract::<_, true, 1, 1, CUBIC_SUPPORT, 1>(rows, &bases0)
                                }
                            };
                            let mut local_patch = match surface.pole_grid() {
                                NurbsPoleGrid::Polynomial { rows } => {
                                    LocalSpanPatch::populate::<_, false>(
                                        rows,
                                        [bases0[0].span, bases0[1].span],
                                        [u_deg, v_deg],
                                    )
                                }
                                NurbsPoleGrid::Rational { rows } => {
                                    LocalSpanPatch::populate::<_, true>(
                                        rows,
                                        [bases0[0].span, bases0[1].span],
                                        [u_deg, v_deg],
                                    )
                                }
                            }
                            .unwrap();
                            let got = if rational {
                                contract_from_patch::<true, 1, 1, 1>(&local_patch, &bases0)
                            } else {
                                contract_from_patch::<false, 1, 1, 1>(&local_patch, &bases0)
                            };
                            match (want, got) {
                                (None, None) => {}
                                (Some((ws, wr)), Some((gs, gr))) => {
                                    assert_eq!(wr.map(f64::to_bits), gr.map(f64::to_bits));
                                    assert_eq!(
                                        ws[0].sum.map(f64::to_bits),
                                        gs[0].sum.map(f64::to_bits)
                                    );
                                    assert_eq!(
                                        ws[0].magnitude.map(f64::to_bits),
                                        gs[0].magnitude.map(f64::to_bits)
                                    );
                                }
                                _ => panic!("admission mismatch"),
                            }
                            local_patch.valid = false;
                            assert!(contract_from_patch::<false, 1, 1, 1>(&local_patch, &bases0)
                                .is_none());
                        }
                        if surface_bases_fast::<1, CUBIC_SUPPORT, 2, false>(
                            &surface,
                            [u, v],
                            &mut bases1,
                            None,
                            false,
                        )
                        .is_some()
                        {
                            let mut local_patch = match surface.pole_grid() {
                                NurbsPoleGrid::Polynomial { rows } => {
                                    LocalSpanPatch::populate::<_, false>(
                                        rows,
                                        [bases1[0].span, bases1[1].span],
                                        [u_deg, v_deg],
                                    )
                                }
                                NurbsPoleGrid::Rational { rows } => {
                                    LocalSpanPatch::populate::<_, true>(
                                        rows,
                                        [bases1[0].span, bases1[1].span],
                                        [u_deg, v_deg],
                                    )
                                }
                            }
                            .unwrap();
                            let want = match surface.pole_grid() {
                                NurbsPoleGrid::Polynomial { rows } => {
                                    contract::<_, false, 3, 2, CUBIC_SUPPORT, 2>(rows, &bases1)
                                }
                                NurbsPoleGrid::Rational { rows } => {
                                    contract::<_, true, 3, 2, CUBIC_SUPPORT, 2>(rows, &bases1)
                                }
                            };
                            let got = if rational {
                                contract_from_patch::<true, 3, 2, 2>(&local_patch, &bases1)
                            } else {
                                contract_from_patch::<false, 3, 2, 2>(&local_patch, &bases1)
                            };
                            match (want, got) {
                                (None, None) => {}
                                (Some((ws, wr)), Some((gs, gr))) => {
                                    assert_eq!(wr.map(f64::to_bits), gr.map(f64::to_bits));
                                    for i in 0..3 {
                                        assert_eq!(
                                            ws[i].sum.map(f64::to_bits),
                                            gs[i].sum.map(f64::to_bits)
                                        );
                                        assert_eq!(
                                            ws[i].magnitude.map(f64::to_bits),
                                            gs[i].magnitude.map(f64::to_bits)
                                        );
                                    }
                                }
                                _ => panic!("admission mismatch"),
                            }
                            let _ = &mut local_patch;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn contract_fixed_wide_and_high_degree_matches_generic_bit_exact() {
        use crate::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, WeightedPole3};
        use crate::math::Point3;
        use crate::scalar::NonZeroReal;

        let make_knots = |deg: usize, spans: usize| -> Vec<f64> {
            let mut knots = vec![0.3_f64; deg + 1];
            for k in 1..spans {
                // Non-power-of-two knot widths (M3 regression coverage).
                knots.push(0.3 + 0.37 * f64::from(u32::try_from(k).unwrap()));
            }
            let end = 0.3 + 0.37 * f64::from(u32::try_from(spans).unwrap());
            knots.extend(std::iter::repeat_n(end, deg + 1));
            knots
        };

        let pairs = [
            (3, 3),
            (3, 2),
            (2, 3),
            (4, 3),
            (3, 4),
            (4, 4),
            (4, 2),
            (2, 4),
            (4, 1),
            (1, 4),
            (5, 3),
            (3, 5),
            (5, 4),
            (4, 5),
            (5, 5),
            (5, 1),
        ];

        for (u_deg, v_deg) in pairs {
            for spans in [1_usize, 2] {
                let u_knots = make_knots(u_deg, spans);
                let v_knots = make_knots(v_deg, spans);
                let u_count = u_deg + spans;
                let v_count = v_deg + spans;
                for rational in [false, true] {
                    let grid = if rational {
                        let rows = (0..u_count)
                            .map(|i| {
                                (0..v_count)
                                    .map(|j| {
                                        let fi = f64::from(u32::try_from(i).unwrap());
                                        let fj = f64::from(u32::try_from(j).unwrap());
                                        let pt = FinitePoint3::new(Point3::new(
                                            1.1 * fi + 0.25 * fj + 0.5,
                                            -0.4 * fi + 1.3 * fj - 0.7,
                                            0.17 * fi * fi - 0.13 * fi * fj + 0.21 * fj * fj,
                                        ))
                                        .unwrap();
                                        let w = NonZeroReal::new(
                                            1.0 + 0.15
                                                * f64::from(
                                                    u32::try_from((i + 2 * j) % 5).unwrap(),
                                                ),
                                        )
                                        .unwrap();
                                        WeightedPole3 {
                                            point: pt,
                                            weight: w,
                                        }
                                    })
                                    .collect()
                            })
                            .collect();
                        NurbsPoleGrid::Rational { rows }
                    } else {
                        let rows = (0..u_count)
                            .map(|i| {
                                (0..v_count)
                                    .map(|j| {
                                        let fi = f64::from(u32::try_from(i).unwrap());
                                        let fj = f64::from(u32::try_from(j).unwrap());
                                        FinitePoint3::new(Point3::new(
                                            1.1 * fi + 0.25 * fj + 0.5,
                                            -0.4 * fi + 1.3 * fj - 0.7,
                                            0.17 * fi * fi - 0.13 * fi * fj + 0.21 * fj * fj,
                                        ))
                                        .unwrap()
                                    })
                                    .collect()
                            })
                            .collect();
                        NurbsPoleGrid::Polynomial { rows }
                    };
                    let surface = NurbsSurface::new(
                        NurbsSurfaceAxis::new(
                            u32::try_from(u_deg).unwrap(),
                            u_knots.clone(),
                            false,
                        ),
                        NurbsSurfaceAxis::new(
                            u32::try_from(v_deg).unwrap(),
                            v_knots.clone(),
                            false,
                        ),
                        grid,
                        false,
                    )
                    .unwrap();
                    let u_lo = u_knots[u_deg];
                    let u_hi = u_knots[u_count];
                    let v_lo = v_knots[v_deg];
                    let v_hi = v_knots[v_count];
                    let at = [u_lo + 0.41 * (u_hi - u_lo), v_lo + 0.63 * (v_hi - v_lo)];

                    // Compare AxisBasis<QUINTIC_SUPPORT>::fill_fast against AxisBasis<INLINE_SUPPORT>::fill
                    let mut b6 = [AxisBasis::<QUINTIC_SUPPORT>::EMPTY; 2];
                    let mut b16_fast = [AxisBasis::<INLINE_SUPPORT>::EMPTY; 2];
                    let mut b16_ref = [AxisBasis::<INLINE_SUPPORT>::EMPTY; 2];
                    assert!(surface_bases_fast::<2, QUINTIC_SUPPORT, 3, false>(
                        &surface, at, &mut b6, None, true
                    )
                    .is_some());
                    assert!(surface_bases_fast::<2, INLINE_SUPPORT, 3, false>(
                        &surface,
                        at,
                        &mut b16_fast,
                        None,
                        true
                    )
                    .is_some());
                    assert!(surface_bases::<2, INLINE_SUPPORT>(
                        &surface,
                        at,
                        &mut b16_ref,
                        None,
                        true
                    )
                    .is_some());
                    for axis in 0..2 {
                        assert_eq!(b6[axis].span, b16_ref[axis].span);
                        assert_eq!(b6[axis].steps, b16_ref[axis].steps);
                        assert_eq!(b16_fast[axis].span, b16_ref[axis].span);
                        assert_eq!(b16_fast[axis].steps, b16_ref[axis].steps);
                        for level in 0..3 {
                            assert_eq!(
                                b6[axis].level(level).iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                                b16_ref[axis].level(level).iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                                "basis6 mismatch ({u_deg},{v_deg}) spans={spans} axis={axis} level={level}"
                            );
                            assert_eq!(
                                b16_fast[axis].level(level).iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                                b16_ref[axis].level(level).iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                                "basis16 mismatch ({u_deg},{v_deg}) spans={spans} axis={axis} level={level}"
                            );
                        }
                    }

                    // Compare contract::<..., 6, 3, 16> and contract::<..., 6, 3, 6> directly against contract_generic::<..., 6, 3, 16>
                    let (got16, got6, want16) = match surface.pole_grid() {
                        NurbsPoleGrid::Polynomial { rows } => (
                            contract::<_, false, 6, 3, INLINE_SUPPORT, 3>(rows, &b16_fast).unwrap(),
                            contract::<_, false, 6, 3, QUINTIC_SUPPORT, 3>(rows, &b6).unwrap(),
                            contract_generic::<_, false, 6, 3, INLINE_SUPPORT, 3>(rows, &b16_ref)
                                .unwrap(),
                        ),
                        NurbsPoleGrid::Rational { rows } => (
                            contract::<_, true, 6, 3, INLINE_SUPPORT, 3>(rows, &b16_fast).unwrap(),
                            contract::<_, true, 6, 3, QUINTIC_SUPPORT, 3>(rows, &b6).unwrap(),
                            contract_generic::<_, true, 6, 3, INLINE_SUPPORT, 3>(rows, &b16_ref)
                                .unwrap(),
                        ),
                    };
                    assert_eq!(got16.1.map(f64::to_bits), want16.1.map(f64::to_bits));
                    assert_eq!(got6.1.map(f64::to_bits), want16.1.map(f64::to_bits));
                    for s in 0..6 {
                        assert_eq!(
                            got16.0[s].sum.map(f64::to_bits),
                            want16.0[s].sum.map(f64::to_bits),
                            "contract16 sum mismatch ({u_deg},{v_deg}) rat={rational} spans={spans} s={s}"
                        );
                        assert_eq!(
                            got16.0[s].magnitude.map(f64::to_bits),
                            want16.0[s].magnitude.map(f64::to_bits),
                            "contract16 mag mismatch ({u_deg},{v_deg}) rat={rational} spans={spans} s={s}"
                        );
                        assert_eq!(
                            got6.0[s].sum.map(f64::to_bits),
                            want16.0[s].sum.map(f64::to_bits),
                            "contract6 sum mismatch ({u_deg},{v_deg}) rat={rational} spans={spans} s={s}"
                        );
                        assert_eq!(
                            got6.0[s].magnitude.map(f64::to_bits),
                            want16.0[s].magnitude.map(f64::to_bits),
                            "contract6 mag mismatch ({u_deg},{v_deg}) rat={rational} spans={spans} s={s}"
                        );
                    }

                    // Verify WorkBudget and jet output parity between QUINTIC_SUPPORT and INLINE_SUPPORT.
                    let mut basis6 = None;
                    let mut basis16 = None;
                    let jet6 = surface_jet_with_support::<QUINTIC_SUPPORT>(
                        &surface,
                        at,
                        None,
                        true,
                        &mut basis6,
                    )
                    .unwrap();
                    let jet16 = surface_jet_with_support::<INLINE_SUPPORT>(
                        &surface,
                        at,
                        None,
                        true,
                        &mut basis16,
                    )
                    .unwrap();
                    assert_eq!(jet6.point_work, jet16.point_work);
                    assert_eq!(
                        jet6.point.map(|x| x.get().to_bits()),
                        jet16.point.map(|x| x.get().to_bits())
                    );
                    assert_eq!(
                        jet6.first
                            .map(|(v, w)| (v.map(|a| a.map(|x| x.get().to_bits())), w)),
                        jet16
                            .first
                            .map(|(v, w)| (v.map(|a| a.map(|x| x.get().to_bits())), w))
                    );
                    assert_eq!(
                        jet6.second
                            .map(|(v, w)| (v.map(|a| a.map(|x| x.get().to_bits())), w)),
                        jet16
                            .second
                            .map(|(v, w)| (v.map(|a| a.map(|x| x.get().to_bits())), w))
                    );
                }
            }
        }
    }

    #[test]
    fn curve_point_slice_fixed_matches_generic_curve_lanes() {
        use crate::geometry::nurbs::{NurbsCurve, NurbsPoles3};
        for degree in [1_usize, 2, 3] {
            let count = degree + 2;
            let mut knots = vec![0.0; degree + 1];
            knots.push(0.4);
            knots.extend(std::iter::repeat_n(1.0, degree + 1));
            let pts: Vec<Point3> = (0..count)
                .map(|i| {
                    let f = f64::from(u32::try_from(i).unwrap());
                    Point3::new(f * 1.2 + 0.3, -f * 0.7 + 2.0, 0.5 * f * f)
                })
                .collect();
            let weights: Vec<f64> = (0..count)
                .map(|i| 1.0 + 0.25 * f64::from(u32::try_from(i).unwrap()))
                .collect();
            for rational in [false, true] {
                let curve = NurbsCurve::from_lanes(
                    u32::try_from(degree).unwrap(),
                    knots.clone(),
                    pts.clone(),
                    rational.then(|| weights.clone()),
                    false,
                )
                .unwrap();
                for t in [0.0, 0.15, 0.39, 0.4, 0.65, 0.9, 1.0] {
                    let got = curve_point_fast(&curve, t, true);
                    let want = match curve.pole_rows() {
                        NurbsPoles3::Polynomial { points } => {
                            curve_with_support::<0, CUBIC_SUPPORT, false, 1, true>(
                                degree,
                                curve.knots(),
                                points.len(),
                                |i| points.get(i).copied(),
                                |_| None,
                                t,
                                true,
                            )
                            .map(|l| (l.point, l.point_work))
                        }
                        NurbsPoles3::Rational { points } => {
                            curve_with_support::<0, CUBIC_SUPPORT, true, 1, true>(
                                degree,
                                curve.knots(),
                                points.len(),
                                |i| points.get(i).map(|p| p.point),
                                |i| points.get(i).map(|p| p.weight.get()),
                                t,
                                true,
                            )
                            .map(|l| (l.point, l.point_work))
                        }
                    };
                    assert_eq!(
                        got.map(|(p, w)| (p.map(|x| x.get().to_bits()), w)),
                        want.map(|(p, w)| (p.map(|x| x.get().to_bits()), w)),
                        "curve_point_fast mismatch deg={degree} rational={rational} t={t}"
                    );
                }
            }
        }
    }

    #[test]
    fn axis_basis_fill_fast_and_parallel_diff_are_bit_exact_against_reference() {
        use super::super::basis::differentiate_window_const;
        let knot_vectors: &[(&str, usize, &[f64], usize)] = &[
            ("deg1_nonuniform", 1, &[0.0, 0.0, 0.3, 0.9, 1.0, 1.0], 4),
            (
                "deg2_nonuniform",
                2,
                &[0.0, 0.0, 0.0, 0.25, 0.7, 1.0, 1.0, 1.0],
                5,
            ),
            (
                "deg3_nonuniform",
                3,
                &[0.0, 0.0, 0.0, 0.0, 0.17, 0.53, 0.89, 1.0, 1.0, 1.0, 1.0],
                7,
            ),
            (
                "deg3_non_pow2_bezier",
                3,
                &[0.1, 0.1, 0.1, 0.1, 0.85, 0.85, 0.85, 0.85],
                4,
            ),
            (
                "deg3_pow2_bezier",
                3,
                &[0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 0.5],
                4,
            ),
            (
                "deg3_repeated_interior",
                3,
                &[0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0],
                7,
            ),
        ];
        for &(name, degree, knots, count) in knot_vectors {
            let low = knots[degree];
            let high = knots[count];
            for step in 0..=32 {
                let t = low + (high - low) * (f64::from(step) / 32.0);
                let mut fast0 = AxisBasis::<CUBIC_SUPPORT>::EMPTY;
                let mut ref0 = AxisBasis::<INLINE_SUPPORT>::EMPTY;
                let g0 = fast0.fill_fast::<0, false>(knots, degree, count, t, None, true);
                let w0 = ref0.fill::<0>(knots, degree, count, t, None, true);
                assert_eq!(g0.is_some(), w0.is_some(), "{name} order=0 t={t}");
                if g0.is_some() {
                    assert_eq!(
                        fast0
                            .values()
                            .iter()
                            .map(|v| v.to_bits())
                            .collect::<Vec<_>>(),
                        ref0.values()
                            .iter()
                            .map(|v| v.to_bits())
                            .collect::<Vec<_>>(),
                        "{name} order=0 values t={t}"
                    );
                }

                let mut fast2 = AxisBasis::<CUBIC_SUPPORT>::EMPTY;
                let mut ref2 = AxisBasis::<INLINE_SUPPORT>::EMPTY;
                let g2 = fast2.fill_fast::<2, false>(knots, degree, count, t, None, true);
                let w2 = ref2.fill::<2>(knots, degree, count, t, None, true);
                assert_eq!(g2.is_some(), w2.is_some(), "{name} order=2 t={t}");
                if g2.is_some() {
                    let canon = |v: &f64| if *v == 0.0 { 0_u64 } else { v.to_bits() };
                    for level in 0..=2 {
                        assert_eq!(
                            fast2.level(level).iter().map(canon).collect::<Vec<_>>(),
                            ref2.level(level).iter().map(canon).collect::<Vec<_>>(),
                            "{name} order=2 level={level} t={t}"
                        );
                    }
                }
            }
        }

        // Verify differentiate_window_parallel matches differentiate_window_const bit-for-bit,
        // including zero denominators and non-finite knot differences.
        let windows: &[&[f64]] = &[
            &[0.0, 0.1, 0.3, 0.4, 0.9, 1.2, 1.7, 2.0],
            &[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            &[0.0, 0.5, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0],
            &[-f64::MAX, 0.0, 0.5, 1.0, 1.5, 2.0, 2.5, f64::MAX],
        ];
        for window in windows {
            let mut a = [0.25, 0.5, 0.25, 0.0];
            let mut b = a;
            let ra = differentiate_window_parallel::<3>(window, &mut a);
            let rb = differentiate_window_const::<3>(window, &mut b);
            assert_eq!(ra, rb);
            if ra.is_some() {
                assert_eq!(a.map(f64::to_bits), b.map(f64::to_bits));
            }
        }
    }
}
