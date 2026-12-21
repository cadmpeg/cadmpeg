// SPDX-License-Identifier: Apache-2.0
//! The regions of an Extrude by the parallel planes that its transition
//! changed.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;

use super::super::{ResolvedProfileSelection, ScopedExtrudeProfileResolution};
use super::compact::{changed_outline, extent_interval};
use super::{
    changed_planes_with_gaps, face_cap_indexed, has_required_entities, parallel_plane_indexed,
    sample_regions, trimmed_selection, unique_state, Cap, HistoricalTopologyIndex, ParallelPlane,
    PlaneFrame, PlaneSides, Sampled,
};
use crate::design::extrude_travel::{ExtrudeTravel, TravelStart};
use crate::design::geometry::{atomic_sketch_regions, ProfileGeometryWork};
use crate::history_records::AsmHistoricalTopology;
use crate::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ids::SketchEntityId;

/// What the transition states about one region of the arrangement.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Taken {
    /// The transition changed the region.
    Yes,
    /// The state after the transition contradicts the region.
    No,
    /// The region held all, or none, of the material on both sides, so an
    /// Extrude with it and one without it make the same body.
    Unknown,
}

/// A face of the state after the transition parallel to the sketch.
struct EndFace {
    height: f64,
    cap: Cap,
    /// The outward normal runs along the sketch normal.
    upward: bool,
}

fn end_faces(frame: &PlaneFrame, topology: &AsmHistoricalTopology, tolerance: f64) -> Vec<EndFace> {
    let index = HistoricalTopologyIndex::new(topology);
    topology
        .faces
        .iter()
        .filter_map(|face| {
            let ParallelPlane::At(point) = parallel_plane_indexed(&index, *face, frame.normal)
            else {
                return None;
            };
            let outward =
                crate::history::extrude_start_offset::historical_outward(topology, *face)?;
            Some(EndFace {
                height: frame.height(point),
                cap: face_cap_indexed(frame, &index, *face, tolerance)?,
                upward: outward.dot(frame.normal) > 0.0,
            })
        })
        .collect()
}

/// Whether `face` bounds, inside `(low, high)`, material that a Cut over the
/// face removes, or a void that a Join over it fills.
fn contradicts(
    face: &EndFace,
    (low, high): (f64, f64),
    operation: DesignExtrudeOperation,
    tolerance: f64,
) -> bool {
    let below = face.height > low + tolerance && face.height <= high + tolerance;
    let above = face.height >= low - tolerance && face.height < high - tolerance;
    match operation {
        DesignExtrudeOperation::Cut => {
            if face.upward {
                below
            } else {
                above
            }
        }
        DesignExtrudeOperation::Join => {
            if face.upward {
                above
            } else {
                below
            }
        }
        _ => false,
    }
}

type Piece<'a> = (&'a SketchEntityId, [u64; 2]);

