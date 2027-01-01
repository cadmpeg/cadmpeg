// SPDX-License-Identifier: Apache-2.0
//! Read a stored profile that names curves its Sketch no longer holds.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::ellipse_rings::region_of_whole_curves;
use super::own_rings::{self, sole_region, Coincident};
use super::stored_rings::{member_selections, rings, Entry, Loop, StoredRegion};
use super::{
    native_stream, transition_check, DesignOperandRole, DesignParameterScope,
    EntitySelectionPathResolution, ScopedExtrudeProfileResolution, SketchCurveSelectionResolution,
};
use crate::container::ContainerScan;
use crate::design::decode::operands::tracked_curves::{bind_tracked_curves, TrackedCurve};
use crate::design::extrusions::{AbsentProfileCurves, Extrusion};
use crate::design::geometry::counted_incidence::named_pieces::{
    members_of_whole_curves, named_piece, piece_counts,
};
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::geometry::{
    arrangement_regions_matching_member_rings, entities_share_carrier, ProfileGeometryWork,
};
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::scope_members::ScopeGroups;
use crate::design::sketch_curves::{native_stream_fast, CurveName, SketchCurveIndex};
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse};
use crate::loss::F3dLossCode;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection;
use cadmpeg_f3d_native::records::topology::sketch_profile::{
    DesignSketchProfileOperand, DesignSketchProfileRegionSelection,
};
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub(super) mod construction_curves;
mod later_chains;
mod later_curves;

/// The entries of the curves inside the area of `region` that do not lie
/// between two parts, each with the position of its ring. The first region
/// does not name these curves. A curve between two parts is listed in both
/// directions, and an absent curve piece by piece, or in all of its pieces in
/// each direction: the ring of each part has its own piece count.
fn one_sided_curves<'a>(
    region: &'a StoredRegion,
    held: &HeldCurves<'_>,
) -> Vec<(usize, &'a Entry)> {
    let outline = region
        .first
        .iter()
        .flat_map(|stored| &stored.entries)
        .map(Entry::identity)
        .collect::<HashSet<_>>();
    let mut inner = BTreeMap::<_, Vec<(usize, &Entry)>>::new();
    for (ring, stored) in region.further.iter().flatten().enumerate() {
        for entry in &stored.entries {
            if !outline.contains(&entry.identity()) {
                inner
                    .entry(entry.identity())
                    .or_default()
                    .push((ring, entry));
            }
        }
    }
    inner.retain(|(primary, _), entries| {
        let [mut along, mut against] = [false, true].map(|reversed| {
            entries
                .iter()
                .filter(|(_, entry)| entry.reversed == reversed)
                .map(|(_, entry)| entry.piece)
                .collect::<Vec<_>>()
        });
        if held.holds(*primary) {
            return along.is_empty() || against.is_empty();
        }
        along.sort_unstable();
        against.sort_unstable();
        along != against && !(are_whole(&along) && are_whole(&against))
    });
    inner.into_values().flatten().collect()
}

/// Whether sorted entries name each piece of their curve once.
fn are_whole(pieces: &[[u32; 2]]) -> bool {
    pieces.first().is_some_and(|[_, count]| {
        pieces
            .iter()
            .copied()
            .eq((1..=*count).map(|ordinal| [ordinal, *count]))
    })
}

fn lies_on_a_curve<'a>(
    point: Point2,
    mut entries: impl Iterator<Item = &'a Entry>,
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> bool {
    entries.any(|entry| {
        held.entity(entry)
            .and_then(|id| {
                let work = resolution.profile_work;
                work.find_entity(resolution.entities, &id)
            })
            .and_then(|curve| curve.geometry.whole_segment())
            .is_some_and(|curve| curve.distance(point) <= resolution.linear_tolerance)
    })
}

