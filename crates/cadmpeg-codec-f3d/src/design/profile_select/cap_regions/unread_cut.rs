// SPDX-License-Identifier: Apache-2.0
//! Compare the regions that a cut shows on read planes with the edges of its
//! changed faces on the planes that are not read.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::split_piece;
use super::{
    boundary_use_carrier, carrier_pieces_contain, distance, edge_is_closed, edge_piece,
    oriented_loops, parallel_plane, ring_uses, HistoricalTopologyIndex, ParallelPlane, PlaneFrame,
    PlaneSides, Sampled, Step,
};
use crate::design::geometry::{analytic_segment_intersections, ProfileGeometryWork};
use crate::design::profiles::SketchProfileBoundaryUse;
use crate::design::sketches::{Sketch, SketchEntity};
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use std::collections::BTreeSet;

/// The edges of the changed faces on one plane in one state.
#[derive(Default)]
struct PlaneEdges {
    pieces: Vec<PlanarSegment>,
    /// The edges for which no proven carrier gives the curve.
    unread: Vec<(i64, [Point3; 2])>,
}

impl PlaneEdges {
    /// `None` when a loop of a `changed` face on the plane at `height` is not read.
    fn at(
        height: f64,
        frame: &PlaneFrame,
        index: &HistoricalTopologyIndex<'_>,
        changed: [&[i64]; 2],
        tolerance: f64,
    ) -> Option<Self> {
        let mut edges = Self::default();
        for face in changed.into_iter().flatten() {
            let ParallelPlane::At(point) = parallel_plane(index, *face, frame.normal) else {
                continue;
            };
            if (height - frame.height(point)).abs() > tolerance {
                continue;
            }
            for (edge, from, to) in oriented_loops(index, *face)?.into_iter().flatten() {
                match edge_piece(frame, index, *face, edge, (from, to), tolerance) {
                    Some((piece, None)) => {
                        if piece.length() > tolerance || edge_is_closed(index, edge)? {
                            edges.pieces.push(piece);
                        }
                    }
                    _ => edges.unread.push((edge, [from, to])),
                }
            }
        }
        Some(edges)
    }

    /// Whether both states hold the same unread edges, each equally often.
    fn has_unread_of(&self, other: &Self, tolerance: f64) -> bool {
        let close = |a: Point3, b: Point3| a.vector_from(b).norm() <= tolerance;
        let same = |row: (i64, [Point3; 2]), other: (i64, [Point3; 2])| {
            let ((edge, [from, to]), (other, [start, end])) = (row, other);
            edge == other
                && (close(from, start) && close(to, end) || close(from, end) && close(to, start))
        };
        let count =
            |edges: &Self, row| edges.unread.iter().filter(|edge| same(row, **edge)).count();
        self.unread.len() == other.unread.len()
            && self
                .unread
                .iter()
                .all(|row| count(self, *row) == count(other, *row))
    }
}

fn is_same(a: &PlanarSegment, b: &PlanarSegment, tolerance: f64) -> bool {
    a.same_points(b, |p, q| distance(p, q) <= tolerance)
}

/// The parts of `pieces` that lie on one piece alone. An edge between two faces of
/// one plane bounds no material.
fn sole_parts(pieces: &[PlanarSegment], breaks: &[Point2], tolerance: f64) -> Vec<PlanarSegment> {
    let parts = parts_of(pieces, breaks, tolerance);
    parts
        .iter()
        .enumerate()
        .filter(|(index, part)| {
            !parts
                .iter()
                .enumerate()
                .any(|(other, shared)| other != *index && is_same(part, shared, tolerance))
        })
        .map(|(_, part)| *part)
        .collect()
}

fn parts_of(pieces: &[PlanarSegment], breaks: &[Point2], tolerance: f64) -> Vec<PlanarSegment> {
    pieces
        .iter()
        .flat_map(|piece| split_piece(piece, breaks, tolerance))
        .collect()
}

/// The ends of `pieces` and the points where two of them meet.
fn joints(pieces: &[PlanarSegment]) -> Vec<Point2> {
    let mut points = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        let (start, end) = piece.ends();
        points.extend([start, end]);
        for other in &pieces[..index] {
            let crossings = analytic_segment_intersections(piece, other).unwrap_or_default();
            points.extend(crossings.into_iter().flatten());
        }
    }
    points
}

