// SPDX-License-Identifier: Apache-2.0
//! Turns about an axis, and the axis, angle and quaternion of a rotation.

use super::Transform;
use crate::math::portable::Portable;
use crate::math::sum::finite_dot;
use crate::math::{Point3, Vector3};
use crate::scalar::{Angle, FiniteReal};
use crate::units::{ProperRigidTransform, UnitVector3};

/// A turn about a direction, counterclockwise for a viewer whom the direction
/// points at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turn {
    /// The direction, of unit length to rounding.
    axis: Vector3,
    sine: f64,
    cosine: f64,
}

impl Turn {
    /// The turn by `angle` radians about `axis`.
    ///
    /// The admission of `axis` holds its length within `1e-9` of one. The
    /// turn scales it to unit length, so a turned vector keeps its length to
    /// rounding.
    #[must_use]
    pub fn new(axis: UnitVector3, angle: f64) -> Self {
        let axis = *axis.as_raw();
        let (sine, cosine) = angle.portable_sin_cos();
        Self {
            axis: axis.scale(1.0 / axis.norm()),
            sine,
            cosine,
        }
    }

    /// The axis, of unit length to rounding.
    #[must_use]
    pub const fn axis(self) -> Vector3 {
        self.axis
    }

    /// `vector` turned about the axis. A component outside the finite range
    /// is not finite.
    #[must_use]
    pub fn vector(self, vector: Vector3) -> Vector3 {
        let across = self.axis.cross(vector);
        let factors = [
            self.cosine,
            self.sine,
            self.axis.dot(vector) * (1.0 - self.cosine),
        ];
        let component = |vector: f64, across: f64, axis: f64| {
            finite_dot(factors, [vector, across, axis]).map_or_else(|plain| plain, FiniteReal::get)
        };
        Vector3::new(
            component(vector.x, across.x, self.axis.x),
            component(vector.y, across.y, self.axis.y),
            component(vector.z, across.z, self.axis.z),
        )
    }

    /// `point` turned about the line through `origin` along the axis.
    #[must_use]
    pub fn point(self, origin: Point3, point: Point3) -> Point3 {
        origin + self.vector(point.vector_from(origin))
    }

    /// The turn about the line through `origin` along the axis, as a
    /// transform. It is absent where the angle or a coefficient is not finite.
    #[must_use]
    pub fn transform(self, origin: Point3) -> Option<ProperRigidTransform> {
        let axis = [self.axis.x, self.axis.y, self.axis.z];
        let across = [
            [0.0, -self.axis.z, self.axis.y],
            [self.axis.z, 0.0, -self.axis.x],
            [-self.axis.y, self.axis.x, 0.0],
        ];
        let center = [origin.x, origin.y, origin.z];
        let mut rows = [[0.0; 4]; 3];
        for (row, values) in rows.iter_mut().enumerate() {
            let [x, y, z] = std::array::from_fn(|column| {
                let along = if row == column { self.cosine } else { 0.0 };
                along
                    + self.sine * across[row][column]
                    + (1.0 - self.cosine) * axis[row] * axis[column]
            });
            let shift = finite_dot(
                [1.0, -x, -y, -z],
                [center[row], origin.x, origin.y, origin.z],
            );
            *values = [x, y, z, shift.ok()?.get()];
        }
        ProperRigidTransform::new(Transform::affine(rows)?)
    }
}

impl ProperRigidTransform {
    /// The rotation as the unit quaternion `[w, x, y, z]`, real part first.
    ///
    /// The real part is positive where the rotation is less than a third of a
    /// turn. Otherwise the largest imaginary component is positive.
    #[must_use]
    pub fn quaternion(&self) -> [f64; 4] {
        let rows = self.affine_rows();
        let trace = rows[0][0] + rows[1][1] + rows[2][2];
        // Each branch divides by a component of at least one half.
        let mut quaternion = [0.0; 4];
        if trace > 0.0 {
            let divisor = (trace + 1.0).sqrt() * 2.0;
            quaternion = [
                0.25 * divisor,
                (rows[2][1] - rows[1][2]) / divisor,
                (rows[0][2] - rows[2][0]) / divisor,
                (rows[1][0] - rows[0][1]) / divisor,
            ];
        } else {
            let largest = if rows[0][0] > rows[1][1] && rows[0][0] > rows[2][2] {
                0
            } else if rows[1][1] > rows[2][2] {
                1
            } else {
                2
            };
            let next = (largest + 1) % 3;
            let last = (largest + 2) % 3;
            let divisor =
                (1.0 + rows[largest][largest] - rows[next][next] - rows[last][last]).sqrt() * 2.0;
            quaternion[0] = (rows[last][next] - rows[next][last]) / divisor;
            quaternion[1 + largest] = 0.25 * divisor;
            quaternion[1 + next] = (rows[next][largest] + rows[largest][next]) / divisor;
            quaternion[1 + last] = (rows[last][largest] + rows[largest][last]) / divisor;
        }
        let norm = quaternion
            .iter()
            .map(|value| value * value)
            .sum::<f64>()
            .sqrt();
        quaternion.map(|value| value / norm)
    }

    /// The rotation of the quaternion `[w, x, y, z]`, real part first, with no
    /// translation. The quaternion need not be a unit one. It is absent where
    /// a component is not finite or all are zero.
    #[must_use]
    pub fn from_quaternion(quaternion: [f64; 4]) -> Option<Self> {
        let largest = quaternion
            .iter()
            .fold(0.0_f64, |largest, value| largest.max(value.abs()));
        let exponent = crate::math::power_of_two_bound(largest)?;
        let quaternion =
            quaternion.map(|value| crate::math::power_of_two_product(value, -exponent));
        let norm = quaternion
            .iter()
            .map(|value| value * value)
            .sum::<f64>()
            .sqrt();
        let [w, x, y, z] = quaternion.map(|value| value / norm);
        Self::new(Transform::affine([
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - w * z),
                2.0 * (x * z + w * y),
                0.0,
            ],
            [
                2.0 * (x * y + w * z),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - w * x),
                0.0,
            ],
            [
                2.0 * (x * z - w * y),
                2.0 * (y * z + w * x),
                1.0 - 2.0 * (x * x + y * y),
                0.0,
            ],
        ])?)
    }

    /// The axis and the angle, above zero and at most a half turn, of the
    /// rotation. It is absent where the matrix states no turn: an angle of at
    /// most `1e-14` is the rounding of its coefficients.
    ///
    /// The two axes of a half turn state the same rotation. The one whose
    /// largest component is positive is returned, also where rounding makes
    /// the angle about it larger than a half turn.
    #[must_use]
    pub fn axis_angle(&self) -> Option<(UnitVector3, Angle)> {
        const NO_TURN: f64 = 1.0e-14;
        let [w, x, y, z] = self.quaternion();
        let (cosine, axis) = if w < -NO_TURN {
            (-w, Vector3::new(-x, -y, -z))
        } else {
            (w.max(0.0), Vector3::new(x, y, z))
        };
        let angle = 2.0 * axis.norm().portable_atan2(cosine);
        if angle <= NO_TURN {
            return None;
        }
        Some((UnitVector3::normalized(axis)?, Angle::new(angle)?))
    }
}

#[cfg(test)]
mod tests;