/// The piece that `entry` names in the ring `ring` of the further regions, with
/// the position of the hole ring of the first region that it joins to the rest
/// of its ring. The ring lists the outline of a part and a hole in it as one
/// exterior ring then, and it lists the piece between them once.
fn bridge_to_a_hole(
    region: &StoredRegion,
    (ring, entry): (usize, &Entry),
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Option<(usize, PlanarSegment)> {
    let stored = region.further.iter().flatten().nth(ring)?;
    let curves = rings(std::slice::from_ref(stored), |entry| held.entity(entry))?.pop()?;
    let piece = named_piece(
        &curves,
        &held.entity(entry)?,
        resolution.entities,
        resolution.linear_tolerance,
        resolution.profile_work,
    )?;
    let listed = stored
        .entries
        .iter()
        .map(Entry::identity)
        .collect::<HashSet<_>>();
    let joins = |hole: &Loop| {
        let names = hole
            .entries
            .iter()
            .map(Entry::identity)
            .collect::<HashSet<_>>();
        let on_hole = |point| lies_on_a_curve(point, hole.entries.iter(), held, resolution);
        let on_rest = |point| {
            let rest = stored.entries.iter().filter(|other| {
                other.identity() != entry.identity() && !names.contains(&other.identity())
            });
            lies_on_a_curve(point, rest, held, resolution)
        };
        let (from, to) = piece.ends();
        names.is_subset(&listed)
            && ((on_hole(from) && on_rest(to)) || (on_hole(to) && on_rest(from)))
    };
    let mut holes = region
        .first
        .iter()
        .enumerate()
        .filter(|(_, stored)| !stored.outer)
        .filter(|(_, hole)| joins(hole));
    let (Some((hole, _)), None) = (holes.next(), holes.next()) else {
        return None;
    };
    Some((hole, piece))
}

/// The pieces that join a hole to the outline of its part alone, and the curves
/// of `one_sided` without such a piece. Two curves of one ring to the same hole
/// can divide the area between them, so neither counts.
fn apart_from_bridges<'a>(
    region: &StoredRegion,
    one_sided: Vec<(usize, &'a Entry)>,
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> (Vec<PlanarSegment>, Vec<(usize, &'a Entry)>) {
    let found = one_sided
        .iter()
        .map(|(ring, entry)| {
            let (hole, piece) = bridge_to_a_hole(region, (*ring, entry), held, resolution)?;
            Some(((*ring, hole), piece))
        })
        .collect::<Vec<_>>();
    let mut bridges = Vec::new();
    let mut others = Vec::new();
    for (one, bridge) in one_sided.into_iter().zip(&found) {
        let sole = bridge.filter(|(joined, _)| {
            let same = found.iter().flatten().filter(|(other, _)| other == joined);
            same.count() == 1
        });
        match sole {
            Some((_, piece)) => bridges.push(piece),
            None => others.push(one),
        }
    }
    (bridges, others)
}

/// Whether the curves can lie in pairs along cuts into the parts: a ring that
/// runs along a cut and back lists one curve of a pair on each way, and it
/// lists the curves around its part too.
fn line_cuts(region: &StoredRegion, one_sided: &[(usize, &Entry)]) -> bool {
    let mut names = HashSet::new();
    let mut counts = BTreeMap::<usize, usize>::new();
    for (ring, entry) in one_sided {
        if !names.insert(entry.identity()) {
            return false;
        }
        let count = counts.entry(*ring).or_default();
        let Some(next) = count.checked_add(1_usize) else {
            return false;
        };
        *count = next;
    }
    region
        .further
        .iter()
        .flatten()
        .enumerate()
        .all(|(ring, stored)| {
            counts
                .get(&ring)
                .is_none_or(|count| (count & 1_usize) == 0_usize && *count < stored.entries.len())
        })
}

/// Whether each of the curves that the Sketch still holds lies inside `area`,
/// along another one of its ring or, for want of one, in a pair with a lost
/// curve of its ring.
fn lie_inside(
    one_sided: &[(usize, &Entry)],
    area: &SketchProfileRegion,
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<bool, CodecError> {
    let mut rings = BTreeMap::<usize, (Vec<&SketchEntity>, usize)>::new();
    for (ring, entry) in one_sided {
        let (curves, lost) = rings.entry(*ring).or_default();
        if !held.holds(entry.primary_id) {
            *lost = lost
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("lost curve count overflows usize"))?;
            continue;
        }
        let curve = held
            .entity(entry)
            .and_then(|id| {
                resolution
                    .profile_work
                    .find_entity(resolution.entities, &id)
            })
            .and_then(|entity| Some((entity, entity.geometry.whole_segment()?.middle())));
        let Some((entity, middle)) = curve else {
            return Ok(false);
        };
        curves.push(entity);
        if transition_check::is_inside(middle, area, held.sketch, resolution)? != Some(true) {
            return Ok(false);
        }
    }
    let runs_along = |curve: &SketchEntity, other: &SketchEntity| {
        let reaches = |from: &SketchEntity, to: &SketchEntity| {
            let segments = (from.geometry.whole_segment(), to.geometry.whole_segment());
            matches!(segments, (Some(from), Some(to))
                if from.distance(to.middle()) <= resolution.linear_tolerance)
        };
        curve.id() != other.id()
            && entities_share_carrier(&[curve, other], resolution.linear_tolerance)
            && (reaches(curve, other) || reaches(other, curve))
    };
    Ok(rings.values().all(|(curves, lost)| {
        let alone = curves
            .iter()
            .filter(|curve| !curves.iter().any(|other| runs_along(curve, other)))
            .count();
        alone <= *lost
    }))
}

struct StoredProfile<'a> {
    stream: &'a str,
    owner: u32,
    counted: bool,
    regions: Vec<StoredRegion>,
}

impl<'a> StoredProfile<'a> {
    fn of(
        scope: &'a DesignParameterScope,
        groups: &ScopeGroups<'_>,
        profile_curves: &[DesignProfileCurveSelection],
    ) -> Option<Self> {
        let stream = native_stream(&scope.id)?;
        if let Some((operand, selection)) = scope
            .extrude_profile()
            .and_then(|operand| Some((operand, operand.planar_region_selection()?)))
        {
            return Self::of_operand(stream, operand, selection);
        }
        let mut groups = groups
            .of_scope(scope)
            .iter()
            .filter(|group| group.role() == DesignOperandRole::PROFILE);
        let group = groups.next().filter(|_| groups.next().is_none())?;
        Self::of_group(stream, group, profile_curves)
    }

    fn of_operand(
        stream: &'a str,
        operand: &DesignSketchProfileOperand,
        selection: &DesignSketchProfileRegionSelection,
    ) -> Option<Self> {
        Some(Self {
            stream,
            owner: u32::try_from(operand.entity_id.suffix()).ok()?,
            counted: true,
            regions: selection
                .selected_regions()
                .iter()
                .map(StoredRegion::of_operand)
                .collect(),
        })
    }

    fn of_group(
        stream: &'a str,
        group: &DesignConstructionOperandGroup,
        profile_curves: &[DesignProfileCurveSelection],
    ) -> Option<Self> {
        let mut owner = None;
        let mut regions = Vec::new();
        for selection in member_selections(group, profile_curves)? {
            let named = selection.owner_text.parse::<u32>().ok()?;
            if owner.is_some_and(|owner| owner != named) {
                return None;
            }
            owner = Some(named);
            for group in &selection.groups {
                regions.push(StoredRegion::of_selection(group)?);
            }
        }
        Some(Self {
            stream,
            owner: owner?,
            counted: false,
            regions,
        })
    }

    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.regions
            .iter()
            .flat_map(|region| std::iter::once(&region.first).chain(&region.further))
            .flatten()
            .flat_map(|stored| &stored.entries)
    }
}

pub(crate) fn bind_absent_profile_curves(
    scan: &ContainerScan,
    extrusions: &mut [Extrusion<'_>],
    groups: &[DesignConstructionOperandGroup],
    profile_curves: &[DesignProfileCurveSelection],
    curve_identities: &[SketchCurveIdentity],
) -> Result<(), CodecError> {
    let mut held = HashSet::with_capacity(curve_identities.len());
    for curve in curve_identities {
        if let (Some(stream), Some(owner)) = (native_stream_fast(&curve.id), curve.owner_reference)
        {
            held.insert((stream, owner, curve.primary_id.get()));
        }
    }
    let owners = held
        .iter()
        .map(|(stream, owner, _)| (*stream, *owner))
        .collect::<HashSet<_>>();
    let mut any = false;
    let scope_groups = ScopeGroups::of(groups);
    for extrusion in &mut *extrusions {
        let Some(stored) = StoredProfile::of(extrusion.scope, &scope_groups, profile_curves)
            .filter(|stored| owners.contains(&(stored.stream, stored.owner)))
        else {
            continue;
        };
        let identities = stored
            .entries()
            .map(|entry| entry.primary_id)
            .filter(|primary| !held.contains(&(stored.stream, stored.owner, *primary)))
            .collect::<BTreeSet<_>>();
        if !identities.is_empty() {
            any = true;
            extrusion.absent_curves = Some(AbsentProfileCurves {
                identities,
                tracked: Vec::new(),
            });
        }
    }
    if any {
        bind_tracked_curves(scan, extrusions)?;
    }
    Ok(())
}

struct HeldCurves<'a> {
    sketch: &'a Sketch,
    stream: &'a str,
    owner: u32,
    curves: &'a SketchCurveIndex<'a>,
}

impl<'a> HeldCurves<'a> {
    fn of<'s, 'c>(
        stored: &'s StoredProfile<'s>,
        path: &'s EntitySelectionPathResolution<'s>,
        curves: &'c SketchCurveIndex<'c>,
    ) -> Option<HeldCurves<'a>>
    where
        's: 'a,
        'c: 'a,
    {
        let placement = DesignSketchPlacement::sole_of_suffix(
            path.placements,
            stored.stream,
            stored.owner.into(),
        )?;
        let id = crate::record_ids::neutral_sketch_id(placement);
        let sketch = path.sketches.iter().find(|sketch| sketch.id == id)?;
        Some(HeldCurves {
            sketch,
            stream: stored.stream,
            owner: stored.owner,
            curves,
        })
    }

    fn name(&self, primary: u64, secondary: u64) -> CurveName<'_> {
        CurveName::of_entry(self.stream, self.owner, primary, secondary)
    }

    fn holds(&self, primary_id: u64) -> bool {
        self.curves.named(self.name(primary_id, 0)).next().is_some()
    }

    fn holds_one(&self, primary_id: u64) -> bool {
        self.curves.sole(self.name(primary_id, 0)).is_some()
    }

    /// The primary identities in the rings of the first region of `region`
    /// that no curve of the Sketch has.
    fn lost_in(&self, region: &StoredRegion) -> BTreeSet<u64> {
        region
            .first
            .iter()
            .flat_map(|stored| &stored.entries)
            .map(|entry| entry.primary_id)
            .filter(|primary| !self.holds(*primary))
            .collect()
    }

    fn entity(&self, entry: &Entry) -> Option<SketchEntityId> {
        let curve = self
            .curves
            .sole(self.name(entry.primary_id, entry.secondary_id))?;
        Some(self.curves.entity_id(&self.sketch.id, curve))
    }
}

