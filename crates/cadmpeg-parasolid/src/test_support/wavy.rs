// SPDX-License-Identifier: Apache-2.0
//! A curve that turns often enough to make a bounded inverse search prune.

use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::Point3;

/// A cubic over seven poles that wind about the x axis, with `weights`.
pub(crate) fn wavy_curve(weights: Option<Vec<f64>>) -> NurbsCurve {
    let poles = (0..7_u32)
        .map(|index| {
            let t = f64::from(index);
            Point3::new(10.0 * t, 15.0 * (1.3 * t).sin(), 4.0 * (0.7 * t).cos())
        })
        .collect();
    NurbsCurve::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0, 4.0, 4.0],
        poles,
        weights,
        false,
    )
    .expect("valid test NURBS curve")
}
