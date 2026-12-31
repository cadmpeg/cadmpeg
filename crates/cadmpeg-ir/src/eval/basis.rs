// SPDX-License-Identifier: Apache-2.0
//! B-spline span selection and basis recurrences.

use super::admission::{EvaluationAdmission, EvaluationRefusal};
use super::{decode, difference_quotient, finite_or_refusal};
use crate::scalar::sum::scaled_ratio_products;
use crate::scalar::{FiniteReal, PositiveReal};
use cadmpeg_core::convert::f64_from_index;

/// Active control-pole index range for knot `span` and `degree`.
#[inline]
pub(super) fn active_pole_range(span: usize, degree: usize) -> std::ops::RangeInclusive<usize> {
    (span - degree)..=span
}

/// The B-splines of one axis that are not zero at a parameter. They blend
/// stored rows, which can hold a pole of weight zero that a neutral spline
/// refuses.
pub struct SpanBasis {
    pub(super) first: usize,
    pub(super) values: decode::SupportValues<f64>,
}

impl SpanBasis {
    /// The basis over `count` rows at `t`. The first and the last span hold
    /// outside the domain. `None` where `knots` does not support `count` rows
    /// or a value leaves the finite range.
    #[must_use]
    pub fn at(knots: &[f64], count: usize, t: f64) -> Option<Self> {
        let degree = knots.len().checked_sub(count.checked_add(1)?)?;
        let span = bspline_span_search(knots, degree, count, t, None, None)?;
        let scratch = decode::Scratch::new(EvaluationAdmission::Standard);
        Some(Self {
            first: span - degree,
            values: bspline_basis(&scratch, knots, degree, span, t)?,
        })
    }

    /// Writes each value to its place in `row`, which has one place for each
    /// pole.
    pub fn write_to(&self, row: &mut [f64]) -> Option<()> {
        for (index, value) in self.values() {
            *row.get_mut(index)? = value;
        }
        Some(())
    }

    /// Each row that has a value here, with the value.
    pub fn values(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        (self.first..).zip(self.values.iter().copied())
    }

    /// The sum of the rows, each times its value here. `None` where `row` has
    /// none of them.
    pub fn blend<const D: usize>(
        &self,
        row: impl Fn(usize) -> Option<[f64; D]>,
    ) -> Option<[f64; D]> {
        let mut sum = [0.0; D];
        for (index, value) in self.values() {
            let row = row(index)?;
            for (sum, coordinate) in sum.iter_mut().zip(row) {
                *sum += value * coordinate;
            }
        }
        Some(sum)
    }

    /// The point of a rational curve over rows `[x, y, z, w]` whose
    /// coordinates hold the factor `w`. `None` where `row` lacks a row or the
    /// weights cancel here.
    pub fn rational(&self, row: impl Fn(usize) -> Option<[f64; 4]>) -> Option<[f64; 3]> {
        let largest = self.values().try_fold(0.0_f64, |most, (index, _)| {
            Some(most.max(row(index)?[3].abs()))
        })?;
        let [x, y, z, weight] = self.blend(&row)?;
        crate::eval::nurbs_weight_holds(weight, largest, self.values().count() - 1, 0)
            .then(|| [x / weight, y / weight, z / weight])
    }

    /// [`Self::rational`] of a surface whose rows lie along this basis and
    /// whose columns lie along `across`.
    pub fn rational_surface(
        &self,
        across: &Self,
        pole: impl Fn(usize, usize) -> Option<[f64; 4]>,
    ) -> Option<[f64; 3]> {
        let mut largest = 0.0_f64;
        for (row, _) in self.values() {
            for (column, _) in across.values() {
                largest = largest.max(pole(row, column)?[3].abs());
            }
        }
        let [x, y, z, weight] = self.blend(|row| across.blend(|column| pole(row, column)))?;
        let degrees = [self, across].map(|axis| axis.values().count() - 1);
        crate::eval::nurbs_weight_holds(weight, largest, degrees[0], degrees[1])
            .then(|| [x / weight, y / weight, z / weight])
    }
}

