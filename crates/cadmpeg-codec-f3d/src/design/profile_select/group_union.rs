// SPDX-License-Identifier: Apache-2.0
//! A typed-reference region group whose first region is the union of its
//! further regions.

use crate::design::geometry::ProfileGeometryWork;
use crate::design::profiles::{SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::SketchEntity;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use std::collections::{HashMap, HashSet};

/// Remove and return the region that a group's first stored region added
/// when the regions its further stored regions added are the atomic regions
/// of that first region.
///
/// `regions[group_start..first_end]` are the regions the first stored region
/// added, and `regions[first_end..]` the regions the further stored regions
/// added. The first region is removed only when it added exactly one region,
/// the further regions added at least two, no region has holes, and the
/// directed outer intervals of the further regions, after opposite uses of
/// the same interval cancel, are exactly the outer intervals of the first
/// region.
pub(super) fn remove_union_first_region(
    regions: &mut Vec<SketchProfileRegion>,
    group_start: usize,
    first_end: usize,
) -> Option<SketchProfileRegion> {
    if first_end.checked_sub(group_start) != Some(1) {
        return None;
    }
    let further = regions.get(first_end..)?;
    if further.len() < 2 {
        return None;
    }
    let first = trimmed_uses(regions.get(group_start)?)?;
    let remaining = union_trimmed_uses(further)?;
    if remaining.len() != first.len() {
        return None;
    }
    let mut counts = HashMap::new();
    for usage in remaining {
        *counts.entry(usage).or_insert(0usize) += 1;
    }
    for usage in first {
        let count = counts.get_mut(usage)?;
        *count = count.checked_sub(1)?;
    }
    Some(regions.remove(group_start))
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
    let Some(remaining) = union_trimmed_uses(&distinct) else {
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

/// The directed boundary intervals (outer and hole boundaries) of `regions`
/// that remain after opposite uses of the same curve interval cancel. `None`
/// when any region is not a trimmed boundary region.
fn union_trimmed_uses(regions: &[SketchProfileRegion]) -> Option<Vec<&SketchProfileBoundaryUse>> {
    let mut pending = HashMap::new();
    let mut remaining = Vec::new();
    for region in regions {
        for usage in trimmed_uses(region)? {
            let key = usage.interval_key();
            let positions: &mut Vec<usize> = pending.entry((key, !usage.reversed)).or_default();
            if let Some(opposite) = positions.pop() {
                remaining[opposite] = None;
            } else {
                pending
                    .entry((key, usage.reversed))
                    .or_default()
                    .push(remaining.len());
                remaining.push(Some(usage));
            }
        }
    }
    Some(remaining.into_iter().flatten().collect())
}

fn trimmed_uses(region: &SketchProfileRegion) -> Option<Vec<&SketchProfileBoundaryUse>> {
    match region {
        SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } => Some(
            outer_boundary
                .iter()
                .chain(hole_boundaries.iter().flatten())
                .collect(),
        ),
        SketchProfileRegion::Loops { .. } => None,
    }
}

#[cfg(test)]
mod tests;
