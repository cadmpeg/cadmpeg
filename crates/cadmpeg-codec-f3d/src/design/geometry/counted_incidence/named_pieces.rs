// SPDX-License-Identifier: Apache-2.0
//! Trace the closed loops of the pieces that the entries of stored rings name.

use super::{
    collect_coincident_cuts, collect_crossing_cuts, collect_near_cuts, full_segment,
    CountedMembers, CurvePieces, FULL_CIRCLE_SPAN_TOLERANCE,
};
use crate::design::geometry::{
    arrangement_focus_bounds, bounds_meet, certified_pieces_separated, collinear_line_segments,
    point_distance, sketch_geometry_point, CertifiedProfileLoop, ProfileGeometryWork,
};
use crate::design::profiles::SketchProfileBoundaryUse;
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::planar::segment::PlanarSegment;
use cadmpeg_ir::math::Point2;
use std::f64::consts::TAU;

/// Which traversal flags a loop accepts.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::design) enum Flags {
    /// Each edge has an entry that runs with the loop.
    WithLoop,
    /// The entries of fewer than half of the edges can run against the loop,
    /// when these edges are lines.
    FewLinesAgainst,
}

/// The loops around one region.
pub(in crate::design) struct RegionLoops {
    pub(in crate::design) outer: Vec<SketchProfileBoundaryUse>,
    pub(in crate::design) holes: Vec<Vec<SketchProfileBoundaryUse>>,
    /// Whether two curves run along one another on a loop.
    pub(in crate::design) coincident: bool,
}

/// The loops that `rings` make, the exterior ring first. A hole ring can make
/// several loops, and each one is a hole.
///
/// `None` when a curve has another number of pieces than its entries count,
/// when the named pieces do not close the rings in the directions that `flags`
/// accepts, when a hole does not lie apart from the other holes inside the
/// exterior loop, or for a curve other than a line, an arc, or a circle.
pub(in crate::design) fn loops_of_rings(
    rings: &[CountedMembers],
    sketch: &Sketch,
    entities: &[SketchEntity],
    (tolerance, flags): (f64, Flags),
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<RegionLoops>, CodecError> {
    let mut loops = Vec::new();
    for (index, ring) in rings.iter().enumerate() {
        let exterior = index == 0;
        let mut traced = None;
        for near_first in [false, true] {
            let edges = ring_edges(ring, sketch, entities, (tolerance, near_first), work, ctx)?;
            traced = edges
                .and_then(|edges| directed_loops(edges, exterior, flags, tolerance))
                .filter(|loops| !exterior || loops.len() == 1);
            if traced.is_some() {
                break;
            }
        }
        let Some(traced) = traced else {
            return Ok(None);
        };
        loops.extend(traced);
    }
    Ok(separate_loops(&loops, work))
}

/// The pieces of one or more curves that run along one another between two
/// nodes, as a piece of the first of them.
struct Edge<'a> {
    curve: &'a SketchEntity,
    /// The parameters of the piece, low end first.
    range: [f64; 2],
    /// Whether the walk runs from the high parameter to the low one.
    reversed: bool,
    /// The points where the walk enters and leaves the edge.
    ends: [Point2; 2],
    middle: Point2,
    /// The edge is a full circle.
    closed: bool,
    /// Whether an entry runs with the walk, and whether one runs against it.
    entries: [bool; 2],
    /// Pieces of several curves make the edge.
    coincident: bool,
}

