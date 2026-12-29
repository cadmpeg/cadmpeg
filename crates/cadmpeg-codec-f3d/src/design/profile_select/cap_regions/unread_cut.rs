// SPDX-License-Identifier: Apache-2.0
//! Compare the regions that a cut shows on read planes with the edges of its
//! changed faces on the planes that are not read.

use super::compact::split_piece;
use super::{
    boundary_use_carrier, carrier_pieces_contain, distance, edge_is_closed, edge_piece,
    oriented_loops, parallel_plane, ring_uses, HistoricalTopologyIndex, ParallelPlane, PlaneFrame,
    Sampled, Step,
};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::sketches::{Sketch, SketchEntity};
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;

/// An edge of a changed face on an unread plane.
struct FaceEdge {
    edge: i64,
    ends: [Point3; 2],
    /// `None` when no proven carrier gives the curve.
    piece: Option<PlanarSegment>,
}

impl FaceEdge {
    fn is_in(&self, others: &[Self], tolerance: f64) -> bool {
        let close = |a: Point3, b: Point3| a.vector_from(b).norm() <= tolerance;
        let [from, to] = self.ends;
        others.iter().any(|other| {
            let [start, end] = other.ends;
            other.edge == self.edge
                && (close(from, start) && close(to, end) || close(from, end) && close(to, start))
        })
    }
}

/// The edges of the `changed` faces on the planes `gaps`. `None` when a loop of
/// such a face is not read.
fn edges_at(
    gaps: &[(f64, bool)],
    frame: &PlaneFrame,
    topology: &AsmHistoricalTopology,
    changed: [&[i64]; 2],
    tolerance: f64,
) -> Option<Vec<FaceEdge>> {
    let index = HistoricalTopologyIndex::new(topology);
    let mut edges = Vec::new();
    for face in changed.into_iter().flatten() {
        let ParallelPlane::At(point) = parallel_plane(&index, *face, frame.normal) else {
            continue;
        };
        let offset = frame.height(point);
        if !gaps
            .iter()
            .any(|(gap, _)| (gap - offset).abs() <= tolerance)
        {
            continue;
        }
        for (edge, from, to) in oriented_loops(&index, *face)?.into_iter().flatten() {
            let piece = edge_piece(frame, &index, *face, edge, (from, to), tolerance)
                .and_then(|(piece, assumed)| assumed.is_none().then_some(piece));
            let is_point = piece.is_some_and(|piece| piece.length() <= tolerance)
                && !edge_is_closed(&index, edge)?;
            if !is_point {
                edges.push(FaceEdge {
                    edge,
                    ends: [from, to],
                    piece,
                });
            }
        }
    }
    Some(edges)
}

/// The pieces of `edges` that `others` does not hold as the same edges. `None`
/// when the curve of one is not read.
fn changed_pieces(
    edges: &[FaceEdge],
    others: &[FaceEdge],
    tolerance: f64,
) -> Option<Vec<PlanarSegment>> {
    edges
        .iter()
        .filter(|edge| !edge.is_in(others, tolerance))
        .map(|edge| edge.piece)
        .collect()
}