pub(super) fn bspline_span<'ctx, 'arena: 'ctx>(
    admission: impl Into<EvaluationAdmission<'ctx, 'arena>>,
    knots: &[f64],
    degree: usize,
    count: usize,
    t: f64,
) -> Result<Option<usize>, EvaluationRefusal> {
    let admission = admission.into();
    let mut steps = 0_usize;
    let span = bspline_span_search(knots, degree, count, t, None, Some(&mut steps));
    if !super::charges_each_step() && steps <= admission.work_allowance() {
        admission.work(steps)?;
        return Ok(span);
    }
    admission.work(0)?;
    bspline_span_with(knots, degree, count, t, None, || admission.work(1))
}

/// [`bspline_span_at`] that first tries the span `hint` and adds the steps of
/// its binary search to `steps`.
#[inline]
#[must_use]
pub fn bspline_span_search(
    knots: &[f64],
    degree: usize,
    count: usize,
    t: f64,
    hint: Option<usize>,
    mut steps: Option<&mut usize>,
) -> Option<usize> {
    match bspline_span_with(knots, degree, count, t, hint, || {
        if let Some(steps) = steps.as_deref_mut() {
            *steps += 1;
        }
        Ok::<_, std::convert::Infallible>(())
    }) {
        Ok(span) => span,
        Err(never) => match never {},
    }
}

/// The first span of the domain that is not empty. The knots of an unclamped
/// spline can repeat the knot where the domain starts.
fn first_span(knots: &[f64], degree: usize, count: usize) -> usize {
    let mut spans = degree..count;
    let filled = spans.find(|&span| knots[span] < knots[span + 1]);
    filled.unwrap_or(degree)
}

/// The last span of the domain that is not empty, as [`first_span`].
fn last_span(knots: &[f64], degree: usize, count: usize) -> usize {
    let mut spans = (degree..count).rev();
    let filled = spans.find(|&span| knots[span] < knots[span + 1]);
    filled.unwrap_or(count - 1)
}

#[inline]
fn bspline_span_with<E>(
    knots: &[f64],
    degree: usize,
    count: usize,
    t: f64,
    hint: Option<usize>,
    mut on_step: impl FnMut() -> Result<(), E>,
) -> Result<Option<usize>, E> {
    let Some(required) = count
        .checked_add(degree)
        .and_then(|size| size.checked_add(1))
    else {
        return Ok(None);
    };
    if count <= degree || knots.len() < required {
        return Ok(None);
    }
    if t >= knots[count] {
        return Ok(Some(last_span(knots, degree, count)));
    }
    if t <= knots[degree] || count - degree == 1 {
        return Ok(Some(first_span(knots, degree, count)));
    }
    if let Some(h) = hint {
        if degree <= h && h < count && knots[h] <= t && t < knots[h + 1] {
            return Ok(Some(h));
        }
    }
    let mut lo = degree;
    let mut hi = count;
    while lo < hi {
        on_step()?;
        let mid = usize::midpoint(lo, hi);
        if t < knots[mid] {
            hi = mid;
        } else if t >= knots[mid + 1] {
            lo = mid + 1;
        } else {
            return Ok(Some(mid));
        }
    }
    Ok(Some(lo))
}

/// The span of `count` poles that holds `t`: the last span that starts at or
/// before `t`, and the first or last span that is not empty outside the domain.
/// `None` where `knots` does not support `count` poles of `degree`.
#[must_use]
pub fn bspline_span_at(knots: &[f64], degree: usize, count: usize, t: f64) -> Option<usize> {
    bspline_span_search(knots, degree, count, t, None, None)
}

/// Non-zero basis function values at `t` for the given span (Cox–de Boor).
/// Scratch contains `degree + 1` values, at most the admitted control count.
pub(super) fn bspline_basis(
    scratch: &decode::Scratch<'_, '_>,
    knots: &[f64],
    degree: usize,
    span: usize,
    t: f64,
) -> Option<decode::SupportValues<f64>> {
    let support = degree.checked_add(1)?;
    let mut values = if support <= decode::INLINE_SUPPORT {
        if support > 4 {
            scratch.work(support)?;
        }
        decode::SupportValues::Inline {
            values: [0.0; decode::INLINE_SUPPORT],
            len: support,
        }
    } else {
        decode::SupportValues::Heap(scratch.filled(support, 0.0)?)
    };
    scratch.admit(fill_bspline_basis(
        scratch.admission,
        knots,
        degree,
        span,
        t,
        &mut values,
    ))??;
    Some(values)
}

