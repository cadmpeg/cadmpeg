// SPDX-License-Identifier: Apache-2.0
//! Compare the regions that a stored transition shows with the rings of the
//! stored profile.

use super::own_rings::{self, Ring};
use super::{
    native_stream, profile_curve_selection_candidates, DesignOperandRole, DesignParameterScope,
    ScopedExtrudeProfileResolution, SketchCurveSelectionResolution,
};
use crate::design::geometry::{
    boundary_use_carrier_indexed, boundary_use_samples_indexed, entities_share_carrier,
    point_in_polygon, profile_nesting, sketch_geometry_parameter_range, BoundaryCarrier,
};
use crate::design::profiles::{PlanarProfileRef, SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntityUse, SketchGeometry};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::Point2;
use std::collections::{HashMap, HashSet};

/// The chords that stand for one boundary use when a point is tested.
const CHORDS_PER_USE: u32 = 32;

/// What the stored rings say about the regions of a transition.
pub(super) enum Checked {
    /// The regions are parts of the Sketch that cover the area of the rings.
    Agrees,
    /// Nothing contradicts these regions, and not every ring closes.
    Assumed(PlanarProfileRef),
    /// Every ring closes, and the rings state these regions.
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
    /// The curves of the hole rings of the first regions.
    holes: HashSet<SketchEntityId>,
    /// Whether the Sketch holds no curve of one of these hole rings.
    hole_lost: bool,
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

/// The profile groups of `scope`.
fn profile_groups<'a>(
    scope: &'a DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'a>,
) -> impl Iterator<Item = &'a DesignConstructionOperandGroup> {
    selection.groups.iter().filter(move |group| {
        native_stream(&group.id) == native_stream(&scope.id)
            && group.scope_record_index == scope.record_index
            && group.role() == DesignOperandRole::PROFILE
    })
}

