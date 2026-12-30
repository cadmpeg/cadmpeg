// SPDX-License-Identifier: Apache-2.0
//! Real quadratic roots over coefficients that carry the magnitudes of the
//! terms they were formed from, which is what states the degree of the problem
//! and the sign of its discriminant.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{multiply_divide, power_of_two_bound, scale_power_of_two};
use std::ops::{Deref, DerefMut};

/// The relative band inside which a sum of products states zero.
///
/// A sum of n products in f64 carries one rounding per product and one per
/// addition, and each product whose factors are themselves read or computed
/// values carries one further rounding, so the computed value differs from the
/// exact sum of the exact products by at most `(3n - 1) * u * terms`, where
/// `u = f64::EPSILON / 2` is the unit roundoff and `terms` is the sum of the
/// magnitudes of the products. This constant is `128 * u`, which covers
/// `n = 43`.
///
/// The longest sum a caller forms is the constant term of a quadric restricted
/// to a line or to a plane: three products against the matrix-vector product,
/// three against the linear part, and the quadric constant, which is thirteen
/// products once each matrix-vector entry's own three-product dot is counted.
/// That is `38 * u`, under a third of the band. The Bezier plane-distance
/// differences of a cubic extrusion reach four products and the section
/// equal-length constant four, well inside it.
const EPS_QUADRATIC_CANCELLATION: f64 = 64.0 * f64::EPSILON;

#[derive(Debug, Clone, Copy)]
pub(super) struct QuadraticRoots {
    values: [f64; 2],
    len: usize,
}

impl QuadraticRoots {
    fn empty() -> Self {
        Self {
            values: [0.0; 2],
            len: 0,
        }
    }

    fn one(value: f64) -> Self {
        Self {
            values: [value, 0.0],
            len: 1,
        }
    }

    pub(super) fn as_slice(&self) -> &[f64] {
        &self.values[..self.len]
    }

    pub(super) fn retain(&mut self, mut predicate: impl FnMut(&f64) -> bool) {
        match self.len {
            0 => {}
            1 => {
                if !predicate(&self.values[0]) {
                    self.len = 0;
                }
            }
            _ => {
                let keep_first = predicate(&self.values[0]);
                let keep_second = predicate(&self.values[1]);
                match (keep_first, keep_second) {
                    (true, true) => {}
                    (true, false) => self.len = 1,
                    (false, true) => {
                        self.values[0] = self.values[1];
                        self.len = 1;
                    }
                    (false, false) => self.len = 0,
                }
            }
        }
    }

    pub(super) fn dedup_by(&mut self, same: impl FnOnce(&mut f64, &mut f64) -> bool) {
        if self.len == 2 {
            let [first, second] = &mut self.values;
            if same(second, first) {
                self.len = 1;
            }
        }
    }
}

impl Deref for QuadraticRoots {
    type Target = [f64];

    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl DerefMut for QuadraticRoots {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.values[..self.len]
    }
}

impl IntoIterator for QuadraticRoots {
    type Item = f64;
    type IntoIter = std::iter::Take<std::array::IntoIter<f64, 2>>;

    fn into_iter(self) -> Self::IntoIter {
        self.values.into_iter().take(self.len)
    }
}

pub(super) fn cancellation_bound(terms: f64) -> f64 {
    EPS_QUADRATIC_CANCELLATION * terms.abs()
}

/// A coefficient of a quadratic root problem, with the sum of the magnitudes of
/// the products that formed it.
///
/// `terms` bounds the coefficient's own error at `EPS_QUADRATIC_CANCELLATION *
/// terms`. That bound is what lets `real_roots` state the degree and the sign
/// of the discriminant from the arithmetic that produced the coefficients
/// rather than from the coefficient values alone, which say nothing about how
/// much cancellation they carry.
#[derive(Clone, Copy)]
pub(super) struct Coefficient {
    value: f64,
    terms: f64,
}

impl Coefficient {
    /// A coefficient formed as a sum of products, where `terms` is the sum of
    /// the magnitudes of those products.
    ///
    /// A sum that cancels to within the rounding error of its terms states
    /// zero. A zero quadratic coefficient states that the problem is linear, so
    /// `real_roots` takes the lower-degree branch. A zero constant states that
    /// the origin of the restriction satisfies the equation.
    pub(super) fn summed(value: f64, terms: f64) -> Self {
        let terms = terms.abs();
        if value.abs() <= cancellation_bound(terms) {
            return Self { value: 0.0, terms };
        }
        Self { value, terms }
    }