pub(super) fn fill_bspline_basis<'ctx, 'arena: 'ctx>(
    admission: impl Into<EvaluationAdmission<'ctx, 'arena>>,
    knots: &[f64],
    degree: usize,
    span: usize,
    t: f64,
    values: &mut [f64],
) -> Result<Option<()>, EvaluationRefusal> {
    let admission = admission.into();
    if !super::charges_each_step()
        && Some(values.len()) == degree.checked_add(1)
        && fill_bspline_basis_ratios(knots, degree, span, t, values).is_some()
    {
        let work = if degree > 1 {
            degree.checked_mul(degree + 3).map(|steps| steps / 2 + 1)
        } else {
            Some(0)
        };
        if let Some(work) = work.filter(|work| *work <= admission.work_allowance()) {
            admission.work(work)?;
            return Ok(Some(()));
        }
    }
    admission.work(0)?;
    if Some(values.len()) != degree.checked_add(1) {
        return Ok(None);
    }
    let finite_t = FiniteReal::new(t);
    if degree > 1 {
        admission.work(1)?;
    }
    values[0] = 1.0;
    for j in 1..=degree {
        let mut saved = 0.0;
        for r in 0..j {
            if degree > 1 {
                admission.work(1)?;
            }
            let value = values[r];
            let right = FiniteReal::new(knots[span + r + 1] - t);
            let left = FiniteReal::new(t - knots[span + 1 - j + r]);
            let ratio_terms = right.zip(left).and_then(|(right, left)| {
                Some((right, left, FiniteReal::new(right.get() + left.get())?))
            });
            let [right_term, left_term] = if let Some((right, left, denominator)) = ratio_terms {
                let Some(value) = FiniteReal::new(value) else {
                    return Ok(None);
                };
                let Some(terms) = scaled_ratio_products(value, denominator, [right, left]) else {
                    return Ok(None);
                };
                terms.map(FiniteReal::get)
            } else {
                let Some(t) = finite_t else {
                    return Ok(None);
                };
                let Some([right_knot, left_knot]) =
                    FiniteReal::admit([knots[span + r + 1], knots[span + 1 - j + r]])
                else {
                    return Ok(None);
                };
                let Some(right_quotient) =
                    finite_or_refusal(difference_quotient(right_knot, t, right_knot, left_knot))?
                else {
                    return Ok(None);
                };
                let Some(left_quotient) =
                    finite_or_refusal(difference_quotient(t, left_knot, right_knot, left_knot))?
                else {
                    return Ok(None);
                };
                [value * right_quotient.get(), value * left_quotient.get()]
            };
            values[r] = saved + right_term;
            saved = left_term;
        }
        if degree > 1 {
            admission.work(1)?;
        }
        values[j] = saved;
    }
    Ok(Some(()))
}

fn fill_bspline_basis_ratios(
    knots: &[f64],
    degree: usize,
    span: usize,
    t: f64,
    values: &mut [f64],
) -> Option<()> {
    values[0] = 1.0;
    for j in 1..=degree {
        let mut saved = 0.0;
        for r in 0..j {
            let value = FiniteReal::new(values[r])?;
            let right = FiniteReal::new(knots[span + r + 1] - t)?;
            let left = FiniteReal::new(t - knots[span + 1 - j + r])?;
            let denominator = FiniteReal::new(right.get() + left.get())?;
            let [right_term, left_term] =
                scaled_ratio_products(value, denominator, [right, left])?.map(FiniteReal::get);
            values[r] = saved + right_term;
            saved = left_term;
        }
        values[j] = saved;
    }
    Some(())
}

