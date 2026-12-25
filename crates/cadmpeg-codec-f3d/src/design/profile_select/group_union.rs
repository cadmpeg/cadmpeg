// SPDX-License-Identifier: Apache-2.0
//! A typed-reference region group whose first region is the union of its
//! further regions.

use super::region_outline::{boundaries_agree, outline_uses};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{SketchEntity, SketchEntityUse};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use std::collections::HashSet;

/// Remove and return the region that a group's first stored region added
/// when the regions its further stored regions added are the atomic regions
/// of that first region.
///
/// `regions[group_start..first_end]` are the regions the first stored region
/// added, and `regions[first_end..]` the regions the further stored regions
/// added. The first region is removed only when it added exactly one region,
/// the further regions added at least two, and the further regions have the
/// outline of the first region.
pub(super) fn remove_union_first_region(
    regions: &mut Vec<SketchProfileRegion>,
    group_start: usize,
    first_end: usize,
) -> Option<SketchProfileRegion> {
    if first_end.checked_sub(group_start) != Some(1) {
        return None;
    }
    let (first, further) = regions.get(group_start..)?.split_at_checked(1)?;
    (further.len() >= 2 && boundaries_agree(first, further)).then(|| regions.remove(group_start))
}

/// Whether the further regions of a group are the atomic regions of its first
/// stored region when that region's loop resolves to no face of the Sketch.
///
/// `further` are the regions the further stored regions resolve to, each
/// distinct region counted once, and `first` names the curve of each entry of
/// the first region's single exterior loop with the entry's piece ordinal and
/// piece count. The further regions are at least two, no region has holes,
/// and the directed outer intervals of the further regions remain after
/// opposite uses of the same interval cancel. At least one interval remains,
/// and every remaining interval belongs to a curve that `first` names. The
/// piece that each entry of `first` names lies on the remaining intervals, as
/// a coincident curve does.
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

/// Whether whole-loop `further` regions are the atomic regions of the
/// whole-loop region `first`.
///
/// Each region counts its exterior loop once and each hole loop minus once.
/// The further regions are at least one distinct region, and their counts
/// summed per loop equal the counts of `first`. Equal sums give equal point
/// sets for any nesting of the loops.
pub(super) fn further_loop_regions_compose_first(
    further: &[SketchProfileRegion],
    first: &SketchProfileRegion,
) -> bool {
    fn add_counts(
        region: &SketchProfileRegion,
        counts: &mut std::collections::BTreeMap<u32, i64>,
    ) -> Option<()> {
        let SketchProfileRegion::Loops { loops } = region else {
            return None;
        };
        *counts.entry(loops.outer()).or_default() += 1;
        for hole in loops.holes() {
            *counts.entry(*hole).or_default() -= 1;
        }
        Some(())
    }
    let distinct: HashSet<_> = further.iter().collect();
    if distinct.is_empty() || distinct.contains(&first) {
        return false;
    }
    let mut expected = std::collections::BTreeMap::new();
    let mut summed = std::collections::BTreeMap::new();
    if add_counts(first, &mut expected).is_none()
        || distinct
            .iter()
            .any(|region| add_counts(region, &mut summed).is_none())
    {
        return false;
    }
    summed.retain(|_, count| *count != 0);
    summed == expected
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
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    /// Steps per interval: enough for the sign of the area of a curved loop.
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
        let Some(mut points) =
            crate::design::geometry::boundary_use_samples(use_, entities, STEPS, ctx)?
        else {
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

/// Whether each interval of the exterior boundary of `face` borders `regions`
/// from the other side.
pub(super) fn borders(regions: &[SketchProfileRegion], face: &SketchProfileRegion) -> bool {
    let SketchProfileRegion::Trimmed { outer_boundary, .. } = face else {
        return false;
    };
    outline_uses(regions).is_some_and(|remaining| {
        outer_boundary.iter().all(|use_| {
            remaining.iter().any(|other| {
                other.interval_key() == use_.interval_key() && other.reversed != use_.reversed
            })
        })
    })
}

#[cfg(test)]
mod tests;
