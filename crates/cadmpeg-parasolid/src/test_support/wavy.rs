// SPDX-License-Identifier: Apache-2.0
//! A curve and a surface that turn often enough to make a bounded search prune.

#[cfg(test)]
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::math::Point3;

#[cfg(test)]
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

/// A cubic surface over a 6 by 6 grid with three knot spans per axis.
///
/// # Panics
///
/// Panics if `weights` does not match the grid.
#[must_use]
pub fn wavy_surface(weights: Option<Vec<Vec<f64>>>) -> NurbsSurface {
    let knots = || vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0, 3.0];
    let rows = (0..6)
        .map(|u| {
            (0..6)
                .map(|v| {
                    let exact = |index| {
                        cadmpeg_core::convert::f64_from_index(index).expect("small index is exact")
                    };
                    let (u, v) = (exact(u), exact(v));
                    Point3::new(3.1 * u, 2.7 * v, 2.2 * (0.9 * u).sin() * (0.7 * v).cos())
                })
                .collect()
        })
        .collect();
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, knots(), false),
        NurbsSurfaceAxis::new(3, knots(), false),
        NurbsSurfaceLanes::new(rows, weights),
        false,
    )
    .expect("valid test NURBS surface")
}
