// SPDX-License-Identifier: Apache-2.0
//! Faces whose edges meet after curves replace straight edges.

use cadmpeg_ir::math::array::{add, cross, distance, dot, scale, segment_distance, sub};

use super::curved::FIT_TOLERANCE_MM;
use super::edges::{cubic, EdgeCurve};
use super::geom::{to_u32, to_usize, Slot, NONE, V3};
use super::mesh::Mesh;
use super::regions::Regions;
use super::runs::RunSet;
use super::MeshBrepError;

/// Least distance between edges of one face that do not meet.
const CLEARANCE_MM: f64 = 2.0 * FIT_TOLERANCE_MM;

/// Angle between the samples of an arc.
const ARC_STEP: f64 = 0.1;

/// The samples of each cubic of a spline.
const CUBIC_STEPS: u32 = 8;

/// The distance from a common corner within which two edges can be close.
const CORNER_MM: f64 = 20.0 * FIT_TOLERANCE_MM;

struct Piece {
    from: V3,
    to: V3,
    ring: usize,
    place: usize,
    curved: bool,
}

/// Points along `curve` from `from` to `to`.
fn points(curve: &EdgeCurve, from: V3, to: V3) -> Vec<V3> {
    let mut points = vec![from];
    match curve {
        EdgeCurve::Line => {}
        EdgeCurve::Arc {
            center,
            axis,
            start,
            radius,
            sweep,
        } => {
            let side = cross(*axis, *start);
            let mut angle = ARC_STEP;
            while angle < *sweep {
                let (sin, cos) = angle.sin_cos();
                let radial = add(scale(*start, cos), scale(side, sin));
                points.push(add(*center, scale(radial, *radius)));
                angle += ARC_STEP;
            }
        }
        EdgeCurve::Spline { knots, poles } => {
            // The pieces are cubics of equal speed where they meet.
            let pieces = poles.len() / 2 - 1;
            let length = |piece: usize| match (knots.get(3 + 2 * piece), knots.get(4 + 2 * piece)) {
                (Some(low), Some(high)) => high - low,
                _ => 0.0,
            };
            let mut start = from;
            for piece in 0..pieces {
                let (one, two) = (poles[1 + 2 * piece], poles[2 + 2 * piece]);
                let end = if piece + 1 == pieces {
                    to
                } else {
                    let (here, next) = (length(piece), length(piece + 1));
                    let share = here / (here + next);
                    add(scale(two, 1.0 - share), scale(poles[3 + 2 * piece], share))
                };
                points.extend((1..CUBIC_STEPS).map(|step| {
                    let t = f64::from(step) / f64::from(CUBIC_STEPS);
                    cubic([start, one, two, end], t)
                }));
                points.push(end);
                start = end;
            }
            points.pop();
        }
    }
    points.push(to);
    points
}

/// Points along the edge of the run `index`, from its start to its end.
pub(super) fn along(run_set: &RunSet, mesh: &Mesh, index: usize) -> Result<Vec<V3>, MeshBrepError> {
    let run = run_set.runs.slot(index)?;
    let partner = to_usize(run.partner)?;
    let (from, to) = (
        *mesh.pos.slot(to_usize(run.start)?)?,
        *mesh.pos.slot(to_usize(run.end)?)?,
    );
    if partner < index {
        let mut along = points(&run_set.runs.slot(partner)?.curve, to, from);
        along.reverse();
        return Ok(along);
    }
    Ok(points(&run.curve, from, to))
}

fn beside(point: V3, line: &[V3]) -> bool {
    line.windows(2)
        .any(|pair| segment_distance(point, pair[0], pair[1]) < FIT_TOLERANCE_MM)
}

/// Whether two neighbours in a ring run along each other: a curve that comes
/// back to a straight edge away from their corners, or two edges with no room
/// between them.
fn grazes(one: &[V3], next: &[V3], both_corners: bool) -> bool {
    if both_corners && one.iter().all(|&p| beside(p, next)) {
        return true;
    }
    let (curve, line) = match (one.len(), next.len()) {
        (2, 3..) => (next, one),
        (3.., 2) => (one, next),
        _ => return false,
    };
    curve
        .iter()
        .any(|&p| line.iter().all(|&corner| distance(p, corner) > CORNER_MM) && beside(p, line))
}