pub(super) fn all_finite(scratch: &decode::Scratch<'_, '_>, values: &[f64]) -> Option<bool> {
    let first_non_finite = values.iter().position(|value| !value.is_finite());
    let steps = if values.len() > 2 {
        first_non_finite.map_or(values.len(), |index| index + 1)
    } else {
        0
    };
    if !super::charges_each_step() && steps <= scratch.admission.work_allowance() {
        scratch.work(steps)?;
        return Some(first_non_finite.is_none());
    }
    scratch.work(0)?;
    for value in values {
        if values.len() > 2 {
            scratch.work(1)?;
        }
        if !value.is_finite() {
            return Some(false);
        }
    }
    Some(true)
}

fn nan_quotient(scratch: &decode::Scratch<'_, '_>, lanes: Option<[FiniteReal; 3]>) -> Option<f64> {
    let Some([value, end, start]) = lanes else {
        return Some(f64::NAN);
    };
    let quotient = scratch.admit(finite_or_refusal(difference_quotient(
        value,
        FiniteReal::ZERO,
        end,
        start,
    )))?;
    Some(quotient.map_or(f64::NAN, FiniteReal::get))
}

fn derivative_level(
    scratch: &decode::Scratch<'_, '_>,
    knots: &[f64],
    degree: usize,
    span: usize,
    lower: &[f64],
    scale: Option<PositiveReal>,
) -> Option<decode::SupportValues<f64>> {
    let degree_real = f64_from_index(degree)?;
    let lower_start = span - (degree - 1);
    scratch.support_values((0..degree.checked_add(1)?).map(|local| {
        let index = span - degree + local;
        let lower_at = |global: usize| {
            global
                .checked_sub(lower_start)
                .and_then(|at| lower.get(at))
                .copied()
                .unwrap_or(0.0)
        };
        let (a, b) = (lower_at(index), lower_at(index + 1));
        match scale {
            None => {
                let term = |value: f64, hi: usize, lo: usize| {
                    let denominator = knots[hi] - knots[lo];
                    if denominator == 0.0 {
                        Some(0.0)
                    } else if denominator.is_finite() {
                        Some(degree_real * value / denominator)
                    } else {
                        nan_quotient(
                            scratch,
                            FiniteReal::admit([degree_real * value, knots[hi], knots[lo]]),
                        )
                    }
                };
                Some(term(a, index + degree, index)? - term(b, index + degree + 1, index + 1)?)
            }
            Some(scale) => {
                let ratio = |hi: usize, lo: usize| {
                    if knots[hi] == knots[lo] {
                        Some(0.0)
                    } else {
                        let [hi_knot, lo_knot] = FiniteReal::admit([knots[hi], knots[lo]])?;
                        scratch
                            .admit(finite_or_refusal(difference_quotient(
                                scale.into(),
                                FiniteReal::ZERO,
                                hi_knot,
                                lo_knot,
                            )))?
                            .map(FiniteReal::get)
                    }
                };
                let left = ratio(index + degree, index)?;
                let right = ratio(index + degree + 1, index + 1)?;
                let derivative = degree_real * (left * a - right * b);
                derivative.is_finite().then_some(derivative)
            }
        }
    }))
}

fn differentiated_basis(
    scratch: &decode::Scratch<'_, '_>,
    knots: &[f64],
    degree: usize,
    span: usize,
    lower_level: impl FnOnce() -> Option<decode::SupportValues<f64>>,
) -> Option<decode::SupportValues<f64>> {
    let lower = lower_level()?;
    if let Some(values) = finite_derivative_level(scratch, knots, degree, span, &lower) {
        return Some(values);
    }
    derivative_level(scratch, knots, degree, span, &lower, None)
}

pub(super) fn bspline_basis_derivative(
    scratch: &decode::Scratch<'_, '_>,
    knots: &[f64],
    degree: usize,
    span: usize,
    t: f64,
) -> Option<decode::SupportValues<f64>> {
    if degree == 0 {
        return scratch.support_values(std::iter::once(Some(0.0)));
    }
    differentiated_basis(scratch, knots, degree, span, || {
        bspline_basis(scratch, knots, degree - 1, span, t)
    })
}

