// SPDX-License-Identifier: Apache-2.0
//! The centimetre length unit of the stored model.

use cadmpeg_ir::math::Point3;

pub(crate) const MM_PER_CM: f64 = 10.0;

/// The point in millimetres of stored centimetre coordinates.
pub(crate) fn point_mm(stored: &[impl Copy + Into<f64>; 3]) -> Point3 {
    let [x, y, z] = stored.map(|value| value.into() * MM_PER_CM);
    Point3::new(x, y, z)
}