impl Edge<'_> {
    fn is_named(&self) -> bool {
        self.entries.contains(&true)
    }

    fn turn(&mut self) {
        self.reversed = !self.reversed;
        self.ends.swap(0, 1);
        self.entries.swap(0, 1);
    }

    fn segment(&self) -> Option<PlanarSegment> {
        match self.curve.geometry {
            SketchGeometry::Curve(PlanarCurve::Line { .. }) => {
                let [start, end] = self.ends;
                Some(PlanarSegment::Line { start, end })
            }
            SketchGeometry::Curve(
                PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
            ) => {
                // A node on a whole circle does not divide it.
                let [low, high] = if self.closed { [0.0, TAU] } else { self.range };
                let (start_angle, end_angle) = if self.reversed {
                    (high, low)
                } else {
                    (low, high)
                };
                Some(PlanarSegment::Arc {
                    center: center.get(),
                    radius,
                    start_angle,
                    end_angle,
                })
            }
            _ => None,
        }
    }

    fn boundary_use(&self) -> Option<SketchProfileBoundaryUse> {
        Some(SketchProfileBoundaryUse {
            entity: self.curve.id().clone(),
            parameter_range: DirectedParameterRange::new(self.range).ok()?,
            reversed: self.reversed,
        })
    }
}

/// The edges of the pieces that the entries of `ring` name. An edge is
/// coincident also when a curve along it has no entry there.
///
/// The crossings of the curves divide them, or their near cuts when
/// `near_first`. A curve that then has another number of pieces than its
/// entries count takes the other cuts. The two numbers can also agree by
/// chance: a line that crosses one circle twice where it touches it, and misses
/// another one that it touches, has as many pieces as with one cut at each.
fn ring_edges<'a>(
    ring: &[(SketchEntityUse, [u32; 2])],
    sketch: &Sketch,
    entities: &'a [SketchEntity],
    (tolerance, near_first): (f64, bool),
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Edge<'a>>>, CodecError> {
    let mut curves = Vec::<(&SketchEntity, PlanarSegment)>::new();
    for (use_, _) in ring {
        if curves.iter().any(|(curve, _)| curve.id() == &use_.entity) {
            continue;
        }
        let Some(curve) = work.find_entity(entities, &use_.entity) else {
            return Ok(None);
        };
        if curve.construction {
            return Ok(None);
        }
        let Some(segment) = full_segment(curve) else {
            return Ok(None);
        };
        curves.push((curve, segment));
    }
    let mut edges = Vec::<Edge<'a>>::new();
    for (index, &(curve, segment)) in curves.iter().enumerate() {
        let read = |near: bool| {
            let mut cuts = Vec::new();
            for (_, (_, other)) in curves
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
            {
                if collect_coincident_cuts(&segment, other, tolerance, &mut cuts, &mut Vec::new()) {
                    continue;
                }
                if near {
                    collect_near_cuts(&segment, other, tolerance, &mut cuts);
                } else {
                    collect_crossing_cuts(&segment, other, tolerance, &mut cuts);
                }
            }
            let partition = CurvePieces::of(curve, &cuts, tolerance)?;
            let named = named_directions(ring, curve, &partition)?;
            Some((partition, named))
        };
        let Some((partition, mut named)) = read(near_first).or_else(|| read(!near_first)) else {
            return Ok(None);
        };
        let charged = edges
            .len()
            .checked_add(entities.len())
            .and_then(|count| count.checked_mul(partition.ranges.len()))
            .and_then(|count| count.checked_add(curves.len()))
            .is_some_and(|count| work.arrangement.charge_by(count));
        if !charged {
            work.arrangement_skipped.set(true);
            return Ok(None);
        }
        if let PlanarSegment::Line { start, end } = segment {
            let point = |parameter: f64| {
                Point2::new(
                    start.u + parameter * (end.u - start.u),
                    start.v + parameter * (end.v - start.v),
                )
            };
            join_along_line(&mut named, &partition, |parameter| {
                leaves_line(point(parameter), &segment, sketch, entities, tolerance)
            });
        }
        for (range, against) in partition.ranges.iter().zip(&named) {
            let [low, high] = *range;
            let (Some(from), Some(to), Some(middle)) = (
                sketch_geometry_point(&curve.geometry, low, ctx)?,
                sketch_geometry_point(&curve.geometry, high, ctx)?,
                sketch_geometry_point(&curve.geometry, f64::midpoint(low, high), ctx)?,
            ) else {
                return Ok(None);
            };
            let closed = partition.periodic && high - low >= TAU - FULL_CIRCLE_SPAN_TOLERANCE;
            if !closed && near(from, to, tolerance) {
                if against.is_none() {
                    continue;
                }
                return Ok(None);
            }
            let edge = Edge {
                curve,
                range: *range,
                reversed: false,
                ends: [from, to],
                middle,
                closed,
                entries: [*against == Some(false), *against == Some(true)],
                coincident: false,
            };
            add_edge(&mut edges, edge, tolerance);
        }
    }
    edges.retain(Edge::is_named);
    Ok(Some(edges))
}

