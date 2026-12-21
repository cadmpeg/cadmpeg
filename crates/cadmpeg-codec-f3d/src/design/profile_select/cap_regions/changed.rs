// SPDX-License-Identifier: Apache-2.0
//! The regions of an Extrude by the parallel planes that its transition
//! changed.

use std::collections::HashSet;

use cadmpeg_core::CodecError;

use super::super::{ResolvedProfileSelection, ScopedExtrudeProfileResolution};
use super::compact::changed_outline;
use super::{
    changed_planes_with_gaps, has_required_entities, sample_regions, trimmed_selection,
    unique_state,
};
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::geometry::{atomic_sketch_regions, ProfileGeometryWork};
use crate::records::feature::extrude::DesignExtrudeOperation;

/// The regions over which the transition from `state_ids.1` to `state_ids.0`
/// changed the material of a plane parallel to the sketch.
///
/// A face that the transition only trimmed or extended holds the regions
/// outside the profile on both sides, so those regions stay unselected. On
/// each changed plane the outline of the changed part has to equal the outline
/// of the regions it covers. `None` for an Intersect, which changes the
/// regions outside its profile, when a changed plane has no such region set or
/// a face with no proven cap, or when a `named` curve does not bound the
/// selection.
pub(in crate::design::profile_select) fn changed_selection(
    sketch: &crate::design::sketches::Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    travel: &ExtrudeTravel,
    named: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    if travel.operation == DesignExtrudeOperation::Intersect {
        return Ok(None);
    }
    let Some((after, state)) = unique_state(resolution.histories, state_ids.0) else {
        return Ok(None);
    };
    let Some(transition) = state
        .transition
        .as_ref()
        .filter(|transition| transition.previous_state_id == Some(state_ids.1))
    else {
        return Ok(None);
    };
    let Some((before, _)) = unique_state(resolution.histories, state_ids.1) else {
        return Ok(None);
    };
    let tolerance = resolution.linear_tolerance;
    let Some((planes, gaps)) = changed_planes_with_gaps(
        sketch,
        (&*before, &*after),
        &transition.topology.faces,
        tolerance,
    ) else {
        return Ok(None);
    };
    if planes.is_empty() || !gaps.is_empty() {
        return Ok(None);
    }
    // The proof spends its own budget, so it takes no arrangement work from
    // the selections of later features.
    let work = ProfileGeometryWork::new();
    let scoped = ScopedExtrudeProfileResolution {
        profile_work: &work,
        ..resolution
    };
    let Some(regions) =
        atomic_sketch_regions(sketch, scoped.entities, tolerance, &work, scoped.ctx)?
    else {
        return Ok(None);
    };
    let Some(sampled) = sample_regions(&regions, tolerance, &work) else {
        return Ok(None);
    };
    let mut selected = HashSet::new();
    for plane in &planes {
        let covered: Vec<_> = sampled
            .iter()
            .enumerate()
            .filter(|(_, region)| {
                plane.before.iter().any(|cap| cap.contains(region.point))
                    != plane.after.iter().any(|cap| cap.contains(region.point))
            })
            .map(|(index, _)| index)
            .collect();
        if changed_outline(plane, &sampled, &covered, scoped, tolerance)?.is_none() {
            return Ok(None);
        }
        selected.extend(covered);
    }
    let mut selected: Vec<_> = selected.into_iter().collect();
    selected.sort_unstable();
    if selected.is_empty()
        || !has_required_entities(&sampled, &selected, named)
        || work.assumed_flags().into_iter().any(|assumed| assumed)
    {
        return Ok(None);
    }
    Ok(trimmed_selection(&sampled, &selected, tolerance))
}

#[cfg(test)]
mod tests;
