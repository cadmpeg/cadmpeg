// SPDX-License-Identifier: Apache-2.0
//! Tell the parts of a stated profile that the stored step leaves from the
//! parts where it has material to change.
//!
//! A curve that is later than the stored rings divides their area in the
//! Sketch of today. The step was computed before this curve, or after another
//! edit, and its material shows the parts that it took.

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;

use super::super::{carrier_pieces_contain, refined_samples, PlaneFrame};
use super::{
    copies_another_body, holds_corners, outlines, sample_point, shown_by, Change, Shown, State,
};
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::geometry::atomic_regions_with;
use crate::design::geometry::elliptical_arcs::EllipticalArcs;
use crate::design::profile_select::transition_check::boundary_segments;
use crate::design::profile_select::ScopedExtrudeProfileResolution;
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::Sketch;

/// The regions of `stated` without those that the step of an Extrude leaves:
/// it changes nothing over them, although its reach holds material that a Cut
/// takes, or air that a Join takes. `None` when it leaves none of them, when it
/// does not decide every region of the Sketch, when a region has no point that
/// shows which region of `stated` holds it, or when the step changes material off
/// the other regions.
pub(in crate::design::profile_select) fn without_left_regions(
    sketch: &Sketch,
    stated: &[SketchProfileRegion],
    resolution: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    travel: &ExtrudeTravel,
) -> Result<Option<Vec<SketchProfileRegion>>, CodecError> {
    let tolerance = resolution.linear_tolerance;
    let work = resolution.profile_work;
    let frame = PlaneFrame::of_sketch(sketch);
    let Some((change, before)) = Change::of_step(&frame, resolution, states, travel) else {
        return Ok(None);
    };
    let arcs = EllipticalArcs::Outside.within(sketch, resolution.entities, work);
    let Some(regions) = atomic_regions_with(
        sketch,
        resolution.entities,
        arcs,
        tolerance,
        work,
        resolution.ctx,
    )?
    else {
        return Ok(None);
    };
    let sampled = refined_samples(sketch, resolution, (&regions[..], arcs));
    let Some(outlines) = outlines(&sampled, resolution.entities, work, tolerance) else {
        return Ok(None);
    };
    let arrangement = (sampled.as_slice(), outlines.as_slice());
    let Some(Shown {
        changed,
        idle,
        open,
    }) = shown_by(&change, travel, arrangement, tolerance)
    else {
        return Ok(None);
    };
    let points = outlines
        .iter()
        .enumerate()
        .map(|(region, outline)| sample_point(&sampled, region, outline, tolerance))
        .collect::<Option<Vec<_>>>();
    let Some(points) = points else {
        return Ok(None);
    };
    let changed_regions = changed
        .iter()
        .map(|picked| picked.region)
        .collect::<FastSet<_>>();
    let mut kept = Vec::new();
    let mut selected = Vec::new();
    for region in stated {
        let Some(boundary) = boundary_segments(region, sketch, resolution) else {
            return Ok(None);
        };
        let inside = points
            .iter()
            .enumerate()
            .filter(|(_, point)| carrier_pieces_contain(&boundary, **point, tolerance))
            .map(|(part, _)| part)
            .collect::<Vec<_>>();
        let taken = inside
            .iter()
            .filter(|part| changed_regions.contains(*part) || idle.contains(*part))
            .count();
        if inside.is_empty() || (taken != 0_usize && taken != inside.len()) {
            return Ok(None);
        }
        if taken != 0_usize {
            kept.push(region.clone());
            selected.extend(inside);
        }
    }
    selected.sort_unstable();
    selected.dedup();
    if kept.len() == stated.len()
        || selected.iter().any(|region| open.contains(region))
        || changed_regions
            .iter()
            .any(|region| !selected.contains(region))
        || !holds_corners(
            &change,
            &sampled,
            &selected,
            (resolution.entities, work),
            tolerance,
        )
        || (travel.operation == DesignExtrudeOperation::Join
            && copies_another_body(
                (&State::new(&frame, &before, tolerance), &change),
                &sampled,
                &changed,
                tolerance,
            ))
    {
        return Ok(None);
    }
    Ok(Some(kept))
}
