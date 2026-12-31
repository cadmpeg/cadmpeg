// SPDX-License-Identifier: Apache-2.0
//! Read stored rings with later curves in the places of the curves that the
//! Sketch lost.
//!
//! An edit can delete a curve of a picked outline and draw another one there.
//! The persistent identity of a curve is a value of a counter, so a curve with
//! a higher identity than every named one was drawn after them. The rings state
//! the area again when each lost curve has one such curve in its place and
//! every entry still names its piece of the same number of pieces.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::cap_regions::distance;
use super::super::own_rings::{self, Coincident};
use super::super::stored_rings::{rings, Entry, Loop, StoredRegion};
use super::super::{native_stream, ScopedExtrudeProfileResolution};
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

struct LaterCurve {
    identity: Identity,
    segment: PlanarSegment,
}

impl LaterCurve {
    fn all_of(
        stored: &StoredProfile<'_>,
        held: &HeldCurves<'_>,
        curves: &[SketchCurveIdentity],
        resolution: ScopedExtrudeProfileResolution<'_>,
    ) -> Vec<Self> {
        let Some(last) = stored.entries().map(|entry| entry.primary_id).max() else {
            return Vec::new();
        };
        curves
            .iter()
            .filter(|curve| {
                curve.primary_id.get() > last
                    && curve.owner_reference == Some(stored.owner)
                    && native_stream(&curve.id) == Some(stored.stream)
            })
            .filter_map(|curve| {
                let id = held.curves.entity_id(&held.sketch.id, curve);
                let entity = resolution
                    .profile_work
                    .find_entity(resolution.entities, &id)
                    .filter(|entity| !entity.construction)?;
                Some(Self {
                    identity: (curve.primary_id.get(), curve.secondary_id),
                    segment: entity.geometry.whole_segment()?,
                })
            })
            .collect()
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
    let later = LaterCurve::all_of(stored, held, curves, resolution);
    if later.is_empty() {
        return Ok(None);
    }
    let mut places = Places::new();
    let mut absent = BTreeSet::new();
    let mut areas = Vec::new();
    for region in &stored.regions {
        let area = if let Some(area) = area_beside(region, held, resolution, Coincident::Assumed)? {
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
        reading: format!("with the later curves {taken:?}; its Sketch does not hold the curves {absent:?}, and the listed pieces close each ring when a later curve takes the place of each lost one that did not run along another curve (DR-4328)"),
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
    later: &[LaterCurve],
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<(SketchProfileRegion, Places)>, CodecError> {
    if !region.is_composed() || !one_sided_curves(region, held).is_empty() {
        return Ok(None);
    }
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
