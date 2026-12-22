// SPDX-License-Identifier: Apache-2.0
//! Compare the regions that a stored transition shows with the rings of the
//! stored profile.

use super::own_rings::{self, Ring};
use super::{
    native_stream, DesignOperandRole, DesignParameterScope, ScopedExtrudeProfileResolution,
    SketchCurveSelectionResolution,
};
use crate::design::geometry::{
    boundary_use_samples_indexed, entities_share_carrier, point_in_polygon,
    profile_loop_contains_points,
};
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::sketches::Sketch;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use std::collections::{HashMap, HashSet};

/// The chords that stand for one boundary use when a point is tested.
const CHORDS_PER_USE: u32 = 32;

/// What the stored rings say about the regions of a transition.
pub(super) enum Checked {
    /// The regions are the ones that the rings state.
    Agrees,
    /// Nothing contradicts these regions, and not every ring closes.
    Assumed(PlanarProfileRef),
    /// Every ring closes, and the rings state these other regions.
    Stored(PlanarProfileRef),
    /// The regions contradict the rings, and not every ring closes.
    Refused,
}

/// What the rings of a stored profile state.
struct Stored {
    /// The curves of the first region of each region group.
    outline: HashSet<SketchEntityId>,
    /// The curves of every ring.
    named: HashSet<SketchEntityId>,
    /// The regions whose rings close with their stored pieces.
    closed: Vec<SketchProfileRegion>,
    /// Whether `closed` is the whole profile.
    complete: bool,
    /// Whether the rings leave out a curve around the profile: a ring names a
    /// curve that the Sketch does not state, or another member adds to it.
    absent: bool,
}

