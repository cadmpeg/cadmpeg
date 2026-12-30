// SPDX-License-Identifier: Apache-2.0
//! A place in metres.

use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::queries::joint_sides::ROTATION_TOLERANCE;
use cadmpeg_ir::transform::Transform;

use super::METRE;

/// A place: a rotation and then a translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// The translation, in metres.
    pub position: [f64; 3],
    /// The rotation as a unit quaternion, its real part first.
    pub rotation: [f64; 4],
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            rotation: [1.0, 0.0, 0.0, 0.0],
        }
    }
}

impl Pose {
    /// The place that `transform`, in millimetres, gives without its scale.
    pub(super) fn of(transform: Transform) -> Self {
        let position = transform.affine_rows().map(|row| row[3] * METRE);
        let turn = transform.scaled_rigid(ROTATION_TOLERANCE);
        Self {
            position,
            rotation: turn.map_or(Self::default().rotation, |(turn, _)| turn.quaternion()),
        }
    }

    /// The angles about the fixed axes x, y, and z that turn as `rotation`
    /// does, applied in this order.
    #[must_use]
    pub fn roll_pitch_yaw(&self) -> [f64; 3] {
        let [w, x, y, z] = self.rotation;
        let sine = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0);
        let cosine = (1.0 - sine * sine).sqrt();
        if cosine < ROTATION_TOLERANCE {
            // The turns about x and z are about one line.
            let yaw = -2.0 * sine.signum() * x.portable_atan2(w);
            return [0.0, sine.signum() * std::f64::consts::FRAC_PI_2, yaw];
        }
        [
            (2.0 * (w * x + y * z)).portable_atan2(1.0 - 2.0 * (x * x + y * y)),
            sine.portable_atan2(cosine),
            (2.0 * (w * z + x * y)).portable_atan2(1.0 - 2.0 * (y * y + z * z)),
        ]
    }
}

#[cfg(test)]
mod tests;
