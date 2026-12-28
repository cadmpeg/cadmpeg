// SPDX-License-Identifier: Apache-2.0
//! Small geometric value types shared by geometry and topology.
//!
//! These are plain data carriers (no invariants enforced at construction); the
//! validation pass is responsible for sanity checks such as "a direction is
//! non-degenerate" where the IR is expected to hold geometry.

use crate::math::portable::Portable;
use crate::scalar::FiniteReal;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub mod array;
/// The least value of a function of one parameter.
#[doc(hidden)]
pub mod minimum;
pub(crate) mod natural_cubic;
/// Whole periods of angles and closed parameters.
#[doc(hidden)]
pub mod period;
/// Scaled planar intersections and exact orientation signs.
#[doc(hidden)]
pub mod planar;
/// Points held in a grid of cells.
#[doc(hidden)]
pub mod point_grid;
/// The plane through a set of points.
#[doc(hidden)]
pub mod point_plane;
#[doc(hidden)]
pub mod portable;

/// Scaled least-squares solvers.
#[doc(hidden)]
pub mod solve;
#[doc(hidden)]
pub mod sum;

pub(crate) trait OneZeroFloat: Copy + Serialize {
    fn normalized_zero(self) -> Self;
}

impl OneZeroFloat for f64 {
    fn normalized_zero(self) -> Self {
        self + 0.0
    }
}

impl OneZeroFloat for f32 {
    fn normalized_zero(self) -> Self {
        self + 0.0
    }
}

/// Writes a float, negative zero as zero: a number has one zero (§2.5).
pub(crate) fn serialize_one_zero<T: OneZeroFloat, S: serde::Serializer>(
    value: &T,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    value.normalized_zero().serialize(serializer)
}

/// A point in 3D model space, in the document's length unit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
pub struct Point3 {
    /// X coordinate.
    #[serde(serialize_with = "serialize_one_zero")]
    pub x: f64,
    /// Y coordinate.
    #[serde(serialize_with = "serialize_one_zero")]
    pub y: f64,
    /// Z coordinate.
    #[serde(serialize_with = "serialize_one_zero")]
    pub z: f64,
}

impl From<[f64; 3]> for Point3 {
    fn from([x, y, z]: [f64; 3]) -> Self {
        Point3::new(x, y, z)
    }
}

impl From<Point3> for [f64; 3] {
    fn from(point: Point3) -> Self {
        [point.x, point.y, point.z]
    }
}

impl Point3 {
    /// Construct a point.
    #[inline]
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Point3 { x, y, z }
    }

    /// Whether every coordinate is finite.
    #[inline]
    pub const fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    /// Euclidean distance to another point.
    #[inline]
    pub fn distance(self, other: Point3) -> f64 {
        (self.x - other.x)
            .portable_hypot(self.y - other.y)
            .portable_hypot(self.z - other.z)
    }

    /// Squared Euclidean distance to another point (no square root).
    #[inline]
    pub fn distance_squared(self, other: Point3) -> f64 {
        let delta = [self.x - other.x, self.y - other.y, self.z - other.z];
        sum::finite_dot(delta, delta).map_or_else(
            |_| delta[0].powi(2) + delta[1].powi(2) + delta[2].powi(2),
            FiniteReal::get,
        )
    }

    /// Displacement from `origin` to `self`, i.e. `self - origin`.
    #[inline]
    pub fn vector_from(self, origin: Point3) -> Vector3 {
        Vector3::new(self.x - origin.x, self.y - origin.y, self.z - origin.z)
    }

    /// Point translated by `scale * vector`.
    #[inline]
    #[must_use]
    pub fn translated(self, vector: Vector3, scale: f64) -> Point3 {
        Point3::new(
            scale.mul_add(vector.x, self.x),
            scale.mul_add(vector.y, self.y),
            scale.mul_add(vector.z, self.z),
        )
    }
}

/// A 3D vector. Depending on context this may be a direction (often but not
/// always unit length) or a length-bearing displacement.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
pub struct Vector3 {
    /// X component.
    #[serde(serialize_with = "serialize_one_zero")]
    pub x: f64,
    /// Y component.
    #[serde(serialize_with = "serialize_one_zero")]
    pub y: f64,
    /// Z component.
    #[serde(serialize_with = "serialize_one_zero")]
    pub z: f64,
}

impl From<[f64; 3]> for Vector3 {
    fn from([x, y, z]: [f64; 3]) -> Self {
        Vector3::new(x, y, z)
    }
}

impl From<Vector3> for [f64; 3] {
    fn from(vector: Vector3) -> Self {
        [vector.x, vector.y, vector.z]
    }
}

