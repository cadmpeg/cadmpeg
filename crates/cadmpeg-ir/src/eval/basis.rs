// SPDX-License-Identifier: Apache-2.0
//! B-spline span selection and basis recurrences.

use super::admission::{EvaluationAdmission, EvaluationRefusal};
use super::{decode, difference_quotient, finite_or_refusal};
use crate::math::sum::scaled_ratio_products;
use crate::scalar::{FiniteReal, PositiveReal};
use cadmpeg_core::convert::f64_from_index;

/// The B-splines of one axis that are not zero at a parameter. They blend
/// stored rows, which can hold a pole of weight zero that a neutral spline
/// refuses.
pub struct SpanBasis {
    first: usize,
    values: decode::SupportValues<f64>,
}

impl SpanBasis {
    /// The basis over `count` rows at `t`. The first and the last span hold
    /// outside the domain. `None` where `knots` does not support `count` rows
    /// or a value leaves the finite range.
    #[must_use]
    pub fn at(knots: &[f64], count: usize, t: f64) -> Option<Self> {
        let degree = knots.len().checked_sub(count.checked_add(1)?)?;
        let span = bspline_span_hinted(knots, degree, count, t, None)?;
        let scratch = decode::Scratch::new(EvaluationAdmission::Standard);
        Some(Self {
            first: span - degree,
            values: bspline_basis(&scratch, knots, degree, span, t)?,
        })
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
}

/// Knot span index of `t` for a clamped B-spline basis, or `None` when the
/// knot vector cannot support `count` poles of the given degree.
pub(super) fn bspline_span<'ctx, 'arena: 'ctx>(
    admission: impl Into<EvaluationAdmission<'ctx, 'arena>>,
    knots: &[f64],
    degree: usize,
    count: usize,
    t: f64,
) -> Result<Option<usize>, EvaluationRefusal> {
    let admission = admission.into();
    let mut steps = 0_usize;
    let span = bspline_span_counting(knots, degree, count, t, &mut steps);
    if !super::charges_each_step() && steps <= admission.work_allowance() {
        admission.work(steps)?;
        return Ok(span);
    }
    admission.work(0)?;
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
        return Ok(Some(count - 1));
    }
    if t <= knots[degree] {
        return Ok(Some(degree));
    }
    if count - degree == 1 {
        return Ok(Some(degree));
    }
    let mut lo = degree;
    let mut hi = count;
    while lo < hi {
        admission.work(1)?;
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

/// The knot span that holds `t`, without charges, counting in `steps` the
/// steps of its search.
#[inline]
pub(super) fn bspline_span_counting(
    knots: &[f64],
    degree: usize,
    count: usize,
    t: f64,
    steps: &mut usize,
) -> Option<usize> {
    let required = count.checked_add(degree)?.checked_add(1)?;
    if count <= degree || knots.len() < required {
        return None;
    }
    if t >= knots[count] {
        return Some(count - 1);
    }
    if t <= knots[degree] || count - degree == 1 {
        return Some(degree);
    }
    let mut lo = degree;
    let mut hi = count;
    while lo < hi {
        *steps += 1;
        let mid = usize::midpoint(lo, hi);
        if t < knots[mid] {
            hi = mid;
        } else if t >= knots[mid + 1] {
            lo = mid + 1;
        } else {
            return Some(mid);
        }
    }
    Some(lo)
}

/// [`bspline_span`] without charges, checking an optional `hint` span first.
pub(super) fn bspline_span_hinted(
    knots: &[f64],
    degree: usize,
    count: usize,
    t: f64,
    hint: Option<usize>,
) -> Option<usize> {
    let required = count.checked_add(degree)?.checked_add(1)?;
    if count <= degree || knots.len() < required {
        return None;
    }
    if t >= knots[count] {
        return Some(count - 1);
    }
    if t <= knots[degree] || count - degree == 1 {
        return Some(degree);
    }
    if let Some(h) = hint {
        if degree <= h && h < count && knots[h] <= t && t < knots[h + 1] {
            return Some(h);
        }
    }
    let mut lo = degree;
    let mut hi = count;
    while lo < hi {
        let mid = usize::midpoint(lo, hi);
        if t < knots[mid] {
            hi = mid;
        } else if t >= knots[mid + 1] {
            lo = mid + 1;
        } else {
            return Some(mid);
        }
    }
    Some(lo)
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
        // Preserve initialization work for support that required filled backing.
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

/// Writes the non-zero basis values at `t` for `span` into `values`, which
/// holds exactly `degree + 1` entries. `None` states a buffer of another
/// length, or a term that left the finite range.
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
        // The steps that the charged recurrence below takes when every
        // knot ratio is finite.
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
            // Each knot distance is admitted where it is formed.
            let right = FiniteReal::new(knots[span + r + 1] - t);
            let left = FiniteReal::new(t - knots[span + 1 - j + r]);
            // Two finite distances with a finite sum form the scaled ratio. A
            // distance or a sum outside the finite range takes the exact knot
            // differences instead.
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
                    FiniteReal::array([knots[span + r + 1], knots[span + 1 - j + r]])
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

/// The recurrence of [`fill_bspline_basis`] without charges where each knot
/// distance and its sum is finite. `None` states another case, which the
/// charged recurrence decides.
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

/// Inspect the finite range of a basis, admitting input-sized visits first.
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

/// The quotient of three finite lanes over the exact knot difference, NaN where
/// a lane or the quotient left the finite range, and `None` with the refusal
/// recorded when the quotient was refused a resource.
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

/// The derivative basis of `degree` at `span`, over the level one degree
/// below it that `lower_level` forms.
fn differentiated_basis(
    scratch: &decode::Scratch<'_, '_>,
    knots: &[f64],
    degree: usize,
    span: usize,
    lower_level: impl FnOnce() -> Option<decode::SupportValues<f64>>,
) -> Option<decode::SupportValues<f64>> {
    let degree_real = f64_from_index(degree)?;
    let lower = lower_level()?;
    if let Some(values) = finite_derivative_level(scratch, knots, degree, span, &lower) {
        return Some(values);
    }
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
        let left_denominator = knots[index + degree] - knots[index];
        let right_denominator = knots[index + degree + 1] - knots[index + 1];
        let left = if left_denominator == 0.0 {
            0.0
        } else if left_denominator.is_finite() {
            degree_real * lower_at(index) / left_denominator
        } else {
            nan_quotient(
                scratch,
                FiniteReal::array([
                    degree_real * lower_at(index),
                    knots[index + degree],
                    knots[index],
                ]),
            )?
        };
        let right = if right_denominator == 0.0 {
            0.0
        } else if right_denominator.is_finite() {
            degree_real * lower_at(index + 1) / right_denominator
        } else {
            nan_quotient(
                scratch,
                FiniteReal::array([
                    degree_real * lower_at(index + 1),
                    knots[index + degree + 1],
                    knots[index + 1],
                ]),
            )?
        };
        Some(left - right)
    }))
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