/// Compare the regions `shown` by the transition of `scope` with its stored
/// profile. `operand` is the operand whose region selection no other reading
/// resolves.
pub(super) fn of_extrude(
    shown: &PlanarProfileRef,
    operand: Option<&DesignSketchProfileOperand>,
    scope: &DesignParameterScope,
    sketch: &Sketch,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Checked, CodecError> {
    let work = resolution.profile_work;
    let (inferred, assumed) = (work.inferred_counts(), work.assumed_flags());
    let stored = match operand {
        Some(operand) => of_operand(scope, operand, sketch, selection, resolution)?,
        None => of_group(scope, sketch, selection, resolution)?,
    };
    work.set_inferred_counts(inferred);
    work.set_assumed_flags(assumed);
    match stored {
        Some(stored) => compare(shown, stored, sketch, resolution),
        None if operand.is_none() && !names_curves(scope, selection) => Ok(Checked::Agrees),
        None => Ok(Checked::Assumed(shown.clone())),
    }
}

/// Whether a profile group of `scope` selects curves.
fn names_curves(
    scope: &DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'_>,
) -> bool {
    let stream = native_stream(&scope.id);
    selection.groups.iter().any(|group| {
        native_stream(&group.id) == stream
            && group.scope_record_index == scope.record_index
            && group.role() == DesignOperandRole::PROFILE
            && selection.profile_curves.iter().any(|curves| {
                native_stream(&curves.id) == stream
                    && curves.scope_record_index == group.scope_record_index
                    && curves.group_record_index == group.record_index
                    && !curves.groups.is_empty()
            })
    })
}

fn of_operand(
    scope: &DesignParameterScope,
    operand: &DesignSketchProfileOperand,
    sketch: &Sketch,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Stored>, CodecError> {
    let (Some(stream), Some(regions), Ok(owner)) = (
        native_stream(&scope.id),
        operand.planar_region_selection(),
        u32::try_from(operand.entity_id.suffix()),
    ) else {
        return Ok(None);
    };
    let whole = own_rings::operand_is_whole(scope, operand, selection);
    let mut stored = Stored {
        outline: HashSet::new(),
        named: HashSet::new(),
        closed: Vec::new(),
        complete: whole,
        absent: !whole,
    };
    for selected in regions.selected_regions() {
        for (first, member) in selected
            .own
            .iter()
            .map(|ring| (true, ring))
            .chain(selected.atomic.iter().flatten().map(|ring| (false, ring)))
            .flat_map(|(first, ring)| ring.members.iter().map(move |member| (first, member)))
        {
            let Some(entity) = super::sketch_profile_member_entity(
                stream,
                owner,
                member,
                sketch,
                selection.curve_identities,
                resolution.entities,
            ) else {
                stored.absent = true;
                continue;
            };
            if first {
                stored.outline.insert(entity.clone());
            }
            stored.named.insert(entity.clone());
        }
        let parts = if selected.atomic.is_empty() {
            std::slice::from_ref(&selected.own)
        } else {
            selected.atomic.as_slice()
        };
        for loops in parts {
            let rings: Option<Vec<Ring>> = own_rings::operand_region(
                stream,
                owner,
                loops,
                sketch,
                selection.curve_identities,
                resolution.entities,
            );
            let region = match rings {
                Some(rings) => own_rings::region(&rings, sketch, resolution)?,
                None => None,
            };
            match region {
                Some(region) if !stored.closed.contains(&region) => stored.closed.push(region),
                Some(_) => {}
                None => stored.complete = false,
            }
        }
        stored.complete &= selected.resolution().is_some();
    }
    Ok(Some(stored))
}

/// The stored rings of a profile group, when all of them close.
fn of_group(
    scope: &DesignParameterScope,
    sketch: &Sketch,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Stored>, CodecError> {
    let Some(PlanarProfileRef::SketchRegions {
        sketch: owner,
        regions,
    }) = own_rings::of_extrude(scope, selection, resolution)?
    else {
        return Ok(None);
    };
    if owner != sketch.id {
        return Ok(None);
    }
    let closed = regions.as_slice().to_vec();
    let (Some(outline), Some(named)) = (
        outline_curves(&closed, sketch),
        closed
            .iter()
            .map(|region| region_curves(region, sketch))
            .collect::<Option<Vec<_>>>(),
    ) else {
        return Ok(None);
    };
    Ok(Some(Stored {
        outline: outline.into_iter().cloned().collect(),
        named: named.into_iter().flatten().cloned().collect(),
        closed,
        complete: true,
        absent: false,
    }))
}

fn compare(
    shown: &PlanarProfileRef,
    stored: Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Checked, CodecError> {
    let regions = match shown {
        PlanarProfileRef::SketchProfiles { profiles, .. } => profiles
            .as_slice()
            .iter()
            .map(|index| SketchProfileRegion::loops(*index, Vec::new()).ok())
            .collect::<Option<Vec<_>>>(),
        PlanarProfileRef::SketchRegions { regions, .. } => Some(regions.as_slice().to_vec()),
        _ => None,
    };
    let Some(mut regions) = regions else {
        return Ok(Checked::Refused);
    };
    let holds_outline = {
        let curves = regions
            .iter()
            .map(|region| region_curves(region, sketch))
            .collect::<Option<Vec<_>>>();
        curves.is_some_and(|curves| {
            let held = curves.into_iter().flatten().collect::<HashSet<_>>();
            stored
                .outline
                .iter()
                .all(|curve| lies_on(curve, held.iter().copied(), resolution))
        })
    };
    let adds_no_outline = outline_curves(&regions, sketch).is_some_and(|outline| {
        outline
            .into_iter()
            .all(|curve| lies_on(curve, stored.named.iter(), resolution))
    });
    let mut lacking = Vec::new();
    let mut undecided = false;
    for region in &stored.closed {
        match covers(&regions, region, sketch, resolution)? {
            Some(true) => {}
            Some(false) => lacking.push(region.clone()),
            None => undecided = true,
        }
    }
    if stored.complete {
        if holds_outline && adds_no_outline && lacking.is_empty() && !undecided {
            return Ok(Checked::Agrees);
        }
        return Ok(
            PlanarProfileRef::sketch_regions(sketch.id.clone(), stored.closed)
                .map_or(Checked::Refused, Checked::Stored),
        );
    }
    if !holds_outline || !(adds_no_outline || stored.absent) {
        return Ok(Checked::Refused);
    }
    if lacking.is_empty() {
        return Ok(Checked::Assumed(shown.clone()));
    }
    // A region inside a stored part that the regions lack divides that part.
    for region in &regions {
        if covers(&lacking, region, sketch, resolution)? == Some(true) {
            return Ok(Checked::Refused);
        }
    }
    regions.extend(lacking);
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions)
        .map_or(Checked::Refused, Checked::Assumed))
}

/// The curves around `region`.
fn region_curves<'a>(
    region: &'a SketchProfileRegion,
    sketch: &'a Sketch,
) -> Option<HashSet<&'a SketchEntityId>> {
    match region {
        SketchProfileRegion::Loops { loops } => {
            let mut curves = HashSet::new();
            for index in std::iter::once(loops.outer()).chain(loops.holes().iter().copied()) {
                let profile = sketch.profiles.get(usize::try_from(index).ok()?)?;
                curves.extend(profile.iter().map(|use_| &use_.entity));
            }
            Some(curves)
        }
        SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } => Some(
            outer_boundary
                .iter()
                .chain(hole_boundaries.iter().flat_map(|hole| hole.iter()))
                .map(|use_| &use_.entity)
                .collect(),
        ),
    }
}

