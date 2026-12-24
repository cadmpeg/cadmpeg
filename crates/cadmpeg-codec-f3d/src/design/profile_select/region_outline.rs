// SPDX-License-Identifier: Apache-2.0
//! The outline of a set of touching trimmed regions.

use crate::design::profiles::{SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::SketchEntityUse;
use crate::records::topology::entity_selection::DesignProfileCurveLoop;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use std::collections::HashMap;

/// The uses around `regions` in region order. Two uses of one piece in
/// opposite directions divide two regions, and both go away. `None` when a
/// region has whole loops.
pub(super) fn outline_uses(
    regions: &[SketchProfileRegion],
) -> Option<Vec<&SketchProfileBoundaryUse>> {
    let mut pending = HashMap::<_, Vec<usize>>::new();
    let mut remaining = Vec::new();
    for region in regions {
        if matches!(region, SketchProfileRegion::Loops { .. }) {
            return None;
        }
        for use_ in region.trimmed_uses() {
            let key = use_.interval_key();
            if let Some(opposite) = pending.entry((key, !use_.reversed)).or_default().pop() {
                remaining[opposite] = None;
            } else {
                pending
                    .entry((key, use_.reversed))
                    .or_default()
                    .push(remaining.len());
                remaining.push(Some(use_));
            }
        }
    }
    Some(remaining.into_iter().flatten().collect())
}

/// Whether two sets of trimmed regions have one outline. The points that
/// divide a curve of the outline are free. `false` when a set has whole loops
/// or an outline that covers a part of a curve twice.
pub(super) fn boundaries_agree(
    regions: &[SketchProfileRegion],
    others: &[SketchProfileRegion],
) -> bool {
    match (outline(regions), outline(others)) {
        (Some(outline), Some(other)) => outline == other,
        _ => false,
    }
}

/// The outline of `regions` by curve, direction and parameter, with the pieces
/// of one curve that meet joined. `None` when two of its pieces overlap.
fn outline(regions: &[SketchProfileRegion]) -> Option<Vec<SketchProfileBoundaryUse>> {
    let bounds = |use_: &SketchProfileBoundaryUse| {
        let [start, end] = use_.parameter_range.endpoints();
        (start.min(end), start.max(end), end < start)
    };
    let mut uses = outline_uses(regions)?;
    uses.sort_by(|a, b| {
        let ((low_a, _, descends_a), (low_b, _, descends_b)) = (bounds(a), bounds(b));
        a.entity
            .as_str()
            .cmp(b.entity.as_str())
            .then((a.reversed, descends_a).cmp(&(b.reversed, descends_b)))
            .then(low_a.total_cmp(&low_b))
    });
    let mut joined: Vec<SketchProfileBoundaryUse> = Vec::new();
    for use_ in uses {
        let (next_low, next_high, descends) = bounds(use_);
        if next_low == next_high {
            return None;
        }
        if let Some(last) = joined.last_mut() {
            let (low, high, last_descends) = bounds(last);
            let continues = last.entity == use_.entity
                && last.reversed == use_.reversed
                && last_descends == descends;
            if continues && next_low < high {
                return None;
            }
            if continues && next_low == high {
                let range = if descends {
                    [next_high, low]
                } else {
                    [low, next_high]
                };
                last.parameter_range = DirectedParameterRange::new(range).ok()?;
                continue;
            }
        }
        joined.push(use_.clone());
    }
    Some(joined)
}

/// Whether `regions` is one region and each stored ring is one whole boundary
/// of it: the exterior ring its outer boundary, another ring one of its holes.
/// A whole boundary has one piece for each member of the ring.
pub(super) fn rings_are_boundaries(
    stored: &[DesignProfileCurveLoop],
    rings: &[Vec<SketchEntityUse>],
    regions: &[SketchProfileRegion],
) -> bool {
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions
    else {
        return false;
    };
    stored.iter().zip(rings).all(|(ring, members)| {
        let boundaries = if ring.outer {
            std::slice::from_ref(outer_boundary)
        } else {
            hole_boundaries.as_slice()
        };
        let whole = boundaries.iter().filter(|boundary| {
            boundary.len() == members.len()
                && members.iter().all(|member| {
                    let mut pieces = boundary.iter().filter(|use_| use_.entity == member.entity);
                    pieces.next().is_some() && pieces.next().is_none()
                })
        });
        whole.count() == 1
    })
}

#[cfg(test)]
mod tests;
