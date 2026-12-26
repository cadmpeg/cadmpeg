// SPDX-License-Identifier: Apache-2.0
//! Read the profile of a new body from its two end sections.
//!
//! A new body has material over each picked region, so each of its end sections
//! shows the whole profile. A section edge along a Sketch spline is compared at
//! its ends and at its interior sample; the other section and the curves that
//! the stored rings name confirm the regions.

use std::collections::HashSet;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;

use super::placed::sections;
use super::{cap_profile_selection, CapPlane, HistoricalTopologyIndex, PlaneFrame, Step};
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::{ResolvedProfileSelection, ScopedExtrudeProfileResolution};
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::sketches::Sketch;

/// The regions that both end sections of the new body show, when they are the
/// same ones and each of the curves `named` is on their boundary.
pub(in crate::design::profile_select) fn section_regions(
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    travel: &ExtrudeTravel,
    named: &HashSet<SketchEntityId>,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(heights) = section_heights(sketch, resolution, state_ids, travel) else {
        return Ok(None);
    };
    let work = resolution.profile_work.with_isolated_flags();
    let isolated = ScopedExtrudeProfileResolution {
        profile_work: &work,
        ..resolution
    };
    let mut shown: Option<Vec<SketchProfileRegion>> = None;
    for height in heights {
        let section =
            cap_profile_selection(sketch, isolated, state_ids, None, CapPlane::At(height))?;
        resolution.profile_work.note_skips_of(&work);
        let Some(ResolvedProfileSelection::Regions(regions)) = section else {
            return Ok(None);
        };
        if shown.as_ref().is_some_and(|other| *other != regions) {
            return Ok(None);
        }
        shown = Some(regions);
    }
    let regions = shown.unwrap_or_default();
    let bounds = regions
        .iter()
        .flat_map(SketchProfileRegion::trimmed_uses)
        .map(|use_| &use_.entity)
        .collect::<HashSet<_>>();
    if !named.iter().all(|curve| bounds.contains(curve))
        || !regions
            .iter()
            .all(|region| states_whole_pieces(region, sketch, resolution))
    {
        return Ok(None);
    }
    keep_assumptions(&work, resolution.profile_work);
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok())
}

/// Add the assumptions of `isolated` to those of `work`.
pub(super) fn keep_assumptions(isolated: &ProfileGeometryWork, work: &ProfileGeometryWork) {
    let assumed = isolated.assumed_flags();
    let before = work.assumed_flags();
    work.set_assumed_flags(std::array::from_fn(|flag| before[flag] || assumed[flag]));
}

/// The heights of the two ends of the new body over the Sketch plane. `None`
/// when the state has another change, or a face parallel to the Sketch that is
/// at neither end.
fn section_heights(
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    travel: &ExtrudeTravel,
) -> Option<[f64; 2]> {
    let heights = travel.heights()?;
    if (heights[1] - heights[0]).abs() <= resolution.linear_tolerance {
        return None;
    }
    let step = Step::of(resolution.histories, state_ids)?;
    let faces = &step.transition.topology.faces;
    if !faces.deleted.is_empty() || !faces.updated.is_empty() {
        return None;
    }
    let frame = PlaneFrame::of_sketch(sketch);
    let index = HistoricalTopologyIndex::new(&step.after);
    sections(
        &frame,
        &index,
        &faces.inserted,
        heights,
        resolution.linear_tolerance,
    )?;
    Some(heights)
}

pub(super) fn states_whole_pieces(
    region: &SketchProfileRegion,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> bool {
    let SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    } = region
    else {
        return false;
    };
    let stated = resolution.profile_work.trimmed_sketch_region(
        sketch,
        resolution.entities,
        outer_boundary,
        hole_boundaries,
        resolution.linear_tolerance,
    );
    stated.is_some()
}
