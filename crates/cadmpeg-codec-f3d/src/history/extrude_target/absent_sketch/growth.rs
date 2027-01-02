// SPDX-License-Identifier: Apache-2.0
//! The area by which the faces in one plane grow in one step.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;

use super::{holds_the_stored_loops, Inputs, Shown};
use crate::design::decode::operands::sketch_profiles::SketchlessProfile;
use crate::design::profile_select::cap_regions::outline::{
    beside, outline, wall_runs_along, within,
};
use crate::design::profile_select::cap_regions::HistoricalTopologyIndex;
use crate::design::sketches::SketchFrame;

/// Linear tolerances within which the ends of two pieces are one joint.
const TOLERANCES_PER_JOINT: f64 = 4.0;

impl Inputs<'_> {
    /// The profile that the growth of the end faces shows. A piece of its
    /// outline is a part of the new outline, where the wall runs back along
    /// the extrusion, or a part of the outline before the step. Without stored
    /// rings the growth can be a part of the profile.
    pub(super) fn grown_faces(
        &self,
        frame: SketchFrame,
        (after, faces): (&HistoricalTopologyIndex<'_>, &[i64]),
        (before, held): (&HistoricalTopologyIndex<'_>, &[i64]),
        direction: Vector3,
        selection: &SketchlessProfile,
    ) -> Option<Shown> {
        if selection.cached_faces.is_some() {
            return None;
        }
        let tolerance = self.linear_tolerance;
        let outlines = |index: &HistoricalTopologyIndex<'_>, faces: &[i64]| {
            faces
                .iter()
                .map(|face| Some((*face, outline(frame, index, *face, tolerance)?)))
                .collect::<Option<Vec<_>>>()
        };
        let (new, old) = (outlines(after, faces)?, outlines(before, held)?);
        let areas = |outlines: &[(i64, Vec<Vec<_>>)]| {
            outlines
                .iter()
                .map(|(_, loops)| loops.iter().map(|ring| pieces(ring)).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        };
        let (new_areas, old_areas) = (areas(&new), areas(&old));
        let new_pieces = new_areas
            .iter()
            .flatten()
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        let old_pieces = old_areas
            .iter()
            .flatten()
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        let mut bounds = Vec::new();
        for (face, edge) in new
            .iter()
            .flat_map(|(face, loops)| loops.iter().flatten().map(move |edge| (*face, edge)))
        {
            let rest = uncovered(&edge.piece, &old_pieces, tolerance);
            if !rest.is_empty() && wall_runs_along(after, (face, edge.edge), direction, tolerance)?
            {
                return None;
            }
            bounds.extend(rest);
        }
        let own = bounds.len();
        for piece in &old_pieces {
            bounds.extend(uncovered(piece, &new_pieces, tolerance));
        }
        let met = bounds.len() > own;
        let in_new = |point| new_areas.iter().any(|loops| within(point, loops));
        let in_old = |point| old_areas.iter().any(|loops| within(point, loops));
        for piece in &bounds {
            let [left, right] = beside(piece, tolerance)?;
            let grown = |point| in_new(point) && !in_old(point);
            let shrunk = |point| in_old(point) && !in_new(point);
            if grown(left) == grown(right) || shrunk(left) || shrunk(right) {
                return None;
            }
        }
        let rings = rings(bounds, TOLERANCES_PER_JOINT * tolerance)?;
        let nested = rings.iter().enumerate().any(|(at, ring)| {
            rings.iter().enumerate().any(|(other, inner)| {
                other != at
                    && inner
                        .first()
                        .is_some_and(|piece| within(piece.middle(), std::slice::from_ref(ring)))
            })
        });
        let alone = selection
            .groups
            .iter()
            .all(|group| group.further.is_empty());
        if nested || !alone || !has_the_stored_pieces(&rings, selection) {
            return None;
        }
        let regions = rings.into_iter().map(|ring| vec![ring]).collect::<Vec<_>>();
        holds_the_stored_loops(&regions, selection, true).then_some(Shown {
            frame,
            regions,
            met,
        })
    }
}

fn pieces(
    ring: &[crate::design::profile_select::cap_regions::outline::OutlineEdge],
) -> Vec<PlanarSegment> {
    ring.iter().map(|edge| edge.piece).collect()
}

/// Whether each loop of the first region of each group has as many entries as
/// one of `rings` has pieces. The first region is the outline of its group.
/// Cached faces store no entries.
pub(super) fn has_the_stored_pieces(
    rings: &[Vec<PlanarSegment>],
    selection: &SketchlessProfile,
) -> bool {
    if selection.cached_faces.is_some() {
        return true;
    }
    let mut shown = rings.iter().map(Vec::len).collect::<Vec<_>>();
    let mut stored = selection
        .groups
        .iter()
        .flat_map(|group| &group.region)
        .map(|ring| ring.entries.len())
        .collect::<Vec<_>>();
    shown.sort_unstable();
    stored.sort_unstable();
    shown == stored
}

/// The parts of `piece` that no one of `others` runs along.
fn uncovered(
    piece: &PlanarSegment,
    others: &[PlanarSegment],
    tolerance: f64,
) -> Vec<PlanarSegment> {
    match *piece {
        PlanarSegment::Line { start, end } => {
            let length = gap(start, end);
            if length <= tolerance {
                return Vec::new();
            }
            let (du, dv) = ((end.u - start.u) / length, (end.v - start.v) / length);
            let place = |point: Point2| {
                let (u, v) = (point.u - start.u, point.v - start.v);
                (u * du + v * dv, (u * dv - v * du).abs())
            };
            let spans = others
                .iter()
                .filter_map(|other| {
                    let PlanarSegment::Line { start, end } = *other else {
                        return None;
                    };
                    let [(first, off), (last, away)] = [place(start), place(end)];
                    (off <= tolerance && away <= tolerance)
                        .then(|| [first.min(last), first.max(last)])
                })
                .collect();
            let at = |along: f64| Point2::new(start.u + du * along, start.v + dv * along);
            gaps(spans, length, tolerance)
                .into_iter()
                .map(|[from, to]| PlanarSegment::Line {
                    start: at(from),
                    end: at(to),
                })
                .collect()
        }
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let first = start_angle.min(end_angle);
            let spans = others
                .iter()
                .filter_map(|other| match *other {
                    PlanarSegment::Arc {
                        center: about,
                        radius: other,
                        start_angle,
                        end_angle,
                    } if gap(center, about) <= tolerance
                        && (radius.get() - other.get()).abs() <= tolerance =>
                    {
                        let from = f64::rem_euclid(start_angle.min(end_angle) - first, TAU);
                        let to = from + (end_angle - start_angle).abs();
                        Some([[from, to], [from - TAU, to - TAU]])
                    }
                    _ => None,
                })
                .flatten()
                .collect();
            gaps(
                spans,
                (end_angle - start_angle).abs(),
                tolerance / radius.get(),
            )
            .into_iter()
            .map(|[from, to]| PlanarSegment::Arc {
                center,
                radius,
                start_angle: first + from,
                end_angle: first + to,
            })
            .collect()
        }
    }
}