/// The curves that are around exactly one of `regions`. A curve between two
/// of them only divides their area.
fn outline_curves<'a>(
    regions: &'a [SketchProfileRegion],
    sketch: &'a Sketch,
) -> Option<Vec<&'a SketchEntityId>> {
    let mut counts = HashMap::<_, usize>::new();
    for region in regions {
        for curve in region_curves(region, sketch)? {
            *counts.entry(curve).or_default() += 1;
        }
    }
    Some(
        counts
            .into_iter()
            .filter_map(|(curve, count)| (count == 1).then_some(curve))
            .collect(),
    )
}

/// Whether `curve` is one of `others` or runs along one of them.
fn lies_on<'a>(
    curve: &SketchEntityId,
    others: impl Iterator<Item = &'a SketchEntityId> + Clone,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> bool {
    if others.clone().any(|other| other == curve) {
        return true;
    }
    let find = |id: &SketchEntityId| resolution.profile_work.find_entity(resolution.entities, id);
    let Some(curve) = find(curve) else {
        return false;
    };
    others
        .filter_map(find)
        .any(|other| entities_share_carrier(&[curve, other], resolution.linear_tolerance))
}

/// Whether a point inside `region` lies in one of `regions`. `None` when a
/// boundary cannot be evaluated.
fn covers(
    regions: &[SketchProfileRegion],
    region: &SketchProfileRegion,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<bool>, CodecError> {
    let Some(point) = polygons(region, resolution)?.and_then(|rings| inner_point(&rings)) else {
        return Ok(None);
    };
    for region in regions {
        match contains(region, point, sketch, resolution)? {
            Some(true) => return Ok(Some(true)),
            Some(false) => {}
            None => return Ok(None),
        }
    }
    Ok(Some(false))
}

fn contains(
    region: &SketchProfileRegion,
    point: Point2,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<bool>, CodecError> {
    let SketchProfileRegion::Loops { loops } = region else {
        return Ok(polygons(region, resolution)?.map(|rings| in_rings(point, &rings)));
    };
    let inside = |index: u32| -> Result<Option<bool>, CodecError> {
        let Some(profile) = usize::try_from(index)
            .ok()
            .and_then(|index| sketch.profiles.get(index))
        else {
            return Ok(None);
        };
        let inside = profile_loop_contains_points(
            profile,
            resolution.entities,
            &[point],
            resolution.linear_tolerance,
            resolution.profile_work,
            resolution.ctx,
        )?;
        Ok(inside.and_then(|inside| inside.first().copied()))
    };
    match inside(loops.outer())? {
        Some(true) => {}
        other => return Ok(other),
    }
    for hole in loops.holes() {
        match inside(*hole)? {
            Some(false) => {}
            Some(true) => return Ok(Some(false)),
            None => return Ok(None),
        }
    }
    Ok(Some(true))
}

/// The rings of a trimmed region as polygons.
fn polygons(
    region: &SketchProfileRegion,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Vec<Vec<Point2>>>, CodecError> {
    let SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    } = region
    else {
        return Ok(None);
    };
    let mut rings = Vec::new();
    for ring in std::iter::once(outer_boundary).chain(hole_boundaries) {
        let mut polygon = Vec::new();
        for use_ in ring.iter() {
            let Some(mut points) = boundary_use_samples_indexed(
                use_,
                resolution.entities,
                resolution.profile_work,
                CHORDS_PER_USE,
                resolution.ctx,
            )?
            else {
                return Ok(None);
            };
            // The next use starts at the last point.
            points.pop();
            polygon.extend(points);
        }
        rings.push(polygon);
    }
    Ok(Some(rings))
}

/// Whether `point` is inside an odd number of `rings`.
fn in_rings(point: Point2, rings: &[Vec<Point2>]) -> bool {
    rings
        .iter()
        .filter(|ring| point_in_polygon(point, ring))
        .count()
        % 2
        == 1
}

/// A point inside `rings`: the middle of the widest stretch of the line that
/// halves the largest gap between the heights of their corners.
fn inner_point(rings: &[Vec<Point2>]) -> Option<Point2> {
    let mut heights = rings
        .iter()
        .flatten()
        .map(|point| point.v)
        .collect::<Vec<_>>();
    heights.sort_by(f64::total_cmp);
    let v = heights
        .windows(2)
        .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
        .map(|gap| f64::midpoint(gap[0], gap[1]))?;
    let mut crossings = Vec::new();
    for ring in rings {
        for (start, end) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            if (start.v > v) != (end.v > v) {
                crossings.push(start.u + (v - start.v) * (end.u - start.u) / (end.v - start.v));
            }
        }
    }
    crossings.sort_by(f64::total_cmp);
    crossings
        .chunks_exact(2)
        .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
        .map(|stretch| Point2::new(f64::midpoint(stretch[0], stretch[1]), v))
}

#[cfg(test)]
mod tests;