impl Vector3 {
    /// Construct a vector.
    #[inline]
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Vector3 { x, y, z }
    }

    /// Whether every component is finite.
    #[inline]
    pub const fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    /// Euclidean length.
    #[inline]
    pub fn norm(&self) -> f64 {
        self.x.portable_hypot(self.y).portable_hypot(self.z)
    }

    /// Dot product with another vector.
    #[inline]
    pub fn dot(self, other: Vector3) -> f64 {
        sum::plain_dot([self.x, self.y, self.z], [other.x, other.y, other.z])
            .map_or_else(|| self.exact_dot(other), FiniteReal::get)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exact_dot(self, other: Vector3) -> f64 {
        sum::finite_dot([self.x, self.y, self.z], [other.x, other.y, other.z])
            .map_or_else(|plain| plain, FiniteReal::get)
    }

    /// Cross product with another vector.
    #[inline]
    #[must_use]
    pub fn cross(self, other: Vector3) -> Vector3 {
        Vector3::new(
            cross_component(self.y, self.z, other.z, other.y),
            cross_component(self.z, self.x, other.x, other.z),
            cross_component(self.x, self.y, other.y, other.x),
        )
    }

    /// Vector scaled by a factor.
    #[inline]
    #[must_use]
    pub fn scale(self, factor: f64) -> Vector3 {
        Vector3::new(self.x * factor, self.y * factor, self.z * factor)
    }

    /// Unit vector in the same direction, or `None` when a component is
    /// non-finite or the length is within [`f64::EPSILON`] of zero.
    #[must_use]
    pub fn unit(self) -> Option<Vector3> {
        if !self.is_finite() {
            return None;
        }
        let largest = self.x.abs().max(self.y.abs()).max(self.z.abs());
        // `sqrt(3) * 0.5 * ε < ε`, so no vector with `largest <= 0.5ε` passes.
        if largest <= 0.5 * f64::EPSILON {
            return None;
        }
        let exponent = power_of_two_bound(largest)?;
        let cx = power_of_two_product(self.x, -exponent);
        let cy = power_of_two_product(self.y, -exponent);
        let cz = power_of_two_product(self.z, -exponent);
        let length = Vector3::new(cx, cy, cz).norm();
        if largest <= 2.0 * f64::EPSILON && power_of_two_product(length, exponent) <= f64::EPSILON {
            return None;
        }
        let component = |value: f64, chart: f64| {
            if chart.abs() < f64::MIN_POSITIVE {
                if let (Some(value), Some(len)) = (
                    crate::scalar::NonZeroReal::new(value),
                    crate::scalar::NonZeroReal::new(length),
                ) {
                    return sum::ScaledValue::of_nonzero(value)
                        .quotient_shifted_product(sum::ScaledValue::of_nonzero(len), -exponent);
                }
            }
            chart / length
        };
        Some(Vector3::new(
            component(self.x, cx),
            component(self.y, cy),
            component(self.z, cz),
        ))
    }
}

#[cold]
#[inline(never)]
fn exact_cross_component(a: f64, b: f64, c: f64, d: f64) -> f64 {
    sum::finite_dot([a, -b], [c, d]).map_or_else(|plain| plain, FiniteReal::get)
}

#[inline]
fn cross_component(a: f64, b: f64, c: f64, d: f64) -> f64 {
    match plain_cross_component(a, b, c, d) {
        Some(value) => value,
        None => exact_cross_component(a, b, c, d),
    }
}

#[inline]
fn plain_cross_component(a: f64, b: f64, c: f64, d: f64) -> Option<f64> {
    let left = a * c;
    let right = -b * d;
    if left == 0.0 && (a == 0.0 || c == 0.0) {
        return if right == 0.0 {
            (b == 0.0 || d == 0.0).then_some(0.0)
        } else {
            (right.abs() >= f64::MIN_POSITIVE && right.is_finite()).then_some(right)
        };
    }
    if right == 0.0 && (b == 0.0 || d == 0.0) {
        return (left.abs() >= f64::MIN_POSITIVE && left.is_finite()).then_some(left);
    }
    let sum = 0.0 + left + right;
    let abs_l = left.abs();
    let abs_r = right.abs();
    let scale = abs_l.max(abs_r);
    if abs_l >= f64::MIN_POSITIVE && abs_r >= f64::MIN_POSITIVE {
        (sum.is_finite() && sum.abs() >= scale * f64::EPSILON).then_some(sum)
    } else {
        let rounded = (abs_l < f64::MIN_POSITIVE && a != 0.0 && c != 0.0)
            || (abs_r < f64::MIN_POSITIVE && b != 0.0 && d != 0.0);
        (!rounded && sum.is_finite() && sum.abs() >= scale * f64::EPSILON).then_some(sum)
    }
}

impl std::ops::Add<Vector3> for Point3 {
    type Output = Point3;

    fn add(self, offset: Vector3) -> Point3 {
        Point3::new(self.x + offset.x, self.y + offset.y, self.z + offset.z)
    }
}

impl std::ops::Add for Vector3 {
    type Output = Vector3;

