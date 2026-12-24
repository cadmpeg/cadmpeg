// SPDX-License-Identifier: Apache-2.0
//! Read a stored profile that names curves its Sketch no longer holds.

use super::own_rings::{self, Coincident, Ring};
use super::{
    native_stream, DesignOperandRole, DesignParameterScope, ScopedExtrudeProfileResolution,
    SketchCurveSelectionResolution,
};
use crate::container::ContainerScan;
use crate::design::decode::operands::tracked_curves::{bind_tracked_curves, TrackedCurve};
use crate::design::extrusions::{AbsentProfileCurves, Extrusion};
use crate::design::geometry::{arrangement_regions_matching_member_rings, ProfileGeometryWork};
use crate::design::profiles::{PlanarProfileRef, SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse};
use crate::loss::F3dLossCode;
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::entity_selection::{
    DesignProfileCurveLoop, DesignProfileCurveSelection,
};
use crate::records::topology::sketch_profile::DesignSketchProfileRegion;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// One curve of a stored loop. A zero secondary identity names none.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    primary_id: u64,
    secondary_id: u64,
    reversed: bool,
    /// The piece ordinal and piece count of a stored curve.
    piece: [u32; 2],
}

impl Entry {
    fn identity(&self) -> (u64, u64) {
        (self.primary_id, self.secondary_id)
    }
}

#[derive(Debug, Clone)]
struct Loop {
    entries: Vec<Entry>,
    outer: bool,
}

/// A selected region and the further regions that compose it.
struct StoredRegion {
    first: Vec<Loop>,
    further: Vec<Vec<Loop>>,
}

impl StoredRegion {
    /// Whether the further regions, if there are any, name every curve of the
    /// first region.
    fn is_composed(&self) -> bool {
        if self.further.is_empty() {
            return true;
        }
        let further = self
            .further
            .iter()
            .flatten()
            .flat_map(|stored| &stored.entries)
            .map(Entry::identity)
            .collect::<HashSet<_>>();
        self.first
            .iter()
            .flat_map(|stored| &stored.entries)
            .all(|entry| further.contains(&entry.identity()))
    }

    /// Whether each curve that the first region does not name lies between
    /// further regions: they list it in both directions, and an absent curve
    /// piece by piece.
    fn leaves_out_inner_curves(&self, held: &HeldCurves<'_>) -> bool {
        let outline = self
            .first
            .iter()
            .flat_map(|stored| &stored.entries)
            .map(Entry::identity)
            .collect::<HashSet<_>>();
        let mut inner = BTreeMap::<_, [Vec<[u32; 2]>; 2]>::new();
        for entry in self
            .further
            .iter()
            .flatten()
            .flat_map(|stored| &stored.entries)
            .filter(|entry| !outline.contains(&entry.identity()))
        {
            inner.entry(entry.identity()).or_default()[usize::from(entry.reversed)]
                .push(entry.piece);
        }
        inner
            .into_iter()
            .all(|((primary, _), [mut along, mut against])| {
                if held.holds(primary) {
                    return !along.is_empty() && !against.is_empty();
                }
                along.sort_unstable();
                against.sort_unstable();
                along == against
            })
    }
}

/// The profile that an Extrude scope stores.
struct StoredProfile<'a> {
    stream: &'a str,
    /// Entity suffix of the Sketch.
    owner: u32,
    /// Whether the sketch-profile operand counts the regions. A profile group
    /// states them otherwise.
    counted: bool,
    regions: Vec<StoredRegion>,
}

fn operand_loops(loops: &[&DesignSketchProfileRegion]) -> Vec<Loop> {
    loops
        .iter()
        .map(|stored| Loop {
            entries: stored
                .members
                .iter()
                .map(|member| Entry {
                    primary_id: u64::from(member.curve_primary_id.get()),
                    secondary_id: member
                        .curve_secondary_id
                        .map_or(0, |secondary| u64::from(secondary.get())),
                    reversed: member.incidence_flag,
                    piece: member.incidence_values.map(u32::from),
                })
                .collect(),
            outer: !stored.hole,
        })
        .collect()
}

