// SPDX-License-Identifier: Apache-2.0
//! Faces whose edges meet after curves replace straight edges.

use std::collections::BTreeMap;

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

/// Greatest angle between the samples of an arc.
const ARC_STEP: f64 = 0.1;

/// Greatest distance from an arc to the line between two of its samples.
const ARC_SAG_MM: f64 = 0.1 * FIT_TOLERANCE_MM;

/// The samples of each cubic of a spline, and of a spline of few cubics, which
/// can cross the next edge near their corner.
const CUBIC_STEPS: [u32; 2] = [8, 32];
const FEW_CUBICS: usize = 3;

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
            let step = (8.0 * ARC_SAG_MM / *radius).sqrt().min(ARC_STEP);
            let mut angle = step;
            while angle < *sweep {
                let (sin, cos) = angle.sin_cos();
                let radial = add(scale(*start, cos), scale(side, sin));
                points.push(add(*center, scale(radial, *radius)));
                angle += step;
            }
        }
        EdgeCurve::Spline { knots, poles } => {
            // The pieces are cubics of equal speed where they meet.
            let pieces = poles.get(1..).unwrap_or_default().as_chunks::<2>().0;
            // Each knot between two pieces is there twice, and the first four times.
            let breaks: Vec<f64> = (knots.get(2..).unwrap_or_default().as_chunks::<2>().0)
                .iter()
                .map(|[at, _]| *at)
                .collect();
            let lengths: Vec<f64> = breaks.windows(2).map(|pair| pair[1] - pair[0]).collect();
            let steps = CUBIC_STEPS[usize::from(pieces.len() <= FEW_CUBICS)];
            let mut start = from;
            for (piece, &[one, two]) in pieces.iter().enumerate() {
                let beside = lengths.get(piece..).unwrap_or_default();
                let end = match (pieces.iter().skip(piece).nth(1), beside) {
                    (Some(&[first, _]), &[here, next, ..]) => {
                        let share = here / (here + next);
                        add(scale(two, 1.0 - share), scale(first, share))
                    }
                    _ => to,
                };
                points.extend((1..steps).map(|step| {
                    let t = f64::from(step) / f64::from(steps);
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

/// Whether two edges with a common corner run along each other: they come
/// together away from their corners, or have no room between them.
fn grazes(one: &[V3], other: &[V3], both_corners: bool) -> bool {
    if both_corners && one.iter().all(|&p| beside(p, other)) {
        return true;
    }
    if one.len() == 2 && other.len() == 2 {
        return false;
    }
    let returns = |curve: &[V3], line: &[V3]| {
        curve.iter().any(|&p| {
            let clear = [line.first(), line.last()]
                .into_iter()
                .flatten()
                .all(|&corner| distance(p, corner) > CORNER_MM);
            clear && beside(p, line)
        })
    };
    returns(one, other) || returns(other, one)
}

/// Whether two of `edges`, each between two vertices, graze.
fn any_grazes(edges: &[([u32; 2], Vec<V3>)]) -> bool {
    let mut at: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (index, (ends, _)) in edges.iter().enumerate() {
        for &end in ends {
            at.entry(end).or_default().push(index);
        }
    }
    at.values().any(|around| {
        around.iter().enumerate().any(|(place, &one)| {
            around.iter().skip(place).skip(1).any(|&other| {
                let ((ends, one), (others, other)) = (&edges[one], &edges[other]);
                grazes(one, other, ends.iter().all(|end| others.contains(end)))
            })
        })
    })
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
        pieces
            .iter()
            .skip(index)
            .skip(1)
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
                let meet = a.ring == b.ring && (apart <= 1 || count.checked_sub(1) == Some(apart));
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
        let (mut curved, mut edges) = (false, Vec::new());
        for (ring, runs) in rings.iter().enumerate() {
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
                edges.push(([run.start, run.end], along));
            }
        }
        if !curved {
            continue;
        }
        let normal = region
            .carrier()
            .normal(pieces.first().map_or(region.origin, |piece| piece.from))
            .unwrap_or(region.normal);
        if any_grazes(&edges) || clash(&mut pieces, rings, normal) {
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
