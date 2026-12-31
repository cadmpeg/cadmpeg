// SPDX-License-Identifier: Apache-2.0
//! Products, quotients and parameter maps that keep the finite range.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::sum;
use super::FiniteReal;
use crate::math::portable::Portable;
use crate::math::power_of_two_product;

/// Multiply a finite value by a power of two, retaining representable subnormals.
/// Large exponents are applied in normal chunks. Downward chunks leave 53 bits
/// of exponent headroom so only the final multiplication rounds to subnormal.
/// A chunk that rounds the value to zero ends the downward chunks: the final
/// factor is then finite and positive, so the product keeps the signed zero.
#[doc(hidden)]
pub fn scale_power_of_two(value: f64, exponent: i32) -> Option<FiniteReal> {
    let admitted = FiniteReal::new(value)?;
    if value == 0.0 {
        return Some(admitted);
    }
    FiniteReal::new(power_of_two_product(value, exponent))
}

/// The exponent of the least power of two above a finite nonzero magnitude.
///
/// `value` has magnitude in `[2^(exponent - 1), 2^exponent)`, so
/// `scale_power_of_two(value, -exponent)` lands in `[0.5, 1)` and states the
/// same significand: a normalisation by this exponent moves no bit of the data
/// it normalises. `None` states a zero or non-finite value, which bounds no
/// binade.
#[doc(hidden)]
pub fn power_of_two_bound(value: f64) -> Option<i32> {
    sum::scaled_finite(value).map(sum::ScaledValue::exponent)
}

/// Compute `left * right / denominator` without intermediate range loss.
/// The denominator must be nonzero and the result finite.
#[doc(hidden)]
pub fn multiply_divide(
    left: FiniteReal,
    right: FiniteReal,
    denominator: FiniteReal,
) -> Option<FiniteReal> {
    let denominator = sum::scaled_finite(denominator.get())?;
    match sum::product_sum(std::iter::once(Some([left.get(), right.get()]))) {
        sum::ProductSum::Value(numerator) => numerator.quotient(denominator).ok(),
        sum::ProductSum::Zero => Some(FiniteReal::ZERO),
        sum::ProductSum::Undefined => None,
    }
}

/// Evaluate a quotient of products with up to four finite factors per side.
/// A zero denominator or a nonfinite result returns `None`. Intermediate
/// products keep their exponent range until the final division.
#[doc(hidden)]
pub fn product_quotient<const N: usize, const D: usize>(
    numerator: [f64; N],
    denominator: [f64; D],
) -> Option<FiniteReal> {
    if N > 4 || D > 4 {
        return None;
    }
    let sum::ProductSum::Value(denominator) = sum::product_sum(std::iter::once(Some(denominator)))
    else {
        return None;
    };
    match sum::product_sum(std::iter::once(Some(numerator))) {
        sum::ProductSum::Value(value) => value.quotient(denominator).ok(),
        sum::ProductSum::Zero => Some(FiniteReal::ZERO),
        sum::ProductSum::Undefined => None,
    }
}

/// The finite products `(scale * sinh(parameter), scale * cosh(parameter))`.
/// Large parameters are exponentiated in thirds before the products are
/// combined; a small scale can then retain otherwise overflowing values.
///
/// A product outside the finite range leaves the pair non-finite; it then
/// carries the plain products.
#[doc(hidden)]
pub fn scaled_sinh_cosh(
    scale: FiniteReal,
    parameter: FiniteReal,
) -> Result<(FiniteReal, FiniteReal), (f64, f64)> {
    let parameter = parameter.get();
    let plain = || {
        (
            scale.get() * parameter.portable_sinh(),
            scale.get() * parameter.portable_cosh(),
        )
    };
    if scale == FiniteReal::ZERO {
        return Ok((FiniteReal::ZERO, FiniteReal::ZERO));
    }
    let sinh = parameter.portable_sinh();
    if let Some(cosh) = FiniteReal::new(parameter.portable_cosh()) {
        let products = FiniteReal::new(sinh).and_then(|sinh| {
            Some((
                multiply_divide(scale, sinh, FiniteReal::ONE)?,
                multiply_divide(scale, cosh, FiniteReal::ONE)?,
            ))
        });
        return products.ok_or_else(plain);
    }
    let third = parameter.abs() / 3.0;
    let exponential = third.portable_exp();
    let tail = (parameter.abs() - third - third).portable_exp();
    let magnitude =
        product_quotient([scale.get(), exponential, exponential, tail], [2.0]).ok_or_else(plain)?;
    let signed = if parameter.is_sign_negative() {
        magnitude.negated()
    } else {
        magnitude
    };
    Ok((signed, magnitude))
}

/// Interpolate between finite endpoints at a fraction in `[0, 1]`.
/// The weighted sum does not form an overflowing endpoint difference.
#[doc(hidden)]
pub fn interpolate(start: f64, end: f64, fraction: f64) -> Option<FiniteReal> {
    if !(0.0..=1.0).contains(&fraction) {
        return None;
    }
    sum::finite_dot([1.0 - fraction, fraction], [start, end]).ok()
}

