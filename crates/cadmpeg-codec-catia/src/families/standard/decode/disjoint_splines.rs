// SPDX-License-Identifier: Apache-2.0
//! Spline surfaces that lie outside the stored bounds of their faces.

use super::STANDARD_FACE_BOUNDS_TOLERANCE;
use crate::families::standard::records::StandardFaceBounds;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::pole_box::PoleBox;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use std::collections::HashMap;

/// Withholds each spline surface whose control points and the stored bounds of
/// every face on it have no common point, and returns the number of them.
pub(super) fn withhold_disjoint_spline_surfaces(
    ir: &mut CadIr,
    face_bounds: &[Option<StandardFaceBounds>],
) -> usize {
    let mut bounds_by_surface = HashMap::<&str, Vec<Option<StandardFaceBounds>>>::new();
    for face in &ir.geometry.faces {
        let bounds = face
            .id
            .as_str()
            .strip_prefix("catia:standard:face#")
            .and_then(|ordinal| ordinal.parse::<usize>().ok())
            .and_then(|ordinal| face_bounds.get(ordinal).copied().flatten());
        bounds_by_surface
            .entry(face.surface.as_str())
            .or_default()
            .push(bounds);
    }
    let mut withheld = 0;
    for surface in &mut ir.geometry.surfaces {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &surface.geometry else {
            continue;
        };
        let (Some(control), Some(faces)) = (
            PoleBox::of_surface(nurbs),
            bounds_by_surface.get(surface.id.as_str()),
        ) else {
            continue;
        };
        let disjoint = |bounds: &Option<StandardFaceBounds>| {
            bounds.is_some_and(|bounds| standard_bounds_are_disjoint(control.bounds(), bounds))
        };
        if faces.iter().all(disjoint) {
            surface.geometry =
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
            withheld += 1;
        }
    }
    withheld
}

fn standard_bounds_are_disjoint(control: [[f64; 2]; 3], bounds: StandardFaceBounds) -> bool {
    control.iter().enumerate().any(|(axis, [low, high])| {
        let center = bounds.aabb_center[axis].get();
        let reach = bounds.aabb_half_extents[axis].get() + STANDARD_FACE_BOUNDS_TOLERANCE;
        center + reach < *low || center - reach > *high
    })
}

#[cfg(test)]
mod tests {
    use super::standard_bounds_are_disjoint;
    use crate::families::standard::records::StandardFaceBounds;

    fn bounds(center: [f64; 3], half_extents: [f64; 3], radius: f64) -> StandardFaceBounds {
        let finite = crate::test_support::test_b5::finite;
        let length = crate::test_support::test_b5::nonnegative_length;
        StandardFaceBounds {
            aabb_center: center.map(finite),
            aabb_half_extents: half_extents.map(length),
            sphere_center: center.map(finite),
            sphere_radius: length(radius),
        }
    }

    #[test]
    fn control_points_apart_from_the_stored_face_bounds_are_disjoint() {
        let control = [[0.0, 2.0], [0.0, 2.0], [0.0, 1.0]];
        let disjoint =
            |center| standard_bounds_are_disjoint(control, bounds(center, [1.0, 1.0, 0.5], 2.0));
        assert!(!disjoint([1.0, 1.0, 0.5]));
        assert!(!disjoint([3.0, 1.0, 0.5]));
        assert!(disjoint([3.01, 1.0, 0.5]));
        assert!(disjoint([1.0, -1.01, 0.5]));
    }
}