/// Add `edge`, or merge it with the edge that it runs along. The merged edge
/// is a piece of a curve that an entry names there, when one does.
fn add_edge<'a>(edges: &mut Vec<Edge<'a>>, mut edge: Edge<'a>, tolerance: f64) {
    for known in edges.iter_mut() {
        if known.closed != edge.closed || !near(known.middle, edge.middle, tolerance) {
            continue;
        }
        if !near(known.ends[0], edge.ends[0], tolerance) {
            edge.turn();
        }
        if !near(known.ends[0], edge.ends[0], tolerance)
            || !near(known.ends[1], edge.ends[1], tolerance)
        {
            edge.turn();
            continue;
        }
        if known.is_named() {
            for (held, entry) in known.entries.iter_mut().zip(edge.entries) {
                *held |= entry;
            }
        } else {
            *known = edge;
        }
        known.coincident = true;
        return;
    }
    edges.push(edge);
}

/// For each piece of `curve`, whether its entry runs against the curve. `None`
/// when an entry counts other pieces, or when two entries name one piece.
fn named_directions(
    ring: &[(SketchEntityUse, [u32; 2])],
    curve: &SketchEntity,
    partition: &CurvePieces,
) -> Option<Vec<Option<bool>>> {
    let mut named = vec![None; partition.ranges.len()];
    for (use_, [ordinal, count]) in ring.iter().filter(|(use_, _)| &use_.entity == curve.id()) {
        if usize::try_from(*count).ok()? != named.len() {
            return None;
        }
        let piece = named.get_mut(usize::try_from(*ordinal).ok()?.checked_sub(1)?)?;
        if piece.replace(use_.reversed).is_some() {
            return None;
        }
    }
    Some(named)
}

/// Name each piece of a line that makes one edge of the Sketch with a named
/// piece. The edge runs on through a node where no curve leaves the line.
fn join_along_line(
    named: &mut [Option<bool>],
    partition: &CurvePieces,
    ends_edge: impl Fn(f64) -> bool,
) {
    // Node `i` lies between the pieces `i` and `i + 1`.
    let nodes = partition
        .ranges
        .iter()
        .skip(1)
        .map(|[low, _]| *low)
        .collect::<Vec<_>>();
    for (index, node) in nodes.iter().enumerate() {
        if named[index].is_some() && named[index + 1].is_none() && !ends_edge(*node) {
            named[index + 1] = named[index];
        }
    }
    for (index, node) in nodes.iter().enumerate().rev() {
        if named[index + 1].is_some() && named[index].is_none() && !ends_edge(*node) {
            named[index] = named[index + 1];
        }
    }
}

/// Whether a curve of the Sketch passes through `node` or ends there, and does
/// not run along `line`.
fn leaves_line(
    node: Point2,
    line: &PlanarSegment,
    sketch: &Sketch,
    entities: &[SketchEntity],
    tolerance: f64,
) -> bool {
    entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id && !entity.construction)
        .any(|entity| match entity.geometry.curve() {
            None | Some(PlanarCurve::Point(_)) => false,
            Some(_) => match full_segment(entity) {
                Some(segment) => {
                    segment.distance(node) <= tolerance
                        && collinear_line_segments(line, &segment, tolerance).is_none()
                }
                None => arrangement_focus_bounds(entity)
                    .is_none_or(|bounds| bounds_meet(bounds, [node, node], tolerance)),
            },
        })
}

/// Whether two points are one node.
fn near(left: Point2, right: Point2, tolerance: f64) -> bool {
    point_distance(left, right) <= 2.0 * tolerance
}

