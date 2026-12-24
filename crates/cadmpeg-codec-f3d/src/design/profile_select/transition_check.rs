// SPDX-License-Identifier: Apache-2.0
//! Compare the regions that a stored transition shows with the rings of the
//! stored profile.

use super::own_rings::{self, Coincident, Ring};
use super::{
    native_stream, profile_curve_selection_candidates, DesignOperandRole, DesignParameterScope,
    ScopedExtrudeProfileResolution, SketchCurveSelectionResolution,
};
use crate::design::geometry::{
    boundary_use_carrier_indexed, boundary_use_samples_indexed, detached_curves,
    entities_share_carrier, point_in_polygon, profile_nesting, sketch_geometry_parameter_range,
    BoundaryCarrier,
};
use crate::design::profiles::{PlanarProfileRef, SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntityUse, SketchGeometry};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::planar::polygon_area_twice;
use cadmpeg_ir::math::Point2;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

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
    /// The regions contradict the rings or cannot be compared with them, and
    /// not every ring closes.
    Refused,
    /// The reading of the rings reached a work cap.
    Unread,
}

/// What the rings of a stored profile state.
struct Stored {
    /// The curves of the first region of each region group.
    outline: HashSet<SketchEntityId>,
    /// The curves of every ring.
    named: HashSet<SketchEntityId>,
    /// The curves of the hole rings of the first regions.
    holes: HashSet<SketchEntityId>,
    /// The held curves of each exterior ring.
    exteriors: Vec<HashSet<SketchEntityId>>,
    /// The held curves of each hole ring around another selected region.
    picked_holes: Vec<HashSet<SketchEntityId>>,
    /// The held curves of the exterior ring of each first region that has a
    /// hole ring of which the Sketch holds no curve, and that is around no
    /// other selected region.
    hole_lost: Vec<HashSet<SketchEntityId>>,
    /// The held curves of the exterior rings of the first regions: whether a
    /// ring runs in the direction of the curve, and whether one runs against it.
    sides: HashMap<SketchEntityId, [bool; 2]>,
    /// The regions whose rings close with their stored pieces.
    closed: Vec<SketchProfileRegion>,
    /// Whether `closed` is the whole profile.
    complete: bool,
    /// Whether the rings leave out a curve around the profile: a ring names a
    /// curve that [`current_curves`] leaves out, or another member adds to it.
    absent: bool,
}

/// One ring of a selected region.
struct StoredRing<Id> {
    /// The stored identities of its curves.
    names: HashSet<Id>,
    /// Its curves that the profile of the Sketch holds.
    held: HashSet<SketchEntityId>,
}

/// The curves of a stored `ring` that the profile of the Sketch still holds,
/// and whether these are all. `None` stands for a curve that the Sketch lacks.
/// Construction geometry bounds no profile. When the Sketch holds the whole
/// ring, a curve that meets none of the others was moved away from it.
fn current_curves<'a>(
    ring: impl Iterator<Item = Option<&'a SketchEntityId>>,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> (HashSet<SketchEntityId>, bool) {
    let mut whole = true;
    let mut seen = HashSet::new();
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
                sketch,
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

/// The rings of the first region of one selected region.
struct StoredRegion<Id> {
    exteriors: Vec<StoredRing<Id>>,
    holes: Vec<StoredRing<Id>>,
}

impl Stored {
    /// Take the direction in which an exterior ring holds `curve`.
    fn take_side(&mut self, curve: &SketchEntityId, reversed: bool) {
        self.sides.entry(curve.clone()).or_default()[usize::from(reversed)] = true;
    }

