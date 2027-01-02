// SPDX-License-Identifier: Apache-2.0
//! Read the end of an Extrude from the end face that its stored step makes.
//!
//! An Extrude between two planes makes walls along its profile normal and end
//! faces across it. One new plane away from the profile plane, whose faces have
//! the area of the profile, is then the end. An inclined end plane alone shows no
//! end: it confirms a target that the recipe names.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::states::{
    effective_scope_previous_history_state_id, histories_of_scope,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, UnitVector3};
use cadmpeg_ir::topology::parallel::planes;

use super::outline::heights_along;
use super::{
    cap_profile_selection, parallel_plane, parallel_vectors, CapPlane, HistoricalTopologyIndex,
    ParallelPlane, PlaneFrame, Step, PARALLEL_CAP_SINE,
};
use crate::design::extrude_travel::{ExtrudeTravel, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::transition_check::{covers, same_area};
use crate::design::profile_select::{ExtrudeProfileResolution, ResolvedProfileSelection};
use crate::design::profiles::{PlanarProfileRef, ProfileRef, SketchProfileRegion};
use crate::design::sketches::Sketch;

/// The distance from the profile plane, along the normal of `sketch`, of the
/// one plane in which the stored step of `extrusion` shows its end. The step
/// starts in the profile plane, makes walls along the normal alone, and its end
/// faces have the area of the profile. A new body also shows this area in the
/// profile plane. `None` where the step shows another end or more than one.
pub(crate) fn height(
    extrusion: &Extrusion<'_>,
    sketch: &Sketch,
    resolution: &ExtrudeProfileResolution<'_>,
) -> Result<Option<FiniteReal>, CodecError> {
    let scope = extrusion.scope;
    let ProfileRef::Planar(profile) = &extrusion.profile else {
        return Ok(None);
    };
    let histories = histories_of_scope(
        resolution.scope_histories.of(&scope.id),
        resolution.histories,
    );
    let states = scope
        .history_state_id()
        .zip(effective_scope_previous_history_state_id(scope, histories));
    let (Some(profile), Some(states)) = (regions_of(profile, sketch), states) else {
        return Ok(None);
    };
    let work = ProfileGeometryWork::new();
    let scoped = ExtrudeProfileResolution {
        profile_work: &work,
        ..*resolution
    }
    .scoped(histories);
    let frame = PlaneFrame::of_sketch(sketch);
    let end = Step::of(histories, states)
        .and_then(|step| sole_end(&frame, &step, &extrusion.travel, scoped.linear_tolerance));
    let Some(end) = end else {
        return Ok(None);
    };
    let start = (extrusion.travel.operation == DesignExtrudeOperation::NewBody).then_some(0.0);
    for plane in start.into_iter().chain([end]) {
        let shown = cap_profile_selection(sketch, scoped, states, None, CapPlane::At(plane))?;
        let Some(ResolvedProfileSelection::Regions(shown)) = shown else {
            return Ok(None);
        };
        if !same_area(&profile, &shown, sketch, scoped) {
            return Ok(None);
        }
        for region in &shown {
            if covers(&profile, region, sketch, scoped)? != Some(true) {
                return Ok(None);
            }
        }
    }
    if work.assumed() != ProfileNotes::NONE {
        return Ok(None);
    }
    Ok(FiniteReal::new(end))
}

/// The one plane, across the travel of `extrusion` and apart from its profile
/// plane, that holds new planar faces of the stored step. These faces lie on
/// the side of the travel. The plane can be inclined to the profile plane.
/// `None` where several planes hold such faces, or where a new face does not
/// read.
pub(crate) fn plane(
    extrusion: &Extrusion<'_>,
    sketch: &Sketch,
    resolution: &ExtrudeProfileResolution<'_>,
) -> Option<(Point3, UnitVector3)> {
    let (scope, travel) = (extrusion.scope, &extrusion.travel);
    let (TravelStart::ProfilePlane, TravelSides::One(_)) = (&travel.start, &travel.sides) else {
        return None;
    };
    if travel.operation == DesignExtrudeOperation::Intersect {
        return None;
    }
    let ahead = travel.sign()?;
    let histories = histories_of_scope(
        resolution.scope_histories.of(&scope.id),
        resolution.histories,
    );
    let states = scope
        .history_state_id()
        .zip(effective_scope_previous_history_state_id(scope, histories))?;
    let step = Step::of(histories, states)?;
    let frame = PlaneFrame::of_sketch(sketch);
    let (normal, tolerance) = (frame.normal, resolution.linear_tolerance);
    let index = HistoricalTopologyIndex::new(&step.after);
    let base = normal.dot(frame.origin.vector_from(Point3::new(0.0, 0.0, 0.0)));
    let mut end: Option<(Point3, UnitVector3)> = None;
    for face in &step.transition.topology.faces.inserted {
        let surface = index.face_surface(*face).ok()??;
        let Some(held) = index.surface_plane(surface).ok()? else {
            continue;
        };
        let across = UnitVector3::normalized(held.normal)?;
        let is_wall = Vector3::from(across).dot(normal).abs() <= PARALLEL_CAP_SINE;
        let is_start =
            parallel_vectors(held.normal, normal) && frame.height(held.origin).abs() <= tolerance;
        if is_wall || is_start {
            continue;
        }
        let reach = heights_along(&index, *face, normal)?.map(|height| (height - base) * ahead);
        let (near, far) = (reach[0].min(reach[1]), reach[0].max(reach[1]));
        let here = (held.origin, across);
        let is_other = end.is_some_and(|end| {
            planes(end, here, PARALLEL_CAP_SINE)
                .is_none_or(|(_, distance)| distance.abs() > tolerance)
        });
        if near < -tolerance || far <= tolerance || is_other {
            return None;
        }
        end = Some(end.unwrap_or(here));
    }
    end
}

pub(super) fn regions_of(
    profile: &PlanarProfileRef,
    of: &Sketch,
) -> Option<Vec<SketchProfileRegion>> {
    match profile {
        PlanarProfileRef::SketchProfiles { sketch, profiles } if *sketch == of.id => profiles
            .as_slice()
            .iter()
            .map(|index| SketchProfileRegion::loops(*index, Vec::new()).ok())
            .collect(),
        PlanarProfileRef::SketchRegions { sketch, regions } if *sketch == of.id => {
            Some(regions.as_slice().to_vec())
        }
        _ => None,
    }
}

/// The height of the one plane away from the plane of `frame` that the new faces
/// of `step` lie in across its normal. Every other new face is a wall along the
/// normal, and together they reach from the plane of `frame` to this height, in
/// the direction of `travel`.
fn sole_end(
    frame: &PlaneFrame,
    step: &Step<'_>,
    travel: &ExtrudeTravel,
    tolerance: f64,
) -> Option<f64> {
    let (TravelStart::ProfilePlane, TravelSides::One(_)) = (&travel.start, &travel.sides) else {
        return None;
    };
    let adds = match travel.operation {
        DesignExtrudeOperation::NewBody | DesignExtrudeOperation::Join => true,
        DesignExtrudeOperation::Cut => false,
        DesignExtrudeOperation::Intersect => return None,
    };
    let ahead = travel.sign()?;
    let normal = frame.normal;
    let index = HistoricalTopologyIndex::new(&step.after);
    let base = normal.dot(frame.origin.vector_from(Point3::new(0.0, 0.0, 0.0)));
    let mut end: Option<f64> = None;
    let mut reach = [0.0_f64, 0.0_f64];
    for face in &step.transition.topology.faces.inserted {
        let [low, high] = heights_along(&index, *face, normal)?;
        reach = [reach[0].min(low - base), reach[1].max(high - base)];
        match parallel_plane(&index, *face, normal) {
            ParallelPlane::At(origin) => {
                let height = frame.height(origin);
                if height.abs() <= tolerance {
                    continue;
                }
                let outward = step.after.outward_normal(*face)?.dot(normal) * ahead;
                let leaves_step = if adds { outward > 0.0 } else { outward < 0.0 };
                let is_other = end.is_some_and(|end| (end - height).abs() > tolerance);
                if height * ahead <= 0.0 || !leaves_step || is_other {
                    return None;
                }
                end = Some(end.unwrap_or(height));
            }
            ParallelPlane::Elsewhere if is_wall(&index, *face, normal) => {}
            ParallelPlane::Elsewhere | ParallelPlane::Unreadable => return None,
        }
    }
    let end = end?;
    let held = [end.min(0.0), end.max(0.0)];
    let fits = reach
        .iter()
        .zip(held)
        .all(|(reached, held)| (reached - held).abs() <= tolerance);
    fits.then_some(end)
}

fn is_wall(index: &HistoricalTopologyIndex<'_>, face: i64, normal: Vector3) -> bool {
    let Ok(Some(surface)) = index.face_surface(face) else {
        return false;
    };
    if let Ok(Some(plane)) = index.surface_plane(surface) {
        return plane
            .normal
            .unit()
            .is_some_and(|across| across.dot(normal).abs() <= PARALLEL_CAP_SINE);
    }
    index
        .surface_cylinders
        .sole(surface)
        .is_some_and(|cylinder| parallel_vectors(cylinder.axis, normal))
}

#[cfg(test)]
pub(crate) mod tests;
