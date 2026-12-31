// SPDX-License-Identifier: Apache-2.0
//! Real roots of univariate polynomials.
//!
//! Coefficients carry the magnitudes of the terms they were formed from, which
//! is what states the degree of the problem and the sign of a discriminant.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::scalar::{multiply_divide, power_of_two_bound, scale_power_of_two, FiniteReal};
use std::ops::{Deref, DerefMut};

const F64_EXPONENT_MASK: u64 = 0x7ff0_0000_0000_0000;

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

/// At most two roots, in ascending order.
#[derive(Debug, Clone, Copy)]
pub struct QuadraticRoots {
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

    /// The roots.
    #[must_use]
    pub fn as_slice(&self) -> &[f64] {
        &self.values[..self.len]
    }

    /// Keeps the roots that `predicate` accepts.
    pub fn retain(&mut self, mut predicate: impl FnMut(&f64) -> bool) {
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

    /// Keeps one of two roots that `same` calls equal.
    pub fn dedup_by(&mut self, same: impl FnOnce(&mut f64, &mut f64) -> bool) {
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

/// The distance from zero that rounding alone gives a sum of products whose
/// magnitudes add to `terms`.
#[must_use]
pub fn cancellation_bound(terms: f64) -> f64 {
    EPS_QUADRATIC_CANCELLATION * terms.abs()
}

/// A coefficient of a quadratic root problem, with the sum of the magnitudes of
/// the products that formed it.
///
/// `terms` bounds the coefficient's own error at `EPS_QUADRATIC_CANCELLATION *
/// terms`. That bound is what lets `quadratic_roots` state the degree and the sign
/// of the discriminant from the arithmetic that produced the coefficients
/// rather than from the coefficient values alone, which say nothing about how
/// much cancellation they carry.
#[derive(Clone, Copy)]
pub struct Coefficient {
    value: f64,
    terms: f64,
}

impl Coefficient {
    /// A coefficient formed as a sum of products, where `terms` is the sum of
    /// the magnitudes of those products.
    ///
    /// A sum that cancels to within the rounding error of its terms states
    /// zero. A zero quadratic coefficient states that the problem is linear, so
    /// `quadratic_roots` takes the lower-degree branch. A zero constant states that
    /// the origin of the restriction satisfies the equation.
    #[must_use]
    pub fn summed(value: f64, terms: f64) -> Self {
        let terms = terms.abs();
        if value.abs() <= cancellation_bound(terms) {
            return Self { value: 0.0, terms };
        }
        Self { value, terms }
    }

    /// A coefficient that is stated, not formed by a sum.
    #[must_use]
    pub fn single(value: f64) -> Self {
        Self {
            value,
            terms: value.abs(),
        }
    }

    /// The value, zero where its terms cancel.
    #[must_use]
    pub const fn stated(self) -> f64 {
        self.value
    }

    /// The sum of the magnitudes that formed the value.
    #[must_use]
    pub const fn terms(self) -> f64 {
        self.terms
    }
}

/// The finite real roots of `quadratic t² + linear t + constant`, in ascending order.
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
#[must_use]
pub fn quadratic_roots(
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

/// A coefficient of a polynomial with the distance that it can lie from the
/// exact one.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BoundedCoefficient {
    /// The computed coefficient.
    pub value: f64,
    /// How far the exact coefficient can lie from `value`.
    pub bound: f64,
}

impl BoundedCoefficient {
    /// A sum of products whose magnitudes add to `terms`.
    #[must_use]
    pub fn summed(value: f64, terms: f64) -> Self {
        Self {
            value,
            bound: cancellation_bound(terms),
        }
    }
}

/// A root, or a station of the derivative that can be one.
#[derive(Debug, Clone, Copy, Default)]
pub struct PolynomialRoot {
    /// The parameter.
    pub value: f64,
    /// How far an exact root can lie from `value`. It is broad for a station
    /// that is not certified as a root.
    pub error: f64,
    /// The error of `value` as the point of the bisection or division that gave
    /// it.
    pub position_error: f64,
    /// Whether the derivative vanishes here.
    pub stationary: bool,
    /// Whether the polynomial and its derivative are exactly zero here.
    pub multiple: bool,
}

/// The roots of a polynomial of `N` coefficients, in ascending order.
#[derive(Debug, Clone, Copy)]
pub struct PolynomialRoots<const N: usize> {
    // The stations of a derivative and the crossings between them are together
    // fewer than twice the coefficients.
    values: [[PolynomialRoot; N]; 2],
    len: usize,
}

impl<const N: usize> PolynomialRoots<N> {
    fn new() -> Self {
        Self {
            values: [[PolynomialRoot::default(); N]; 2],
            len: 0,
        }
    }

    fn push(&mut self, root: PolynomialRoot) {
        let slots = (1..).zip(self.values.as_flattened_mut());
        if let Some((len, slot)) = { slots }.nth(self.len) {
            *slot = root;
            self.len = len;
        }
    }
}

impl<const N: usize> Deref for PolynomialRoots<N> {
    type Target = [PolynomialRoot];

    fn deref(&self) -> &Self::Target {
        &self.values.as_flattened()[..self.len]
    }
}

/// Halves `[lower, upper]` round a change of sign until no parameter lies
/// between the ends. `positive` gives the sign at a parameter, and `None` where
/// the parameter is itself the root.
#[must_use]
pub fn bisected(
    [mut lower, mut upper]: [f64; 2],
    lower_positive: bool,
    mut positive: impl FnMut(f64) -> Option<bool>,
) -> [f64; 2] {
    loop {
        let middle = f64::midpoint(lower, upper);
        if !(lower < middle && middle < upper) {
            return [lower, upper];
        }
        match positive(middle) {
            None => return [middle, middle],
            Some(side) if side == lower_positive => lower = middle,
            Some(_) => upper = middle,
        }
    }
}

/// The roots in [0, 1] of the Bezier polynomial with `controls`, in ascending
/// order, without a change to the power basis, which loses digits.
///
/// As for [`real_polynomial_roots`], the roots of the derivative part [0, 1]
/// into stretches where the polynomial is monotone, and a value within
/// [`cancellation_bound`] of the sum of the magnitudes of its terms is zero, so
/// a root where the polynomial only touches zero is found. A polynomial that is
/// zero everywhere names no root. `None` where `charge` refuses or a value
/// leaves the finite range.
pub fn bernstein_roots(controls: &[f64], charge: &mut impl FnMut() -> bool) -> Option<Vec<f64>> {
    if controls.iter().all(|control| *control == 0.0) {
        return Some(Vec::new());
    }
    let derivative: Vec<f64> = controls.windows(2).map(|pair| pair[1] - pair[0]).collect();
    if derivative.is_empty() {
        return Some(Vec::new());
    }
    let mut stations = vec![0.0];
    stations.extend(bernstein_roots(&derivative, charge)?);
    stations.push(1.0);
    let magnitudes: Vec<f64> = controls.iter().map(|control| control.abs()).collect();
    let mut roots = Vec::new();
    let mut previous: Option<(f64, bool)> = None;
    for station in stations {
        if !charge() {
            return None;
        }
        let value = bernstein_value(controls, station);
        let bound = cancellation_bound(bernstein_value(&magnitudes, station));
        if !value.is_finite() || !bound.is_finite() {
            return None;
        }
        if value.abs() <= bound {
            roots.push(station);
            previous = None;
            continue;
        }
        let positive = value.is_sign_positive();
        if let Some((lower, lower_positive)) = previous {
            if positive != lower_positive {
                let [low, high] = bisected([lower, station], lower_positive, |middle| {
                    Some(bernstein_value(controls, middle).is_sign_positive())
                });
                roots.push(f64::midpoint(low, high));
            }
        }
        previous = Some((station, positive));
    }
    roots.dedup_by(|second, first| (*second - *first).abs() <= cancellation_bound(1.0));
    Some(roots)
}

/// De Casteljau's value of a Bezier polynomial.
fn bernstein_value(controls: &[f64], parameter: f64) -> f64 {
    let mut values = controls.to_vec();
    while values.len() > 1 {
        values = values
            .windows(2)
            .map(|pair| pair[0] * (1.0 - parameter) + pair[1] * parameter)
            .collect();
    }
    values.first().copied().unwrap_or(0.0)
}

/// One polynomial of the derivative chain, scaled and cut to its degree.
#[derive(Clone, Copy)]
struct Scaled<const N: usize> {
    terms: [BoundedCoefficient; N],
    len: usize,
}

impl<const N: usize> Scaled<N> {
    const ZERO: Self = Self {
        terms: [BoundedCoefficient {
            value: 0.0,
            bound: 0.0,
        }; N],
        len: 0,
    };

    /// `None` where `coefficients` states no polynomial of a positive degree.
    fn new(coefficients: &[BoundedCoefficient]) -> Option<Self> {
        let largest = coefficients
            .iter()
            .map(|coefficient| coefficient.value.abs())
            .fold(0.0, f64::max);
        if largest == 0.0 || !largest.is_finite() {
            return None;
        }
        // Division by the power of two at the largest coefficient is exact. The
        // largest quotient remains below two for a normal coefficient and below
        // one when every coefficient is subnormal, so the normalization cannot
        // overflow and does not discard a coefficient's significand.
        let normal_scale = f64::from_bits(largest.to_bits() & F64_EXPONENT_MASK);
        let scale = if normal_scale == 0.0 {
            f64::MIN_POSITIVE
        } else {
            normal_scale
        };
        let mut scaled = Self::ZERO;
        for (slot, coefficient) in scaled.terms.iter_mut().zip(coefficients) {
            *slot = BoundedCoefficient {
                value: coefficient.value / scale,
                bound: coefficient.bound / scale,
            };
        }
        // A leading coefficient inside its bound is the residue of a
        // cancellation: kept, it states roots of order `1 / residue` that no
        // exact polynomial has.
        let cut = scaled.terms[..coefficients.len()]
            .iter()
            .rposition(|coefficient| coefficient.value.abs() > coefficient.bound)?;
        scaled.len = cut.checked_add(1)?;
        (scaled.len > 1).then_some(scaled)
    }

    fn terms(&self) -> &[BoundedCoefficient] {
        &self.terms[..self.len]
    }

    fn derivative(&self) -> ([BoundedCoefficient; N], usize) {
        let mut derivative = [BoundedCoefficient::default(); N];
        let mut power = 0.0;
        let above_constant = self.terms().iter().skip(1);
        let len = above_constant.len();
        for (slot, coefficient) in derivative.iter_mut().zip(above_constant) {
            power += 1.0;
            *slot = BoundedCoefficient {
                value: coefficient.value * power,
                bound: coefficient.bound * power,
            };
        }
        (derivative, len)
    }
}

/// The finite certified roots and the derivative stations that can be roots of
/// the polynomial whose coefficient of `t^i` is `coefficients[i]`, in
/// ascending order. A leading coefficient inside its bound is not a degree.
#[must_use]
pub fn real_polynomial_roots<const N: usize>(
    coefficients: &[BoundedCoefficient; N],
) -> PolynomialRoots<N> {
    let mut chain = [Scaled::<N>::ZERO; N];
    let mut levels = 0usize;
    let mut next = Scaled::new(coefficients);
    for (count, slot) in (1..).zip(&mut chain) {
        let Some(polynomial) = next else {
            break;
        };
        *slot = polynomial;
        levels = count;
        if polynomial.len == 2 {
            break;
        }
        let (derivative, len) = polynomial.derivative();
        next = Scaled::new(&derivative[..len]);
    }
    let mut roots = PolynomialRoots::new();
    for polynomial in chain[..levels].iter().rev() {
        roots = isolated(polynomial, &roots);
    }
    roots
}

/// The roots of `polynomial`, from those of its derivative.
fn isolated<const N: usize>(
    polynomial: &Scaled<N>,
    derivative_roots: &PolynomialRoots<N>,
) -> PolynomialRoots<N> {
    let scaled = polynomial.terms();
    let mut roots = PolynomialRoots::new();
    if let [constant, linear] = scaled {
        // The leading coefficient is outside its own bound, so the difference
        // below is positive. The exact root is `-(c0 + e0)/(c1 + e1)` for some
        // `|e| <= bound`, which is within `(b0 + |root| b1)/(|c1| - b1)` of the
        // stated one, and the division itself rounds once.
        let value = -constant.value / linear.value;
        let error = (constant.bound + value.abs() * linear.bound)
            / (linear.value.abs() - linear.bound)
            + cancellation_bound(value);
        roots.push(PolynomialRoot {
            value,
            error,
            position_error: error,
            stationary: false,
            multiple: false,
        });
        return roots;
    }
    let (derivative, len) = polynomial.derivative();
    let derivative = &derivative[..len];
    let Some((leading, lower)) = scaled.split_last() else {
        return roots;
    };
    // Twice the Cauchy bound: a root as large as the bound itself, where the
    // one rounds off, stays inside the interval.
    let bound = 1.0
        + lower
            .iter()
            .map(|coefficient| coefficient.value.abs() + coefficient.bound)
            .fold(0.0, f64::max)
            / (leading.value.abs() - leading.bound);
    let bound = (2.0 * bound).min(f64::MAX);
    let mut gaps = [(0.0, None, 0.0, None); N];
    let mut gap_count = 0usize;
    let mut gap_lower = -bound;
    let mut gap_lower_sign = polynomial_sign(scaled, gap_lower);
    for station in derivative_roots
        .iter()
        .filter(|root| root.value.is_finite() && root.value > -bound && root.value < bound)
        .map(|root| PolynomialRoot {
            stationary: true,
            ..*root
        })
    {
        let station_lower = station.value - station.error;
        let station_upper = station.value + station.error;
        if gap_lower < station_lower {
            if let Some((count, gap)) = (1..).zip(&mut gaps).nth(gap_count) {
                *gap = (
                    gap_lower,
                    gap_lower_sign,
                    station_lower,
                    polynomial_sign(scaled, station_lower),
                );
                gap_count = count;
            }
        }
        let (station_value, _) = polynomial_value_and_bound(scaled, station.value);
        let station_value_bound =
            polynomial_interval_value_bound::<N>(scaled, station.value, station.error);
        let station_lower_sign = polynomial_sign(scaled, station_lower);
        let station_upper_sign = polynomial_sign(scaled, station_upper);
        let certified_crossing = station_lower_sign
            .zip(station_upper_sign)
            .is_some_and(|(lower, upper)| lower != upper);
        let certified_touch =
            station_lower_sign
                .zip(station_upper_sign)
                .is_some_and(|(lower, upper)| {
                    lower == upper
                        && if lower {
                            station_value + station_value_bound <= 0.0
                        } else {
                            station_value - station_value_bound >= 0.0
                        }
                });
        let certified_multiple = polynomial_is_exactly_zero(scaled, station.value)
            && polynomial_is_exactly_zero(derivative, station.value);
        if certified_crossing || certified_touch || certified_multiple {
            roots.push(PolynomialRoot {
                multiple: certified_multiple,
                ..station
            });
        } else if station_value.is_finite()
            && station_value_bound.is_finite()
            && station_value.abs() <= station_value_bound
        {
            roots.push(PolynomialRoot {
                error: (station.value + bound)
                    .abs()
                    .max((bound - station.value).abs()),
                multiple: false,
                ..station
            });
        }
        gap_lower = gap_lower.max(station_upper);
        gap_lower_sign = polynomial_sign(scaled, gap_lower);
    }
    let last = (
        gap_lower,
        gap_lower_sign,
        bound,
        polynomial_sign(scaled, bound),
    );
    let value_at = |parameter| {
        scaled.iter().rev().fold(0.0, |value: f64, coefficient| {
            value.mul_add(parameter, coefficient.value)
        })
    };
    for &(lower, lower_sign, upper, upper_sign) in gaps[..gap_count].iter().chain([&last]) {
        let (Some(lower_sign), Some(upper_sign)) = (lower_sign, upper_sign) else {
            continue;
        };
        if lower_sign == upper_sign {
            continue;
        }
        let [low, high] = bisected([lower, upper], lower_sign, |middle| {
            Some(
                polynomial_sign(scaled, middle)
                    .unwrap_or_else(|| value_at(middle).is_sign_positive()),
            )
        });
        let value = f64::midpoint(low, high);
        let derivative_value = derivative
            .iter()
            .rev()
            .fold(0.0, |sum: f64, coefficient| {
                sum.mul_add(value, coefficient.value)
            })
            .abs();
        let derivative_error = polynomial_value_bound(derivative, value);
        let coefficient_error = if derivative_value > derivative_error {
            polynomial_value_bound(scaled, value) / (derivative_value - derivative_error)
        } else {
            (value - lower).max(upper - value)
        };
        let error = (0.5 * (high - low).abs())
            .max(coefficient_error)
            .max(cancellation_bound(value));
        roots.push(PolynomialRoot {
            value,
            error,
            position_error: error,
            stationary: false,
            multiple: false,
        });
    }
    let count = roots.len;
    roots.values.as_flattened_mut()[..count]
        .sort_by(|first, second| first.value.total_cmp(&second.value));
    roots
}

fn operation_rounding_bound(value: f64) -> f64 {
    f64::EPSILON * value.abs() + f64::from_bits(1)
}

fn inflate_positive_bound(value: f64) -> f64 {
    value + cancellation_bound(value) + f64::from_bits(1)
}

fn polynomial_value_and_bound(coefficients: &[BoundedCoefficient], parameter: f64) -> (f64, f64) {
    coefficients
        .iter()
        .rev()
        .fold((0.0, 0.0), |(value, bound), coefficient| {
            let next_value = value.mul_add(parameter, coefficient.value);
            let propagated = bound.mul_add(parameter.abs(), coefficient.bound);
            (
                next_value,
                inflate_positive_bound(propagated + operation_rounding_bound(next_value)),
            )
        })
}

fn polynomial_value_bound(coefficients: &[BoundedCoefficient], parameter: f64) -> f64 {
    let magnitude = parameter.abs();
    let (coefficient_error, evaluation_terms, _) = coefficients.iter().fold(
        (0.0, 0.0, 1.0),
        |(coefficient_error, evaluation_terms, power), coefficient| {
            (
                coefficient.bound.mul_add(power, coefficient_error),
                coefficient.value.abs().mul_add(power, evaluation_terms),
                power * magnitude,
            )
        },
    );
    coefficient_error + cancellation_bound(evaluation_terms)
}

fn polynomial_interval_value_bound<const N: usize>(
    coefficients: &[BoundedCoefficient],
    parameter: f64,
    parameter_error: f64,
) -> f64 {
    let (_, mut bound) = polynomial_value_and_bound(coefficients, parameter);
    let mut derivative = [BoundedCoefficient::default(); N];
    let mut len = coefficients.len().min(N);
    derivative[..len].copy_from_slice(&coefficients[..len]);
    let mut parameter_error_power = 1.0;
    let mut factorial = 1.0;
    for order in 1..coefficients.len() {
        let mut factor = 0.0;
        for (lower, power) in (0..).zip(1..len) {
            factor += 1.0;
            let value = derivative[power].value * factor;
            derivative[lower] = BoundedCoefficient {
                value,
                bound: inflate_positive_bound(
                    derivative[power].bound * factor + operation_rounding_bound(value),
                ),
            };
        }
        if let Some(shorter) = len.checked_sub(1) {
            len = shorter;
        }
        let Ok(order) = u32::try_from(order) else {
            return f64::INFINITY;
        };
        parameter_error_power *= parameter_error;
        factorial *= f64::from(order);
        let (derivative_value, derivative_bound) =
            polynomial_value_and_bound(&derivative[..len], parameter);
        let term = inflate_positive_bound(
            (derivative_value.abs() + derivative_bound) * parameter_error_power / factorial,
        );
        bound = inflate_positive_bound(bound + term);
    }
    bound
}

fn polynomial_sign(coefficients: &[BoundedCoefficient], parameter: f64) -> Option<bool> {
    let (value, bound) = polynomial_value_and_bound(coefficients, parameter);
    (value.is_finite() && bound.is_finite() && value.abs() > bound)
        .then_some(value.is_sign_positive())
}

fn polynomial_is_exactly_zero(coefficients: &[BoundedCoefficient], parameter: f64) -> bool {
    if coefficients
        .iter()
        .any(|coefficient| coefficient.bound != 0.0)
    {
        return false;
    }
    let mut value = 0.0;
    for coefficient in coefficients.iter().rev() {
        let parameter_magnitude = parameter.abs();
        let parameter_bits = parameter_magnitude.to_bits();
        let parameter_exponent = parameter_bits & F64_EXPONENT_MASK;
        let parameter_fraction = parameter_bits & !F64_EXPONENT_MASK;
        let parameter_is_power_of_two = parameter_magnitude.is_finite()
            && if parameter_exponent == 0 {
                parameter_fraction.is_power_of_two()
            } else {
                parameter_fraction == 0
            };
        if value != 0.0 && parameter != 0.0 && !parameter_is_power_of_two {
            return false;
        }
        let product = value * parameter;
        if !product.is_finite()
            || (value != 0.0 && parameter != 0.0 && product / parameter != value)
        {
            return false;
        }
        let sum = product + coefficient.value;
        if !sum.is_finite() {
            return false;
        }
        let product_part = sum - coefficient.value;
        let coefficient_part = sum - product_part;
        if (product - product_part) + (coefficient.value - coefficient_part) != 0.0 {
            return false;
        }
        value = sum;
    }
    value == 0.0
}

#[cfg(test)]
mod tests {
    use super::{real_polynomial_roots, BoundedCoefficient, Coefficient};

    #[test]
    fn numerical_followup_quadratic_roots_ignore_common_coefficient_scale() {
        for scale in [1.0, 1e-20, 1e-200, 1e200, 1e308] {
            assert_eq!(
                super::quadratic_roots(
                    Coefficient::single(scale),
                    Coefficient::single(0.0),
                    Coefficient::single(-scale)
                )
                .as_slice(),
                [-1.0, 1.0]
            );
            assert!(super::quadratic_roots(
                Coefficient::single(scale),
                Coefficient::single(0.0),
                Coefficient::single(scale)
            )
            .is_empty());
            assert_eq!(
                super::quadratic_roots(
                    Coefficient::single(0.0),
                    Coefficient::single(scale),
                    Coefficient::single(-scale)
                )
                .as_slice(),
                [1.0]
            );
        }
        let roots = super::quadratic_roots(
            Coefficient::single(1.0),
            Coefficient::single(-1e16),
            Coefficient::single(1.0),
        );
        assert_eq!(roots.as_slice(), [1e-16, 1e16]);
    }
    #[test]
    fn numerical_0922b_finite_quadratic_roots() {
        for s in [1., 1e200, 1e-200] {
            let roots = super::quadratic_roots(
                Coefficient::single(1. / s),
                Coefficient::single(0.),
                Coefficient::single(-s),
            );
            println!("Quadratic x^2/{s:e}-{s:e}: {roots:?}");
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
                let roots = super::quadratic_roots(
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

    #[test]
    fn polynomial_roots_keep_exact_coefficients_during_normalization() {
        let roots = real_polynomial_roots(&[
            BoundedCoefficient {
                value: 6.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: -5.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
        ]);

        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].value, 2.0);
        assert_eq!(roots[1].value, 3.0);
    }

    #[test]
    fn polynomial_roots_admit_only_even_roots_stated_by_the_arithmetic() {
        let no_roots = real_polynomial_roots(&[
            BoundedCoefficient {
                value: 5.0e-12,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 0.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
        ]);
        assert!(no_roots.is_empty());

        let roots = real_polynomial_roots(&[
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: -2.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
        ]);
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].value, 1.0);
        assert!(roots[0].error <= super::cancellation_bound(1.0));
    }

    #[test]
    fn polynomial_roots_bound_an_uncertain_derivative_station() {
        let roots = real_polynomial_roots(&[
            BoundedCoefficient {
                value: 0.0,
                bound: 1.0,
            },
            BoundedCoefficient {
                value: 0.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
        ]);

        assert_eq!(roots.len(), 1);
        assert!(roots[0].error > roots[0].position_error);
        assert!(!roots[0].multiple);
        assert!(
            (roots[0].value - roots[0].error..=roots[0].value + roots[0].error).contains(&-1.0)
        );
        assert!((roots[0].value - roots[0].error..=roots[0].value + roots[0].error).contains(&1.0));
    }

    #[test]
    fn polynomial_roots_keep_distinct_roots_closer_than_a_fixed_relative_band() {
        const SECOND_ROOT: f64 = 5.0e-8;
        let roots = real_polynomial_roots(&[
            BoundedCoefficient {
                value: 0.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: -SECOND_ROOT,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
        ]);

        assert_eq!(roots.len(), 2);
        for (root, expected) in roots.iter().zip([0.0, SECOND_ROOT]) {
            assert!((root.value - expected).abs() <= root.error);
        }
    }

    #[test]
    fn polynomial_root_intervals_cover_exactly_the_clustered_quartic_roots() {
        let roots = real_polynomial_roots(&[
            BoundedCoefficient {
                value: 156.982_737_423_565_65,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: -177.398_141_926_765_25,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 75.175_686_368_480_33,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: -14.158_691_457_556_788,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
        ]);
        let expected = [
            3.537_110_093_263_118,
            3.538_086_303_440_86,
            3.538_796_911_152_453,
            3.544_698_149_700_357,
        ];

        assert_eq!(roots.len(), expected.len());
        assert!(roots.iter().all(|root| !root.multiple));
        assert!(expected
            .iter()
            .all(|expected_root| roots.iter().any(|root| {
                (root.value - root.error..=root.value + root.error).contains(expected_root)
            })));
        assert!(roots
            .iter()
            .all(|root| expected.iter().any(|expected_root| {
                (root.value - root.error..=root.value + root.error).contains(expected_root)
            })));
    }

    fn exact<const N: usize>(coefficients: [f64; N]) -> Vec<f64> {
        let coefficients = coefficients.map(|value| BoundedCoefficient { value, bound: 0.0 });
        real_polynomial_roots(&coefficients)
            .iter()
            .map(|root| root.value)
            .collect()
    }

    #[test]
    fn a_bezier_polynomial_keeps_a_root_where_it_only_touches_zero() {
        // (t - 0.3)^2
        let touching = super::bernstein_roots(&[0.09, -0.21, 0.49], &mut || true).unwrap();
        assert_eq!(touching.len(), 1, "{touching:?}");
        assert!((touching[0] - 0.3).abs() < 1.0e-12, "{touching:?}");
        // (t - 0.25) (t - 0.75)
        let crossing = super::bernstein_roots(&[0.1875, -0.3125, 0.1875], &mut || true).unwrap();
        assert_eq!(crossing, [0.25, 0.75]);
        assert!(super::bernstein_roots(&[1.0, -1.0], &mut || false).is_none());
    }

    #[test]
    fn a_leading_coefficient_inside_its_bound_states_no_root() {
        let roots = real_polynomial_roots(&[
            BoundedCoefficient::summed(-1.0, 1.0),
            BoundedCoefficient::summed(1.0, 1.0),
            BoundedCoefficient::summed(1.0e-17, 1.0),
        ]);
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].value, 1.0);
        assert_eq!(exact([6.0, -5.0, 1.0]), [2.0, 3.0]);
    }

    #[test]
    fn polynomial_root_isolation_retains_repeated_real_roots() {
        let roots = exact([-1.0, 3.5, -3.0, -0.5, 1.0]);
        assert_eq!(roots.len(), 3, "{roots:?}");
        for (actual, expected) in roots.iter().zip([-2.0, 0.5, 1.0]) {
            assert!((actual - expected).abs() < 1.0e-10, "{actual}");
        }
        assert_eq!(exact([-0.5, 1.0]), [0.5]);
        assert!(exact([3.0]).is_empty());

        // x^32 * (x + 2) * (x - 4) * (x + 1/2) * (x - 1/4). The roots lie
        // inside and outside [-1, 1], and the root at 0 has multiplicity 32.
        let mut wide = [0.0; 37];
        wide[32..].copy_from_slice(&[1.0, -1.75, -8.625, -1.75, 1.0]);
        let wide_roots = exact(wide);
        for expected in [-2.0, -0.5, 0.0, 0.25, 4.0] {
            assert!(
                wide_roots
                    .iter()
                    .any(|root| (root - expected).abs() < 1.0e-8),
                "{wide_roots:?} missing {expected}"
            );
        }
    }

    #[test]
    fn a_quadratic_of_far_apart_magnitudes_keeps_both_roots() {
        let roots = super::quadratic_roots(
            Coefficient::single(1.0e-200),
            Coefficient::single(0.0),
            Coefficient::single(-1.0e200),
        );
        assert_eq!(roots.as_slice(), [-1.0e200, 1.0e200]);
    }

    #[test]
    fn a_small_leading_coefficient_keeps_the_roots_that_it_states() {
        // (1e-30 t - 1) (t - 2) (t + 3)
        let roots = exact([6.0, -1.0, -1.0 - 6.0e-30, 1.0e-30]);
        for (actual, expected) in roots.iter().zip([-3.0, 2.0, 1.0e30]) {
            assert!((actual / expected - 1.0).abs() < 1.0e-12, "{roots:?}");
        }
        assert_eq!(roots.len(), 3, "{roots:?}");
    }
}
