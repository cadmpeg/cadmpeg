// SPDX-License-Identifier: Apache-2.0
//! Certify the two end sections and changed faces of a two-sided blind Join.

use super::super::{
    changed_planes, face_cap, face_is_unchanged, parallel_plane, sample_regions,
    HistoricalTopologyIndex, ParallelPlane, PlaneFrame, PlaneSides, Step,
};
use super::{changed_outline, deleted_sides, inserted_sides_agree};
use crate::design::extrude_travel::{ExtrudeTravel, TravelSides, TravelStart};
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::geometry::{atomic_sketch_regions, ProfileGeometryWork};
use crate::design::profile_select::{ResolvedProfileSelection, ScopedExtrudeProfileResolution};
use crate::design::profiles::PlanarProfileRef;
use crate::design::sketches::Sketch;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;

fn travel(sweep: &ExtrudeTravel, planes: &[PlaneSides], tolerance: f64) -> Option<(f64, f64)> {
    if !matches!(
        sweep.operation,
        DesignExtrudeOperation::Join | DesignExtrudeOperation::NewBody
    ) {
        return None;
    }
    let on_planes = |(low, high): &(f64, f64)| {
        high - low > tolerance
            && [low, high].into_iter().all(|height| {
                planes
                    .iter()
                    .any(|plane| (plane.offset - height).abs() <= tolerance)
            })
    };
    if matches!(sweep.start, TravelStart::Offset(_)) {
        return super::extent_interval(sweep).filter(on_planes);
    }
    let TravelSides::Two(first, second) = &sweep.sides else {
        return None;
    };
    if first.blind()? <= 0.0 || second.blind()? <= 0.0 {
        return None;
    }
    let [first, second] = sweep.heights()?;
    let mut matching = [second, -second]
        .into_iter()
        .map(|second| (first.min(second), first.max(second)))
        .filter(on_planes);
    let interval = matching.next()?;
    matching.next().is_none().then_some(interval)
}

pub(super) fn added_candidate(
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    sweep: &ExtrudeTravel,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(step) = Step::of(resolution.histories, state_ids) else {
        return Ok(None);
    };
    let Some(before) = step.before() else {
        return Ok(None);
    };
    let (before, after, transition) = (&*before, &*step.after, step.transition);
    let frame = PlaneFrame::of_sketch(sketch);
    let mut faces = transition.topology.faces.clone();
    let indexes = [
        HistoricalTopologyIndex::new(before),
        HistoricalTopologyIndex::new(after),
    ];
    let updated = transition.records.updated.iter().copied().collect();
    faces
        .updated
        .retain(|face| !face_is_unchanged(&indexes, &updated, *face));
    let old: Vec<_> = faces
        .deleted
        .iter()
        .chain(&faces.updated)
        .copied()
        .collect();
    let new: Vec<_> = faces
        .inserted
        .iter()
        .chain(&faces.updated)
        .copied()
        .collect();
    let tolerance = resolution.linear_tolerance;
    for (index, changed) in [(&indexes[0], &old), (&indexes[1], &new)] {
        for face in changed {
            match parallel_plane(index, *face, frame.normal) {
                ParallelPlane::At(_) => {
                    if face_cap(&frame, index, *face, tolerance).is_none() {
                        return Ok(None);
                    }
                }
                ParallelPlane::Unreadable => return Ok(None),
                ParallelPlane::Elsewhere => {
                    let Ok(Some(surface)) = index.face_surface(*face) else {
                        return Ok(None);
                    };
                    if !matches!(
                        (
                            index.surface_plane(surface),
                            index.surface_cylinders.at_most_one(surface)
                        ),
                        (Ok(Some(_)), Ok(None)) | (Ok(None), Ok(Some(_)))
                    ) {
                        return Ok(None);
                    }
                }
            }
        }
    }
    let Some(planes) = changed_planes(sketch, (before, after), &faces, tolerance) else {
        return Ok(None);
    };
    let Some(travel) = travel(sweep, &planes, tolerance) else {
        return Ok(None);
    };
    let work = ProfileGeometryWork::new();
    let Some(regions) = atomic_sketch_regions(
        sketch,
        resolution.entities,
        tolerance,
        &work,
        resolution.ctx,
    )?
    else {
        return Ok(None);
    };
    if work.assumed() != ProfileNotes::NONE {
        return Ok(None);
    }
    let sampled = sample_regions(&regions, tolerance, resolution.profile_work);
    let Some(end) = planes
        .iter()
        .find(|plane| (plane.offset - travel.1).abs() <= tolerance)
    else {
        return Ok(None);
    };
    let selected = end.changed_regions(&sampled);
    if selected.is_empty() {
        return Ok(None);
    }
    let mut ends = [false; 2];
    let mut outline = Vec::new();
    for plane in &planes {
        let covered = plane.changed_regions(&sampled);
        let Some(pieces) = changed_outline(plane, &sampled, &covered, resolution, tolerance)?
        else {
            return Ok(None);
        };
        let endpoint = [travel.0, travel.1]
            .iter()
            .position(|height| (plane.offset - height).abs() <= tolerance);
        if let Some(endpoint) = endpoint {
            if covered != selected
                || selected
                    .iter()
                    .any(|index| sampled[*index].lies_where(|point| plane.held(point)))
            {
                return Ok(None);
            }
            ends[endpoint] = true;
            outline.extend(pieces);
        } else if !covered.is_empty()
            && (plane.offset < travel.0 - tolerance
                || plane.offset > travel.1 + tolerance
                || covered.iter().any(|index| {
                    !selected.contains(index)
                        || sampled[*index].lies_where(|point| plane.holds(point))
                }))
        {
            return Ok(None);
        }
    }
    if !ends.into_iter().all(|end| end) {
        return Ok(None);
    }
    let deleted = deleted_sides(before, &old, &frame);
    if !inserted_sides_agree(after, &new, &deleted, &frame, &outline, travel, tolerance) {
        return Ok(None);
    }
    let old_lateral: Vec<_> = old
        .iter()
        .copied()
        .filter(|face| {
            matches!(
                parallel_plane(&indexes[0], *face, frame.normal),
                ParallelPlane::Elsewhere
            )
        })
        .collect();
    let continued = deleted_sides(after, &new, &frame);
    if !old_lateral.is_empty()
        && !inserted_sides_agree(
            before,
            &old_lateral,
            &continued,
            &frame,
            &outline,
            travel,
            tolerance,
        )
    {
        return Ok(None);
    }
    let Some(ResolvedProfileSelection::Regions(regions)) =
        super::super::trimmed_selection(&sampled, &selected, tolerance)
    else {
        return Ok(None);
    };
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok())
}

#[cfg(test)]
mod tests;