struct Run {
    curves: BTreeSet<u64>,
    before: u64,
    after: u64,
}

fn absent_runs(stored: &Loop, held: &HeldCurves<'_>, tracked: &[TrackedCurve]) -> Option<Vec<Run>> {
    let mut links = BTreeMap::new();
    for entry in &stored.entries {
        if held.holds(entry.primary_id) {
            continue;
        }
        let mut ends = tracked
            .iter()
            .filter(|curve| {
                (curve.primary_id, curve.secondary_id) == (entry.primary_id, entry.secondary_id)
            })
            .filter_map(|curve| {
                let [first, second] = &curve.ends;
                match (first.as_slice(), second.as_slice()) {
                    ([first], [second]) => Some([*first, *second]),
                    _ => None,
                }
            })
            .filter(|ends| {
                ends.iter()
                    .all(|end| stored.entries.iter().any(|entry| entry.primary_id == *end))
            })
            .collect::<Vec<_>>();
        ends.sort_unstable();
        ends.dedup();
        let [[first, second]] = ends.as_slice() else {
            return None;
        };
        let link = if entry.reversed {
            (*second, *first)
        } else {
            (*first, *second)
        };
        if links.insert(entry.primary_id, link).is_some() {
            return None;
        }
    }
    let mut runs = Vec::new();
    let mut taken = 0usize;
    for (head, (before, after)) in &links {
        if !held.holds(*before) {
            continue;
        }
        let mut run = Run {
            curves: BTreeSet::from([*head]),
            before: *before,
            after: *after,
        };
        let mut last = *head;
        while let Some((before, after)) = links.get(&run.after) {
            if *before != last || !run.curves.insert(run.after) {
                return None;
            }
            last = run.after;
            run.after = *after;
        }
        taken = taken.checked_add(run.curves.len())?;
        runs.push(run);
    }
    (taken == links.len()).then_some(runs)
}