    fn add(self, other: Vector3) -> Vector3 {
        Vector3::new(self.x + other.x, self.y + other.y, self.z + other.z)
    }
}

impl std::ops::Sub for Vector3 {
    type Output = Vector3;

    fn sub(self, other: Vector3) -> Vector3 {
        Vector3::new(self.x - other.x, self.y - other.y, self.z - other.z)
    }
}

/// A point in 2D surface parameter (u, v) space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
pub struct Point2 {
    /// U parameter.
    #[serde(serialize_with = "serialize_one_zero")]
    pub u: f64,
    /// V parameter.
    #[serde(serialize_with = "serialize_one_zero")]
    pub v: f64,
}

impl From<[f64; 2]> for Point2 {
    fn from([u, v]: [f64; 2]) -> Self {
        Self { u, v }
    }
}

impl From<Point2> for [f64; 2] {
    fn from(point: Point2) -> Self {
        [point.u, point.v]
    }
}

impl Point2 {
    /// Construct a 2D parameter point.
    pub fn new(u: f64, v: f64) -> Self {
        Point2 { u, v }
    }

    /// Whether every coordinate is finite.
    pub const fn is_finite(&self) -> bool {
        self.u.is_finite() && self.v.is_finite()
    }
}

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

pub(crate) fn power_of_two_product(mut value: f64, mut exponent: i32) -> f64 {
    while exponent > 1023 {
        value *= 2.0_f64.powi(1023);
        if !value.is_finite() {
            return value;
        }
        exponent -= 1023;
    }
    while exponent < -1022 {
        value *= 2.0_f64.powi(-969);
        if value == 0.0 {
            break;
        }
        exponent += 969;
    }
    value * normal_power_of_two(exponent).unwrap_or_else(|| power_of_two_by_powi(exponent))
}

#[cold]
#[inline(never)]
fn power_of_two_by_powi(exponent: i32) -> f64 {
    2.0_f64.powi(exponent)
}

/// `2^exponent` for a normal binary64 exponent, `-1022..=1023`, formed from
/// its exponent field; none outside that range. Every such power of two is
/// exact, so it is the value `powi` reaches by repeated exact multiplication.
pub(crate) fn normal_power_of_two(exponent: i32) -> Option<f64> {
    let field = u64::try_from(exponent.checked_add(1023)?).ok()?;
    (1..=2046)
        .contains(&field)
        .then(|| f64::from_bits(field << 52))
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

/// The decimal of `number` with the fewest digits that `accepted` takes, and
/// `number` where it takes none with up to 17 digits.
pub fn shortest_decimal(number: f64, accepted: impl Fn(f64) -> bool) -> f64 {
    (0..17)
        .filter_map(|places| format!("{number:.places$e}").parse::<f64>().ok())
        .find(|decimal| accepted(*decimal))
        .unwrap_or(number)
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
        relative.rem_euclid(period)
    } else {
        (parameter.rem_euclid(period) - start.rem_euclid(period)).rem_euclid(period)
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

#[cfg(test)]
mod h15c_tests {
    use super::Vector3;

    #[test]
    fn vector3_unit_single_norm_matches_reference_near_epsilon() {
        let eps = f64::EPSILON;
        let samples = [
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(0.5 * eps, 0.0, 0.0),
            Vector3::new(0.5 * eps, 0.5 * eps, 0.5 * eps),
            Vector3::new(0.6 * eps, 0.6 * eps, 0.6 * eps),
            Vector3::new(eps, 0.0, 0.0),
            Vector3::new(eps.next_up(), 0.0, 0.0),
            Vector3::new(1.5 * eps, -0.8 * eps, 0.2 * eps),
            Vector3::new(2.0 * eps, 0.0, 0.0),
            Vector3::new(2.0 * eps.next_up(), 0.0, 0.0),
            Vector3::new(f64::MIN_POSITIVE, 0.0, 0.0),
            Vector3::new(f64::from_bits(1), 0.0, 0.0),
            Vector3::new(1.0e200, -1.0e200, 1.0e200),
            Vector3::new(3.0, -4.0, 12.0),
            Vector3::new(f64::NAN, 1.0, 0.0),
            Vector3::new(f64::INFINITY, 1.0, 0.0),
        ];
        for v in samples {
            let reference = if v.is_finite() {
                let largest = v.x.abs().max(v.y.abs()).max(v.z.abs());
                if largest <= 2.0 * eps && v.norm() <= eps {
                    None
                } else {
                    crate::units::FiniteVector3::new(v)
                        .and_then(crate::units::FiniteVector3::unit_nonzero)
                }
            } else {
                None
            };
            let got = v.unit();
            assert_eq!(
                got.map(|u| [u.x.to_bits(), u.y.to_bits(), u.z.to_bits()]),
                reference.map(|u| [u.x.to_bits(), u.y.to_bits(), u.z.to_bits()]),
                "Vector3::unit mismatch for {v:?}"
            );
        }
    }
}