/// The regions that use each boundary piece, a region once for its boundary
/// and once for the boundary of each region nested directly in it.
fn piece_uses<'a>(sampled: &'a [Sampled<'_>]) -> HashMap<Piece<'a>, Vec<usize>> {
    let mut uses = HashMap::<_, Vec<usize>>::new();
    for (index, region) in sampled.iter().enumerate() {
        for ring in std::iter::once(index).chain(region.nested.iter().copied()) {
            for usage in &sampled[ring].region.boundary {
                let [a, b] = usage.parameter_range.endpoints();
                uses.entry((&usage.entity, [a.min(b).to_bits(), a.max(b).to_bits()]))
                    .or_default()
                    .push(index);
            }
        }
    }
    uses
}

/// Whether the curves `named` exclude every region that `taken` leaves
/// unknown.
///
/// A region is out when a selection that holds it cannot have a named curve on
/// its outline. When the curves name the complete outline of the taken
/// regions, a region is also out when it puts another curve on the outline.
/// Each region that is out can put more on the outline, until none changes.
fn names_exclude_unknown(
    sampled: &[Sampled<'_>],
    mut taken: Vec<Taken>,
    named: &HashSet<SketchEntityId>,
) -> bool {
    let uses = piece_uses(sampled);
    let on_outline = |taken: &[Taken], holders: &[usize]| {
        holders
            .iter()
            .filter(|index| taken[**index] == Taken::Yes)
            .count()
            % 2
            == 1
    };
    let complete = uses
        .iter()
        .filter(|(_, holders)| on_outline(&taken, holders))
        .all(|((entity, _), _)| named.contains(*entity));
    loop {
        let excluded = (0..taken.len())
            .filter(|&index| taken[index] == Taken::Unknown)
            .find(|&index| {
                let mut with = taken.clone();
                with[index] = Taken::Yes;
                let open = |holders: &[usize]| {
                    holders.iter().any(|holder| with[*holder] == Taken::Unknown)
                };
                let loses_named = named.iter().any(|entity| {
                    !uses.iter().any(|((used, _), holders)| {
                        *used == entity && (open(holders) || on_outline(&with, holders))
                    })
                });
                loses_named
                    || complete
                        && uses.iter().any(|((entity, _), holders)| {
                            holders.contains(&index)
                                && !named.contains(*entity)
                                && !open(holders)
                                && on_outline(&with, holders)
                        })
            });
        let Some(index) = excluded else {
            return !taken.contains(&Taken::Unknown);
        };
        taken[index] = Taken::No;
    }
}

/// What the transition states about each region, with the `changed` regions
/// taken.
fn evidence(
    sampled: &[Sampled<'_>],
    changed: &HashSet<usize>,
    planes: &[(&PlaneSides, bool)],
    faces: &[EndFace],
    travel: &ExtrudeTravel,
    tolerance: f64,
) -> Vec<Taken> {
    let start = match travel.start {
        TravelStart::ProfilePlane => Some(0.0),
        TravelStart::Offset(offset) => Some(offset),
        TravelStart::Faces { .. } | TravelStart::Unread => None,
    };
    let (low, high) = planes
        .iter()
        .filter(|(_, changed)| *changed)
        .map(|(plane, _)| plane.offset)
        .chain(start)
        .chain(
            extent_interval(travel)
                .into_iter()
                .flat_map(|(low, high)| [low, high]),
        )
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), height| {
            (low.min(height), high.max(height))
        });
    sampled
        .iter()
        .enumerate()
        .map(|(index, region)| {
            if changed.contains(&index) {
                return Taken::Yes;
            }
            let out = if travel.operation == DesignExtrudeOperation::NewBody {
                // The new body has a changed face over each of its regions.
                !planes
                    .iter()
                    .any(|(plane, _)| plane.after.iter().any(|cap| cap.contains(region.point)))
            } else {
                faces.iter().any(|face| {
                    contradicts(face, (low, high), travel.operation, tolerance)
                        && face.cap.contains(region.point)
                })
            };
            if out {
                Taken::No
            } else {
                Taken::Unknown
            }
        })
        .collect()
}

/// The regions over which the transition from `state_ids.1` to `state_ids.0`
/// changed the material of a plane parallel to the sketch.
///
/// A face that the transition only trimmed or extended holds the regions
/// outside the profile on both sides, so those regions stay unselected. On
/// each changed plane the outline of the changed part has to equal the outline
/// of the regions it covers.
///
/// A region that a Join finds solid, or a Cut finds empty, does not change
/// either. Such a region is unknown: `None` unless the `named` curves exclude
/// it. `None` for an Intersect, which changes the
/// regions outside its profile, when a changed plane has no such region set or
/// a face with no proven cap, or when a `named` curve does not bound the
/// selection.
pub(in crate::design::profile_select) fn changed_selection(
    sketch: &crate::design::sketches::Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    travel: &ExtrudeTravel,
    named: &HashSet<SketchEntityId>,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    if travel.operation == DesignExtrudeOperation::Intersect {
        return Ok(None);
    }
    let Some((after, state)) = unique_state(resolution.histories, state_ids.0) else {
        return Ok(None);
    };
    let Some(transition) = state
        .transition
        .as_ref()
        .filter(|transition| transition.previous_state_id == Some(state_ids.1))
    else {
        return Ok(None);
    };
    let Some((before, _)) = unique_state(resolution.histories, state_ids.1) else {
        return Ok(None);
    };
    let tolerance = resolution.linear_tolerance;
    let Some((planes, gaps)) = changed_planes_with_gaps(
        sketch,
        (&*before, &*after),
        &transition.topology.faces,
        tolerance,
    ) else {
        return Ok(None);
    };
    if planes.is_empty() || !gaps.is_empty() {
        return Ok(None);
    }
    // The proof spends its own budget, so it takes no arrangement work from
    // the selections of later features.
    let work = ProfileGeometryWork::new();
    let scoped = ScopedExtrudeProfileResolution {
        profile_work: &work,
        ..resolution
    };
    let Some(regions) =
        atomic_sketch_regions(sketch, scoped.entities, tolerance, &work, scoped.ctx)?
    else {
        return Ok(None);
    };
    let Some(sampled) = sample_regions(&regions, tolerance, &work) else {
        return Ok(None);
    };
    let mut changed = HashSet::new();
    let mut witnesses = Vec::new();
    for plane in &planes {
        let covered: Vec<_> = sampled
            .iter()
            .enumerate()
            .filter(|(_, region)| {
                plane.before.iter().any(|cap| cap.contains(region.point))
                    != plane.after.iter().any(|cap| cap.contains(region.point))
            })
            .map(|(index, _)| index)
            .collect();
        if changed_outline(plane, &sampled, &covered, scoped, tolerance)?.is_none() {
            return Ok(None);
        }
        witnesses.push((plane, !covered.is_empty()));
        changed.extend(covered);
    }
    let mut selected: Vec<_> = changed.iter().copied().collect();
    selected.sort_unstable();
    if selected.is_empty()
        || !has_required_entities(&sampled, &selected, named)
        || work.assumed_flags().into_iter().any(|assumed| assumed)
    {
        return Ok(None);
    }
    let taken = evidence(
        &sampled,
        &changed,
        &witnesses,
        &end_faces(&PlaneFrame::of_sketch(sketch), &after, tolerance),
        travel,
        tolerance,
    );
    if !names_exclude_unknown(&sampled, taken, named) {
        return Ok(None);
    }
    Ok(trimmed_selection(&sampled, &selected, tolerance))
}

#[cfg(test)]
mod tests;