    /// Take the hole rings of the selected `regions`. A region that shares a
    /// curve with a hole ring of another region lies inside that hole. It is
    /// the whole hole unless its exterior ring holds another curve.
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

/// Compare the regions `shown` by the transition of `scope` with its stored
/// profile. `operand` is the operand whose region selection no other reading
/// resolves. The stored rings are read with a work budget of their own.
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
        exteriors: Vec::new(),
        picked_holes: Vec::new(),
        hole_lost: Vec::new(),
        sides: HashMap::new(),
        closed: Vec::new(),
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
            let (held, whole) =
                current_curves(named.iter().map(|(curve, _)| *curve), sketch, resolution);
            if first && !ring.hole {
                for (curve, reversed) in &named {
                    if let Some(curve) = curve.filter(|curve| held.contains(*curve)) {
                        stored.take_side(curve, *reversed);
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
            let region = match rings {
                Some(rings) => own_rings::region(&rings, sketch, resolution, Coincident::Refused)?,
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
    stored.take_holes(&selected_rings);
    Ok(Some(stored))
}

/// The stored rings of a profile group.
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
        holes: HashSet::new(),
        exteriors: closed
            .iter()
            .filter_map(|region| exterior_curves(region, sketch))
            .map(|curves| curves.into_iter().cloned().collect())
            .collect(),
        picked_holes: Vec::new(),
        hole_lost: Vec::new(),
        sides: HashMap::new(),
        closed,
        complete: true,
        absent: false,
    };
    stored.take_holes(&rings.unwrap_or_default());
    Ok(Some(stored))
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
    let Some((_, entries)) = candidates.filter(|(owner, _)| *owner == sketch.id) else {
        return Ok(None);
    };
    let mut entries = entries.into_iter();
    let mut stored = Stored {
        outline: HashSet::new(),
        named: HashSet::new(),
        holes: HashSet::new(),
        exteriors: Vec::new(),
        picked_holes: Vec::new(),
        hole_lost: Vec::new(),
        sides: HashMap::new(),
        closed: Vec::new(),
        complete: false,
        absent: false,
    };
    let mut selected_rings = Vec::new();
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
                let mut around = HashSet::new();
                let mut rings = StoredRegion {
                    exteriors: Vec::new(),
                    holes: Vec::new(),
                };
                for stored_loop in loops {
                    let mut ring = Ring::new();
                    let mut stored_ring = StoredRing {
                        names: HashSet::new(),
                        held: HashSet::new(),
                    };
                    let named = entries
                        .by_ref()
                        .take(stored_loop.entries.len())
                        .collect::<Vec<_>>();
                    let (current, _) = current_curves(
                        named.iter().flat_map(|curves| {
                            curves
                                .iter()
                                .map(Some)
                                .chain(curves.is_empty().then_some(None))
                        }),
                        sketch,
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
                            if first && stored_loop.outer {
                                stored.take_side(curve, direction == 1);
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
                // The further regions compose the first one.
                let composed = first && !group.further.is_empty();
                if composed || !held || exterior.len() != 1 {
                    continue;
                }
                exterior.append(&mut holes);
                if let Some(region) =
                    own_rings::region(&exterior, sketch, resolution, Coincident::Refused)?
                {
                    if !stored.closed.contains(&region) {
                        stored.closed.push(region);
                    }
                }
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
        match covers(&regions, region, sketch, resolution)? {
            Some(true) => {}
            Some(false) => lacking.push(region.clone()),
            None => return Ok(Checked::Refused),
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
        || lies_on_other_sides(&regions, &stored, sketch, resolution)?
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

/// What a loop or a region inside a shown region is in the profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Inner {
    /// The region around it leaves it out.
    Hole,
    /// The region around it leaves it out, and it is a region of its own or
    /// holds one.
    HoleAndRegion,
    /// It only divides the region around it.
    Part,
    /// It is a region of its own, and the region around it has no such hole.
    Region,
}

/// Decide what a loop inside a shown region is: from whether a stored exterior
/// ring names it, whether a stored hole ring names it, whether the stored
/// region around it lost a whole hole ring, and whether it is shown too.
fn inner([exterior, hole, hole_lost, shown]: [bool; 4]) -> Inner {
    match (exterior, hole) {
        (true, true) => Inner::HoleAndRegion,
        (false, true) => Inner::Hole,
        (true, false) if shown => Inner::Region,
        (false, false) if hole_lost => Inner::Hole,
        (_, false) => Inner::Part,
    }
}

/// Decide what the loop of `curves` inside the region with the exterior
/// `around` is.
fn inner_of(
    curves: &HashSet<&SketchEntityId>,
    around: &HashSet<&SketchEntityId>,
    shown: bool,
    stored: &Stored,
) -> Inner {
    let meets = |ring: &HashSet<SketchEntityId>, curves: &HashSet<&SketchEntityId>| {
        ring.iter().any(|curve| curves.contains(curve))
    };
    // The exterior ring of a part between both loops has curves of both.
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

/// The regions of `shown`, as the `stored` rings read a loop that lies inside
/// one of them. Regions that state their own boundaries stay as they are when
/// every stored ring closes.
fn shown_regions(
    shown: &PlanarProfileRef,
    stored: &Stored,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Vec<SketchProfileRegion>>, CodecError> {
    let given = match shown {
        PlanarProfileRef::SketchProfiles { profiles, .. } => profiles
            .as_slice()
            .iter()
            .map(|index| SketchProfileRegion::loops(*index, Vec::new()).ok())
            .collect::<Option<Vec<_>>>(),
        PlanarProfileRef::SketchRegions { regions, .. } => Some(regions.as_slice().to_vec()),
        _ => None,
    };
    let Some(given) = given else {
        return Ok(None);
    };
    let by_index = matches!(shown, PlanarProfileRef::SketchProfiles { .. });
    if stored.complete && !by_index {
        return Ok(Some(given));
    }
    let nesting = profile_nesting(sketch, resolution.entities, resolution.linear_tolerance);
    if by_index && nesting.is_none() {
        return Ok(None);
    }
    let regions = given
        .iter()
        .map(|region| with_stored_holes(region, &given, nesting.as_deref(), stored, sketch))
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
                    with_stored_holes(&picked, &given, nesting.as_deref(), stored, sketch)
                });
            regions.extend(picked);
        }
        position += 1;
    }
    let bounded: &[SketchProfileRegion] = if by_index { &[] } else { &given };
    own_regions(regions, bounded, stored, sketch, resolution).map(Some)
}

/// The holes of `region` that are whole loops of the Sketch and selected
/// regions of their own, and that no one of `regions` stands for.
fn picked_loops(
    region: &SketchProfileRegion,
    regions: &[SketchProfileRegion],
    stored: &Stored,
    sketch: &Sketch,
) -> Vec<u32> {
    let (Some(around), Some(holes)) =
        (exterior_curves(region, sketch), hole_curves(region, sketch))
    else {
        return Vec::new();
    };
    let is_picked = |hole: &HashSet<&SketchEntityId>| {
        inner_of(hole, &around, false, stored) == Inner::HoleAndRegion
            && stored
                .picked_holes
                .iter()
                .any(|ring| ring.iter().any(|curve| hole.contains(curve)))
            && !regions
                .iter()
                .any(|other| exterior_curves(other, sketch).as_ref() == Some(hole))
    };
    holes
        .into_iter()
        .filter(is_picked)
        .filter_map(|hole| {
            let index = sketch.profiles.iter().position(|profile| {
                profile
                    .iter()
                    .map(|use_| &use_.entity)
                    .collect::<HashSet<_>>()
                    == hole
            })?;
            u32::try_from(index).ok()
        })
        .collect()
}

/// `region` with the loops directly inside it that are holes.
fn with_stored_holes(
    region: &SketchProfileRegion,
    shown: &[SketchProfileRegion],
    nesting: Option<&[Vec<usize>]>,
    stored: &Stored,
    sketch: &Sketch,
) -> Option<SketchProfileRegion> {
    let (SketchProfileRegion::Loops { loops }, Some(nesting)) = (region, nesting) else {
        return Some(region.clone());
    };
    let around = exterior_curves(region, sketch)?;
    let mut holes = loops.holes().to_vec();
    for index in nesting.get(usize::try_from(loops.outer()).ok()?)? {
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

/// `regions` without each one that is a hole of the region around it, or that
/// this region covers and no stored exterior ring names. `bounded` holds the
/// first of `regions` as they are shown, when they state their own boundaries. A
/// lost hole ring does not stand for a region that the nearest `bounded` region
/// that stays around it leaves out, unless a stored part that closes covers that
/// region and not the one around it.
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
                            .is_some_and(|ring| point_in_polygon(point, ring))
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
                    && !curves.iter().any(|curve| stored.holes.contains(*curve))
                    && !in_other_part
            }
        }
    };
    // The regions around a region are larger, so they are decided before it.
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

/// Whether `regions` have a held exterior curve around them, and each one has
/// the area on the side that its stored ring leaves out. The area is left of an
/// exterior ring. `false` when a region with such a curve cannot be measured.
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
        let Some((boundary, polygons)) =
            boundary_rings(region, sketch, resolution).zip(polygons(region, sketch, resolution)?)
        else {
            return Ok(false);
        };
        for (position, (ring, polygon)) in boundary.iter().zip(&polygons).enumerate() {
            let Some(area) = polygon_area_twice(polygon) else {
                return Ok(false);
            };
            let left = (area.get() > 0.0) == (position == 0);
            for use_ in ring {
                let Some(sides) = stored.sides.get(&use_.entity) else {
                    continue;
                };
                let reversed = use_.reversed == left;
                if sides[usize::from(reversed)] {
                    return Ok(false);
                }
                other = true;
            }
        }
    }
    Ok(other)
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

/// The curves of the exterior ring of `region`.
fn exterior_curves<'a>(
    region: &'a SketchProfileRegion,
    sketch: &'a Sketch,
) -> Option<HashSet<&'a SketchEntityId>> {
    match region {
        SketchProfileRegion::Loops { loops } => {
            let profile = sketch.profiles.get(usize::try_from(loops.outer()).ok()?)?;
            Some(profile.iter().map(|use_| &use_.entity).collect())
        }
        SketchProfileRegion::Trimmed { outer_boundary, .. } => {
            Some(outer_boundary.iter().map(|use_| &use_.entity).collect())
        }
    }
}

