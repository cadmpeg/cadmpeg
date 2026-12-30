// SPDX-License-Identifier: Apache-2.0
//! Right-handed frames and rigid motions for CSG primitives.

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::reference::ReferenceRule;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Frame {
    pub(super) origin: Point3,
    pub(super) x: Vector3,
    pub(super) y: Vector3,
    pub(super) z: Vector3,
}

impl Frame {
    pub(super) fn from_placement(
        (origin, axis, reference): (FinitePoint3, UnitVector3, UnitVector3),
    ) -> Self {
        let z = *axis.as_raw();
        let x = *reference.as_raw();
        Self {
            origin: origin.get(),
            x,
            y: z.cross(x),
            z,
        }
    }

    pub(super) fn about(origin: Point3, axis: Vector3) -> Option<Self> {
        let axis = UnitVector3::normalized(axis)?;
        let z = *axis.as_raw();
        let x = *ReferenceRule::STEP_CSG.direction(axis).as_raw();
        Some(Self {
            origin,
            x,
            y: z.cross(x),
            z,
        })
    }

    pub(super) fn point(&self, x: f64, y: f64, z: f64) -> Point3 {
        self.origin
            .translated(self.x, x)
            .translated(self.y, y)
            .translated(self.z, z)
    }

    pub(super) fn shifted(&self, distance: f64) -> Self {
        Self {
            origin: self.origin.translated(self.z, distance),
            ..*self
        }
    }
}

pub(super) fn unit(vector: Vector3) -> Option<Vector3> {
    vector.unit().filter(Vector3::is_finite)
}

/// `point` turned by `angle` radians about the line through `center` along
/// the unit vector `axis`, counterclockwise about `axis`.
pub(super) fn rotate_about(point: Point3, center: Point3, axis: Vector3, angle: f64) -> Point3 {
    center.translated(turn(point.vector_from(center), axis, angle), 1.0)
}

/// `vector` turned by `angle` radians counterclockwise about the unit vector
/// `axis` (Rodrigues' rotation formula).
pub(super) fn turn(vector: Vector3, axis: Vector3, angle: f64) -> Vector3 {
    let (sin, cos) = angle.sin_cos();
    let cross = axis.cross(vector);
    let along = axis.dot(vector) * (1.0 - cos);
    Vector3::new(
        vector.x * cos + cross.x * sin + axis.x * along,
        vector.y * cos + cross.y * sin + axis.y * along,
        vector.z * cos + cross.z * sin + axis.z * along,
    )
}