fn finite_derivative_level(
    scratch: &decode::Scratch<'_, '_>,
    knots: &[f64],
    degree: usize,
    span: usize,
    lower: &[f64],
) -> Option<decode::SupportValues<f64>> {
    let len = degree.checked_add(1)?;
    if super::charges_each_step()
        || len > decode::INLINE_SUPPORT
        || len > scratch.admission.work_allowance()
        || lower.len() < degree
    {
        return None;
    }
    let mut values = [0.0; decode::INLINE_SUPPORT];
    values[..degree].copy_from_slice(&lower[..degree]);
    let window = &knots[span - degree..=span + degree + 1];
    differentiate_window(degree, window, &mut values[..len])?;
    scratch.work(len)?;
    Some(decode::SupportValues::Inline { values, len })
}

pub(super) fn bspline_basis_second_derivative(
    scratch: &decode::Scratch<'_, '_>,
    knots: &[f64],
    degree: usize,
    span: usize,
    t: f64,
) -> Option<decode::SupportValues<f64>> {
    if degree <= 1 {
        return Some(decode::SupportValues::Inline {
            values: [0.0; decode::INLINE_SUPPORT],
            len: degree + 1,
        });
    }
    differentiated_basis(scratch, knots, degree, span, || {
        bspline_basis_derivative(scratch, knots, degree - 1, span, t)
    })
}

/// Basis derivatives with respect to a local coordinate whose unit is the
/// active knot span. This keeps the coefficients finite when derivatives in
/// the original parameter would exceed binary64 range.
#[derive(Debug, PartialEq)]
pub(super) struct ScaledBasisDerivatives {
    pub(super) first: decode::SupportValues<f64>,
    pub(super) second: decode::SupportValues<f64>,
}

pub(super) fn bspline_basis_scaled_derivatives(
    scratch: &decode::Scratch<'_, '_>,
    knots: &[f64],
    degree: usize,
    span: usize,
    t: f64,
    scale: PositiveReal,
) -> Option<ScaledBasisDerivatives> {
    if degree == 0 {
        return Some(ScaledBasisDerivatives {
            first: scratch.support_values(std::iter::once(Some(0.0)))?,
            second: scratch.support_values(std::iter::once(Some(0.0)))?,
        });
    }
    let lower = bspline_basis(scratch, knots, degree - 1, span, t)?;
    let first = derivative_level(scratch, knots, degree, span, &lower, Some(scale))?;
    let second = if degree == 1 {
        scratch.support_values(std::iter::repeat_n(Some(0.0), 2))?
    } else {
        let lower_lower = bspline_basis(scratch, knots, degree - 2, span, t)?;
        let lower_first =
            derivative_level(scratch, knots, degree - 1, span, &lower_lower, Some(scale))?;
        derivative_level(scratch, knots, degree, span, &lower_first, Some(scale))?
    };
    Some(ScaledBasisDerivatives { first, second })
}

/// Replace the basis one degree below `DEGREE` with the derivative
/// basis over the sliced knot window `[span - DEGREE ..= span + DEGREE + 1]`.
/// `level` holds `DEGREE` values on entry and `DEGREE + 1` on return. `None`
/// when a knot difference is not finite, and `level` is left unchanged.
///
/// # Panics
///
/// Panics when `window` has fewer than `2 * DEGREE + 2` values or `level` has
/// fewer than `DEGREE + 1`.
#[inline]
pub fn differentiate_window_const<const DEGREE: usize>(
    window: &[f64],
    level: &mut [f64],
) -> Option<()> {
    differentiate_window_inline::<DEGREE>(&window[..2 * DEGREE + 2], &mut level[..=DEGREE])
}

fn differentiate_window_inline<const DEGREE: usize>(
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
    let mut ok = ((window[DEGREE] - window[0]).to_bits() & 0x7fff_ffff_ffff_ffff) < INF_BITS
        && ((window[2 * DEGREE + 1] - window[DEGREE + 1]).to_bits() & 0x7fff_ffff_ffff_ffff)
            < INF_BITS;
    let mut denoms = [0.0_f64; DEGREE];
    for (local, slot) in denoms.iter_mut().enumerate() {
        let d = window[DEGREE + 1 + local] - window[local + 1];
        *slot = d;
        ok &= (d.to_bits() & 0x7fff_ffff_ffff_ffff) < INF_BITS;
    }
    if !ok {
        return None;
    }
    let mut rights = [0.0_f64; DEGREE];
    for ((right, &d), &lv) in rights.iter_mut().zip(&denoms).zip(level.iter()) {
        *right = if d == 0.0 { 0.0 } else { degree_real * lv / d };
    }
    let mut left = 0.0;
    for (lv, &right) in level.iter_mut().zip(&rights) {
        *lv = left - right;
        left = right;
    }
    level[DEGREE] = left;
    Some(())
}

