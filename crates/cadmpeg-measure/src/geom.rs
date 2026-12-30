// SPDX-License-Identifier: Apache-2.0
//! Small vector helpers over the IR's raw point and vector lanes.

use cadmpeg_ir::math::{Point3, Vector3};

pub(crate) use cadmpeg_ir::math::Aabb3 as Aabb;

#[inline]
pub(crate) fn offset(point: Point3, vector: Vector3) -> Point3 {
    Point3::new(point.x + vector.x, point.y + vector.y, point.z + vector.z)
}

#[inline]
pub(crate) fn combine(terms: &[(f64, Vector3)]) -> Vector3 {
    terms
        .iter()
        .fold(Vector3::new(0.0, 0.0, 0.0), |sum, (scale, vector)| {
            sum + vector.scale(*scale)
        })
}

#[inline]
pub(crate) const fn coordinate(point: Point3, axis: usize) -> f64 {
    match axis {
        0 => point.x,
        1 => point.y,
        _ => point.z,
    }
}