/// The curves of each hole ring of `region`.
fn hole_curves<'a>(
    region: &'a SketchProfileRegion,
    sketch: &'a Sketch,
) -> Option<Vec<HashSet<&'a SketchEntityId>>> {
    match region {
        SketchProfileRegion::Loops { loops } => loops
            .holes()
            .iter()
            .map(|index| {
                let profile = sketch.profiles.get(usize::try_from(*index).ok()?)?;
                Some(profile.iter().map(|use_| &use_.entity).collect())
            })
            .collect(),
        SketchProfileRegion::Trimmed {
            hole_boundaries, ..
        } => Some(
            hole_boundaries
                .iter()
                .map(|hole| hole.iter().map(|use_| &use_.entity).collect())
                .collect(),
        ),
    }
}

/// The rings of a region whose curves the Sketch holds.
fn region_rings(
    region: &SketchProfileRegion,
    sketch: &Sketch,
) -> Option<StoredRegion<SketchEntityId>> {
    let ring = |curves: HashSet<&SketchEntityId>| {
        let held = curves.into_iter().cloned().collect::<HashSet<_>>();
        StoredRing {
            names: held.clone(),
            held,
        }
    };
    Some(StoredRegion {
        exteriors: vec![ring(exterior_curves(region, sketch)?)],
        holes: hole_curves(region, sketch)?.into_iter().map(ring).collect(),
    })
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