pub(super) fn differentiate_window(degree: usize, window: &[f64], level: &mut [f64]) -> Option<()> {
    const DEGREE_F64: [f64; 6] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
    let degree_real = if degree < DEGREE_F64.len() {
        DEGREE_F64[degree]
    } else {
        f64_from_index(degree)?
    };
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

/// Normalized local coordinates and quadratic Bernstein products for a clamped
/// dyadic Bézier knot span.
#[derive(Debug, Clone, Copy)]
pub struct ClampedBezierUnit {
    /// Complement parameter `(high - t) / (high - low)`.
    pub rem: f64,
    /// Local parameter `(t - low) / (high - low)`.
    pub param: f64,
    /// Reciprocal span width `1.0 / (high - low)`.
    pub inv: f64,
    /// Squared complement `rem * rem`.
    pub r2: f64,
    /// Doubled cross product `2 * rem * param`.
    pub rs2: f64,
    /// Squared parameter `param * param`.
    pub s2: f64,
}

impl ClampedBezierUnit {
    /// Normalize `t` inside `[low, high]`.
    #[inline]
    #[must_use]
    pub fn of(low: f64, high: f64, t: f64) -> Option<Self> {
        let width = high - low;
        let right = high - t;
        let left = t - low;
        if !low.is_finite()
            || !high.is_finite()
            || !right.is_finite()
            || !left.is_finite()
            || right + left != width
        {
            return None;
        }
        let (rem, param, inv) = if width == 1.0 {
            (right, left, 1.0)
        } else {
            let inv = 1.0 / width;
            if !inv.is_normal() {
                return None;
            }
            (right * inv, left * inv, inv)
        };
        if !(0.0..=1.0).contains(&rem) || !(0.0..=1.0).contains(&param) {
            return None;
        }
        Some(Self::from_normalized(rem, param, inv))
    }

    /// Build quadratic Bernstein products from normalized coordinates.
    #[inline]
    #[must_use]
    pub fn from_normalized(rem: f64, param: f64, inv: f64) -> Self {
        let rs = rem * param;
        Self {
            rem,
            param,
            inv,
            r2: rem * rem,
            rs2: rs + rs,
            s2: param * param,
        }
    }

    /// Degree-2 Bernstein basis values.
    #[inline]
    #[must_use]
    pub fn degree_2_values(&self) -> [f64; 3] {
        [self.r2, self.rs2, self.s2]
    }

    /// Degree-2 Bernstein first derivatives.
    #[inline]
    #[must_use]
    pub fn degree_2_slopes(&self) -> [f64; 3] {
        let f0 = 2.0 * self.rem * self.inv;
        let f1 = 2.0 * self.param * self.inv;
        [-f0, f0 - f1, f1]
    }

    /// Degree-2 Bernstein second derivatives.
    #[inline]
    #[must_use]
    pub fn degree_2_curvs(&self) -> [f64; 3] {
        let curv = 2.0 * (self.inv * self.inv);
        [curv, -curv - curv, curv]
    }

    /// Degree-3 Bernstein basis values.
    #[inline]
    #[must_use]
    pub fn degree_3_values(&self) -> [f64; 4] {
        [
            self.r2 * self.rem,
            self.r2 * self.param + self.rs2 * self.rem,
            self.rs2 * self.param + self.s2 * self.rem,
            self.s2 * self.param,
        ]
    }

    /// Degree-3 Bernstein first derivatives.
    #[inline]
    #[must_use]
    pub fn degree_3_slopes(&self) -> [f64; 4] {
        let f0 = 3.0 * self.r2 * self.inv;
        let f1 = 3.0 * self.rs2 * self.inv;
        let f2 = 3.0 * self.s2 * self.inv;
        [-f0, f0 - f1, f1 - f2, f2]
    }

    /// Degree-3 Bernstein second derivatives.
    #[inline]
    #[must_use]
    pub fn degree_3_curvs(&self) -> [f64; 4] {
        let d0 = 2.0 * self.rem * self.inv;
        let d1 = 2.0 * self.param * self.inv;
        let c0 = 3.0 * (-d0) * self.inv;
        let c1 = 3.0 * (d0 - d1) * self.inv;
        let c2 = 3.0 * d1 * self.inv;
        [-c0, c0 - c1, c1 - c2, c2]
    }
}

/// Blends `work[..=degree]` in place with de Boor's recurrence for the span
/// starting at `first` at parameter `t`. Returns `None` if `knots`, `work`, or
/// `weights` is too short for the recurrence.
///
/// Spans with `|denom| <= min_denom` take `alpha = 0.0`. When `weights` is
/// `Some`, it blends the matching weight slots with the same `alpha`.
#[inline]
#[must_use]
pub fn de_boor_blend<const N: usize>(
    degree: usize,
    knots: &[f64],
    first: usize,
    t: f64,
    work: &mut [[f64; N]],
    mut weights: Option<&mut [f64]>,
    min_denom: f64,
) -> Option<()> {
    if degree == 0 {
        return (!work.is_empty()).then_some(());
    }
    let last_knot = first.checked_add(degree)?.checked_add(degree)?;
    if knots.len() <= last_knot || work.len() <= degree {
        return None;
    }
    if weights.as_ref().is_some_and(|ww| ww.len() <= degree) {
        return None;
    }
    for level in 1..=degree {
        let base = first + degree + 1 - level;
        for j in (level..=degree).rev() {
            let index = first + j;
            let left = knots[index];
            let right = knots[base + j];
            let denom = right - left;
            let alpha = if denom.is_finite() {
                if denom.abs() <= min_denom {
                    0.0
                } else {
                    (t - left) / denom
                }
            } else {
                let half_denom = right * 0.5 - left * 0.5;
                if half_denom.abs() <= min_denom {
                    0.0
                } else {
                    (t * 0.5 - left * 0.5) / half_denom
                }
            };
            let one_minus = 1.0 - alpha;
            let prev = work[j - 1];
            for (dst, prev_val) in work[j].iter_mut().zip(prev) {
                *dst = alpha * *dst + one_minus * prev_val;
            }
            if let Some(ww) = weights.as_deref_mut() {
                ww[j] = alpha * ww[j] + one_minus * ww[j - 1];
            }
        }
    }
    Some(())
}

/// Non-zero B-spline basis values (and, when `PARTIALS`, first derivatives)
/// at `t` clamped to `[knots[degree], knots[count]]`. Returns the active span.
///
/// `values` must hold at least `degree + 1` elements. When `PARTIALS` is
/// `true`, `partials` must also hold at least `degree + 1` elements.
#[must_use]
pub fn fill_bspline_basis_with_partials<const PARTIALS: bool>(
    knots: &[f64],
    degree: usize,
    count: usize,
    t: f64,
    values: &mut [f64],
    partials: &mut [f64],
) -> Option<usize> {
    let low = *knots.get(degree)?;
    let high = *knots.get(count)?;
    let t = t.clamp(low, high);
    let span = bspline_span_search(knots, degree, count, t, None, None)?;
    let len = degree.checked_add(1)?;
    let values = values.get_mut(..len)?;
    if PARTIALS {
        let partials = partials.get_mut(..len)?;
        if degree == 0 {
            partials[0] = 0.0;
        } else {
            let window = knots.get(span.checked_sub(degree)?..=span.checked_add(len)?)?;
            fill_bspline_basis(
                EvaluationAdmission::Standard,
                knots,
                degree - 1,
                span,
                t,
                &mut partials[..degree],
            )
            .ok()??;
            differentiate_window(degree, window, partials)?;
        }
    }
    fill_bspline_basis(
        EvaluationAdmission::Standard,
        knots,
        degree,
        span,
        t,
        values,
    )
    .ok()??;
    Some(span)
}

#[cfg(test)]
mod tests;