    pub(super) fn single(value: f64) -> Self {
        Self {
            value,
            terms: value.abs(),
        }
    }

    pub(super) const fn stated(self) -> f64 {
        self.value
    }

    pub(super) const fn terms(self) -> f64 {
        self.terms
    }
}

/// Return finite real roots in ascending order.
///
/// The discriminant is read against the error its coefficients carry, not
/// against zero. Each coefficient is within `EPS_QUADRATIC_CANCELLATION *
/// terms` of the exact one, so a discriminant inside the band that propagates
/// from those three error bars states a repeated root, and only a discriminant
/// below the band states that the equation has no real root.
///
/// A power-of-two change of variable balances the quadratic and constant
/// coefficients before common scaling. This preserves finite roots when the
/// original coefficients span more than one f64 exponent range.
pub(super) fn real_roots(
    quadratic: Coefficient,
    linear: Coefficient,
    constant: Coefficient,
) -> QuadraticRoots {
    if [quadratic, linear, constant]
        .iter()
        .any(|coefficient| !coefficient.terms.is_finite())
    {
        return QuadraticRoots::empty();
    }
    let [Some(quadratic_value), Some(linear_value), Some(_)] =
        [quadratic, linear, constant].map(|coefficient| FiniteReal::new(coefficient.value))
    else {
        return QuadraticRoots::empty();
    };
    if quadratic.value == 0.0 {
        let root = -constant.value / linear.value;
        return if root.is_finite() {
            QuadraticRoots::one(root)
        } else {
            QuadraticRoots::empty()
        };
    }
    let exponent = |value: f64| power_of_two_bound(value).unwrap_or(0_i32);
    let variable_exponent = if constant.value != 0.0 {
        let Some(diff) = exponent(constant.value).checked_sub(exponent(quadratic.value)) else {
            return QuadraticRoots::empty();
        };
        diff.div_euclid(2)
    } else if linear.value != 0.0 {
        let Some(diff) = exponent(linear.value).checked_sub(exponent(quadratic.value)) else {
            return QuadraticRoots::empty();
        };
        diff
    } else {
        0_i32
    };
    let coefficients = [quadratic, linear, constant];
    let Some(twice_variable_exponent) = variable_exponent.checked_mul(2) else {
        return QuadraticRoots::empty();
    };
    let shifts = [twice_variable_exponent, variable_exponent, 0_i32];
    let mut scale_exponent: Option<i32> = None;
    for (coefficient, shift) in coefficients.iter().zip(shifts) {
        if let Some(bound) = power_of_two_bound(coefficient.value.abs().max(coefficient.terms)) {
            let Some(shifted) = bound.checked_add(shift) else {
                return QuadraticRoots::empty();
            };
            scale_exponent = Some(scale_exponent.map_or(shifted, |current| current.max(shifted)));
        }
    }
    let scale_exponent = scale_exponent.unwrap_or(0_i32);
    let mut values = [0.0; 3];
    let mut errors = [0.0; 3];
    for (index, (coefficient, shift)) in coefficients.into_iter().zip(shifts).enumerate() {
        let Some(offset) = shift.checked_sub(scale_exponent) else {
            return QuadraticRoots::empty();
        };
        let Some(value) = scale_power_of_two(coefficient.value, offset) else {
            return QuadraticRoots::empty();
        };
        let Some(terms) = scale_power_of_two(coefficient.terms, offset) else {
            return QuadraticRoots::empty();
        };
        values[index] = value.get();
        errors[index] = EPS_QUADRATIC_CANCELLATION * terms.get();
    }
    let [a, b, c] = values;
    let product = 4.0 * a * c;
    let discriminant = b.mul_add(b, -product);
    // With `e_x` the error bar of each scaled coefficient, `|b^2 - exact b^2|`
    // is at most `(2 |b| + e_b) e_b` and `|4ac - exact 4ac|` is at most
    // `4 (|c| e_a + |a| e_c + e_a e_c)`. The last summand is the rounding of
    // the two multiplications and the fused add that form the discriminant
    // here, which is two products and one sum.
    let [error_quadratic, error_linear, error_constant] = errors;
    let error = (2.0 * b.abs() + error_linear) * error_linear
        + 4.0
            * (c.abs() * error_quadratic
                + a.abs() * error_constant
                + error_quadratic * error_constant)
        + EPS_QUADRATIC_CANCELLATION * (b * b + product.abs());
    if discriminant.abs() <= error {
        return multiply_divide(linear_value.negated(), FiniteReal::HALF, quadratic_value)
            .map_or_else(QuadraticRoots::empty, |root| {
                QuadraticRoots::one(root.get())
            });
    }
    if discriminant < 0.0 {
        return QuadraticRoots::empty();
    }
    let root = discriminant.sqrt();
    let q = -0.5 * (b + root.copysign(b));
    let scaled_quotient = |numerator: f64, denominator: f64, shift: i32| {
        let denominator_exponent = power_of_two_bound(denominator)?;
        if numerator == 0.0 {
            return Some(0.0);
        }
        let numerator_exponent = power_of_two_bound(numerator)?;
        let ratio = scale_power_of_two(numerator, numerator_exponent.checked_neg()?)?.get()
            / scale_power_of_two(denominator, denominator_exponent.checked_neg()?)?.get();
        let exponent = numerator_exponent
            .checked_sub(denominator_exponent)?
            .checked_add(shift)?;
        scale_power_of_two(ratio, exponent).map(FiniteReal::get)
    };
    // q is in the scaled variable's chart. Combine the chart exponent with
    // each original coefficient before division can overflow or underflow.
    // Original coefficients also retain bits lost by subnormal common scaling.
    let Some(first_shift) = scale_exponent.checked_sub(variable_exponent) else {
        return QuadraticRoots::empty();
    };
    let Some(second_shift) = variable_exponent.checked_sub(scale_exponent) else {
        return QuadraticRoots::empty();
    };
    let candidates = [
        scaled_quotient(q, quadratic.value, first_shift),
        scaled_quotient(constant.value, q, second_shift),
    ];
    let mut roots = match candidates {
        [Some(first), Some(second)] => QuadraticRoots {
            values: [first, second],
            len: 2,
        },
        [Some(only), None] | [None, Some(only)] => QuadraticRoots::one(only),
        [None, None] => QuadraticRoots::empty(),
    };
    roots.sort_by(f64::total_cmp);
    roots.dedup_by(|second, first| *second == *first);
    roots
}

