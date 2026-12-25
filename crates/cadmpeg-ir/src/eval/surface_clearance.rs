// SPDX-License-Identifier: Apache-2.0
//! Whether a NURBS surface stays clear of a point, settled without finding the
//! nearest point.

use cadmpeg_core::decode::WorkBudget;

use super::{
    rational_patch_distance_bounds_with_budget, rational_surface_residual_patches_near,
    split_rational_surface_patch,
};
use crate::geometry::nurbs::NurbsSurface;
use crate::math::portable::Portable;
use crate::math::Point3;

/// Whether every point of a finite NURBS surface lies at least `radius` from
/// `point`, or `None` where the work slice ends before that is settled.
///
/// The hull of a patch's control points bounds its distance from below, and
/// its corner control points lie on it. Both settle a radius that is not close
/// to the least distance within few subdivisions, also where
/// [`super::nurbs_surface_closest_parameter_with_budget`] runs out of work: the hull
/// bound of a patch oblique to the axes nears the least distance of a point
/// off it only at the resolution of the coordinates.
pub(crate) fn nurbs_surface_clears_point_with_budget(
    surface: &NurbsSurface,
    point: Point3,
    radius: f64,
    budget: &WorkBudget,
) -> Option<bool> {
    let mut patches: Vec<_> =
        rational_surface_residual_patches_near(surface, point, radius, budget)?
            .into_iter()
            .map(|patch| (patch, true))
            .collect();
    while let Some((patch, split_u)) = patches.pop() {
        let (lower_bound, _) = rational_patch_distance_bounds_with_budget(&patch, budget)?;
        if lower_bound >= radius {
            continue;
        }
        let last_row = patch.u_degree * (patch.v_degree + 1);
        for corner in [0, patch.v_degree, last_row, last_row + patch.v_degree] {
            let [x, y, z, weight] = *patch.controls.get(corner)?;
            let distance = (x / weight)
                .portable_hypot(y / weight)
                .portable_hypot(z / weight);
            if distance < radius {
                return Some(false);
            }
        }
        let halves = match split_rational_surface_patch(&patch, split_u, budget) {
            Some(halves) => halves,
            None => split_rational_surface_patch(&patch, !split_u, budget)?,
        };
        patches.extend(halves.map(|half| (half, !split_u)));
    }
    Some(true)
}