fn crosses(a: &Piece, b: &Piece, normal: V3) -> bool {
    let side = |p: V3, q: V3, r: V3| dot(cross(sub(q, p), sub(r, p)), normal);
    side(a.from, a.to, b.from) * side(a.from, a.to, b.to) < 0.0
        && side(b.from, b.to, a.from) * side(b.from, b.to, a.to) < 0.0
}

fn close(a: &Piece, b: &Piece) -> bool {
    [
        segment_distance(a.from, b.from, b.to),
        segment_distance(a.to, b.from, b.to),
        segment_distance(b.from, a.from, a.to),
        segment_distance(b.to, a.from, a.to),
    ]
    .into_iter()
    .any(|distance| distance < CLEARANCE_MM)
}

/// Whether two edges of one face meet where they have no common vertex.
fn clash(pieces: &mut [Piece], rings: &[Vec<u32>], normal: V3) -> bool {
    let low = |piece: &Piece| piece.from[0].min(piece.to[0]);
    let high = |piece: &Piece| piece.from[0].max(piece.to[0]);
    pieces.sort_by(|a, b| low(a).total_cmp(&low(b)));
    pieces.iter().enumerate().any(|(index, a)| {
        pieces[index + 1..]
            .iter()
            .take_while(|b| low(b) <= high(a) + CLEARANCE_MM)
            .filter(|b| a.curved || b.curved)
            .filter(|b| {
                (1..3).all(|k| {
                    a.from[k].min(a.to[k]) <= b.from[k].max(b.to[k]) + CLEARANCE_MM
                        && b.from[k].min(b.to[k]) <= a.from[k].max(a.to[k]) + CLEARANCE_MM
                })
            })
            .any(|b| {
                let count = rings.get(a.ring).map_or(0, Vec::len);
                let apart = a.place.abs_diff(b.place);
                let meet = a.ring == b.ring && (apart <= 1 || apart + 1 == count);
                let share = a.from == b.to || a.to == b.from || a.from == b.from || a.to == b.to;
                if share {
                    return false;
                }
                let near = !meet && close(a, b);
                near || crosses(a, b, normal) && (meet || height(a, b, normal) < CLEARANCE_MM)
            })
    })
}

fn height(a: &Piece, b: &Piece, normal: V3) -> f64 {
    dot(sub(a.from, b.from), normal).abs()
}

/// The curved regions beside a face whose edges clash.
pub(super) fn clashing(
    run_set: &RunSet,
    mesh: &Mesh,
    regions: &Regions,
    twin: &[u32],
) -> Result<Vec<u32>, MeshBrepError> {
    let mut found = Vec::new();
    for (index, rings) in run_set.rings.iter().enumerate() {
        let region = regions.list.slot(index)?;
        let mut pieces = Vec::new();
        let mut beside = Vec::new();
        let (mut curved, mut grazed) = (false, false);
        for (ring, runs) in rings.iter().enumerate() {
            let mut edges = Vec::with_capacity(runs.len());
            for (place, &run) in runs.iter().enumerate() {
                let run_at = to_usize(run)?;
                let run = run_set.runs.slot(run_at)?;
                let along = along(run_set, mesh, run_at)?;
                let bent = along.len() > 2;
                curved |= bent;
                if let Some(&first) = run.along_curved.first() {
                    let other = *twin.slot(to_usize(first)?)?;
                    if other != NONE {
                        beside.push(*regions.region_of.slot(to_usize(other)? / 3)?);
                    }
                }
                pieces.extend(along.windows(2).map(|pair| Piece {
                    from: pair[0],
                    to: pair[1],
                    ring,
                    place,
                    curved: bent,
                }));
                edges.push(along);
            }
            let pairs = edges.iter().zip(edges.iter().cycle().skip(1));
            grazed |= edges.len() > 1
                && pairs
                    .into_iter()
                    .any(|(one, next)| grazes(one, next, edges.len() == 2));
        }
        if !curved {
            continue;
        }
        let normal = region
            .carrier()
            .normal(pieces.first().map_or(region.origin, |piece| piece.from))
            .unwrap_or(region.normal);
        if grazed || clash(&mut pieces, rings, normal) {
            beside.push(to_u32(index)?);
            for side in beside {
                if regions.curved(side) {
                    found.push(side);
                }
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    Ok(found)
}

#[cfg(test)]
mod tests;
