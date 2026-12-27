// SPDX-License-Identifier: Apache-2.0
//! Compare the regions that a stored transition shows with the rings of the
//! stored profile.

use super::own_rings::{self, Coincident};
use super::stored_rings::{member_selections, Ring};
use super::{
    native_stream, profile_curve_selection_candidates, DesignOperandRole, DesignParameterScope,
    ScopedExtrudeProfileResolution, SketchCurveSelectionResolution,
};
use crate::design::geometry::{
    boundary_use_carrier, boundary_use_samples, detached_curves, entities_share_carrier,
    profile_nesting, sketch_geometry_parameter_range,
};
use crate::design::profiles::{
    PlanarProfileRef, RegionRing, SketchProfileBoundaryUse, SketchProfileRegion,
};
use crate::design::sketches::{Sketch, SketchEntityUse, SketchGeometry};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::planar::segment::PlanarSegment;
use cadmpeg_ir::math::planar::{encloses, polygon_area_twice};
use cadmpeg_ir::math::Point2;
use std::hash::Hash;

const CHORDS_PER_USE: u32 = 32;

pub(super) enum Checked {
    Agrees,
    Assumed(PlanarProfileRef),
    /// As `Assumed`, where edits of the Sketch after the pick explain how the
    /// outline and the stored rings differ.
    Edited(PlanarProfileRef, OutlineEdits),
    Stored(PlanarProfileRef),
    Refused,
    Unread,
}

/// How the outline of the shown regions differs from the stored rings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct OutlineEdits {
    /// Curves that no stored ring names join curves of one ring that no longer
    /// meet.
    pub(super) rejoined: bool,
    /// A curve that a stored exterior ring names is off the outline.
    pub(super) left: bool,
}

struct Stored {
    outline: FastSet<SketchEntityId>,
    named: FastSet<SketchEntityId>,
    holes: FastSet<SketchEntityId>,
    exteriors: Vec<FastSet<SketchEntityId>>,
    picked_holes: Vec<FastSet<SketchEntityId>>,
    hole_lost: Vec<FastSet<SketchEntityId>>,
    sides: FastMap<SketchEntityId, [bool; 2]>,
    hole_sides: FastMap<SketchEntityId, [bool; 2]>,
    closed: Vec<SketchProfileRegion>,
    assumed: Vec<SketchProfileRegion>,
    complete: bool,
    absent: bool,
}

struct StoredRing<Id> {
    names: FastSet<Id>,
    held: FastSet<SketchEntityId>,
}

fn current_curves<'a>(
    ring: impl Iterator<Item = Option<&'a SketchEntityId>>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> (FastSet<SketchEntityId>, bool) {
    let mut whole = true;
    let mut seen = FastSet::default();
    let mut curves = Vec::new();
    for id in ring {
        let entity = id
            .and_then(|id| resolution.profile_work.find_entity(resolution.entities, id))
            .filter(|entity| !entity.construction);
        match entity {
            Some(entity) if seen.insert(entity.id()) => curves.push(entity),
            Some(_) => {}
            None => whole = false,
        }
    }
    let detached = whole
        .then(|| {
            detached_curves(
                &curves,
                resolution.linear_tolerance,
                resolution.profile_work,
            )
        })
        .flatten()
        .filter(|detached| detached.contains(&false))
        .unwrap_or_default();
    whole &= !detached.contains(&true);
    let held = curves
        .into_iter()
        .enumerate()
        .filter(|(index, _)| detached.get(*index) != Some(&true))
        .map(|(_, entity)| entity.id().clone())
        .collect();
    (held, whole)
}

struct StoredRegion<Id> {
    exteriors: Vec<StoredRing<Id>>,
    holes: Vec<StoredRing<Id>>,
}

impl Stored {
    fn take_side(&mut self, hole: bool, curve: &SketchEntityId, reversed: bool) {
        let sides = if hole {
            &mut self.hole_sides
        } else {
            &mut self.sides
        };
        sides.entry(curve.clone()).or_default()[usize::from(reversed)] = true;
    }

    fn take_region(
        &mut self,
        rings: &[Ring],
        sketch: &Sketch,
        resolution: ScopedExtrudeProfileResolution<'_>,
    ) -> Result<bool, CodecError> {
        if let Some(region) = own_rings::region(rings, sketch, resolution, Coincident::Refused)? {
            if !self.closed.contains(&region) {
                self.closed.push(region);
            }
            return Ok(true);
        }
        self.assumed.extend(own_rings::region(
            rings,
            sketch,
            resolution,
            Coincident::AssumedWithLinesAgainstFlags,
        )?);
        Ok(false)
    }

