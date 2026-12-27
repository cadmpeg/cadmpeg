// SPDX-License-Identifier: Apache-2.0
//! The outline of a set of touching trimmed regions.

use crate::design::profiles::{SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::SketchEntityUse;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveLoop;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;

pub(super) fn outline_uses(
    regions: &[SketchProfileRegion],
) -> Option<Vec<&SketchProfileBoundaryUse>> {
    if regions
        .iter()
        .any(|region| matches!(region, SketchProfileRegion::Loops { .. }))
    {
        return None;
    }
    let uses = regions.iter().flat_map(SketchProfileRegion::trimmed_uses);
    Some(
        without_shared(uses.map(|use_| (use_.sorted_interval_key(), use_.runs_backward(), use_)))
            .collect(),
    )
}

/// The uses that remain where two uses of one piece in opposite directions
/// cancel each other. A use is its piece, whether it runs backward, and a value.
pub(super) fn without_shared<K: std::hash::Hash + Eq + Clone, T>(
    uses: impl Iterator<Item = (K, bool, T)>,
) -> impl Iterator<Item = T> {
    let mut pending = FastMap::<(K, bool), Vec<usize>>::default();
    let mut remaining = Vec::new();
    for (piece, backward, use_) in uses {
        let opposite = pending.get_mut(&(piece.clone(), !backward));
        if let Some(opposite) = opposite.and_then(Vec::pop) {
            remaining[opposite] = None;
        } else {
            let same = pending.entry((piece, backward)).or_default();
            same.push(remaining.len());
            remaining.push(Some(use_));
        }
    }
    remaining.into_iter().flatten()
}

pub(super) fn boundaries_agree(
    regions: &[SketchProfileRegion],
    others: &[SketchProfileRegion],
) -> bool {
    match (outline(regions), outline(others)) {
        (Some(outline), Some(other)) => outline == other,
        _ => false,
    }
}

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
