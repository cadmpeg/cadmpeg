// SPDX-License-Identifier: Apache-2.0
//! Read a stored ring whose gaps chains of later curves close.
//!
//! An edit can draw several curves in the place of a lost one, or one curve in
//! the place of several. The later curves then stand for no lost curve one by
//! one, and each chain of them runs from one held curve of the ring to another.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::own_rings::{self, Coincident};
use super::super::stored_rings::{rings, Entry, Loop, StoredRegion};
use super::super::ScopedExtrudeProfileResolution;
use super::later_curves::{open_chains, LaterCurve, LaterCurves, Walk};
use super::{area_beside, one_sided_curves, HeldCurves, StaleProfile, StoredProfile};
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use std::collections::BTreeSet;

pub(super) fn profile(
    stored: &StoredProfile<'_>,
    held: &HeldCurves<'_>,
    curves: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<StaleProfile>, CodecError> {
    let later = LaterCurves::of(stored, held, curves, resolution);
    let later_curves = later.curves.as_slice();
    if later.has_others
        || later_curves.is_empty()
        || !resolution
            .profile_work
            .charge_walks(later_curves.len().checked_mul(later_curves.len()))
    {
        return Ok(None);
    }
    let Some(chains) = open_chains(later_curves, resolution.linear_tolerance) else {
        return Ok(None);
    };
    let mut absent = BTreeSet::new();
    let mut taken = BTreeSet::new();
    let mut areas = Vec::new();
    for region in &stored.regions {
        let area = if let Some(area) = area_beside(region, held, resolution)? {
            area
        } else {
            let Some((area, used)) = area_with(region, &chains, held, resolution)? else {
                return Ok(None);
            };
            taken.extend(used);
            area
        };
        absent.extend(held.lost_in(region));
        if !areas.contains(&area) {
            areas.push(area);
        }
    }
    if taken.is_empty() {
        return Ok(None);
    }
    let profile = PlanarProfileRef::sketch_regions(held.sketch.id.clone(), areas).ok();
    Ok(profile.map(|selected| StaleProfile {
        selected,
        reading: format!("with the later curves {taken:?}; its Sketch does not hold the curves {absent:?}, and chains of later curves close each gap that they left (DR-4328)"),
    }))
}

/// The one area that `region` has when every chain that runs between held
/// curves of its exterior ring is a part of this ring, and the primary
/// identities of these chains.
fn area_with(
    region: &StoredRegion,
    chains: &[Walk<'_>],
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<(SketchProfileRegion, BTreeSet<u64>)>, CodecError> {
    if !region.is_composed() || !one_sided_curves(region, held).is_empty() {
        return Ok(None);
    }
    let is_kept = |entry: &&Entry| held.holds(entry.primary_id);
    let mut lost = Vec::new();
    let mut around = Vec::new();
    for stored in &region.first {
        let (kept, gone) = stored.entries.iter().partition::<Vec<_>, _>(is_kept);
        if gone.is_empty() {
            continue;
        }
        if !stored.outer || gone.iter().any(|entry| entry.piece != [1, 1]) {
            return Ok(None);
        }
        lost.extend(gone.into_iter().map(Entry::identity));
        around.extend(
            kept.into_iter()
                .filter_map(|entry| segment(entry, held, resolution)),
        );
    }
    let work = resolution.profile_work;
    let tolerance = resolution.linear_tolerance;
    let meets = |point| around.iter().any(|side| side.distance(point) <= tolerance);
    let chains = chains
        .iter()
        .filter(|chain| ends(chain).is_some_and(|(start, end)| meets(start) && meets(end)))
        .collect::<Vec<_>>();
    let sides = chains.iter().copied().flatten().collect::<Vec<_>>();
    // As many later curves as lost ones stand for them one by one.
    if chains.is_empty() || chains.len() > lost.len() || sides.len() == lost.len() {
        return Ok(None);
    }
    let count = u32::try_from(chains.len())
        .ok()
        .and_then(|chains| 2_usize.checked_pow(chains));
    let entries = region
        .first
        .iter()
        .map(|stored| stored.entries.len())
        .sum::<usize>();
    let walks = entries
        .checked_add(sides.len())
        .and_then(|walks| walks.checked_add(resolution.entities.len()))
        .and_then(|walks| walks.checked_mul(count?));
    let (Some(count), true) = (count, work.charge_walks(walks)) else {
        return Ok(None);
    };
    let lies_along_a_chain = |entry: &Entry| {
        entry.piece == [1, 1]
            && segment(entry, held, resolution).is_some_and(|held| {
                let (start, end) = held.ends();
                let points = [start, held.middle(), end];
                sides.iter().any(|(side, _)| {
                    points
                        .iter()
                        .all(|point| side.segment.distance(*point) <= tolerance)
                })
            })
    };
    let kept = region
        .first
        .iter()
        .map(|stored| Loop {
            entries: stored
                .entries
                .iter()
                .filter(|entry| is_kept(entry) && !(stored.outer && lies_along_a_chain(entry)))
                .cloned()
                .collect(),
            outer: stored.outer,
        })
        .collect::<Vec<_>>();
    let mut found = None;
    for number in 0..count {
        let mut loops = kept.clone();
        let mut directions = number;
        let Some(exterior) = loops.iter_mut().find(|stored| stored.outer) else {
            return Ok(None);
        };
        for chain in &chains {
            let turned = directions.checked_rem(2) == Some(1);
            directions = directions.checked_div(2).unwrap_or(0);
            exterior
                .entries
                .extend(chain.iter().map(|(curve, against)| Entry {
                    primary_id: curve.identity.0,
                    secondary_id: curve.identity.1,
                    reversed: *against != turned,
                    piece: [1, 1],
                }));
        }
        let Some(rings) = rings(&loops, |entry| held.entity(entry)) else {
            return Ok(None);
        };
        let area = own_rings::region(&rings, held.sketch, resolution, Coincident::Assumed)?;
        if work.skipped() {
            return Ok(None);
        }
        let Some(area) = area else {
            continue;
        };
        if found.as_ref().is_some_and(|known| *known != area) {
            return Ok(None);
        }
        found = Some(area);
    }
    let used = sides.iter().map(|(curve, _)| curve.identity.0).collect();
    Ok(found.map(|area| (area, used)))
}

fn segment(
    entry: &Entry,
    held: &HeldCurves<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Option<PlanarSegment> {
    resolution
        .profile_work
        .find_entity(resolution.entities, &held.entity(entry)?)?
        .geometry
        .whole_segment()
}

/// The two ends of a chain.
fn ends(chain: &[(&LaterCurve, bool)]) -> Option<(Point2, Point2)> {
    let end = |(curve, against): &(&LaterCurve, bool), last: bool| {
        let (start, end) = curve.segment.ends();
        if *against == last {
            start
        } else {
            end
        }
    };
    Some((end(chain.first()?, false), end(chain.last()?, true)))
}
