// SPDX-License-Identifier: Apache-2.0
//! Spline surfaces that lie outside the stored bounds of their faces.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::face_carriers::StatedBounds;
use super::STANDARD_FACE_BOUNDS_TOLERANCE;
use crate::families::standard::records::StandardFaceBounds;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::pole_box::PoleBox;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use std::collections::HashMap;

pub(super) fn withhold_disjoint_spline_surfaces(
    ir: &mut CadIr,
    face_bounds: &StatedBounds<'_>,
) -> usize {
    let mut bounds_by_surface = HashMap::<&str, Vec<Option<StandardFaceBounds>>>::new();
    for face in &ir.geometry.faces {
        bounds_by_surface
            .entry(face.surface.as_str())
            .or_default()
            .push(face_bounds.of(face));
    }
    ir.geometry
        .surfaces
        .iter_mut()
        .filter_map(|surface| {
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &surface.geometry
            else {
                return None;
            };
            let (Some(control), Some(faces)) = (
                PoleBox::of_surface(nurbs),
                bounds_by_surface.get(surface.id.as_str()),
            ) else {
                return None;
            };
            let disjoint = |bounds: &Option<StandardFaceBounds>| {
                bounds.is_some_and(|bounds| standard_bounds_are_disjoint(control.bounds(), bounds))
            };
            faces.iter().all(disjoint).then(|| {
                surface.geometry =
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
            })
        })
        .count()
}

fn standard_bounds_are_disjoint(control: [[f64; 2]; 3], bounds: StandardFaceBounds) -> bool {
    control.iter().enumerate().any(|(axis, [low, high])| {
        let center = bounds.aabb_center[axis].get();
        let reach = bounds.aabb_half_extents[axis].get() + STANDARD_FACE_BOUNDS_TOLERANCE;
        center + reach < *low || center - reach > *high
    })
}