#[cfg(test)]
mod tests {
    use super::Coefficient;

    #[test]
    fn numerical_followup_quadratic_roots_ignore_common_coefficient_scale() {
        for scale in [1.0, 1e-20, 1e-200, 1e200, 1e308] {
            assert_eq!(
                super::real_roots(
                    Coefficient::single(scale),
                    Coefficient::single(0.0),
                    Coefficient::single(-scale)
                )
                .as_slice(),
                [-1.0, 1.0]
            );
            assert!(super::real_roots(
                Coefficient::single(scale),
                Coefficient::single(0.0),
                Coefficient::single(scale)
            )
            .is_empty());
            assert_eq!(
                super::real_roots(
                    Coefficient::single(0.0),
                    Coefficient::single(scale),
                    Coefficient::single(-scale)
                )
                .as_slice(),
                [1.0]
            );
        }
        let roots = super::real_roots(
            Coefficient::single(1.0),
            Coefficient::single(-1e16),
            Coefficient::single(1.0),
        );
        assert_eq!(roots.as_slice(), [1e-16, 1e16]);
    }
    #[test]
    fn numerical_0922b_finite_quadratic_roots() {
        for s in [1., 1e200, 1e-200] {
            let roots = super::real_roots(
                Coefficient::single(1. / s),
                Coefficient::single(0.),
                Coefficient::single(-s),
            );
            println!("Creo quadratic x^2/{s:e}-{s:e}: {roots:?}");
            assert_eq!(roots.len(), 2);
            for (root, expected) in roots.iter().zip([-s, s]) {
                assert!((root / expected - 1.0).abs() <= 8.0 * f64::EPSILON);
            }
        }
    }

    #[test]
    fn numerical_0922b_quadratic_rescaling_retains_finite_root() {
        let smallest = f64::from_bits(1);
        for (quadratic, constant) in [(1e308, smallest), (smallest, 1e308)] {
            for sign in [-1.0, 1.0] {
                let roots = super::real_roots(
                    Coefficient::single(quadratic),
                    Coefficient::single(sign * 1e308),
                    Coefficient::single(constant),
                );
                assert!(roots.iter().all(|root| root.is_finite()));
                assert!(roots
                    .iter()
                    .any(|root| (root + sign).abs() <= 8.0 * f64::EPSILON));
            }
        }
    }
}