    fn take_holes<Id: Eq + Hash>(&mut self, regions: &[StoredRegion<Id>]) {
        for (index, region) in regions.iter().enumerate() {
            let mut lost = false;
            for hole in &region.holes {
                let picked = regions
                    .iter()
                    .enumerate()
                    .filter(|(other, _)| *other != index)
                    .flat_map(|(_, other)| &other.exteriors)
                    .any(|ring| {
                        !ring.names.is_disjoint(&hole.names) && ring.held.is_subset(&hole.held)
                    });
                if hole.held.is_empty() {
                    lost |= !picked;
                } else if picked {
                    self.picked_holes.push(hole.held.clone());
                }
                self.holes.extend(hole.held.iter().cloned());
            }
            if lost {
                let around = region.exteriors.iter().flat_map(|ring| &ring.held);
                self.hole_lost.push(around.cloned().collect());
            }
        }
    }
}

pub(super) fn of_extrude(
    shown: &PlanarProfileRef,
    operand: Option<&DesignSketchProfileOperand>,
    scope: &DesignParameterScope,
    sketch: &Sketch,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Checked, CodecError> {
    let work = resolution.profile_work.with_isolated_flags();
    let rings = ScopedExtrudeProfileResolution {
        profile_work: &work,
        ..resolution
    };
    let stored = match operand {
        Some(operand) => of_operand(scope, operand, sketch, selection, rings)?,
        None => of_group(scope, sketch, selection, rings)?,
    };
    resolution.profile_work.note_skips_of(&work);
    match stored {
        Some(stored) if stored.complete => compare(shown, stored, sketch, resolution),
        _ if work.skipped() => Ok(Checked::Unread),
        Some(stored) => compare(shown, stored, sketch, resolution),
        None if operand.is_none() && !names_curves(scope, selection) => Ok(Checked::Agrees),
        None => Ok(Checked::Assumed(shown.clone())),
    }
}

pub(super) fn profile_groups<'a>(
    scope: &'a DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'a>,
) -> impl Iterator<Item = &'a DesignConstructionOperandGroup> {
    selection.groups.iter().filter(move |group| {
        native_stream(&group.id) == native_stream(&scope.id)
            && group.scope_record_index == scope.record_index
            && group.role() == DesignOperandRole::PROFILE
    })
}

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
        outline: FastSet::default(),
        named: FastSet::default(),
        holes: FastSet::default(),
        exteriors: Vec::new(),
        picked_holes: Vec::new(),
        hole_lost: Vec::new(),
        sides: FastMap::default(),
        hole_sides: FastMap::default(),
        closed: Vec::new(),
        assumed: Vec::new(),
        complete: whole,
        absent: !whole,
    };
    let mut selected_rings = Vec::new();
    for selected in regions.selected_regions() {
        let mut region = StoredRegion {
            exteriors: Vec::new(),
            holes: Vec::new(),
        };
        for (first, ring) in selected
            .own
            .iter()
            .map(|ring| (true, *ring))
            .chain(selected.atomic.iter().flatten().map(|ring| (false, *ring)))
        {
            let named = ring
                .members
                .iter()
                .map(|member| {
                    let curve = super::sketch_profile_member_entity(
                        stream,
                        owner,
                        member,
                        sketch,
                        selection.curve_identities,
                        resolution.entities,
                    );
                    (curve, member.incidence_flag)
                })
                .collect::<Vec<_>>();
            let (held, whole) = current_curves(named.iter().map(|(curve, _)| *curve), resolution);
            if first && (whole || !ring.hole) {
                for (curve, reversed) in &named {
                    if let Some(curve) = curve.filter(|curve| held.contains(*curve)) {
                        stored.take_side(ring.hole, curve, *reversed);
                    }
                }
            }
            stored.absent |= !whole;
            stored.named.extend(held.iter().cloned());
            if !ring.hole {
                stored.exteriors.push(held.clone());
            }
            if !first {
                continue;
            }
            stored.outline.extend(held.iter().cloned());
            let names = ring
                .members
                .iter()
                .map(|member| (member.curve_primary_id, member.curve_secondary_id))
                .collect();
            if ring.hole {
                region.holes.push(StoredRing { names, held });
            } else {
                region.exteriors.push(StoredRing { names, held });
            }
        }
        selected_rings.push(region);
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
            let closes = match rings {
                Some(rings) => stored.take_region(&rings, sketch, resolution)?,
                None => false,
            };
            stored.complete &= closes;
        }
        stored.complete &= selected.resolution().is_some();
    }
    stored.take_holes(&selected_rings);
    Ok(Some(stored))
}