fn selection_loops(loops: &[DesignProfileCurveLoop]) -> Vec<Loop> {
    loops
        .iter()
        .map(|stored| Loop {
            entries: stored
                .entries
                .iter()
                .map(|entry| Entry {
                    primary_id: entry.primary_id,
                    secondary_id: entry.secondary_id,
                    reversed: entry.entry_fields[0] == 1,
                    piece: [entry.entry_fields[1], entry.entry_fields[2]],
                })
                .collect(),
            outer: stored.outer,
        })
        .collect()
}

impl<'a> StoredProfile<'a> {
    fn of(
        scope: &'a DesignParameterScope,
        groups: &[DesignConstructionOperandGroup],
        profile_curves: &[DesignProfileCurveSelection],
    ) -> Option<Self> {
        let stream = native_stream(&scope.id)?;
        if let Some((operand, selection)) = scope
            .extrude_profile()
            .and_then(|operand| Some((operand, operand.planar_region_selection()?)))
        {
            return Some(Self {
                stream,
                owner: u32::try_from(operand.entity_id.suffix()).ok()?,
                counted: true,
                regions: selection
                    .selected_regions()
                    .iter()
                    .map(|region| StoredRegion {
                        first: operand_loops(&region.own),
                        further: region
                            .atomic
                            .iter()
                            .map(|loops| operand_loops(loops))
                            .collect(),
                    })
                    .collect(),
            });
        }
        let mut groups = groups.iter().filter(|group| {
            native_stream(&group.id) == Some(stream)
                && group.scope_record_index == scope.record_index
                && group.role() == DesignOperandRole::PROFILE
        });
        let group = groups.next().filter(|_| groups.next().is_none())?;
        let mut owner = None;
        let mut regions = Vec::new();
        for (ordinal, member) in group.members().iter().enumerate() {
            let selection = profile_curves.iter().find(|selection| {
                native_stream(&selection.id) == Some(stream)
                    && selection.scope_record_index == group.scope_record_index
                    && selection.group_record_index == group.record_index
                    && usize::try_from(selection.group_member_ordinal).ok() == Some(ordinal)
                    && selection.record_index == member.value
            })?;
            let named = selection.owner_text.parse::<u32>().ok()?;
            if owner.is_some_and(|owner| owner != named)
                || selection
                    .regions()
                    .flatten()
                    .flat_map(|loops| &loops.entries)
                    .any(|entry| entry.entry_fields[0] > 1)
            {
                return None;
            }
            owner = Some(named);
            regions.extend(selection.groups.iter().map(|group| {
                StoredRegion {
                    first: selection_loops(&group.region),
                    further: group
                        .further
                        .iter()
                        .map(|loops| selection_loops(loops))
                        .collect(),
                }
            }));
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

/// Mark each Extrude whose stored profile names a curve identity that no
/// curve of its Sketch has, and read the curves that it tracks.
pub(crate) fn bind_absent_profile_curves(
    scan: &ContainerScan,
    extrusions: &mut [Extrusion<'_>],
    groups: &[DesignConstructionOperandGroup],
    profile_curves: &[DesignProfileCurveSelection],
    curve_identities: &[SketchCurveIdentity],
) -> Result<(), CodecError> {
    let held = curve_identities
        .iter()
        .filter_map(|curve| {
            Some((
                native_stream(&curve.id)?,
                curve.owner_reference?,
                curve.primary_id.get(),
            ))
        })
        .collect::<HashSet<_>>();
    let owners = held
        .iter()
        .map(|(stream, owner, _)| (*stream, *owner))
        .collect::<HashSet<_>>();
    let mut any = false;
    for extrusion in &mut *extrusions {
        let Some(stored) = StoredProfile::of(extrusion.scope, groups, profile_curves)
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

/// The curves that one Sketch holds, by primary identity.
struct HeldCurves<'a> {
    sketch: &'a Sketch,
    curves: HashMap<u64, Vec<&'a SketchCurveIdentity>>,
}

impl<'a> HeldCurves<'a> {
    fn of(
        stored: &StoredProfile<'_>,
        resolution: &SketchCurveSelectionResolution<'a>,
    ) -> Option<Self> {
        let mut placements = resolution.placements.iter().filter(|placement| {
            native_stream(&placement.id) == Some(stored.stream)
                && placement.entity_id.suffix() == u64::from(stored.owner)
        });
        let placement = placements.next().filter(|_| placements.next().is_none())?;
        let id = crate::record_ids::neutral_sketch_id(placement);
        let sketch = resolution.sketches.iter().find(|sketch| sketch.id == id)?;
        let mut curves = HashMap::<u64, Vec<&SketchCurveIdentity>>::new();
        for curve in resolution.curve_identities.iter().filter(|curve| {
            curve.owner_reference == Some(stored.owner)
                && native_stream(&curve.id) == Some(stored.stream)
        }) {
            curves
                .entry(curve.primary_id.get())
                .or_default()
                .push(curve);
        }
        Some(Self { sketch, curves })
    }

    fn holds(&self, primary_id: u64) -> bool {
        self.curves.contains_key(&primary_id)
    }

    /// Whether one curve has `primary_id`.
    fn holds_one(&self, primary_id: u64) -> bool {
        self.curves
            .get(&primary_id)
            .is_some_and(|curves| curves.len() == 1)
    }

    /// The one curve that `entry` names.
    fn entity(&self, entry: &Entry) -> Option<SketchEntityId> {
        let mut curves =
            self.curves.get(&entry.primary_id)?.iter().filter(|curve| {
                entry.secondary_id == 0 || curve.secondary_id == entry.secondary_id
            });
        let curve = curves.next().filter(|_| curves.next().is_none())?;
        Some(crate::ids::neutral_sketch_curve_id(
            &self.sketch.id,
            curve.primary_id.get(),
            curve.secondary_id,
        ))
    }
}

impl HeldCurves<'_> {
    /// The stored rings of `loops`, the exterior one first. `None` when the
    /// Sketch lacks a curve of a loop.
    fn rings(&self, loops: &[Loop]) -> Option<Vec<Ring>> {
        let mut exterior = None;
        let mut rings = Vec::new();
        for stored in loops {
            let ring = stored
                .entries
                .iter()
                .map(|entry| {
                    let use_ = SketchEntityUse {
                        entity: self.entity(entry)?,
                        reversed: entry.reversed,
                    };
                    Some((use_, entry.piece))
                })
                .collect::<Option<Ring>>()?;
            if !stored.outer {
                rings.push(ring);
            } else if exterior.replace(ring).is_some() {
                return None;
            }
        }
        rings.insert(0, exterior?);
        Some(rings)
    }
}

/// The stored curves of an exterior loop between two curves that the Sketch
/// holds.
struct Run {
    curves: BTreeSet<u64>,
    /// The held curves before and after the run along the loop.
    before: u64,
    after: u64,
}

/// The runs of `stored` that `held` lacks, from the ends that `tracked`
/// states for their curves. `None` when a curve of a run is not tracked
/// between two curves of the loop.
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
        // The first end of a curve of an exterior loop is its start.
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

/// The held tracked curves that lead from `run.before` to `run.after`, each
/// joined to the next at the ends that both state. A curve of `stored` is no
/// candidate. The curves have to be the same in every result. The results then
/// differ in direction, where a curve or the run meets one curve at both ends.
/// `None` also when the budget of `work` ends.
fn chains(
    run: &Run,
    stored: &Loop,
    held: &HeldCurves<'_>,
    tracked: &[TrackedCurve],
    work: &ProfileGeometryWork,
) -> Option<Vec<Vec<Entry>>> {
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
    // Every candidate is entered at each end at most once in an unambiguous
    // table.
    let mut steps = candidates.len().checked_mul(2)?;
    let mut open = vec![(run.before, None::<&[u64]>, Vec::<Entry>::new())];
    while let Some((previous, exits, path)) = open.pop() {
        if !work.charge_walks(candidates.len().checked_mul(path.len() + 1)) {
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
            for entered in [0, 1] {
                if !curve.ends[entered].contains(&previous) {
                    continue;
                }
                steps = steps.checked_sub(1)?;
                let exits = curve.ends[1 - entered].as_slice();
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
    let first = names(found.first()?);
    found
        .iter()
        .all(|path| names(path) == first)
        .then_some(found)
}

/// The readings of a stored loop: its held curves with one list of tracked
/// curves in place of each run of absent curves.
struct CurrentLoop {
    held: Loop,
    /// The lists of tracked curves that can replace each run.
    runs: Vec<Vec<Vec<Entry>>>,
    /// Whether the loop has no absent curve, or one run of them between two
    /// different held curves with one list of tracked curves in its place. The
    /// ends of a tracked curve name primary identities, so each curve of the
    /// join is the only one with its primary identity.
    settled: bool,
}

impl CurrentLoop {
    /// `None` when an absent curve has no tracked curve in its place, or when
    /// the budget of `work` ends.
    fn of(
        stored: &Loop,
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
            let chains = chains(run, stored, held, tracked, work)?;
            settled &= chains.len() == 1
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

    /// The number of readings. `None` when it overflows.
    fn readings(&self) -> Option<usize> {
        self.runs
            .iter()
            .try_fold(1_usize, |count, chains| count.checked_mul(chains.len()))
    }

    /// The number of curves that one reading holds at most. `None` when it
    /// overflows.
    fn curves(&self) -> Option<usize> {
        self.runs
            .iter()
            .filter_map(|chains| chains.iter().map(Vec::len).max())
            .try_fold(self.held.entries.len(), usize::checked_add)
    }

    /// The reading that `index` selects. The rest of `index` selects among the
    /// readings of the next loop.
    fn reading(&self, index: &mut usize) -> Loop {
        let mut reading = self.held.clone();
        for chains in &self.runs {
            reading
                .entries
                .extend(chains[*index % chains.len()].iter().cloned());
            *index /= chains.len();
        }
        reading
    }
}

/// The one region that a reading of `part` encloses. `None` when no reading or
/// several enclose one, or when a work cap leaves a reading open.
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
        let reading = part
            .iter()
            .map(|stored| stored.reading(&mut index))
            .collect::<Vec<_>>();
        match enclosed(&reading, held, entities, resolution)? {
            Some(_) if found.is_some() => return Ok(None),
            Some(region) => found = Some(region),
            None if work.skipped() => return Ok(None),
            None => {}
        }
    }
    Ok(found)
}

/// The region that the curves of `loops` enclose by themselves. `entities` are
/// those of the Sketch.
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
    if selected.crossing_runs_assumed()
        || selected.assumptions.coincident
        || selected.assumptions.island_absence
        || selected.assumptions.coincident_circle_piece
        || assumed
    {
        return Ok(None);
    }
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = selected.regions.as_slice()
    else {
        return Ok(None);
    };
    let (Some(outer), Some(holes)) = (
        whole_curve(outer_boundary),
        hole_boundaries
            .iter()
            .map(|hole| whole_curve(hole))
            .collect::<Option<Vec<_>>>(),
    ) else {
        return Ok(None);
    };
    // A piece that ends between two cuts of the complete Sketch has no
    // neutral fragment.
    if resolution
        .profile_work
        .trimmed_sketch_region(
            held.sketch,
            resolution.entities,
            &outer,
            &holes,
            resolution.linear_tolerance,
        )
        .is_none()
    {
        return Ok(None);
    }
    Ok(SketchProfileRegion::trimmed(outer, holes).ok())
}

/// `ring`, with one use of the whole curve when one closed curve makes the
/// ring. The arrangement divides such a curve where no curve cuts it.
fn whole_curve(ring: &[SketchProfileBoundaryUse]) -> Option<Vec<SketchProfileBoundaryUse>> {
    let first = ring.first()?;
    if ring.len() == 1 || ring.iter().any(|use_| use_.entity != first.entity) {
        return Some(ring.to_vec());
    }
    let ends = ring
        .iter()
        .flat_map(|use_| use_.parameter_range.endpoints());
    let low = ends.clone().fold(f64::INFINITY, f64::min);
    let high = ends.fold(f64::NEG_INFINITY, f64::max);
    Some(vec![SketchProfileBoundaryUse {
        parameter_range: DirectedParameterRange::new([low, high]).ok()?,
        ..first.clone()
    }])
}

/// The profile of `scope` with the outline of each region group whose further
/// regions do not all close. The first region of a group is this outline. The
/// further regions of every other group state its area. `None` when no group
/// needs its outline.
pub(super) fn from_outlines(
    scope: &DesignParameterScope,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
    coincident: Coincident,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    if scope
        .extrude_profile()
        .filter(|operand| operand.planar_region_selection().is_some())
        .is_some_and(|operand| !own_rings::operand_is_whole(scope, operand, selection))
    {
        return Ok(None);
    }
    let Some(stored) = StoredProfile::of(scope, selection.groups, selection.profile_curves) else {
        return Ok(None);
    };
    let Some(held) = HeldCurves::of(&stored, selection) else {
        return Ok(None);
    };
    let area = |loops: &[Loop]| match held.rings(loops) {
        Some(rings) => own_rings::region(&rings, held.sketch, resolution, coincident),
        None => Ok(None),
    };
    let mut areas = Vec::new();
    let mut outlined = false;
    for region in &stored.regions {
        let assumed = resolution.profile_work.assumed_flags();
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
            // The parts that closed are not used, so neither are their
            // assumptions.
            resolution.profile_work.set_assumed_flags(assumed);
            outlined |= !region.further.is_empty();
            let outline = if region.leaves_out_inner_curves(&held) {
                area(&region.first)?
            } else {
                None
            };
            let Some(outline) = outline else {
                return Ok(None);
            };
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

/// A profile whose absent curves are replaced.
pub(super) struct CurrentProfile {
    pub(super) selected: PlanarProfileRef,
    /// Names the replaced curves when the form of the selection leaves the
    /// reading an assumption.
    pub(super) assumed: Option<LossNote>,
}

/// The profile of `scope` with the curves that its table tracks in place of
/// the stored curves that its Sketch lacks. `None` unless every loop with an
/// absent curve has exactly one such reading and the curves of every region
/// enclose one area. All readings of the profile share one work budget of
/// their own.
pub(super) fn current_profile(
    feature: &FeatureId,
    scope: &DesignParameterScope,
    absent: Option<&AbsentProfileCurves>,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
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
) -> Result<Option<CurrentProfile>, CodecError> {
    let Some(stored) = StoredProfile::of(scope, selection.groups, selection.profile_curves) else {
        return Ok(None);
    };
    let Some(held) = HeldCurves::of(&stored, selection) else {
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
    for region in &stored.regions {
        let parts = if region.further.is_empty() {
            std::slice::from_ref(&region.first)
        } else {
            region.further.as_slice()
        };
        settled &= region.further.is_empty();
        for part in parts {
            let Some(loops) = part
                .iter()
                .map(|stored| {
                    CurrentLoop::of(stored, &held, &absent.tracked, resolution.profile_work)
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