/// Whether a profile group of `scope` selects curves.
fn names_curves(
    scope: &DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'_>,
) -> bool {
    profile_groups(scope, selection).any(|group| {
        selection.profile_curves.iter().any(|curves| {
            native_stream(&curves.id) == native_stream(&group.id)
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
        holes: HashSet::new(),
        hole_lost: false,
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
        for ring in selected.own.iter().filter(|ring| ring.hole) {
            let held = ring
                .members
                .iter()
                .filter_map(|member| {
                    super::sketch_profile_member_entity(
                        stream,
                        owner,
                        member,
                        sketch,
                        selection.curve_identities,
                        resolution.entities,
                    )
                })
                .cloned()
                .collect::<Vec<_>>();
            stored.hole_lost |= held.is_empty();
            stored.holes.extend(held);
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

/// The stored rings of a profile group.
fn of_group(
    scope: &DesignParameterScope,
    sketch: &Sketch,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Stored>, CodecError> {
    let Some(own) = own_rings::of_extrude(scope, selection, resolution)? else {
        return of_open_group(scope, sketch, selection, resolution);
    };
    let PlanarProfileRef::SketchRegions {
        sketch: owner,
        regions,
    } = own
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
        holes: region_holes(&closed),
        hole_lost: false,
        closed,
        complete: true,
        absent: false,
    }))
}

/// The curves of a profile group whose rings do not all close, and the regions
/// whose rings do.
fn of_open_group(
    scope: &DesignParameterScope,
    sketch: &Sketch,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Stored>, CodecError> {
    let mut groups = profile_groups(scope, selection);
    let (Some(group), None) = (groups.next(), groups.next()) else {
        return Ok(None);
    };
    let stream = native_stream(&group.id);
    let candidates = stream.and_then(|stream| {
        profile_curve_selection_candidates(group, stream, &selection.path_resolution(), true, true)
    });
    let Some((owner, entries)) = candidates.filter(|(owner, _)| *owner == sketch.id) else {
        return Ok(None);
    };
    let mut entries = entries.into_iter();
    let mut stored = Stored {
        outline: HashSet::new(),
        named: HashSet::new(),
        holes: HashSet::new(),
        hole_lost: false,
        closed: Vec::new(),
        complete: false,
        absent: false,
    };
    for (ordinal, member) in group.members().iter().enumerate() {
        let Some(member) = selection.profile_curves.iter().find(|curves| {
            native_stream(&curves.id) == stream
                && curves.scope_record_index == group.scope_record_index
                && curves.group_record_index == group.record_index
                && usize::try_from(curves.group_member_ordinal).ok() == Some(ordinal)
                && curves.record_index == member.value
        }) else {
            return Ok(None);
        };
        for group in &member.groups {
            let parts = std::iter::once(&group.region).chain(&group.further);
            for (position, loops) in parts.enumerate() {
                let first = position == 0;
                let mut exterior = Vec::new();
                let mut holes = Vec::new();
                let mut held = true;
                for stored_loop in loops {
                    let mut ring = Ring::new();
                    let hole = first && !stored_loop.outer;
                    let mut ring_held = false;
                    for (entry, curves) in stored_loop.entries.iter().zip(entries.by_ref()) {
                        stored.absent |= curves.is_empty();
                        ring_held |= !curves.is_empty();
                        if hole {
                            stored.holes.extend(curves.iter().cloned());
                        }
                        if let ([direction @ (0 | 1), piece, pieces], [curve]) =
                            (entry.entry_fields, curves.as_slice())
                        {
                            ring.push((
                                SketchEntityUse {
                                    entity: curve.clone(),
                                    reversed: direction == 1,
                                },
                                [piece, pieces],
                            ));
                        } else {
                            held = false;
                        }
                        if let ([curve], true) = (curves.as_slice(), first) {
                            stored.outline.insert(curve.clone());
                        }
                        stored.named.extend(curves);
                    }
                    stored.hole_lost |= hole && !ring_held;
                    if stored_loop.outer {
                        exterior.push(ring);
                    } else {
                        holes.push(ring);
                    }
                }
                // The further regions compose the first one.
                let composed = first && !group.further.is_empty();
                if composed || !held || exterior.len() != 1 {
                    continue;
                }
                exterior.append(&mut holes);
                if let Some(region) = own_rings::region(&exterior, sketch, resolution)? {
                    if !stored.closed.contains(&region) {
                        stored.closed.push(region);
                    }
                }
            }
        }
    }
    Ok(Some(stored))
}

fn compare(
    shown: &PlanarProfileRef,
    stored: Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Checked, CodecError> {
    let regions = shown_regions(shown, &stored, sketch, resolution);
    if stored.complete {
        let agreeing = match regions {
            Some(regions) if agrees(&regions, &stored, sketch, resolution)? => Some(regions),
            _ => None,
        };
        if agreeing.is_some() && matches!(shown, PlanarProfileRef::SketchRegions { .. }) {
            return Ok(Checked::Agrees);
        }
        let Ok(closed) = PlanarProfileRef::sketch_regions(sketch.id.clone(), stored.closed) else {
            return Ok(Checked::Refused);
        };
        // The index of a loop states no hole, and its regions do.
        let loops = agreeing
            .and_then(|loops| PlanarProfileRef::sketch_regions(sketch.id.clone(), loops).ok())
            .filter(|loops| own_rings::states_loops(&closed, loops, std::slice::from_ref(sketch)));
        return Ok(Checked::Stored(loops.unwrap_or(closed)));
    }
    let Some(mut regions) = regions else {
        return Ok(Checked::Refused);
    };
    let mut lacking = Vec::new();
    for region in &stored.closed {
        if covers(&regions, region, sketch, resolution)? == Some(false) {
            lacking.push(region.clone());
        }
    }
    // A region inside a stored part that the regions lack divides that part.
    for region in &regions {
        if covers(&lacking, region, sketch, resolution)? == Some(true) {
            return Ok(Checked::Refused);
        }
    }
    regions.extend(lacking);
    if !holds_outline(&regions, &stored, sketch, resolution)
        || !(stored.absent || adds_no_outline(&regions, &stored, sketch, resolution))
    {
        return Ok(Checked::Refused);
    }
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions)
        .map_or(Checked::Refused, Checked::Assumed))
}

/// Whether `regions` cover the area of the `stored` rings, which all close.
/// The same curves are around both, every stored region lies in a shown one,
/// and both areas are equal. `false` when this cannot be measured.
fn agrees(
    regions: &[SketchProfileRegion],
    stored: &Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<bool, CodecError> {
    if !holds_outline(regions, stored, sketch, resolution)
        || !adds_no_outline(regions, stored, sketch, resolution)
        || !same_area(regions, &stored.closed, sketch, resolution)
    {
        return Ok(false);
    }
    for region in &stored.closed {
        if covers(regions, region, sketch, resolution)? != Some(true) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The regions of `shown`. A selected loop leaves out a loop directly inside
/// it that has a curve of a stored hole ring. When the Sketch lost a whole
/// hole ring, each inner loop that no ring names can stand for it. Every other
/// inner loop only divides the area.
fn shown_regions(
    shown: &PlanarProfileRef,
    stored: &Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Option<Vec<SketchProfileRegion>> {
    let profiles = match shown {
        PlanarProfileRef::SketchProfiles { profiles, .. } => profiles.as_slice(),
        PlanarProfileRef::SketchRegions { regions, .. } => {
            return Some(regions.as_slice().to_vec())
        }
        _ => return None,
    };
    let nesting = profile_nesting(sketch, resolution.entities, resolution.linear_tolerance)?;
    let has_one_of = |index: usize, curves: &HashSet<SketchEntityId>| {
        sketch
            .profiles
            .get(index)
            .is_some_and(|uses| uses.iter().any(|use_| curves.contains(&use_.entity)))
    };
    let left_out = |index: usize| {
        has_one_of(index, &stored.holes) || (stored.hole_lost && !has_one_of(index, &stored.named))
    };
    let mut regions = Vec::new();
    for index in profiles {
        let position = usize::try_from(*index).ok()?;
        // A selected loop around it already covers this one.
        let covered = !left_out(position)
            && !has_one_of(position, &stored.named)
            && profiles.iter().any(|outer| {
                usize::try_from(*outer)
                    .ok()
                    .and_then(|outer| nesting.get(outer))
                    .is_some_and(|inner| inner.contains(&position))
            });
        if covered {
            continue;
        }
        let holes = nesting
            .get(position)?
            .iter()
            .filter(|hole| left_out(**hole))
            .map(|hole| u32::try_from(*hole).ok())
            .collect::<Option<Vec<_>>>()?;
        regions.push(SketchProfileRegion::loops(*index, holes).ok()?);
    }
    Some(regions)
}

/// Whether every held curve of the first stored regions is around `regions`.
fn holds_outline(
    regions: &[SketchProfileRegion],
    stored: &Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> bool {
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
}

/// Whether the stored rings name every curve around `regions`.
fn adds_no_outline(
    regions: &[SketchProfileRegion],
    stored: &Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> bool {
    outline_curves(regions, sketch).is_some_and(|outline| {
        outline
            .into_iter()
            .all(|curve| lies_on(curve, stored.named.iter(), resolution))
    })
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

/// The curves of the hole rings of trimmed `regions`.
fn region_holes(regions: &[SketchProfileRegion]) -> HashSet<SketchEntityId> {
    let mut curves = HashSet::new();
    for region in regions {
        if let SketchProfileRegion::Trimmed {
            hole_boundaries, ..
        } = region
        {
            for use_ in hole_boundaries.iter().flat_map(|hole| hole.iter()) {
                curves.insert(use_.entity.clone());
            }
        }
    }
    curves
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

/// Whether `curve` is one of `others` or lies on the line or circle of one.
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
    let Some(point) = polygons(region, sketch, resolution)?.and_then(|rings| inner_point(&rings))
    else {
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
    Ok(polygons(region, sketch, resolution)?.map(|rings| in_rings(point, &rings)))
}

/// The exterior ring of `region` and then its hole rings. `None` when a loop
/// has a curve without a parameter range.
fn boundary_rings(
    region: &SketchProfileRegion,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Option<Vec<Vec<SketchProfileBoundaryUse>>> {
    let whole_loop = |index: u32| {
        sketch
            .profiles
            .get(usize::try_from(index).ok()?)?
            .iter()
            .map(|use_| {
                let entity = resolution
                    .profile_work
                    .find_entity(resolution.entities, &use_.entity)?;
                let range = match &entity.geometry {
                    SketchGeometry::Curve(PlanarCurve::Circle { .. }) => {
                        [0.0, std::f64::consts::TAU]
                    }
                    geometry => sketch_geometry_parameter_range(geometry)?,
                };
                Some(SketchProfileBoundaryUse {
                    entity: use_.entity.clone(),
                    parameter_range: DirectedParameterRange::new(range).ok()?,
                    reversed: use_.reversed,
                })
            })
            .collect::<Option<Vec<_>>>()
    };
    match region {
        SketchProfileRegion::Loops { loops } => std::iter::once(loops.outer())
            .chain(loops.holes().iter().copied())
            .map(whole_loop)
            .collect(),
        SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } => Some(
            std::iter::once(outer_boundary)
                .chain(hole_boundaries)
                .map(|ring| ring.iter().cloned().collect())
                .collect(),
        ),
    }
}

/// The rings of `region` as polygons.
fn polygons(
    region: &SketchProfileRegion,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Vec<Vec<Point2>>>, CodecError> {
    let Some(boundary) = boundary_rings(region, sketch, resolution) else {
        return Ok(None);
    };
    let mut rings = Vec::new();
    for ring in &boundary {
        let mut polygon = Vec::new();
        for use_ in ring {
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
            if use_.reversed {
                points.reverse();
            }
            // The next use starts at the last point.
            points.pop();
            polygon.extend(points);
        }
        rings.push(polygon);
    }
    Ok(Some(rings))
}

/// Whether `left` and `right` have the same area. A boundary that is off by
/// the linear tolerance changes an area by its length times that tolerance.
/// `false` when a boundary has another curve than a line or a circular arc.
fn same_area(
    left: &[SketchProfileRegion],
    right: &[SketchProfileRegion],
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> bool {
    let measure = |regions: &[SketchProfileRegion]| {
        regions
            .iter()
            .try_fold((0.0, 0.0), |(area, length), region| {
                let (own, around) = area_and_length(region, sketch, resolution)?;
                Some((area + own, length + around))
            })
    };
    let (Some((left, around_left)), Some((right, around_right))) = (measure(left), measure(right))
    else {
        return false;
    };
    (left - right).abs() <= resolution.linear_tolerance * (around_left + around_right)
}

/// The area of `region` and the length of its boundary.
fn area_and_length(
    region: &SketchProfileRegion,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Option<(f64, f64)> {
    let mut area = 0.0;
    let mut length = 0.0;
    for (position, ring) in boundary_rings(region, sketch, resolution)?
        .iter()
        .enumerate()
    {
        let mut doubled = 0.0;
        for use_ in ring {
            let (swept, run) = match boundary_use_carrier_indexed(
                use_,
                resolution.entities,
                resolution.profile_work,
            )? {
                BoundaryCarrier::Line { start, end } => (
                    start.u * end.v - end.u * start.v,
                    (end.u - start.u).hypot(end.v - start.v),
                ),
                BoundaryCarrier::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => {
                    let end = start + sweep;
                    (
                        radius * radius * sweep
                            + radius
                                * (center.u * (end.sin() - start.sin())
                                    - center.v * (end.cos() - start.cos())),
                        radius * sweep.abs(),
                    )
                }
            };
            doubled += if use_.reversed { -swept } else { swept };
            length += run;
        }
        let enclosed = 0.5 * doubled.abs();
        area += if position == 0 { enclosed } else { -enclosed };
    }
    Some((area, length))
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