/// One derivative level over `lower`, the level below it, as
/// [`bspline_basis_derivative`] forms it when every knot difference is
/// finite, with the steps of its inline window paid in one charge. `None`
/// states another case, or a slice that cannot pay at once, and charges
/// nothing.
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
    {
        return None;
    }
    let degree_real = f64_from_index(degree)?;
    let lower_start = span - (degree - 1);
    let lower_at = |global: usize| {
        global
            .checked_sub(lower_start)
            .and_then(|at| lower.get(at))
            .copied()
            .unwrap_or(0.0)
    };
    let mut values = [0.0; decode::INLINE_SUPPORT];
    for (local, value) in values[..len].iter_mut().enumerate() {
        let index = span - degree + local;
        let left_denominator = knots[index + degree] - knots[index];
        let right_denominator = knots[index + degree + 1] - knots[index + 1];
        if !left_denominator.is_finite() || !right_denominator.is_finite() {
            return None;
        }
        let left = if left_denominator == 0.0 {
            0.0
        } else {
            degree_real * lower_at(index) / left_denominator
        };
        let right = if right_denominator == 0.0 {
            0.0
        } else {
            degree_real * lower_at(index + 1) / right_denominator
        };
        *value = left - right;
    }
    scratch.work(len)?;
    Some(decode::SupportValues::Inline { values, len })
}

/// The basis has `degree + 1` values, at most the admitted control count.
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
    let first = bspline_basis_scaled_derivative_level(scratch, knots, degree, span, scale, &lower)?;
    let second = if degree == 1 {
        scratch.support_values(std::iter::repeat_n(Some(0.0), 2))?
    } else {
        let lower_lower = bspline_basis(scratch, knots, degree - 2, span, t)?;
        let lower_first = bspline_basis_scaled_derivative_level(
            scratch,
            knots,
            degree - 1,
            span,
            scale,
            &lower_lower,
        )?;
        bspline_basis_scaled_derivative_level(scratch, knots, degree, span, scale, &lower_first)?
    };
    Some(ScaledBasisDerivatives { first, second })
}

fn bspline_basis_scaled_derivative_level(
    scratch: &decode::Scratch<'_, '_>,
    knots: &[f64],
    degree: usize,
    span: usize,
    scale: PositiveReal,
    lower: &[f64],
) -> Option<decode::SupportValues<f64>> {
    let degree_real = f64_from_index(degree)?;
    let lower_start = span - (degree - 1);
    scratch.support_values((0..degree.checked_add(1)?).map(|local| {
        let index = span - degree + local;
        let lower_at = |values: &[f64], global: usize| {
            global
                .checked_sub(lower_start)
                .and_then(|at| values.get(at))
                .copied()
                .unwrap_or(0.0)
        };
        let ratio = |hi: usize, lo: usize| {
            if knots[hi] == knots[lo] {
                Some(0.0)
            } else {
                let [hi_knot, lo_knot] = FiniteReal::array([knots[hi], knots[lo]])?;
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
        let derivative =
            degree_real * (left * lower_at(lower, index) - right * lower_at(lower, index + 1));
        derivative.is_finite().then_some(derivative)
    }))
}

/// Replace the basis one degree below `DEGREE` with the derivative
/// basis over the sliced knot window `[span - DEGREE ..= span + DEGREE + 1]`.
/// `level` holds `DEGREE` values on entry and `DEGREE + 1` on return. `None`
/// when a knot difference is not finite, with `level` partly replaced.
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
    let degree_real = f64_from_index(DEGREE)?;
    if !(window[DEGREE] - window[0]).is_finite()
        || !(window[2 * DEGREE + 1] - window[DEGREE + 1]).is_finite()
    {
        return None;
    }
    let mut left = 0.0;
    for local in 0..DEGREE {
        let denominator = window[DEGREE + 1 + local] - window[local + 1];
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
    level[DEGREE] = left;
    Some(())
}

#[cfg(test)]
mod tests;
