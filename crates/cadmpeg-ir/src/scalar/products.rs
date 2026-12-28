// SPDX-License-Identifier: Apache-2.0
//! Dot and cross products, squared distances, and unit vectors, that keep the finite range.

use super::{power_of_two_bound, sum, FiniteReal};
use crate::math::{power_of_two_product, Point3, Vector3};

impl Point3 {
    /// Squared Euclidean distance to another point (no square root).
    #[inline]
    pub fn distance_squared(self, other: Point3) -> f64 {
        let delta = [self.x - other.x, self.y - other.y, self.z - other.z];
        sum::finite_dot(delta, delta).map_or_else(
            |_| delta[0].powi(2) + delta[1].powi(2) + delta[2].powi(2),
            FiniteReal::get,
        )
    }
}

impl Vector3 {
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

#[cfg(test)]
mod tests;

#[cfg(test)]
mod h15c_tests {
    use crate::math::Vector3;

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
                    crate::scalar::FiniteVector3::new(v)
                        .and_then(crate::scalar::FiniteVector3::unit_nonzero)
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