/// When the results hold different curves, those with a curve that another
/// loop of the stored profile names drop out: that curve was in the Sketch
/// with the absent ones when the selection was stored, so it did not take
/// their place. The flag states whether results dropped out.
fn chains(
    run: &Run,
    stored: &Loop,
    named: &HashSet<u64>,
    held: &HeldCurves<'_>,
    tracked: &[TrackedCurve],
    work: &ProfileGeometryWork,
) -> Option<(Vec<Vec<Entry>>, bool)> {
    let taken = stored
        .entries
        .iter()
        .map(|entry| entry.primary_id)
        .collect::<HashSet<_>>();
    let candidates = tracked
        .iter()
        .filter(|curve| held.holds(curve.primary_id) && !taken.contains(&curve.primary_id))
        .collect::<Vec<_>>();
    let mut found = Vec::<Vec<Entry>>::new();
    let mut steps = candidates.len().checked_mul(2_usize)?;
    let mut open = vec![(run.before, None::<&[u64]>, Vec::<Entry>::new())];
    while let Some((previous, exits, path)) = open.pop() {
        if !work.charge_walks(
            path.len()
                .checked_add(1_usize)
                .and_then(|len| candidates.len().checked_mul(len)),
        ) {
            return None;
        }
        for curve in &candidates {
            if exits.is_some_and(|exits| !exits.contains(&curve.primary_id))
                || path
                    .iter()
                    .any(|entry| entry.primary_id == curve.primary_id)
            {
                continue;
            }
            for (entered, other) in [(0_usize, 1_usize), (1_usize, 0_usize)] {
                if !curve.ends[entered].contains(&previous) {
                    continue;
                }
                steps = steps.checked_sub(1_usize)?;
                let exits = curve.ends[other].as_slice();
                let mut path = path.clone();
                path.push(Entry {
                    primary_id: curve.primary_id,
                    secondary_id: curve.secondary_id,
                    reversed: entered == 1,
                    piece: [1, 1],
                });
                if !exits.contains(&run.after) {
                    open.push((curve.primary_id, Some(exits), path));
                } else if !found.contains(&path) {
                    found.push(path);
                }
            }
        }
    }
    let names = |path: &[Entry]| {
        path.iter()
            .map(|entry| (entry.primary_id, entry.secondary_id))
            .collect::<BTreeSet<_>>()
    };
    let same = |found: &[Vec<Entry>]| {
        let first = names(found.first()?);
        found.iter().all(|path| names(path) == first).then_some(())
    };
    if same(&found).is_some() {
        return Some((found, false));
    }
    found.retain(|path| !path.iter().any(|entry| named.contains(&entry.primary_id)));
    same(&found)?;
    Some((found, true))
}

struct CurrentLoop {
    held: Loop,
    runs: Vec<Vec<Vec<Entry>>>,
    settled: bool,
}

impl CurrentLoop {
    /// `named` holds the primary identities that the other loops of the
    /// stored profile name.
    fn of(
        stored: &Loop,
        named: &HashSet<u64>,
        held: &HeldCurves<'_>,
        tracked: &[TrackedCurve],
        work: &ProfileGeometryWork,
    ) -> Option<Self> {
        if stored
            .entries
            .iter()
            .all(|entry| held.holds(entry.primary_id))
        {
            return Some(Self {
                held: stored.clone(),
                runs: Vec::new(),
                settled: true,
            });
        }
        if !stored.outer {
            return None;
        }
        let absent = absent_runs(stored, held, tracked)?;
        let mut settled = matches!(absent.as_slice(), [run] if run.before != run.after);
        let mut runs = Vec::new();
        for run in &absent {
            let (chains, dropped) = chains(run, stored, named, held, tracked, work)?;
            settled &= !dropped
                && chains.len() == 1
                && chains
                    .iter()
                    .flatten()
                    .map(|entry| entry.primary_id)
                    .chain([run.before, run.after])
                    .all(|primary| held.holds_one(primary));
            runs.push(chains);
        }
        let mut current = stored.clone();
        current.entries.retain(|entry| held.holds(entry.primary_id));
        Some(Self {
            held: current,
            runs,
            settled,
        })
    }

    fn readings(&self) -> Option<usize> {
        self.runs
            .iter()
            .try_fold(1_usize, |count, chains| count.checked_mul(chains.len()))
    }

    fn curves(&self) -> Option<usize> {
        self.runs
            .iter()
            .filter_map(|chains| chains.iter().map(Vec::len).max())
            .try_fold(self.held.entries.len(), usize::checked_add)
    }

    fn reading(&self, index: &mut usize) -> Option<Loop> {
        let mut reading = self.held.clone();
        for chains in &self.runs {
            let choice = index.checked_rem(chains.len())?;
            reading.entries.extend(chains.get(choice)?.iter().cloned());
            *index = index.checked_div(chains.len())?;
        }
        Some(reading)
    }
}

