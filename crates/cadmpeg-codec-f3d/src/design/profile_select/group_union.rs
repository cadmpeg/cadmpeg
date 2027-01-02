// SPDX-License-Identifier: Apache-2.0
//! A typed-reference region group whose first region is the union of its
//! further regions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::region_outline::{boundaries_agree, outline_uses, without_shared};
use crate::design::geometry::{boundary_use_samples, ProfileGeometryWork};
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{SketchEntity, SketchEntityUse};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use std::collections::HashSet;

pub(super) fn remove_union_first_region(
    regions: &mut Vec<SketchProfileRegion>,
    group_start: usize,
    first_end: usize,
    entities: &[SketchEntity],
) -> Option<SketchProfileRegion> {
    if first_end.checked_sub(group_start) != Some(1) {
        return None;
    }
    let (first, further) = regions.get(group_start..)?.split_at_checked(1)?;
    (further.len() >= 2 && boundaries_agree(first, further, entities))
        .then(|| regions.remove(group_start))
}

pub(super) fn further_regions_compose_first(
    further: &[SketchProfileRegion],
    first: &[(SketchEntityId, [u32; 2])],
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let mut seen = HashSet::new();
    let mut distinct: Vec<SketchProfileRegion> = Vec::new();
    for region in further {
        if seen.insert(region) {
            distinct.push(region.clone());
        }
    }
    if distinct.len() < 2 || first.is_empty() {
        return Ok(false);
    }
    let Some(remaining) = outline_uses(&distinct) else {
        return Ok(false);
    };
    if remaining.is_empty()
        || !remaining
            .iter()
            .all(|use_| first.iter().any(|(curve, _)| *curve == use_.entity))
    {
        return Ok(false);
    }
    let boundary = remaining.into_iter().cloned().collect::<Vec<_>>();
    crate::design::geometry::member_loop_union::first_region_pieces_lie_on_boundary(
        entities, first, &boundary, tolerance, work, ctx,
    )
}

pub(super) fn further_loop_regions_compose_first(
    further: &[SketchProfileRegion],
    first: &SketchProfileRegion,
) -> bool {
    fn signed_loops(region: &SketchProfileRegion) -> Option<Vec<(u32, bool)>> {
        let SketchProfileRegion::Loops { loops } = region else {
            return None;
        };
        Some(
            std::iter::once((loops.outer(), false))
                .chain(loops.holes().iter().map(|hole| (*hole, true)))
                .collect(),
        )
    }
    let distinct: HashSet<_> = further.iter().collect();
    if distinct.is_empty() || distinct.contains(&first) {
        return false;
    }
    let Some(mut expected) = signed_loops(first) else {
        return false;
    };
    let mut all = Vec::new();
    for region in distinct {
        let Some(loops) = signed_loops(region) else {
            return false;
        };
        all.extend(
            loops
                .into_iter()
                .map(|(loop_id, is_hole)| (loop_id, is_hole, (loop_id, is_hole))),
        );
    }
    let mut remaining: Vec<_> = without_shared(all.into_iter()).collect();
    expected.sort_unstable();
    remaining.sort_unstable();
    remaining == expected
}

/// Whether `selection` stores a group without a first region. The further
/// regions of such a group can complete the outline of another group.
pub(super) fn holds_lone_regions(selection: &DesignProfileCurveSelection) -> bool {
    selection
        .groups
        .iter()
        .any(|group| group.lone_ordinal.is_some())
}

/// Takes each of `outlines` from `regions` where all the other regions compose
/// it together.
pub(super) fn remove_composed_outlines(
    regions: &mut Vec<SketchProfileRegion>,
    outlines: &[SketchProfileRegion],
    composes: impl Fn(&[SketchProfileRegion], &SketchProfileRegion) -> bool,
) {
    for outline in outlines {
        let parts = regions
            .iter()
            .filter(|region| *region != outline)
            .cloned()
            .collect::<Vec<_>>();
        if composes(&parts, outline) {
            *regions = parts;
        }
    }
}

/// Whether `regions` lie around the closed loop `ring` and leave the area
/// inside it open.
///
/// `ring` names the curve and direction of each member. The directed boundary
/// intervals of `regions` that remain after opposite uses of the same interval
/// cancel have their region on the left. When those of the ring's curves in
/// the ring's directions join end to start, a clockwise run has the regions
/// outside.
pub(super) fn leaves_open_inside(
    regions: &[SketchProfileRegion],
    ring: &[(SketchEntityUse, [u32; 2])],
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    const STEPS: u32 = 32;
    let Some(remaining) = outline_uses(regions) else {
        return Ok(false);
    };
    let mut twice_area = 0.0;
    let mut origin = None;
    let mut ends = Vec::new();
    for use_ in remaining {
        if !ring
            .iter()
            .any(|(member, _)| member.entity == use_.entity && member.reversed == use_.reversed)
        {
            continue;
        }
        let Some(mut points) = boundary_use_samples(use_, entities, Some(work), STEPS, ctx)? else {
            return Ok(false);
        };
        if use_.reversed {
            points.reverse();
        }
        for step in points.windows(2) {
            let [from, to] = step else { continue };
            let base = *origin.get_or_insert(*from);
            twice_area += (from.u - base.u) * (to.v - base.v) - (from.v - base.v) * (to.u - base.u);
        }
        if let [start, .., end] = points.as_slice() {
            ends.push((*start, *end));
        }
    }
    let meet = |a: Point2, b: Point2| (a.u - b.u).hypot(a.v - b.v) <= 2.0 * tolerance;
    let joined = ends.iter().all(|(start, end)| {
        ends.iter().any(|(next, _)| meet(*end, *next))
            && ends.iter().any(|(_, last)| meet(*last, *start))
    });
    Ok(joined && twice_area < -tolerance * tolerance)
}

pub(super) fn borders(regions: &[SketchProfileRegion], face: &SketchProfileRegion) -> bool {
    let SketchProfileRegion::Trimmed { outer_boundary, .. } = face else {
        return false;
    };
    outline_uses(regions).is_some_and(|remaining| {
        outer_boundary.iter().all(|use_| {
            remaining.iter().any(|other| {
                other.sorted_interval_key() == use_.sorted_interval_key()
                    && other.runs_backward() != use_.runs_backward()
            })
        })
    })
}

#[cfg(test)]
mod tests;