fn gap(left: Point2, right: Point2) -> f64 {
    (left.u - right.u).hypot(left.v - right.v)
}

/// The parts of the interval from zero to `length` that `spans` leave, each
/// longer than `slack`.
fn gaps(mut spans: Vec<[f64; 2]>, length: f64, slack: f64) -> Vec<[f64; 2]> {
    spans.sort_by(|left, right| left[0].total_cmp(&right[0]));
    let mut left = Vec::new();
    let mut at = 0.0_f64;
    for [from, to] in spans {
        if from >= length {
            break;
        }
        if from - at > slack {
            left.push([at, from]);
        }
        at = at.max(to);
    }
    if length - at > slack {
        left.push([at, length]);
    }
    left
}

/// Joins `pieces` to closed rings. `None` where an end meets no other end, or
/// more than one.
fn rings(mut pieces: Vec<PlanarSegment>, joint: f64) -> Option<Vec<Vec<PlanarSegment>>> {
    let mut rings = Vec::new();
    while let Some(first) = pieces.pop() {
        let (start, mut end) = first.ends();
        let mut ring = vec![first];
        while gap(start, end) > joint {
            let mut next = pieces.iter().enumerate().filter_map(|(at, piece)| {
                let (from, to) = piece.ends();
                if gap(from, end) <= joint {
                    Some((at, *piece))
                } else {
                    (gap(to, end) <= joint).then(|| (at, reversed(piece)))
                }
            });
            let (Some((at, piece)), None) = (next.next(), next.next()) else {
                return None;
            };
            pieces.swap_remove(at);
            end = piece.ends().1;
            ring.push(piece);
        }
        rings.push(ring);
    }
    (!rings.is_empty()).then_some(rings)
}

fn reversed(piece: &PlanarSegment) -> PlanarSegment {
    match *piece {
        PlanarSegment::Line { start, end } => PlanarSegment::Line {
            start: end,
            end: start,
        },
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => PlanarSegment::Arc {
            center,
            radius,
            start_angle: end_angle,
            end_angle: start_angle,
        },
    }
}

#[cfg(test)]
mod tests;