fn current_region(
    part: &[CurrentLoop],
    held: &HeldCurves<'_>,
    entities: &[&SketchEntity],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<SketchProfileRegion>, CodecError> {
    let work = resolution.profile_work;
    let readings = part.iter().try_fold(1_usize, |count, stored| {
        count.checked_mul(stored.readings()?)
    });
    let curves = part.iter().try_fold(entities.len(), |count, stored| {
        count.checked_add(stored.curves()?)
    });
    let walks = readings
        .zip(curves)
        .and_then(|(readings, curves)| readings.checked_mul(curves));
    let (Some(readings), true) = (readings, work.charge_walks(walks)) else {
        return Ok(None);
    };
    let mut found = None;
    for mut index in 0..readings {
        let Some(reading) = part
            .iter()
            .map(|stored| stored.reading(&mut index))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        match enclosed(&reading, held, entities, resolution)? {
            Some(_) if found.is_some() => return Ok(None),
            Some(region) => found = Some(region),
            None if work.skipped() => return Ok(None),
            None => {}
        }
    }
    Ok(found)
}

fn enclosed(
    loops: &[Loop],
    held: &HeldCurves<'_>,
    entities: &[&SketchEntity],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<SketchProfileRegion>, CodecError> {
    let Some(rings) = loops
        .iter()
        .map(|stored| {
            stored
                .entries
                .iter()
                .map(|entry| {
                    Some(SketchEntityUse {
                        entity: held.entity(entry)?,
                        reversed: entry.reversed,
                    })
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let named = rings
        .iter()
        .flatten()
        .map(|use_| &use_.entity)
        .collect::<HashSet<_>>();
    let own = entities
        .iter()
        .filter(|entity| named.contains(entity.id()))
        .map(|entity| (*entity).clone())
        .collect::<Vec<_>>();
    if own.iter().any(|entity| entity.construction) {
        return Ok(None);
    }
    let (selected, assumed) = resolution.profile_work.assuming(|| {
        arrangement_regions_matching_member_rings(
            held.sketch,
            &own,
            &rings,
            &HashSet::new(),
            resolution.linear_tolerance,
            resolution.profile_work,
            resolution.ctx,
        )
    });
    let Some(selected) = selected? else {
        return Ok(None);
    };
    if assumed || selected.assumptions != ProfileNotes::NONE {
        return Ok(None);
    }
    Ok(sole_region(
        &selected.regions,
        held.sketch,
        resolution.entities,
        resolution.linear_tolerance,
        resolution.profile_work,
    ))
}

/// The Sketch that the stored profile of `scope` names curves of.
pub(super) fn stored_sketch<'a>(
    scope: &'a DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'a>,
    _curves: &SketchCurveIndex<'_>,
) -> Option<&'a Sketch> {
    let stored = StoredProfile::of(scope, selection.groups, selection.paths.profile_curves)?;
    let placement = DesignSketchPlacement::sole_of_suffix(
        selection.paths.placements,
        stored.stream,
        stored.owner.into(),
    )?;
    let id = crate::record_ids::neutral_sketch_id(placement);
    selection
        .paths
        .sketches
        .iter()
        .find(|sketch| sketch.id == id)
}

/// Whether the profile groups of `scope`, if there are any, add nothing to its
/// counted region selection.
fn rings_are_whole(
    scope: &DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'_>,
) -> bool {
    scope
        .extrude_profile()
        .filter(|operand| operand.planar_region_selection().is_some())
        .is_none_or(|operand| own_rings::operand_is_whole(scope, operand, selection))
}

pub(super) fn from_outlines(
    scope: &DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    coincident: Coincident,
    curves: &SketchCurveIndex<'_>,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    if !rings_are_whole(scope, selection) {
        return Ok(None);
    }
    let Some(stored) = StoredProfile::of(scope, selection.groups, selection.paths.profile_curves)
    else {
        return Ok(None);
    };
    let Some(held) = HeldCurves::of(&stored, &selection.paths, curves) else {
        return Ok(None);
    };
    let area = |loops: &[Loop]| match rings(loops, |entry| held.entity(entry)) {
        Some(rings) => own_rings::region(&rings, held.sketch, resolution, coincident),
        None => Ok(None),
    };
    let mut areas = Vec::new();
    let mut outlined = false;
    for region in &stored.regions {
        let assumed = resolution.profile_work.assumed();
        let mut parts = Vec::new();
        for loops in &region.further {
            match area(loops)? {
                Some(part) => parts.push(part),
                None => {
                    parts.clear();
                    break;
                }
            }
        }
        if !region.is_composed() {
            return Ok(None);
        }
        if parts.is_empty() {
            resolution.profile_work.set_assumed(assumed);
            outlined |= !region.further.is_empty();
            let one_sided = one_sided_curves(region, &held);
            let (bridges, one_sided) = apart_from_bridges(region, one_sided, &held, resolution);
            let outline = if line_cuts(region, &one_sided) {
                area(&region.first)?
            } else {
                None
            };
            let Some(outline) = outline else {
                return Ok(None);
            };
            if !lie_inside(&one_sided, &outline, &held, resolution)? {
                return Ok(None);
            }
            for bridge in &bridges {
                let joins = transition_check::joins_boundary_inside(
                    bridge,
                    &outline,
                    held.sketch,
                    resolution,
                )?;
                if joins != Some(true) {
                    return Ok(None);
                }
            }
            parts.push(outline);
        }
        for part in parts {
            if !areas.contains(&part) {
                areas.push(part);
            }
        }
    }
    if !outlined {
        return Ok(None);
    }
    Ok(PlanarProfileRef::sketch_regions(held.sketch.id.clone(), areas).ok())
}

/// A profile that the stored rings state although the Sketch lost curves of
/// them.
pub(super) struct StaleProfile {
    pub(super) selected: PlanarProfileRef,
    /// What stands for the lost curves, as a part of the loss message.
    pub(super) reading: String,
}

/// The profile of stored rings that close without the lost curves, or with
/// later curves in the places of these curves.
pub(super) fn from_rings(
    scope: &DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    curves: &SketchCurveIndex<'_>,
) -> Result<Option<StaleProfile>, CodecError> {
    if !rings_are_whole(scope, selection) {
        return Ok(None);
    }
    let Some(stored) = StoredProfile::of(scope, selection.groups, selection.paths.profile_curves)
    else {
        return Ok(None);
    };
    let Some(held) = HeldCurves::of(&stored, &selection.paths, curves) else {
        return Ok(None);
    };
    without_lost_curves(&stored, &held, selection.paths.curve_identities, resolution)
}

/// The profile of `stored` whose rings close without the lost curves, or with
/// later curves in the places of these curves or in the gaps that they left.
fn without_lost_curves(
    stored: &StoredProfile<'_>,
    held: &HeldCurves<'_>,
    curves: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<StaleProfile>, CodecError> {
    if let Some(profile) = beside_held_pieces(stored, held, resolution)? {
        return Ok(Some(profile));
    }
    let work = resolution.profile_work.with_isolated_flags();
    let isolated = ScopedExtrudeProfileResolution {
        profile_work: &work,
        ..resolution
    };
    let mut profile = later_curves::profile(stored, held, curves, isolated)?;
    if profile.is_none() {
        profile = later_chains::profile(stored, held, curves, isolated)?;
    }
    resolution.profile_work.note_skips_of(&work);
    if profile.is_some() && work.assumed().holds(ProfileNotes::COINCIDENT) {
        resolution.profile_work.note(ProfileNotes::COINCIDENT);
    }
    Ok(profile)
}

/// The profile of the counted rings of `operand`, by the rules of
/// [`from_rings`].
pub(super) fn from_operand_rings(
    stream: &str,
    operand: &DesignSketchProfileOperand,
    path: &EntitySelectionPathResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<StaleProfile>, CodecError> {
    let curves = SketchCurveIndex::for_slice(path.curve_identities);
    let Some(stored) = operand
        .planar_region_selection()
        .and_then(|selection| StoredProfile::of_operand(stream, operand, selection))
    else {
        return Ok(None);
    };
    let Some(held) = HeldCurves::of(&stored, path, &curves) else {
        return Ok(None);
    };
    without_lost_curves(&stored, &held, path.curve_identities, resolution)
}

/// The profile of the stored rings of the only profile group of a Revolve that
/// close without the lost curves.
pub(super) fn from_revolve_rings(
    group: &DesignConstructionOperandGroup,
    operand: Option<&DesignSketchProfileOperand>,
    path: &EntitySelectionPathResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    curves: &SketchCurveIndex<'_>,
) -> Result<Option<StaleProfile>, CodecError> {
    let Some(stream) = native_stream(&group.id) else {
        return Ok(None);
    };
    let counted = operand.and_then(|operand| Some((operand, operand.planar_region_selection()?)));
    let stored = match counted {
        Some((operand, selection)) => StoredProfile::of_operand(stream, operand, selection),
        None => StoredProfile::of_group(stream, group, path.profile_curves),
    };
    let Some(stored) = stored else {
        return Ok(None);
    };
    match HeldCurves::of(&stored, path, curves) {
        Some(held) => beside_held_pieces(&stored, &held, resolution),
        None => Ok(None),
    }
}

/// The area of the stored rings without the curves that the Sketch lost. The
/// listed pieces of the other curves close each ring by themselves, so each
/// absent curve is taken to have run along them. `None` when a ring does not
/// close, when it has no other curve, or when no curve is absent.
fn beside_held_pieces(
    stored: &StoredProfile<'_>,
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<StaleProfile>, CodecError> {
    let mut absent = BTreeSet::new();
    let mut areas = Vec::new();
    for region in &stored.regions {
        let Some(area) = area_beside(region, held, resolution)? else {
            return Ok(None);
        };
        absent.extend(held.lost_in(region));
        if !areas.contains(&area) {
            areas.push(area);
        }
    }
    if absent.is_empty() {
        return Ok(None);
    }
    let profile = PlanarProfileRef::sketch_regions(held.sketch.id.clone(), areas).ok();
    Ok(profile.map(|selected| StaleProfile {
        selected,
        reading: format!("without the curves {absent:?}, which its Sketch does not hold; the listed pieces of the other curves close each ring, and each of these curves is assumed to have run along them (DR-4294)"),
    }))
}

/// The area of one region as in [`beside_held_pieces`], also when the Sketch
/// holds all of its curves.
fn area_beside(
    region: &StoredRegion,
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<SketchProfileRegion>, CodecError> {
    if !region.is_composed() || !one_sided_curves(region, held).is_empty() {
        return Ok(None);
    }
    let mut loops = region.first.clone();
    for current in &mut loops {
        current.entries.retain(|entry| held.holds(entry.primary_id));
        if current.entries.is_empty() {
            return Ok(None);
        }
    }
    let curve = |entry: &Entry| {
        let id = held.entity(entry)?;
        resolution
            .profile_work
            .find_entity(resolution.entities, &id)
    };
    if let Some(area) = region_of_whole_curves(&loops, curve, resolution.linear_tolerance) {
        return Ok(Some(area));
    }
    let current = rings(&loops, |entry| held.entity(entry)).and_then(|rings| {
        rings
            .iter()
            .map(|ring| {
                members_of_whole_curves(
                    ring,
                    resolution.entities,
                    resolution.linear_tolerance,
                    resolution.profile_work,
                )
            })
            .collect::<Option<Vec<_>>>()
    });
    let area = match current {
        Some(rings) => own_rings::region(&rings, held.sketch, resolution, Coincident::Assumed)?,
        None => None,
    };
    match area {
        Some(area) => Ok(Some(area)),
        None => area_without_cuts(region, held, resolution),
    }
}

/// The largest number of places for the lost curves of one region. A region with
/// more keeps its native profile.
// resource-cap: MAX_CUT_CHOICES = 4
const MAX_CUT_CHOICES: usize = 256;

/// The one area that the rings of `region` enclose when each lost curve ran
/// along one held curve of its ring and cut it at one or both of its ends.
///
/// The curve has one piece less today for each of these cuts. The lost curve lay
/// on the ring with its whole length, so the entries of the other curve name the
/// pieces on both sides of each cut. `None` when no place of the lost curves closes the rings, or when
/// two areas are found.
fn area_without_cuts(
    region: &StoredRegion,
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<SketchProfileRegion>, CodecError> {
    if held.lost_in(region).is_empty() {
        return Ok(None);
    }
    let shared = resolution.profile_work;
    let work = shared.with_isolated_flags();
    let area = area_of_one_place(
        region,
        held,
        ScopedExtrudeProfileResolution {
            profile_work: &work,
            ..resolution
        },
    );
    shared.note_skips_of(&work);
    let area = area?;
    if area.is_some() && work.assumed().holds(ProfileNotes::COINCIDENT) {
        shared.note(ProfileNotes::COINCIDENT);
    }
    Ok(area)
}

/// As [`area_without_cuts`]. The rings are compared for the places that give
/// each curve of today its number of pieces.
fn area_of_one_place(
    region: &StoredRegion,
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<SketchProfileRegion>, CodecError> {
    let mut choices = Vec::new();
    let mut counts = Vec::new();
    for (ring, stored) in region.first.iter().enumerate() {
        let (kept, lost) = stored
            .entries
            .iter()
            .partition::<Vec<_>, _>(|entry| held.holds(entry.primary_id));
        let names = kept
            .iter()
            .map(|entry| entry.identity())
            .collect::<BTreeSet<_>>();
        let today = kept
            .iter()
            .map(|entry| {
                let use_ = SketchEntityUse {
                    entity: held.entity(entry)?,
                    reversed: entry.reversed,
                };
                Some((use_, entry.piece))
            })
            .collect::<Option<Vec<_>>>()
            .and_then(|kept| {
                piece_counts(
                    &kept,
                    resolution.entities,
                    resolution.linear_tolerance,
                    resolution.profile_work,
                )
            });
        let names = names
            .into_iter()
            .filter(|name| {
                let entries = kept.iter().filter(|entry| entry.identity() == *name);
                !has_counts(entries.copied(), today.as_deref(), held) || today.is_none()
            })
            .collect::<Vec<_>>();
        counts.push(today);
        for entry in lost {
            if entry.piece != [1, 1] {
                return Ok(None);
            }
            let cut = names
                .iter()
                .flat_map(|name| [1_u32, 2].map(move |cuts| Some((ring, *name, cuts))));
            choices.push(std::iter::once(None).chain(cut).collect::<Vec<_>>());
        }
    }
    let count = choices
        .iter()
        .try_fold(1_usize, |count, places| count.checked_mul(places.len()))
        .filter(|count| *count <= MAX_CUT_CHOICES);
    let work = resolution.profile_work;
    let Some(count) = count else {
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        return Ok(None);
    };
    if !work.charge_walks(count.checked_mul(resolution.entities.len())) {
        return Ok(None);
    }
    let mut found = None;
    for mut number in 1..count {
        let mut cuts = BTreeMap::<_, u32>::new();
        for places in &choices {
            let place = number
                .checked_rem(places.len())
                .and_then(|place| places.get(place).copied().flatten());
            if let Some((ring, name, added)) = place {
                let cuts = cuts.entry((ring, name)).or_default();
                *cuts = cuts
                    .checked_add(added)
                    .ok_or_else(|| CodecError::malformed("curve cut count overflows u32"))?;
            }
            number = number
                .checked_div(places.len())
                .ok_or_else(|| CodecError::malformed("a lost curve has no place"))?;
        }
        let loops = region
            .first
            .iter()
            .enumerate()
            .map(|(ring, stored)| without_cuts(stored, ring, &cuts, held))
            .collect::<Option<Vec<_>>>()
            .filter(|loops| {
                loops
                    .iter()
                    .zip(&counts)
                    .all(|(stored, counts)| has_counts(&stored.entries, counts.as_deref(), held))
            });
        let Some(rings) = loops.and_then(|loops| rings(&loops, |entry| held.entity(entry))) else {
            continue;
        };
        let area = own_rings::region(&rings, held.sketch, resolution, Coincident::Assumed)?;
        let Some(area) = area else {
            continue;
        };
        if found.as_ref().is_some_and(|known| *known != area) {
            return Ok(None);
        }
        found = Some(area);
    }
    Ok(found)
}

/// Whether each entry counts the pieces of its curve in `counts`, which is
/// `None` for a ring with a curve that is not read.
fn has_counts<'a>(
    entries: impl IntoIterator<Item = &'a Entry>,
    counts: Option<&[(SketchEntityId, [u32; 3])]>,
    held: &HeldCurves<'_>,
) -> bool {
    counts.is_none_or(|counts| {
        entries.into_iter().all(|entry| {
            held.entity(entry).is_some_and(|curve| {
                counts
                    .iter()
                    .any(|(id, counts)| *id == curve && counts.contains(&entry.piece[1]))
            })
        })
    })
}

/// The held entries of `stored` with the pieces that their curves have without
/// `cuts`.
fn without_cuts(
    stored: &Loop,
    ring: usize,
    cuts: &BTreeMap<(usize, (u64, u64)), u32>,
    held: &HeldCurves<'_>,
) -> Option<Loop> {
    let mut entries = stored
        .entries
        .iter()
        .filter(|entry| held.holds(entry.primary_id))
        .cloned()
        .collect::<Vec<_>>();
    for ((_, name), cuts) in cuts.iter().filter(|((at, _), _)| *at == ring) {
        let (of_curve, others) = entries
            .into_iter()
            .partition::<Vec<_>, _>(|entry| entry.identity() == *name);
        entries = others;
        entries.extend(joined_pieces(&of_curve, *cuts)?);
    }
    Some(Loop {
        entries,
        outer: stored.outer,
    })
}

/// The entries of one curve that has `cuts` pieces less than they count. The
/// entries name one run of pieces in one direction, and the cuts lie inside
/// this run.
fn joined_pieces(entries: &[Entry], cuts: u32) -> Option<Vec<Entry>> {
    let first = entries.first()?;
    let [_, count] = first.piece;
    let mut ordinals = entries
        .iter()
        .map(|entry| entry.piece[0])
        .collect::<Vec<_>>();
    ordinals.sort_unstable();
    let (start, end) = (*ordinals.first()?, *ordinals.last()?);
    let is_run = ordinals.iter().copied().eq(start..=end)
        && entries
            .iter()
            .all(|entry| entry.piece[1] == count && entry.reversed == first.reversed);
    let end = end
        .checked_sub(cuts)
        .filter(|end| is_run && *end >= start)?;
    let count = count.checked_sub(cuts)?;
    Some(
        (start..=end)
            .map(|ordinal| Entry {
                piece: [ordinal, count],
                ..first.clone()
            })
            .collect(),
    )
}

pub(super) struct CurrentProfile {
    pub(super) selected: PlanarProfileRef,
    pub(super) assumed: Option<LossNote>,
}

pub(super) fn current_profile(
    feature: &FeatureId,
    scope: &DesignParameterScope,
    absent: Option<&AbsentProfileCurves>,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    curves: &SketchCurveIndex<'_>,
) -> Result<Option<CurrentProfile>, CodecError> {
    let Some(absent) = absent else {
        return Ok(None);
    };
    let work = resolution.profile_work.with_isolated_flags();
    let current = read_current_profile(
        feature,
        scope,
        absent,
        selection,
        ScopedExtrudeProfileResolution {
            profile_work: &work,
            ..resolution
        },
        curves,
    );
    resolution.profile_work.note_skips_of(&work);
    current
}

fn read_current_profile(
    feature: &FeatureId,
    scope: &DesignParameterScope,
    absent: &AbsentProfileCurves,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    curves: &SketchCurveIndex<'_>,
) -> Result<Option<CurrentProfile>, CodecError> {
    let Some(stored) = StoredProfile::of(scope, selection.groups, selection.paths.profile_curves)
    else {
        return Ok(None);
    };
    let Some(held) = HeldCurves::of(&stored, &selection.paths, curves) else {
        return Ok(None);
    };
    let entities = resolution
        .entities
        .iter()
        .filter(|entity| entity.sketch == held.sketch.id)
        .collect::<Vec<_>>();
    let mut regions = Vec::new();
    let mut lacking = absent.identities.clone();
    let mut current = BTreeSet::new();
    let mut settled = stored.counted && stored.regions.len() == 1;
    // Each stored loop with the primary identities that it names.
    let stored_ids = stored
        .regions
        .iter()
        .flat_map(|region| std::iter::once(&region.first).chain(&region.further))
        .flatten()
        .flat_map(|stored| {
            stored
                .entries
                .iter()
                .map(move |entry| (stored, entry.primary_id))
        })
        .collect::<Vec<_>>();
    for region in &stored.regions {
        if !region.is_composed() {
            return Ok(None);
        }
        let parts = if region.further.is_empty() {
            std::slice::from_ref(&region.first)
        } else {
            region.further.as_slice()
        };
        settled &= region.further.is_empty();
        for part in parts {
            if sole(part.iter().filter(|stored| stored.outer)).is_none() {
                return Ok(None);
            }
            let Some(loops) = part
                .iter()
                .map(|stored| {
                    let named = stored_ids
                        .iter()
                        .filter(|(at, _)| !std::ptr::eq(*at, stored))
                        .map(|(_, primary)| *primary)
                        .collect::<HashSet<_>>();
                    CurrentLoop::of(
                        stored,
                        &named,
                        &held,
                        &absent.tracked,
                        resolution.profile_work,
                    )
                })
                .collect::<Option<Vec<_>>>()
            else {
                return Ok(None);
            };
            settled &= loops.iter().all(|current| current.settled);
            for entry in part.iter().flat_map(|stored| &stored.entries) {
                lacking.remove(&entry.primary_id);
            }
            current.extend(
                loops
                    .iter()
                    .flat_map(|current| current.runs.iter().flatten().flatten())
                    .map(|entry| entry.primary_id),
            );
            let Some(region) = current_region(&loops, &held, &entities, resolution)? else {
                return Ok(None);
            };
            if !regions.contains(&region) {
                regions.push(region);
            }
        }
    }
    if !lacking.is_empty() || current.is_empty() {
        return Ok(None);
    }
    let Ok(profile) = PlanarProfileRef::sketch_regions(held.sketch.id.clone(), regions) else {
        return Ok(None);
    };
    let assumed = (!settled).then(|| {
        F3dLossCode::FeatureProfileRegionIdentitiesStale.note(format!(
            "Feature {feature} reads its profile with the tracked curves {current:?} in place of the curves {:?}, which its Sketch does not hold.",
            absent.identities
        ))
    });
    Ok(Some(CurrentProfile {
        selected: profile,
        assumed,
    }))
}