/// The finite fraction `(parameter - start) / (end - start)`.
/// Exact differences retain finite quotients across overflowing widths. Fractions
/// outside `[0, 1]` are retained for exterior knots of unclamped curves.
#[doc(hidden)]
pub fn parameter_fraction(parameter: f64, start: f64, end: f64) -> Option<FiniteReal> {
    if ![parameter, start, end].into_iter().all(f64::is_finite) || start == end {
        return None;
    }
    let numerator = parameter - start;
    let denominator = end - start;
    if numerator.is_finite() && denominator.is_finite() {
        if let Some(fraction) = FiniteReal::new(numerator / denominator) {
            return Some(fraction);
        }
    }
    let mut numerator = sum::ExactSignedSum::default();
    numerator.add_product(parameter, 1.0);
    numerator.add_product(start, -1.0);
    let mut denominator = sum::ExactSignedSum::default();
    denominator.add_product(end, 1.0);
    denominator.add_product(start, -1.0);
    let denominator = denominator.finish()?;
    numerator.finish().map_or(Some(FiniteReal::ZERO), |value| {
        value.quotient(denominator).ok()
    })
}

/// Whether a finite parameter lies in an ordered domain, allowing roundoff
/// relative to its width. No absolute parameter-unit floor is imposed.
#[doc(hidden)]
pub fn parameter_in_domain(value: f64, domain: [f64; 2], relative_tolerance: f64) -> bool {
    if ![value, domain[0], domain[1], relative_tolerance]
        .into_iter()
        .all(f64::is_finite)
        || domain[0] > domain[1]
        || relative_tolerance < 0.0
    {
        return false;
    }
    if (domain[0]..=domain[1]).contains(&value) {
        return true;
    }
    parameter_fraction(value, domain[0], domain[1]).is_some_and(|fraction| {
        fraction.get() >= -relative_tolerance && fraction.get() - 1.0 <= relative_tolerance
    })
}

/// Map a finite parameter into the half-open finite interval `[start, end)`.
/// A period wider than f64's range is evaluated in a half-scale chart.
#[doc(hidden)]
pub fn wrap_parameter(parameter: f64, start: f64, end: f64) -> Option<FiniteReal> {
    let [Some(admitted_parameter), Some(admitted_start), Some(_)] =
        [parameter, start, end].map(FiniteReal::new)
    else {
        return None;
    };
    if start >= end {
        return None;
    }
    if (start..end).contains(&parameter) {
        return Some(admitted_parameter);
    }
    if parameter == end {
        return Some(admitted_start);
    }
    let period = end - start;
    if !period.is_finite() {
        return multiply_divide(
            wrap_parameter(parameter * 0.5, start * 0.5, end * 0.5)?,
            FiniteReal::TWO,
            FiniteReal::ONE,
        );
    }
    let relative = parameter - start;
    let offset = if relative.is_finite() {
        f64::rem_euclid(relative, period)
    } else {
        f64::rem_euclid(
            f64::rem_euclid(parameter, period) - f64::rem_euclid(start, period),
            period,
        )
    };
    FiniteReal::new(start + offset).map(|wrapped| {
        if wrapped.get() >= end {
            admitted_start
        } else {
            wrapped
        }
    })
}

/// Reflect a parameter about the midpoint of two bounds.
/// The exact sum avoids overflow and cancellation in `start + end - parameter`.
/// Returns `None` when the reflected result is non-finite.
#[doc(hidden)]
pub fn reflect_parameter(
    parameter: FiniteReal,
    start: FiniteReal,
    end: FiniteReal,
) -> Option<FiniteReal> {
    let ends = start.get() + end.get();
    let added = ends - start.get();
    if (start.get() - (ends - added)) + (end.get() - added) == 0.0 {
        if let Some(reflected) = FiniteReal::new(ends - parameter.get() + 0.0) {
            return Some(reflected);
        }
    }
    let mut sum = sum::ExactSignedSum::default();
    sum.add_product(start.get(), 1.0);
    sum.add_product(end.get(), 1.0);
    sum.add_product(parameter.get(), -1.0);
    sum.finish()
        .map_or(Some(FiniteReal::ZERO), |value| value.finite().ok())
}

/// Reverse knots and negate each value (`t -> -t`).
#[doc(hidden)]
pub fn reverse_negated_knots(knots: &mut [f64]) {
    knots.reverse();
    for knot in knots {
        *knot = -*knot;
    }
}

/// The knots of a spline that is traversed as `start + end - t`: each value
/// reflected by [`reflect_parameter`], in the opposite order. Where that value
/// is not finite, the knot is the plain `start + end - knot`.
#[doc(hidden)]
#[must_use]
pub fn reflected_knots(knots: &[f64], [start, end]: [f64; 2]) -> Vec<f64> {
    let exact = |knot| {
        let [knot, start, end] = [knot, start, end].map(FiniteReal::new);
        reflect_parameter(knot?, start?, end?).map(FiniteReal::get)
    };
    knots
        .iter()
        .rev()
        .map(|knot| exact(*knot).unwrap_or(start + end - knot))
        .collect()
}

#[cfg(test)]
mod tests;