/// The loops that `edges` make, an exterior one counterclockwise and a hole
/// clockwise. `None` when a node does not have exactly two ends of edges, or
/// when a loop runs against more entries than `flags` accepts.
fn directed_loops(
    mut edges: Vec<Edge<'_>>,
    exterior: bool,
    flags: Flags,
    tolerance: f64,
) -> Option<Vec<Vec<Edge<'_>>>> {
    let ends = edges
        .iter()
        .filter(|edge| !edge.closed)
        .flat_map(|edge| edge.ends)
        .collect::<Vec<_>>();
    if ends.iter().any(|end| {
        ends.iter()
            .filter(|other| near(*end, **other, tolerance))
            .count()
            != 2
    }) {
        return None;
    }
    let mut loops = Vec::new();
    while let Some(first) = edges.pop() {
        let [start, mut at] = first.ends;
        let mut walk = vec![first];
        while !near(at, start, tolerance) {
            let next = edges.iter().position(|edge| {
                !edge.closed && edge.ends.iter().any(|end| near(*end, at, tolerance))
            })?;
            let mut edge = edges.swap_remove(next);
            if !near(edge.ends[0], at, tolerance) {
                edge.turn();
            }
            at = edge.ends[1];
            walk.push(edge);
        }
        let mut doubled = 0.0;
        for edge in &walk {
            doubled += doubled_area(&edge.segment()?, start);
        }
        if (doubled > 0.0) != exterior {
            walk.reverse();
            for edge in &mut walk {
                edge.turn();
            }
        }
        let mut against = 0_usize;
        for edge in walk.iter().filter(|edge| !edge.entries[0]) {
            if flags == Flags::WithLoop || !matches!(edge.segment()?, PlanarSegment::Line { .. }) {
                return None;
            }
            against += 1;
        }
        if against >= walk.len() - against {
            return None;
        }
        loops.push(walk);
    }
    Some(loops)
}

/// Twice the signed area between `segment` and `about`.
fn doubled_area(segment: &PlanarSegment, about: Point2) -> f64 {
    match segment {
        PlanarSegment::Line { start, end } => {
            (start.u - about.u) * (end.v - about.v) - (end.u - about.u) * (start.v - about.v)
        }
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let radius = radius.get();
            radius * radius * (end_angle - start_angle)
                + radius
                    * ((center.u - about.u) * (end_angle.sin() - start_angle.sin())
                        - (center.v - about.v) * (end_angle.cos() - start_angle.cos()))
        }
    }
}

/// `loops` as a region, the exterior loop first. `None` when a hole does not
/// lie inside it, or when a hole meets or holds another one.
fn separate_loops(loops: &[Vec<Edge<'_>>], work: &ProfileGeometryWork) -> Option<RegionLoops> {
    let count = loops.iter().map(Vec::len).sum::<usize>();
    if !count
        .checked_mul(count)
        .is_some_and(|count| work.arrangement.charge_by(count))
    {
        work.arrangement_skipped.set(true);
        return None;
    }
    let certified = loops
        .iter()
        .map(|walk| {
            let segments = walk.iter().map(Edge::segment).collect::<Option<Vec<_>>>()?;
            CertifiedProfileLoop::from_segments(segments)
        })
        .collect::<Option<Vec<_>>>()?;
    let (outer, holes) = certified.split_first()?;
    let apart = holes.iter().enumerate().all(|(index, hole)| {
        outer.strictly_contains(hole)
            && holes[index + 1..].iter().all(|other| {
                certified_pieces_separated(&hole.pieces, &other.pieces)
                    && !hole.strictly_contains(other)
                    && !other.strictly_contains(hole)
            })
    });
    if !apart {
        return None;
    }
    let mut uses = loops
        .iter()
        .map(|walk| walk.iter().map(Edge::boundary_use).collect())
        .collect::<Option<Vec<Vec<_>>>>()?
        .into_iter();
    Some(RegionLoops {
        outer: uses.next()?,
        holes: uses.collect(),
        coincident: loops.iter().flatten().any(|edge| edge.coincident),
    })
}