/// Whether the changed faces on the read `planes` lose the `selected` regions
/// whole, and those on every plane lose no material beside them.
///
/// A region that reaches past the lost material has a part of its outline on no
/// edge of a read plane.
///
/// On each plane, the boundary of an area that is lost runs along edges that the
/// faces gain and edges that they lose. Each gained part of an edge lies on the
/// outline of the selected regions, and each lost part lies in them. The boundary
/// of another lost area is then on this outline alone, which `encloses_undecided`
/// finds.
pub(super) fn confirms(
    (step, before): (&Step<'_>, &AsmHistoricalTopology),
    (planes, gaps): (&[PlaneSides], &[(f64, bool)]),
    sketch: &Sketch,
    entities: &[SketchEntity],
    (sampled, selected, undecided): (&[Sampled<'_>], &[usize], &[usize]),
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> bool {
    let frame = PlaneFrame::of_sketch(sketch);
    let faces = &step.transition.topology.faces;
    let outline = region_pieces(sampled, selected, entities, work)
        .into_iter()
        .map(|row| row.piece)
        .collect::<Option<Vec<_>>>();
    let Some(outline) = outline else {
        return false;
    };
    if !follows_edges(&outline, planes, tolerance, work) {
        return false;
    }
    let read_planes_agree = planes.iter().all(|plane| {
        let [old, new] = [&plane.before, &plane.after].map(|caps| {
            caps.iter()
                .flat_map(|cap| cap.pieces.iter().copied())
                .collect::<Vec<_>>()
        });
        loses_within(&outline, [&old, &new], tolerance, work)
    });
    if !read_planes_agree {
        return false;
    }
    let states = [
        (before, [faces.deleted.as_slice(), &faces.updated]),
        (&*step.after, [faces.inserted.as_slice(), &faces.updated]),
    ]
    .map(|(topology, changed)| (HistoricalTopologyIndex::new(topology), changed));
    let mut heights: Vec<f64> = Vec::new();
    for (height, _) in gaps {
        if heights
            .iter()
            .all(|other| (height - other).abs() > tolerance)
        {
            heights.push(*height);
        }
    }
    heights.iter().all(|height| {
        let [old, new] = states
            .each_ref()
            .map(|(index, changed)| PlaneEdges::at(*height, &frame, index, *changed, tolerance));
        let (Some(old), Some(new)) = (old, new) else {
            return false;
        };
        old.has_unread_of(&new, tolerance)
            && loses_within(&outline, [&old.pieces, &new.pieces], tolerance, work)
    }) && !encloses_undecided(sampled, (selected, undecided), entities, tolerance, work)
}

/// Whether each part of `outline` that bounds one region alone lies on an edge of
/// the changed faces on `planes`.
fn follows_edges(
    outline: &[PlanarSegment],
    planes: &[PlaneSides],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> bool {
    let edges = planes
        .iter()
        .flat_map(|plane| plane.before.iter().chain(&plane.after))
        .flat_map(|cap| cap.pieces.iter().copied())
        .collect::<Vec<_>>();
    let all = [outline, &edges].concat();
    if !work.charge_walks(all.len().checked_mul(all.len())) {
        return false;
    }
    let breaks = joints(&all);
    let around = sole_parts(outline, &breaks, tolerance);
    let edges = parts_of(&edges, &breaks, tolerance);
    work.charge_walks(around.len().checked_mul(edges.len()))
        && around
            .iter()
            .all(|part| edges.iter().any(|edge| is_same(part, edge, tolerance)))
}

/// Whether the edges `new` gained in place of `old` lie on `outline`, and the lost
/// ones in the area inside it.
fn loses_within(
    outline: &[PlanarSegment],
    [old, new]: [&[PlanarSegment]; 2],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> bool {
    let all = [outline, old, new].concat();
    if !work.charge_walks(all.len().checked_mul(all.len())) {
        return false;
    }
    let breaks = joints(&all);
    let [old, new] = [old, new].map(|pieces| sole_parts(pieces, &breaks, tolerance));
    let around = parts_of(outline, &breaks, tolerance);
    let compared = old.len().checked_add(new.len()).and_then(|edges| {
        let others = edges.checked_add(around.len())?;
        edges.checked_mul(others)
    });
    if !work.charge_walks(compared) {
        return false;
    }
    let holds = |parts: &[PlanarSegment], part: &PlanarSegment| {
        parts.iter().any(|other| is_same(part, other, tolerance))
    };
    new.iter()
        .all(|part| holds(&old, part) || holds(&around, part))
        && old.iter().all(|part| {
            holds(&new, part)
                || holds(&around, part)
                || carrier_pieces_contain(outline, part.middle(), tolerance)
        })
}

/// A piece of the boundary of a region.
struct RegionPiece<'s> {
    region: usize,
    usage: &'s SketchProfileBoundaryUse,
    /// `None` for a curve that is no line and no arc.
    piece: Option<PlanarSegment>,
}

impl RegionPiece<'_> {
    fn is_same(&self, other: &Self, tolerance: f64) -> bool {
        match (&self.piece, &other.piece) {
            (Some(piece), Some(shared)) => is_same(piece, shared, tolerance),
            _ => self.usage.sorted_interval_key() == other.usage.sorted_interval_key(),
        }
    }
}

fn region_pieces<'s>(
    sampled: &'s [Sampled<'_>],
    regions: &[usize],
    entities: &[SketchEntity],
    work: &ProfileGeometryWork,
) -> Vec<RegionPiece<'s>> {
    regions
        .iter()
        .flat_map(|&region| ring_uses(sampled, region).map(move |(usage, _)| (region, usage)))
        .map(|(region, usage)| RegionPiece {
            region,
            usage,
            piece: boundary_use_carrier(usage, entities, Some(work)),
        })
        .collect()
}

/// Whether the `selected` regions run around an area of `undecided` regions.
fn encloses_undecided(
    sampled: &[Sampled<'_>],
    (selected, undecided): (&[usize], &[usize]),
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> bool {
    let outline = region_pieces(sampled, selected, entities, work);
    let pieces = region_pieces(sampled, undecided, entities, work);
    let compared = outline.len().checked_add(pieces.len());
    if !work.charge_walks(compared.and_then(|all| all.checked_mul(pieces.len()))) {
        return true;
    }
    let mut open = Vec::new();
    let mut neighbors = Vec::new();
    for piece in &pieces {
        let beside = pieces
            .iter()
            .find(|other| other.region != piece.region && other.is_same(piece, tolerance));
        if let Some(other) = beside {
            neighbors.push((piece.region, other.region));
        } else if !outline.iter().any(|other| other.is_same(piece, tolerance)) {
            open.push(piece.region);
        }
    }
    // A segment borders at most two regions, so each pair joins both ways.
    let uses = neighbors
        .iter()
        .enumerate()
        .flat_map(|(pair, &(from, to))| [(from, pair), (to, pair)]);
    let groups = cadmpeg_ir::disjoint_set::labels(sampled.len(), uses);
    let open = open
        .into_iter()
        .map(|region| groups[region])
        .collect::<BTreeSet<_>>();
    undecided
        .iter()
        .any(|&region| !open.contains(&groups[region]))
}