/// Whether the changed faces on the planes `gaps` lose no material beside the
/// `selected` regions.
///
/// The boundary of an area that a face loses runs along edges that the face gains
/// and edges that it loses. Each part of a gained edge lies on the outline of the
/// selected regions or on an old edge. Each part of a lost edge lies in the
/// selected regions or on a new edge. The boundary of another lost area is then
/// on the outline of the selected regions alone, which `encloses_undecided` finds.
pub(super) fn confirms(
    (step, before): (&Step<'_>, &AsmHistoricalTopology),
    gaps: &[(f64, bool)],
    sketch: &Sketch,
    entities: &[SketchEntity],
    (sampled, selected, undecided): (&[Sampled<'_>], &[usize], &[usize]),
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> bool {
    let frame = PlaneFrame::of_sketch(sketch);
    let faces = &step.transition.topology.faces;
    let old = edges_at(
        gaps,
        &frame,
        before,
        [&faces.deleted, &faces.updated],
        tolerance,
    );
    let new = edges_at(
        gaps,
        &frame,
        &step.after,
        [&faces.inserted, &faces.updated],
        tolerance,
    );
    let outline = region_pieces(sampled, selected, entities, work);
    let (Some(old), Some(new), Some(outline)) = (old, new, outline) else {
        return false;
    };
    if !work.charge_walks(old.len().checked_mul(new.len())) {
        return false;
    }
    let (Some(lost), Some(gained)) = (
        changed_pieces(&old, &new, tolerance),
        changed_pieces(&new, &old, tolerance),
    ) else {
        return false;
    };
    let outline = outline
        .into_iter()
        .map(|(_, piece)| piece)
        .collect::<Vec<_>>();
    let pieces_of = |edges: &[FaceEdge]| {
        edges
            .iter()
            .filter_map(|edge| edge.piece)
            .collect::<Vec<_>>()
    };
    let (old, new) = (pieces_of(&old), pieces_of(&new));
    let breaks = outline
        .iter()
        .chain(&old)
        .chain(&new)
        .flat_map(|piece| {
            let (start, end) = piece.ends();
            [start, end]
        })
        .collect::<Vec<_>>();
    if !work.charge_walks(breaks.len().checked_mul(lost.len() + gained.len())) {
        return false;
    }
    let on = |pieces: &[PlanarSegment], point: Point2| {
        pieces
            .iter()
            .any(|piece| piece.distance(point) <= tolerance)
    };
    let parts = |piece: &PlanarSegment| split_piece(piece, &breaks, tolerance);
    gained.iter().flat_map(parts).all(|part| {
        let middle = part.middle();
        on(&outline, middle) || on(&old, middle)
    }) && lost.iter().flat_map(parts).all(|part| {
        let middle = part.middle();
        on(&new, middle)
            || on(&outline, middle)
            || carrier_pieces_contain(&outline, middle, tolerance)
    }) && !encloses_undecided(sampled, (selected, undecided), entities, tolerance, work)
}

/// The boundary pieces of `regions`. `None` when one is no line and no arc.
fn region_pieces(
    sampled: &[Sampled<'_>],
    regions: &[usize],
    entities: &[SketchEntity],
    work: &ProfileGeometryWork,
) -> Option<Vec<(usize, PlanarSegment)>> {
    regions
        .iter()
        .flat_map(|&region| ring_uses(sampled, region).map(move |(usage, _)| (region, usage)))
        .map(|(region, usage)| Some((region, boundary_use_carrier(usage, entities, Some(work))?)))
        .collect()
}

/// Whether the `selected` regions run around an area of `undecided` regions.
/// The answer is `true` when the boundary of an undecided region is not read.
fn encloses_undecided(
    sampled: &[Sampled<'_>],
    (selected, undecided): (&[usize], &[usize]),
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> bool {
    let (Some(outline), Some(pieces)) = (
        region_pieces(sampled, selected, entities, work),
        region_pieces(sampled, undecided, entities, work),
    ) else {
        return true;
    };
    let compared = outline.len().checked_add(pieces.len());
    if !work.charge_walks(compared.and_then(|all| all.checked_mul(pieces.len()))) {
        return true;
    }
    let same =
        |a: &PlanarSegment, b: &PlanarSegment| a.same_points(b, |p, q| distance(p, q) <= tolerance);
    let mut open = Vec::new();
    let mut joints = Vec::new();
    for (region, piece) in &pieces {
        let neighbor = pieces
            .iter()
            .find(|(other, shared)| other != region && same(piece, shared));
        match neighbor {
            Some((other, _)) => joints.push((*region, *other)),
            None if outline.iter().any(|(_, shared)| same(piece, shared)) => {}
            None => open.push(*region),
        }
    }
    let mut next = 0;
    while let Some(&region) = open.get(next) {
        next += 1;
        for &(from, to) in &joints {
            if from == region && !open.contains(&to) {
                open.push(to);
            }
        }
    }
    undecided.iter().any(|region| !open.contains(region))
}