fn of_group(
    scope: &DesignParameterScope,
    sketch: &Sketch,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Stored>, CodecError> {
    let Some(own) = own_rings::of_extrude(scope, selection, resolution, Coincident::Refused)?
    else {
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
    let rings = closed
        .iter()
        .map(|region| region_rings(region, sketch))
        .collect::<Option<Vec<_>>>();
    let mut stored = Stored {
        outline: outline.into_iter().cloned().collect(),
        named: named.into_iter().flatten().cloned().collect(),
        holes: FastSet::default(),
        exteriors: closed
            .iter()
            .filter_map(|region| exterior_curves(region, sketch))
            .map(|curves| curves.into_iter().cloned().collect())
            .collect(),
        picked_holes: Vec::new(),
        hole_lost: Vec::new(),
        sides: FastMap::default(),
        hole_sides: FastMap::default(),
        closed,
        assumed: Vec::new(),
        complete: true,
        absent: false,
    };
    stored.take_holes(&rings.unwrap_or_default());
    Ok(Some(stored))
}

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
    let Some((_, entries)) = candidates.filter(|(owner, _)| *owner == sketch.id) else {
        return Ok(None);
    };
    let mut entries = entries.into_iter();
    let mut stored = Stored {
        outline: FastSet::default(),
        named: FastSet::default(),
        holes: FastSet::default(),
        exteriors: Vec::new(),
        picked_holes: Vec::new(),
        hole_lost: Vec::new(),
        sides: FastMap::default(),
        hole_sides: FastMap::default(),
        closed: Vec::new(),
        assumed: Vec::new(),
        complete: false,
        absent: false,
    };
    let mut selected_rings = Vec::new();
    for member in member_selections(group, selection.profile_curves) {
        let Some(member) = member else {
            return Ok(None);
        };
        for group in &member.groups {
            let parts = std::iter::once(&group.region).chain(&group.further);
            for (position, loops) in parts.enumerate() {
                let first = position == 0;
                let mut exterior = Vec::new();
                let mut holes = Vec::new();
                let mut held = true;
                let mut around = FastSet::default();
                let mut rings = StoredRegion {
                    exteriors: Vec::new(),
                    holes: Vec::new(),
                };
                for stored_loop in loops {
                    let mut ring = Ring::new();
                    let mut stored_ring = StoredRing {
                        names: FastSet::default(),
                        held: FastSet::default(),
                    };
                    let named = entries
                        .by_ref()
                        .take(stored_loop.entries.len())
                        .collect::<Vec<_>>();
                    let (current, whole) = current_curves(
                        named.iter().flat_map(|curves| {
                            curves
                                .iter()
                                .map(Some)
                                .chain(curves.is_empty().then_some(None))
                        }),
                        resolution,
                    );
                    for (entry, mut curves) in stored_loop.entries.iter().zip(named) {
                        curves.retain(|curve| current.contains(curve));
                        stored.absent |= curves.is_empty();
                        stored_ring
                            .names
                            .insert((entry.primary_id, entry.secondary_id));
                        stored_ring.held.extend(curves.iter().cloned());
                        if let ([direction @ (0 | 1), piece, pieces], [curve]) =
                            (entry.entry_fields, curves.as_slice())
                        {
                            if first && (whole || stored_loop.outer) {
                                stored.take_side(!stored_loop.outer, curve, direction == 1);
                            }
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
                    if stored_loop.outer {
                        around.extend(stored_ring.held.iter().cloned());
                        rings.exteriors.push(stored_ring);
                        exterior.push(ring);
                    } else {
                        rings.holes.push(stored_ring);
                        holes.push(ring);
                    }
                }
                stored.exteriors.push(around);
                if first {
                    selected_rings.push(rings);
                }
                let composed = first && !group.further.is_empty();
                if composed || !held || exterior.len() != 1 {
                    continue;
                }
                exterior.append(&mut holes);
                stored.take_region(&exterior, sketch, resolution)?;
            }
        }
    }
    stored.take_holes(&selected_rings);
    Ok(Some(stored))
}

fn compare(
    shown: &PlanarProfileRef,
    stored: Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Checked, CodecError> {
    let regions = shown_regions(shown, &stored, sketch, resolution)?;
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
        match covers(&regions, region, sketch, resolution)? {
            Some(true) => {}
            Some(false) => lacking.push(region.clone()),
            None => return Ok(Checked::Refused),
        }
    }
    for region in &regions {
        if covers(&lacking, region, sketch, resolution)? == Some(true) {
            return Ok(Checked::Refused);
        }
    }
    regions.extend(lacking);
    for region in &stored.assumed {
        if covers(&regions, region, sketch, resolution)? != Some(true) {
            return Ok(Checked::Refused);
        }
    }
    let named = stored.absent || adds_no_outline(&regions, &stored, sketch, resolution);
    let held = holds_outline(&regions, &stored, sketch, resolution);
    if !(held || left_by_edits(&regions, &stored, sketch, resolution))
        || !(named || rejoins_rings(&regions, &stored, sketch, resolution))
        || lies_on_other_sides(&regions, &stored, sketch, resolution)?
    {
        return Ok(Checked::Refused);
    }
    let edits = OutlineEdits {
        rejoined: !named,
        left: !held,
    };
    Ok(
        match PlanarProfileRef::sketch_regions(sketch.id.clone(), regions) {
            Ok(profile) if edits == OutlineEdits::default() => Checked::Assumed(profile),
            Ok(profile) => Checked::Edited(profile, edits),
            Err(_) => Checked::Refused,
        },
    )
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Inner {
    Hole,
    HoleAndRegion,
    Part,
    Region,
}

fn inner([exterior, hole, hole_lost, shown]: [bool; 4]) -> Inner {
    match (exterior, hole) {
        (true, true) => Inner::HoleAndRegion,
        (false, true) => Inner::Hole,
        (true, false) if shown => Inner::Region,
        (false, false) if hole_lost => Inner::Hole,
        (_, false) => Inner::Part,
    }
}

fn inner_of(
    curves: &FastSet<&SketchEntityId>,
    around: &FastSet<&SketchEntityId>,
    shown: bool,
    stored: &Stored,
) -> Inner {
    let meets = |ring: &FastSet<SketchEntityId>, curves: &FastSet<&SketchEntityId>| {
        ring.iter().any(|curve| curves.contains(curve))
    };
    let exterior = stored
        .exteriors
        .iter()
        .any(|ring| meets(ring, curves) && !meets(ring, around));
    let hole_lost = stored.hole_lost.iter().any(|ring| {
        if ring.is_empty() {
            !stored.exteriors.iter().any(|ring| meets(ring, around))
        } else {
            meets(ring, around)
        }
    });
    inner([exterior, meets(&stored.holes, curves), hole_lost, shown])
}

fn given_regions(shown: &PlanarProfileRef) -> Option<Vec<SketchProfileRegion>> {
    match shown {
        PlanarProfileRef::SketchProfiles { profiles, .. } => profiles
            .as_slice()
            .iter()
            .map(|index| SketchProfileRegion::loops(*index, Vec::new()).ok())
            .collect(),
        PlanarProfileRef::SketchRegions { regions, .. } => Some(regions.as_slice().to_vec()),
        _ => None,
    }
}

fn shown_regions(
    shown: &PlanarProfileRef,
    stored: &Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Vec<SketchProfileRegion>>, CodecError> {
    let Some(given) = given_regions(shown) else {
        return Ok(None);
    };
    let by_index = matches!(shown, PlanarProfileRef::SketchProfiles { .. });
    if stored.complete && !by_index {
        return Ok(Some(given));
    }
    let nesting = profile_nesting(
        sketch,
        resolution.entities,
        resolution.linear_tolerance,
        resolution.profile_work,
    );
    if by_index && nesting.is_none() {
        return Ok(None);
    }
    let regions = given
        .iter()
        .map(|region| with_stored_holes(region, &given, nesting.as_ref(), stored, sketch))
        .collect::<Option<Vec<_>>>();
    let Some(mut regions) = regions else {
        return Ok(None);
    };
    let mut position = 0;
    while let Some(region) = regions.get(position) {
        for index in picked_loops(region, &regions, stored, sketch) {
            let picked = SketchProfileRegion::loops(index, Vec::new())
                .ok()
                .and_then(|picked| {
                    with_stored_holes(&picked, &given, nesting.as_ref(), stored, sketch)
                });
            regions.extend(picked);
        }
        position += 1;
    }
    let bounded: &[SketchProfileRegion] = if by_index { &[] } else { &given };
    own_regions(regions, bounded, stored, sketch, resolution).map(Some)
}

fn picked_loops(
    region: &SketchProfileRegion,
    regions: &[SketchProfileRegion],
    stored: &Stored,
    sketch: &Sketch,
) -> Vec<u32> {
    let mut rings = region
        .rings(sketch)
        .into_iter()
        .flatten()
        .map(|ring| ring.curves().collect::<FastSet<_>>());
    let Some(around) = rings.next() else {
        return Vec::new();
    };
    let is_picked = |hole: &FastSet<&SketchEntityId>| {
        inner_of(hole, &around, false, stored) == Inner::HoleAndRegion
            && stored
                .picked_holes
                .iter()
                .any(|ring| ring.iter().any(|curve| hole.contains(curve)))
            && !regions
                .iter()
                .any(|other| exterior_curves(other, sketch).as_ref() == Some(hole))
    };
    rings
        .filter(is_picked)
        .filter_map(|hole| {
            let index = sketch.profiles.iter().position(|profile| {
                profile
                    .iter()
                    .map(|use_| &use_.entity)
                    .collect::<FastSet<_>>()
                    == hole
            })?;
            u32::try_from(index).ok()
        })
        .collect()
}

fn with_stored_holes(
    region: &SketchProfileRegion,
    shown: &[SketchProfileRegion],
    nesting: Option<&Nesting>,
    stored: &Stored,
    sketch: &Sketch,
) -> Option<SketchProfileRegion> {
    let (SketchProfileRegion::Loops { loops }, Some(nesting)) = (region, nesting) else {
        return Some(region.clone());
    };
    let around = exterior_curves(region, sketch)?;
    let mut holes = loops.holes().to_vec();
    for index in nesting.inside(usize::try_from(loops.outer()).ok()?) {
        let curves = sketch.profiles.get(*index)?.iter().map(|use_| &use_.entity);
        let index = u32::try_from(*index).ok()?;
        let is_shown = shown.iter().any(
            |other| matches!(other, SketchProfileRegion::Loops { loops } if loops.outer() == index),
        );
        let inner = inner_of(&curves.collect(), &around, is_shown, stored);
        if matches!(inner, Inner::Hole | Inner::HoleAndRegion) && !holes.contains(&index) {
            holes.push(index);
        }
    }
    SketchProfileRegion::loops(loops.outer(), holes).ok()
}

fn own_regions(
    regions: Vec<SketchProfileRegion>,
    bounded: &[SketchProfileRegion],
    stored: &Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Vec<SketchProfileRegion>, CodecError> {
    let measure = |regions: &[SketchProfileRegion]| {
        regions
            .iter()
            .map(|region| Ok(polygons(region, sketch, resolution)?.unwrap_or_default()))
            .collect::<Result<Vec<_>, CodecError>>()
    };
    let rings = measure(&regions)?;
    let bounded = measure(bounded)?;
    let closed = if bounded.is_empty() {
        Vec::new()
    } else {
        measure(&stored.closed)?
    };
    let size = |rings: &[Vec<Point2>]| {
        rings
            .first()
            .and_then(|ring| polygon_area_twice(ring))
            .map_or(0.0, |area| area.get().abs())
    };
    let beside_hole = regions
        .iter()
        .zip(&rings)
        .map(|(region, polygons)| {
            area_sides(region, polygons, sketch, resolution)
                .is_some_and(|sides| lies_beside_holes(&sides, stored))
        })
        .collect::<Vec<_>>();
    let is_own = |index: usize, own: &[bool]| {
        let Some(point) = inner_point(&rings[index]) else {
            return true;
        };
        let nearest_around = |stays: &dyn Fn(usize) -> bool| {
            (0..regions.len())
                .filter(|other| {
                    stays(*other)
                        && size(&rings[*other]) > size(&rings[index])
                        && rings[*other]
                            .first()
                            .is_some_and(|ring| encloses(ring.iter().copied(), point))
                })
                .min_by(|a, b| size(&rings[*a]).total_cmp(&size(&rings[*b])))
        };
        let Some(around) = nearest_around(&|_| true) else {
            return true;
        };
        let (Some(curves), Some(exterior)) = (
            exterior_curves(&regions[index], sketch),
            exterior_curves(&regions[around], sketch),
        ) else {
            return true;
        };
        match inner_of(&curves, &exterior, true, stored) {
            Inner::HoleAndRegion | Inner::Region => true,
            Inner::Part => !in_rings(point, &rings[around]),
            Inner::Hole => {
                let Some(around) = nearest_around(&|other| own[other]) else {
                    return true;
                };
                let beside = inner_point(&rings[around]);
                let in_other_part = closed.iter().any(|part| {
                    in_rings(point, part) && beside.is_none_or(|beside| !in_rings(beside, part))
                });
                bounded
                    .get(around)
                    .is_some_and(|rings| !in_rings(point, rings))
                    && (!curves.iter().any(|curve| stored.holes.contains(*curve))
                        || beside_hole[index]
                            && !in_stored_hole(
                                point,
                                &regions[around],
                                &rings[around],
                                stored,
                                sketch,
                            ))
                    && !in_other_part
            }
        }
    };
    let mut largest_first = (0..regions.len()).collect::<Vec<_>>();
    largest_first.sort_by(|a, b| size(&rings[*b]).total_cmp(&size(&rings[*a])));
    let mut own = vec![false; regions.len()];
    for index in largest_first {
        own[index] = is_own(index, &own);
    }
    Ok(regions
        .into_iter()
        .zip(own)
        .filter_map(|(region, own)| own.then_some(region))
        .collect())
}

/// Whether `point` lies in a hole of `region` that stored hole rings alone
/// bound. `polygons` are the rings of the region.
fn in_stored_hole(
    point: Point2,
    region: &SketchProfileRegion,
    polygons: &[Vec<Point2>],
    stored: &Stored,
    sketch: &Sketch,
) -> bool {
    let rings = region.rings(sketch).into_iter().flatten();
    rings.zip(polygons).skip(1).any(|(ring, polygon)| {
        encloses(polygon.iter().copied(), point)
            && ring.curves().all(|curve| stored.holes.contains(curve))
    })
}

/// Whether each region of `shown` is a part of `area` beside its outline: it
/// lies in `area`, a curve around `area` is around it too, and none runs inside
/// it. `false` when this cannot be measured.
pub(super) fn shows_part_of(
    shown: &PlanarProfileRef,
    area: &PlanarProfileRef,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<bool, CodecError> {
    let (Some(shown), PlanarProfileRef::SketchRegions { regions: area, .. }) =
        (given_regions(shown), area)
    else {
        return Ok(false);
    };
    let area = area.as_slice();
    let Some(outline) = area
        .iter()
        .map(|region| boundary_rings(region, sketch, resolution))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(false);
    };
    let outline = outline.into_iter().flatten().flatten().collect::<Vec<_>>();
    for region in &shown {
        let beside = region_curves(region, sketch).is_some_and(|curves| {
            let outline = outline.iter().map(|use_| &use_.entity);
            curves
                .iter()
                .any(|curve| lies_on(curve, outline.clone(), resolution))
        });
        if !beside || covers(area, region, sketch, resolution)? != Some(true) {
            return Ok(false);
        }
        for use_ in &outline {
            if runs_inside(use_, region, sketch, resolution)? != Some(false) {
                return Ok(false);
            }
        }
    }
    Ok(!shown.is_empty())
}

/// Whether the middle of `use_` lies inside `region` and not on its boundary.
fn runs_inside(
    use_: &SketchProfileBoundaryUse,
    region: &SketchProfileRegion,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<bool>, CodecError> {
    let carrier = |use_: &SketchProfileBoundaryUse| {
        boundary_use_carrier(use_, resolution.entities, Some(resolution.profile_work))
    };
    let around = boundary_rings(region, sketch, resolution).and_then(|rings| {
        rings
            .iter()
            .flatten()
            .map(carrier)
            .collect::<Option<Vec<_>>>()
    });
    let (Some(segment), Some(around)) = (carrier(use_), around) else {
        return Ok(None);
    };
    let middle = segment.middle();
    if around
        .iter()
        .any(|segment| segment.distance(middle) <= resolution.linear_tolerance)
    {
        return Ok(Some(false));
    }
    contains(region, middle, sketch, resolution)
}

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
        let held = curves.into_iter().flatten().collect::<FastSet<_>>();
        stored
            .outline
            .iter()
            .all(|curve| lies_on(curve, held.iter().copied(), resolution))
    })
}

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

/// Whether an edit of the Sketch after the pick can have taken each stored
/// outline curve that is around none of `regions` off its ring.
fn left_by_edits(
    regions: &[SketchProfileRegion],
    stored: &Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> bool {
    let curves = regions
        .iter()
        .map(|region| region_curves(region, sketch))
        .collect::<Option<Vec<_>>>();
    let outer = regions
        .iter()
        .map(|region| {
            let ring = boundary_rings(region, sketch, resolution)?
                .into_iter()
                .next()?;
            Some(ring.into_iter().map(|use_| use_.entity).collect())
        })
        .collect::<Option<Vec<Vec<_>>>>();
    let (Some(curves), Some(outer)) = (curves, outer) else {
        return false;
    };
    let held = curves.into_iter().flatten().collect::<FastSet<_>>();
    stored
        .outline
        .iter()
        .filter(|curve| !lies_on(curve, held.iter().copied(), resolution))
        .all(|curve| {
            let closes =
                stored.closed.iter().chain(&stored.assumed).any(|region| {
                    region_curves(region, sketch).is_none_or(|own| own.contains(curve))
                });
            let mut rings = stored
                .exteriors
                .iter()
                .filter(|ring| ring.contains(curve))
                .peekable();
            !closes
                && !stored.holes.contains(curve)
                && rings.peek().is_some()
                && rings.all(|ring| {
                    outer
                        .iter()
                        .any(|outline| closes_without(curve, ring, outline, stored, resolution))
                })
        })
}

/// Whether every other curve of `ring` is on `outline`, which shows at one joint
/// of two of them, `x` and `y`, that `curve` left the ring there. A curve on
/// the line or circle of an outline curve is not on `outline`. Either the
/// ring names the whole outline, `x` and `y` meet at the joint, and `curve`
/// meets both, so that one of them now cuts `curve` off; or curves that no
/// stored ring names join `x` and `y`, and `curve` no longer meets both.
fn closes_without(
    curve: &SketchEntityId,
    ring: &FastSet<SketchEntityId>,
    outline: &[SketchEntityId],
    stored: &Stored,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> bool {
    let is_held = ring
        .iter()
        .filter(|other| *other != curve)
        .all(|other| outline.contains(other));
    let first = outline.iter().position(|other| ring.contains(other));
    let (true, Some(first)) = (is_held, first) else {
        return false;
    };
    let is_named = outline.iter().all(|other| ring.contains(other));
    let mut before = &outline[first];
    // Whether all curves since `before` have no name, if there are any.
    let mut run = None::<bool>;
    for other in outline[first + 1..].iter().chain(&outline[..=first]) {
        if !ring.contains(other) {
            run = Some(run.unwrap_or(true) && !stored.named.contains(other));
            continue;
        }
        let [Some(meets_before), Some(meets_other)] =
            [before, other].map(|joined| curves_meet(curve, joined, resolution))
        else {
            return false;
        };
        let meets_both = meets_before && meets_other;
        let left = match run {
            None => is_named && other != before && meets_both,
            Some(unnamed) => unnamed && !meets_both,
        };
        if left {
            return true;
        }
        before = other;
        run = None;
    }
    false
}

/// Whether two curves on different lines or circles meet. `None` when this
/// cannot be told.
fn curves_meet(
    left: &SketchEntityId,
    right: &SketchEntityId,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Option<bool> {
    let find = |id: &SketchEntityId| resolution.profile_work.find_entity(resolution.entities, id);
    let detached = detached_curves(
        &[find(left)?, find(right)?],
        resolution.linear_tolerance,
        resolution.profile_work,
    )?;
    Some(detached == [false, false])
}

/// Whether each outline curve that no stored ring names lies in a run of such
/// curves between two curves that one stored exterior ring names and that no
/// longer meet. The ring was closed there when it was stored.
fn rejoins_rings(
    regions: &[SketchProfileRegion],
    stored: &Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> bool {
    let Some(outline) = outline_curves(regions, sketch) else {
        return false;
    };
    let mut open = outline
        .into_iter()
        .filter(|curve| !lies_on(curve, stored.named.iter(), resolution))
        .collect::<FastSet<_>>();
    let unnamed = open.clone();
    for region in regions {
        let Some(rings) = boundary_rings(region, sketch, resolution) else {
            return false;
        };
        for ring in &rings {
            let curves = ring.iter().map(|use_| &use_.entity).collect::<Vec<_>>();
            let Some(first) = curves.iter().position(|curve| !unnamed.contains(curve)) else {
                return false;
            };
            let mut before = curves[first];
            let mut joins = false;
            let after_first = curves[first + 1..].iter().chain(&curves[..=first]);
            for &curve in after_first {
                if unnamed.contains(curve) {
                    open.remove(curve);
                    joins = true;
                    continue;
                }
                if joins && !were_joined(before, curve, stored, resolution) {
                    return false;
                }
                before = curve;
                joins = false;
            }
        }
    }
    open.is_empty()
}

/// Whether one stored exterior ring names both curves, and they do not meet.
fn were_joined(
    left: &SketchEntityId,
    right: &SketchEntityId,
    stored: &Stored,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> bool {
    let find = |id: &SketchEntityId| resolution.profile_work.find_entity(resolution.entities, id);
    let (Some(left_curve), Some(right_curve)) = (find(left), find(right)) else {
        return false;
    };
    let curves = [left_curve, right_curve];
    let tolerance = resolution.linear_tolerance;
    stored
        .exteriors
        .iter()
        .any(|ring| ring.contains(left) && ring.contains(right))
        && !entities_share_carrier(&curves, tolerance)
        && detached_curves(&curves, tolerance, resolution.profile_work)
            .is_some_and(|detached| detached == [true, true])
}

fn lies_on_other_sides(
    regions: &[SketchProfileRegion],
    stored: &Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<bool, CodecError> {
    let mut other = false;
    for region in regions {
        let has_side = region_curves(region, sketch)
            .is_some_and(|curves| curves.iter().any(|curve| stored.sides.contains_key(*curve)));
        if !has_side {
            continue;
        }
        let sides = polygons(region, sketch, resolution)?
            .and_then(|polygons| area_sides(region, &polygons, sketch, resolution));
        let Some(sides) = sides else {
            return Ok(false);
        };
        for (curve, reversed) in &sides {
            let Some(stated) = stored.sides.get(curve) else {
                continue;
            };
            if stated[usize::from(*reversed)] {
                return Ok(false);
            }
            other = true;
        }
    }
    Ok(other)
}

/// Each boundary curve of `region`, and whether the traversal that has the
/// region on its left runs against the curve. `polygons` are the rings of the
/// region.
fn area_sides(
    region: &SketchProfileRegion,
    polygons: &[Vec<Point2>],
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Option<Vec<(SketchEntityId, bool)>> {
    let boundary = boundary_rings(region, sketch, resolution)?;
    let mut sides = Vec::new();
    for (position, (ring, polygon)) in boundary.into_iter().zip(polygons).enumerate() {
        let area = polygon_area_twice(polygon)?;
        let left = (area.get() > 0.0) == (position == 0);
        sides.extend(
            ring.into_iter()
                .map(|use_| (use_.entity, use_.reversed == left)),
        );
    }
    Some(sides)
}

/// Whether a region with the boundary `sides` has curves of the stored hole
/// rings around it, and lies on the side of each one that the ring gives to the
/// area around the hole.
fn lies_beside_holes(sides: &[(SketchEntityId, bool)], stored: &Stored) -> bool {
    let mut beside = false;
    for (curve, reversed) in sides {
        if !stored.holes.contains(curve) {
            continue;
        }
        let expected = [!reversed, *reversed];
        if stored.hole_sides.get(curve) != Some(&expected) {
            return false;
        }
        beside = true;
    }
    beside
}

fn region_curves<'a>(
    region: &'a SketchProfileRegion,
    sketch: &'a Sketch,
) -> Option<FastSet<&'a SketchEntityId>> {
    let rings = region.rings(sketch)?.into_iter();
    Some(rings.flat_map(RegionRing::curves).collect())
}

fn exterior_curves<'a>(
    region: &'a SketchProfileRegion,
    sketch: &'a Sketch,
) -> Option<FastSet<&'a SketchEntityId>> {
    Some(region.rings(sketch)?.first()?.curves().collect())
}

fn region_rings(
    region: &SketchProfileRegion,
    sketch: &Sketch,
) -> Option<StoredRegion<SketchEntityId>> {
    let mut rings = region.rings(sketch)?.into_iter().map(|ring| {
        let held = ring.curves().cloned().collect::<FastSet<_>>();
        StoredRing {
            names: held.clone(),
            held,
        }
    });
    Some(StoredRegion {
        exteriors: vec![rings.next()?],
        holes: rings.collect(),
    })
}

fn outline_curves<'a>(
    regions: &'a [SketchProfileRegion],
    sketch: &'a Sketch,
) -> Option<Vec<&'a SketchEntityId>> {
    let mut uses = FastMap::<_, Option<()>>::default();
    for region in regions {
        let curves = region_curves(region, sketch)?.into_iter();
        cadmpeg_core::decode::extend_unique(&mut uses, curves.map(|curve| (curve, ())));
    }
    Some(
        uses.into_iter()
            .filter_map(|(curve, once)| once.map(|()| curve))
            .collect(),
    )
}

pub(super) fn lies_on<'a>(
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

pub(super) fn covers(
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
        SketchProfileRegion::Loops { loops } => loops.indices().map(whole_loop).collect(),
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
            let Some(mut points) = boundary_use_samples(
                use_,
                resolution.entities,
                Some(resolution.profile_work),
                CHORDS_PER_USE,
                resolution.ctx,
            )?
            else {
                return Ok(None);
            };
            if use_.reversed {
                points.reverse();
            }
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
pub(super) fn same_area(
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
        let mut about = None;
        for use_ in ring {
            let segment =
                boundary_use_carrier(use_, resolution.entities, Some(resolution.profile_work))?;
            let swept = segment.doubled_area(*about.get_or_insert(segment.ends().0));
            doubled += if use_.reversed { -swept } else { swept };
            length += match segment {
                PlanarSegment::Line { start, end } => (end.u - start.u).hypot(end.v - start.v),
                PlanarSegment::Arc {
                    radius,
                    start_angle,
                    end_angle,
                    ..
                } => radius.get() * (end_angle - start_angle).abs(),
            };
        }
        let enclosed = 0.5 * doubled.abs();
        area += if position == 0 { enclosed } else { -enclosed };
    }
    Some((area, length))
}

fn in_rings(point: Point2, rings: &[Vec<Point2>]) -> bool {
    rings
        .iter()
        .filter(|ring| encloses(ring.iter().copied(), point))
        .count()
        % 2
        == 1
}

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
