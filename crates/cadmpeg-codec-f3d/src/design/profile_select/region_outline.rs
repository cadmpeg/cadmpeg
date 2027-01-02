// SPDX-License-Identifier: Apache-2.0
//! The outline of a set of touching trimmed regions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::geometry::arrangement_regions_matching_member_rings;
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::profiles::{SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveLoop;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::scalar::DirectedParameterRange;
use std::collections::HashSet;
use std::f64::consts::TAU;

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
    entities: &[SketchEntity],
) -> bool {
    match (outline(regions, entities), outline(others, entities)) {
        (Some(outline), Some(other)) => outline == other,
        _ => false,
    }
}

fn outline(
    regions: &[SketchProfileRegion],
    entities: &[SketchEntity],
) -> Option<Vec<SketchProfileBoundaryUse>> {
    let periodic_ids: HashSet<&SketchEntityId> = entities
        .iter()
        .filter(|entity| {
            matches!(
                entity.geometry,
                SketchGeometry::Curve(PlanarCurve::Circle { .. })
            )
        })
        .map(SketchEntity::id)
        .collect();
    let bounds = |use_: &SketchProfileBoundaryUse| {
        let [start, end] = use_.parameter_range.endpoints();
        (start.min(end), start.max(end), end < start)
    };
    let mut uses: Vec<SketchProfileBoundaryUse> = outline_uses(regions)?
        .into_iter()
        .map(|use_| {
            let mut use_ = use_.clone();
            if periodic_ids.contains(&use_.entity) {
                let [start, end] = use_.parameter_range.endpoints();
                let shift = -(start.min(end) / TAU).floor() * TAU;
                if let Ok(range) = DirectedParameterRange::new([start + shift, end + shift]) {
                    use_.parameter_range = range;
                }
            }
            use_
        })
        .collect();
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
        let (next_low, next_high, descends) = bounds(&use_);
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
        joined.push(use_);
    }
    let eps = 4.0 * TAU * f64::EPSILON;
    let mut merged = Vec::with_capacity(joined.len());
    for group in joined.chunk_by(|a, b| {
        a.entity == b.entity && a.reversed == b.reversed && bounds(a).2 == bounds(b).2
    }) {
        let first_use = group.first()?;
        let last_use = group.last()?;
        let periodic = periodic_ids.contains(&first_use.entity);
        let (first_low, first_high, descends) = bounds(first_use);
        let (last_low, last_high, _) = bounds(last_use);
        let wrapped = periodic
            && group.len() >= 2
            && last_high > first_low
            && cadmpeg_ir::scalar::is_full_turn(last_high - first_low, eps);
        if wrapped {
            let mut joined_use = last_use.clone();
            let range = if descends {
                [first_high + TAU, last_low]
            } else {
                [last_low, first_high + TAU]
            };
            joined_use.parameter_range = DirectedParameterRange::new(range).ok()?;
            if let [_, middle @ .., _] = group {
                merged.extend_from_slice(middle);
            }
            merged.push(joined_use);
        } else {
            merged.extend_from_slice(group);
        }
        if periodic && (wrapped || group.len() == 1) {
            let last = merged.last_mut()?;
            let (low, high, descends) = bounds(last);
            if high > low && cadmpeg_ir::scalar::is_full_turn(high - low, eps) {
                let range = if descends { [TAU, 0.0] } else { [0.0, TAU] };
                last.parameter_range = DirectedParameterRange::new(range).ok()?;
            }
        }
    }
    Some(merged)
}

/// Match `rings` in the arrangement of the named curves alone and verify they
/// form the complete stored boundary. Returns `(regions, identity_unique)`.
pub(super) fn initial_boundary_regions(
    sketch: &Sketch,
    sketch_entities: &[SketchEntity],
    named: &[SketchEntityId],
    stored: &[DesignProfileCurveLoop],
    rings: &[Vec<SketchEntityUse>],
    scoped: super::ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<(Vec<SketchProfileRegion>, bool)>, CodecError> {
    let entities = sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id && named.contains(entity.id()))
        .cloned()
        .collect::<Vec<_>>();
    let work = scoped.profile_work.with_isolated_flags();
    let initial = arrangement_regions_matching_member_rings(
        sketch,
        &entities,
        rings,
        &HashSet::new(),
        scoped.linear_tolerance,
        &work,
        scoped.ctx,
    )?;
    scoped.profile_work.note_skips_of(&work);
    let Some(initial) = initial else {
        return Ok(None);
    };
    if initial.assumptions != ProfileNotes::NONE
        || work.assumed() != ProfileNotes::NONE
        || !rings_are_boundaries(stored, rings, &initial.regions)
    {
        return Ok(None);
    }
    Ok(Some((initial.regions, initial.identity_unique)))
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
