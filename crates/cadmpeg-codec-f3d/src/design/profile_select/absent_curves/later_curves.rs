// SPDX-License-Identifier: Apache-2.0
//! Read stored rings with later curves in the places of the curves that the
//! Sketch lost.
//!
//! An edit can delete a curve of a picked outline and draw another one there.
//! The persistent identity of a curve is a value of a counter, so a curve with
//! a higher identity than every named one was drawn after them. The rings state
//! the area again when each lost curve has one such curve in its place and
//! every entry still names its piece of the same number of pieces.
//!
//! An edit can also draw a complete ring again. The one later loop with as many
//! curves takes its place beside a ring that the Sketch holds.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::cap_regions::distance;
use super::super::own_rings::{self, Coincident};
use super::super::stored_rings::{rings, Entry, Loop, StoredRegion};
use super::super::{native_stream, transition_check, ScopedExtrudeProfileResolution};
use super::{area_beside, one_sided_curves, HeldCurves, StaleProfile, StoredProfile};
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_ir::numeric::planar::boxes_overlap;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use std::collections::btree_map::Entry as Place;
use std::collections::{BTreeMap, BTreeSet};

/// The primary and the secondary identity of a curve.
type Identity = (u64, u64);

/// The later curves that can stand for each lost curve.
type Places = BTreeMap<Identity, BTreeSet<Choice>>;

pub(super) struct LaterCurve {
    pub(super) identity: Identity,
    pub(super) segment: PlanarSegment,
}

/// The curves that were drawn after every named one and that are no
/// construction geometry.
pub(super) struct LaterCurves {
    /// The lines, arcs, and circles.
    pub(super) curves: Vec<LaterCurve>,
    /// Whether there is another curve.
    pub(super) has_others: bool,
}

impl LaterCurves {
    pub(super) fn of(
        stored: &StoredProfile<'_>,
        held: &HeldCurves<'_>,
        curves: &[SketchCurveIdentity],
        resolution: ScopedExtrudeProfileResolution<'_>,
    ) -> Self {
        let mut later = Self {
            curves: Vec::new(),
            has_others: false,
        };
        let Some(last) = stored.entries().map(|entry| entry.primary_id).max() else {
            return later;
        };
        for curve in curves.iter().filter(|curve| {
            curve.primary_id.get() > last
                && curve.owner_reference == Some(stored.owner)
                && native_stream(&curve.id) == Some(stored.stream)
        }) {
            let id = held.curves.entity_id(&held.sketch.id, curve);
            let entity = resolution
                .profile_work
                .find_entity(resolution.entities, &id);
            if entity.is_some_and(|entity| entity.construction) {
                continue;
            }
            match entity.and_then(|entity| entity.geometry.whole_segment()) {
                Some(segment) => later.curves.push(LaterCurve {
                    identity: (curve.primary_id.get(), curve.secondary_id),
                    segment,
                }),
                None => later.has_others = true,
            }
        }
        later
    }
}

/// A lost curve of the rings of one region.
struct LostCurve {
    /// Whether each entry names the whole curve as one piece.
    is_whole: bool,
    /// The positions of the rings that name it.
    rings: Vec<usize>,
}

impl LostCurve {
    /// Whether `curve` can take the place of this one beside the held curves
    /// `around` of its rings. The ends of a whole curve lie on two of them, and
    /// a divided curve meets one of them.
    fn admits(&self, curve: &PlanarSegment, around: &[Vec<PlanarSegment>], tolerance: f64) -> bool {
        self.rings.iter().all(|ring| {
            let Some(around) = around.get(*ring) else {
                return false;
            };
            if self.is_whole {
                let (start, end) = curve.ends();
                let on = |point| around.iter().any(|held| held.distance(point) <= tolerance);
                distance(start, end) > tolerance && on(start) && on(end)
            } else {
                around
                    .iter()
                    .any(|held| boxes_overlap(curve.bounds(), held.bounds(), tolerance))
            }
        })
    }
}

/// A later curve in the place of a lost one. It can run in the other direction
/// than the lost curve did.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Choice {
    curve: Identity,
    turned: bool,
}

