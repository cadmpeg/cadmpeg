// SPDX-License-Identifier: Apache-2.0
//! Small geometric value types shared by geometry and topology.
//!
//! These are plain data carriers (no invariants enforced at construction); the
//! validation pass is responsible for sanity checks such as "a direction is
//! non-degenerate" where the IR is expected to hold geometry.

use crate::math::portable::Portable;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub mod array;
pub(crate) mod natural_cubic;
/// Whole periods of angles and closed parameters.
#[doc(hidden)]
pub mod period;
/// Points held in a grid of cells.
#[doc(hidden)]
pub mod point_grid;
#[doc(hidden)]
pub mod portable;

/// Canonicalizes negative zero (`-0.0`) to positive zero (`+0.0`).
#[must_use]
pub fn normalize_zero(value: f64) -> f64 {
    value + 0.0
}

pub(crate) trait OneZeroFloat: Copy + Serialize {
    fn normalized_zero(self) -> Self;
}

impl OneZeroFloat for f64 {
    fn normalized_zero(self) -> Self {
        normalize_zero(self)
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

    /// Euclidean distance from `self` to the closed segment `start..=end`.
    /// Returns `None` when the segment's squared length is not positive and finite.
    #[must_use]
    pub fn segment_distance_if_nondegenerate(self, start: Point3, end: Point3) -> Option<f64> {
        let along = end.vector_from(start);
        let length = along.dot(along);
        if !(length > 0.0 && length.is_finite()) {
            return None;
        }
        let t = (self.vector_from(start).dot(along) / length).clamp(0.0, 1.0);
        Some(self.distance(start.translated(along, t)))
    }

    /// Euclidean distance from `self` to the closed segment `start..=end`.
    /// A degenerate segment returns the distance to `start`.
    #[must_use]
    pub fn segment_distance(self, start: Point3, end: Point3) -> f64 {
        self.segment_distance_if_nondegenerate(start, end)
            .unwrap_or_else(|| self.distance(start))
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

    /// Vector scaled by a factor.
    #[inline]
    #[must_use]
    pub fn scale(self, factor: f64) -> Vector3 {
        Vector3::new(self.x * factor, self.y * factor, self.z * factor)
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

/// The decimal of `number` with the fewest digits that `accepted` takes, and
/// `number` where it takes none with up to 17 digits.
pub fn shortest_decimal(number: f64, accepted: impl Fn(f64) -> bool) -> f64 {
    (0..17)
        .filter_map(|places| format!("{number:.places$e}").parse::<f64>().ok())
        .find(|decimal| accepted(*decimal))
        .unwrap_or(number)
}

#[cfg(test)]
mod tests;