pub(super) fn profile(
    stored: &StoredProfile<'_>,
    held: &HeldCurves<'_>,
    curves: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<StaleProfile>, CodecError> {
    if stored
        .regions
        .iter()
        .all(|region| held.lost_in(region).is_empty())
    {
        return Ok(None);
    }
    let later = LaterCurves::of(stored, held, curves, resolution);
    if later.curves.is_empty() {
        return Ok(None);
    }
    let mut places = Places::new();
    let mut absent = BTreeSet::new();
    let mut areas = Vec::new();
    for region in &stored.regions {
        let area = if let Some(area) = area_beside(region, held, resolution)? {
            area
        } else {
            let Some((area, read)) = area_with(region, &later, held, resolution)? else {
                return Ok(None);
            };
            for (lost, choices) in read {
                match places.entry(lost) {
                    Place::Vacant(place) => {
                        place.insert(choices);
                    }
                    Place::Occupied(mut place) => {
                        place.get_mut().retain(|choice| choices.contains(choice));
                    }
                }
            }
            area
        };
        absent.extend(held.lost_in(region));
        if !areas.contains(&area) {
            areas.push(area);
        }
    }
    if places.is_empty() || !have_own_curves(&places) {
        return Ok(None);
    }
    let taken = places
        .values()
        .flatten()
        .map(|choice| choice.curve.0)
        .collect::<BTreeSet<_>>();
    let profile = PlanarProfileRef::sketch_regions(held.sketch.id.clone(), areas).ok();
    Ok(profile.map(|selected| StaleProfile {
        selected,
        reading: format!("with the later curves {taken:?}; its Sketch does not hold the curves {absent:?}, and the listed pieces close each ring when a later curve takes the place of each lost one that did not run along another curve, or a later loop of as many curves the place of a lost outline (DR-4328)"),
    }))
}

/// Whether each lost curve can have a later curve that stands for no other one.
fn have_own_curves(places: &Places) -> bool {
    let mut taken = BTreeMap::new();
    places
        .keys()
        .all(|lost| takes_a_curve(*lost, places, &mut BTreeSet::new(), &mut taken))
}

/// Gives `lost` a curve that is not in `seen`. The lost curve that has it in
/// `taken` moves to another one.
fn takes_a_curve(
    lost: Identity,
    places: &Places,
    seen: &mut BTreeSet<Identity>,
    taken: &mut BTreeMap<Identity, Identity>,
) -> bool {
    for Choice { curve, .. } in places.get(&lost).into_iter().flatten() {
        if !seen.insert(*curve) {
            continue;
        }
        let holder = taken.get(curve).copied();
        if holder.is_none_or(|holder| takes_a_curve(holder, places, seen, taken)) {
            taken.insert(*curve, lost);
            return true;
        }
    }
    false
}

/// The one area that the rings of `region` enclose with later curves in the
/// places of the lost ones. `None` when they enclose none, or two.
fn area_with(
    region: &StoredRegion,
    later: &LaterCurves,
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<(SketchProfileRegion, Places)>, CodecError> {
    if !region.is_composed() || !one_sided_curves(region, held).is_empty() {
        return Ok(None);
    }
    if let Some(outline) = lost_outline(region, held) {
        return with_later_loop(region, outline, later, held, resolution);
    }
    let later = later.curves.as_slice();
    let work = resolution.profile_work;
    let choices = choices(region, later, held, resolution);
    let count = choices.iter().try_fold(1_usize, |count, (_, choices)| {
        count.checked_mul(choices.len())
    });
    if count == Some(0) {
        return Ok(None);
    }
    let entries = region
        .first
        .iter()
        .map(|stored| stored.entries.len())
        .sum::<usize>();
    // Each combination looks for its curves among all entities.
    let walks = entries
        .checked_add(resolution.entities.len())
        .and_then(|walks| walks.checked_mul(count?));
    let (Some(count), true) = (count, work.charge_walks(walks)) else {
        return Ok(None);
    };
    let mut found: Option<(SketchProfileRegion, Places)> = None;
    for number in 0..count {
        let Some(chosen) = combination(&choices, number) else {
            return Ok(None);
        };
        let curves = chosen
            .values()
            .map(|choice| choice.curve)
            .collect::<BTreeSet<_>>();
        if curves.len() < chosen.len() {
            continue;
        }
        let loops = region
            .first
            .iter()
            .map(|stored| with_choices(stored, &chosen))
            .collect::<Vec<_>>();
        let Some(rings) = rings(&loops, |entry| held.entity(entry)) else {
            continue;
        };
        let area = own_rings::region(&rings, held.sketch, resolution, Coincident::Refused)?;
        if work.skipped() {
            return Ok(None);
        }
        let Some(area) = area else {
            continue;
        };
        let (known, places) = found.get_or_insert_with(|| (area.clone(), Places::new()));
        if *known != area {
            return Ok(None);
        }
        for (lost, choice) in chosen {
            places.entry(lost).or_default().insert(choice);
        }
    }
    Ok(found)
}

/// The exterior ring of `region` when each of its two or more entries names a
/// curve of its own that the Sketch lost, and the Sketch holds each curve of the one
/// or more hole rings.
fn lost_outline<'a>(region: &'a StoredRegion, held: &HeldCurves<'_>) -> Option<&'a Loop> {
    let (outer, holes) = region
        .first
        .iter()
        .partition::<Vec<_>, _>(|stored| stored.outer);
    let [outline] = outer.as_slice() else {
        return None;
    };
    let names = outline
        .entries
        .iter()
        .map(Entry::identity)
        .collect::<BTreeSet<_>>();
    let is_lost = names.len() >= 2
        && names.len() == outline.entries.len()
        && outline
            .entries
            .iter()
            .all(|entry| !held.holds(entry.primary_id));
    let holds_holes = !holes.is_empty()
        && holes
            .iter()
            .flat_map(|hole| &hole.entries)
            .all(|entry| held.holds(entry.primary_id));
    (is_lost && holds_holes).then_some(*outline)
}

/// The area of `region` with the only loop of `later` that has as many curves
/// as its lost `outline`. `None` when another later curve can close a second
/// loop, or lies nearer to the holes: one that is no line, arc, or circle, one
/// that branches off, or one inside the area.
fn with_later_loop(
    region: &StoredRegion,
    outline: &Loop,
    later: &LaterCurves,
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<(SketchProfileRegion, Places)>, CodecError> {
    if later.has_others {
        return Ok(None);
    }
    let later = later.curves.as_slice();
    let work = resolution.profile_work;
    let walks = later
        .len()
        .checked_mul(later.len())
        .and_then(|walks| walks.checked_add(resolution.entities.len()));
    if !work.charge_walks(walks) {
        return Ok(None);
    }
    let Some(loops) = closed_loops(later, resolution.linear_tolerance) else {
        return Ok(None);
    };
    let mut loops = loops
        .into_iter()
        .filter(|walk| walk.len() == outline.entries.len());
    let (Some(walk), None) = (loops.next(), loops.next()) else {
        return Ok(None);
    };
    for backwards in [false, true] {
        let chosen = outline
            .entries
            .iter()
            .zip(&walk)
            .map(|(entry, (curve, against))| {
                let choice = Choice {
                    curve: curve.identity,
                    turned: entry.reversed != (*against != backwards),
                };
                (entry.identity(), choice)
            })
            .collect::<BTreeMap<_, _>>();
        let loops = region
            .first
            .iter()
            .map(|stored| with_choices(stored, &chosen))
            .collect::<Vec<_>>();
        let Some(rings) = rings(&loops, |entry| held.entity(entry)) else {
            return Ok(None);
        };
        let area = own_rings::region(&rings, held.sketch, resolution, Coincident::Assumed)?;
        if work.skipped() {
            return Ok(None);
        }
        if let Some(area) = area {
            if !holds_no_curve(&area, &walk, later, held, resolution)? {
                return Ok(None);
            }
            let places = chosen
                .into_iter()
                .map(|(lost, choice)| (lost, BTreeSet::from([choice])))
                .collect();
            return Ok(Some((area, places)));
        }
    }
    Ok(None)
}

/// Whether no curve of `later` beside the ones of `walk` runs into `area`: it
/// can be a part of the outline that was drawn next to the holes.
fn holds_no_curve(
    area: &SketchProfileRegion,
    walk: &[(&LaterCurve, bool)],
    later: &[LaterCurve],
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<bool, CodecError> {
    let others = later.iter().filter(|curve| {
        !walk
            .iter()
            .any(|(taken, _)| taken.identity == curve.identity)
    });
    for curve in others {
        let (start, end) = curve.segment.ends();
        for point in [start, curve.segment.middle(), end] {
            if transition_check::is_inside(point, area, held.sketch, resolution)? != Some(false) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The curves that a walk along curves of `later` takes, each with a flag that
/// states whether the walk runs against it.
pub(super) type Walk<'a> = Vec<(&'a LaterCurve, bool)>;

/// The position of a curve and whether a walk runs against it.
type Step = (usize, bool);

/// The step that follows each step of a walk along `later`. `None` when an end
/// of a curve meets the ends of two others.
fn following_steps(later: &[LaterCurve], tolerance: f64) -> Option<BTreeMap<Step, Step>> {
    let mut next = BTreeMap::new();
    for (from, curve) in later.iter().enumerate() {
        let (start, end) = curve.segment.ends();
        for (against, end) in [(false, end), (true, start)] {
            let mut met = later
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != from)
                .flat_map(|(index, curve)| {
                    let (start, end) = curve.segment.ends();
                    [(index, false, start), (index, true, end)]
                })
                .filter(|(_, _, point)| distance(end, *point) <= tolerance)
                .map(|(index, against, _)| (index, against));
            if let Some(following) = met.next() {
                if met.next().is_some() {
                    return None;
                }
                next.insert((from, against), following);
            }
        }
    }
    Some(next)
}

/// The open chains of `later`, each in one direction. `None` when an end of a
/// curve meets the ends of two others.
pub(super) fn open_chains(later: &[LaterCurve], tolerance: f64) -> Option<Vec<Walk<'_>>> {
    let next = following_steps(later, tolerance)?;
    let mut seen = BTreeSet::new();
    let mut chains = Vec::new();
    for first in 0..later.len() {
        for against in [false, true] {
            if next.contains_key(&(first, !against)) || seen.contains(&first) {
                continue;
            }
            let mut walk = Vec::new();
            let mut at = Some((first, against));
            while let Some((index, against)) = at.filter(|(index, _)| seen.insert(*index)) {
                walk.push((later.get(index)?, against));
                at = next.get(&(index, against)).copied();
            }
            chains.push(walk);
        }
    }
    Some(chains)
}

/// The loops of `later`, by the rules of [`open_chains`].
fn closed_loops(later: &[LaterCurve], tolerance: f64) -> Option<Vec<Walk<'_>>> {
    let next = following_steps(later, tolerance)?;
    let mut seen = BTreeSet::new();
    let mut loops = Vec::new();
    for first in 0..later.len() {
        let mut walk = Vec::new();
        let mut at = (first, false);
        while seen.insert(at.0) {
            walk.push((later.get(at.0)?, at.1));
            let Some(following) = next.get(&at) else {
                break;
            };
            at = *following;
        }
        if walk.len() >= 2 && at == (first, false) {
            loops.push(walk);
        }
    }
    Some(loops)
}

/// Each lost curve of the rings of `region` with the later curves that can
/// take its place.
fn choices(
    region: &StoredRegion,
    later: &[LaterCurve],
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Vec<(Identity, Vec<Choice>)> {
    let mut lost = BTreeMap::<Identity, LostCurve>::new();
    let mut around = Vec::new();
    for (ring, stored) in region.first.iter().enumerate() {
        let mut held_curves = Vec::new();
        for entry in &stored.entries {
            if held.holds(entry.primary_id) {
                held_curves.extend(held.entity(entry).and_then(|id| {
                    resolution
                        .profile_work
                        .find_entity(resolution.entities, &id)?
                        .geometry
                        .whole_segment()
                }));
                continue;
            }
            let curve = lost.entry(entry.identity()).or_insert(LostCurve {
                is_whole: true,
                rings: Vec::new(),
            });
            curve.is_whole &= entry.piece == [1, 1];
            if curve.rings.last() != Some(&ring) {
                curve.rings.push(ring);
            }
        }
        around.push(held_curves);
    }
    let walks = around
        .iter()
        .map(Vec::len)
        .sum::<usize>()
        .checked_mul(later.len())
        .and_then(|walks| walks.checked_mul(lost.len()));
    if !resolution.profile_work.charge_walks(walks) {
        return lost.into_keys().map(|lost| (lost, Vec::new())).collect();
    }
    lost.into_iter()
        .map(|(identity, lost)| {
            let directions: &[bool] = if lost.is_whole {
                &[false, true]
            } else {
                &[false]
            };
            let choices = later
                .iter()
                .filter(|curve| lost.admits(&curve.segment, &around, resolution.linear_tolerance))
                .flat_map(|curve| {
                    directions.iter().map(move |turned| Choice {
                        curve: curve.identity,
                        turned: *turned,
                    })
                })
                .collect();
            (identity, choices)
        })
        .collect()
}

/// The combination `number` of one choice for each lost curve.
fn combination(
    choices: &[(Identity, Vec<Choice>)],
    mut number: usize,
) -> Option<BTreeMap<Identity, Choice>> {
    let mut chosen = BTreeMap::new();
    for (lost, choices) in choices {
        let choice = number.checked_rem(choices.len())?;
        chosen.insert(*lost, *choices.get(choice)?);
        number = number.checked_div(choices.len())?;
    }
    Some(chosen)
}

fn with_choices(stored: &Loop, chosen: &BTreeMap<Identity, Choice>) -> Loop {
    let entries = stored
        .entries
        .iter()
        .map(|entry| match chosen.get(&entry.identity()) {
            Some(Choice { curve, turned }) => Entry {
                primary_id: curve.0,
                secondary_id: curve.1,
                reversed: entry.reversed != *turned,
                piece: entry.piece,
            },
            None => entry.clone(),
        })
        .collect();
    Loop {
        entries,
        outer: stored.outer,
    }
}
