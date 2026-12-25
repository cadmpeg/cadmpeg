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
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::planar::segment::PlanarSegment;
use cadmpeg_ir::math::point_grid::PointGrid;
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
        let Some(curves) = ring_curves(ring, entities, work) else {
            return Ok(None);
        };
        let trace = |near_first: bool| -> Result<Traced<'_>, CodecError> {
            let context = (sketch, entities, work, ctx);
            let edges = match ring_edges(ring, &curves, context, (tolerance, near_first))? {
                RingEdges::Named(edges) => edges,
                RingEdges::TooShort => return Ok(Traced::Open),
                RingEdges::Unread => return Ok(Traced::Unread),
            };
            Ok(directed_loops(edges, exterior, flags, tolerance)
                .filter(|loops| !exterior || loops.len() == 1)
                .map_or(Traced::Open, Traced::Loops))
        };
        let mut traced = trace(false)?;
        if matches!(traced, Traced::Open) && near_cuts_differ(ring, &curves, tolerance) {
            traced = trace(true)?;
        }
        let Traced::Loops(traced) = traced else {
            return Ok(None);
        };
        loops.extend(traced);
    }
    Ok(separate_loops(&loops, work))
}

/// A curve that entries of a ring name, and the whole of it.
type RingCurve<'a> = (&'a SketchEntity, PlanarSegment);

enum Traced<'a> {
    Loops(Vec<Vec<Edge<'a>>>),
    /// The pieces do not close the ring.
    Open,
    /// No cuts give each curve the pieces that its entries count, or the work
    /// budget is exhausted.
    Unread,
}

enum RingEdges<'a> {
    Named(Vec<Edge<'a>>),
    /// A named piece is no longer than the tolerance.
    TooShort,
    /// As [`Traced::Unread`].
    Unread,
}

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

/// The curves that the entries of `ring` name, each once. `None` when one is
/// construction geometry or no line, arc, or circle.
fn ring_curves<'a>(
    ring: &[(SketchEntityUse, [u32; 2])],
    entities: &'a [SketchEntity],
    work: &ProfileGeometryWork,
) -> Option<Vec<RingCurve<'a>>> {
    let mut curves = Vec::<RingCurve<'a>>::new();
    for (use_, _) in ring {
        if curves.iter().any(|(curve, _)| curve.id() == &use_.entity) {
            continue;
        }
        let curve = work
            .find_entity(entities, &use_.entity)
            .filter(|curve| !curve.construction)?;
        curves.push((curve, full_segment(curve)?));
    }
    Some(curves)
}

/// The pieces of the curve `index` of `curves`, and the direction in which an
/// entry of `ring` names each one. The near cuts of the curves divide it when
/// `near`, else their crossings. `None` when it then has another number of
/// pieces than its entries count.
fn named_pieces(
    ring: &[(SketchEntityUse, [u32; 2])],
    curves: &[RingCurve<'_>],
    index: usize,
    (tolerance, near): (f64, bool),
) -> Option<(CurvePieces, Vec<Option<bool>>)> {
    let (curve, segment) = curves.get(index)?;
    let mut cuts = Vec::new();
    for (_, (_, other)) in curves
        .iter()
        .enumerate()
        .filter(|(other, _)| *other != index)
    {
        if collect_coincident_cuts(segment, other, tolerance, &mut cuts, &mut Vec::new()) {
            continue;
        }
        if near {
            collect_near_cuts(segment, other, tolerance, &mut cuts);
        } else {
            collect_crossing_cuts(segment, other, tolerance, &mut cuts);
        }
    }
    let partition = CurvePieces::of(curve, &cuts, tolerance)?;
    let named = named_directions(ring, curve, &partition)?;
    Some((partition, named))
}

/// Whether the near cuts and the crossings both give a curve the pieces that
/// its entries count, and divide it at different parameters. In a ring without
/// such a curve, the order in which the cuts are tried changes nothing.
fn near_cuts_differ(
    ring: &[(SketchEntityUse, [u32; 2])],
    curves: &[RingCurve<'_>],
    tolerance: f64,
) -> bool {
    (0..curves.len()).any(|index| {
        let ranges = |near| {
            named_pieces(ring, curves, index, (tolerance, near))
                .map(|(partition, _)| partition.ranges)
        };
        ranges(false)
            .zip(ranges(true))
            .is_some_and(|(crossing, near)| crossing != near)
    })
}

/// The edges that the entries of `ring` name.
///
/// The crossings of the curves divide them, or their near cuts when
/// `near_first`. A curve that then has another number of pieces than its
/// entries count takes the other cuts. The two numbers can also agree by
/// chance: a line that crosses one circle twice where it touches it, and misses
/// another one that it touches, has as many pieces as with one cut at each.
fn ring_edges<'a>(
    ring: &[(SketchEntityUse, [u32; 2])],
    curves: &[RingCurve<'a>],
    (sketch, entities, work, ctx): (
        &Sketch,
        &'a [SketchEntity],
        &ProfileGeometryWork,
        &DecodeContext<'_>,
    ),
    (tolerance, near_first): (f64, bool),
) -> Result<RingEdges<'a>, CodecError> {
    let mut edges = Vec::<Edge<'a>>::new();
    for (index, &(curve, segment)) in curves.iter().enumerate() {
        let read = |near| named_pieces(ring, curves, index, (tolerance, near));
        let Some((partition, mut named)) = read(near_first).or_else(|| read(!near_first)) else {
            return Ok(RingEdges::Unread);
        };
        let charged = edges
            .len()
            .checked_add(entities.len())
            .and_then(|count| count.checked_mul(partition.ranges.len()))
            .and_then(|count| count.checked_add(curves.len()))
            .is_some_and(|count| work.arrangement.charge_by(count));
        if !charged {
            work.arrangement_skipped.set(true);
            return Ok(RingEdges::Unread);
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
                return Ok(RingEdges::Unread);
            };
            let closed = partition.periodic && high - low >= TAU - FULL_CIRCLE_SPAN_TOLERANCE;
            if !closed && near(from, to, tolerance) {
                if against.is_none() {
                    continue;
                }
                return Ok(RingEdges::TooShort);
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
    Ok(RingEdges::Named(edges))
}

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

fn join_along_line(
    named: &mut [Option<bool>],
    partition: &CurvePieces,
    ends_edge: impl Fn(f64) -> bool,
) {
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
    edges.reverse();
    let mut nodes = PointGrid::<Point2, 2>::new(2.0 * tolerance);
    // A node on a whole circle does not divide it, so its ends meet no other.
    let ends = edges
        .iter()
        .enumerate()
        .map(|(index, edge)| {
            if edge.closed {
                [(true, index); 2]
            } else {
                edge.ends.map(|end| (false, nodes.weld(end)))
            }
        })
        .collect::<Vec<_>>();
    let mut edges = edges.into_iter().map(Some).collect::<Vec<_>>();
    chains(&ends)
        .into_iter()
        .map(|chain| {
            let Chain::Closed(links) = chain else {
                return None;
            };
            let mut walk = Vec::with_capacity(links.len());
            for link in links {
                let mut edge = edges[link.curve].take()?;
                if link.reversed {
                    edge.turn();
                }
                walk.push(edge);
            }
            let about = walk.first()?.ends[0];
            let mut doubled = 0.0;
            for edge in &walk {
                doubled += edge.segment()?.doubled_area(about);
            }
            if (doubled > 0.0) != exterior {
                walk.reverse();
                for edge in &mut walk {
                    edge.turn();
                }
            }
            let mut against = 0_usize;
            for edge in walk.iter().filter(|edge| !edge.entries[0]) {
                if flags == Flags::WithLoop
                    || !matches!(edge.segment()?, PlanarSegment::Line { .. })
                {
                    return None;
                }
                against += 1;
            }
            (against < walk.len() - against).then_some(walk)
        })
        .collect()
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::test_support::sketch_with_loops;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

    const BUDGET: usize = 10_000;
    const TOLERANCE: f64 = 1.0e-7;

    /// Three sides of a square, the first two joined at a corner.
    fn sides() -> (Sketch, Vec<SketchEntity>) {
        let id = SketchId::mint("synthetic:test:id#counted-ring").unwrap();
        let entities = [
            [(0.0, 0.0), (10.0, 0.0)],
            [(10.0, 0.0), (10.0, 10.0)],
            [(10.0, 10.0), (0.0, 10.0)],
        ]
        .into_iter()
        .zip(["bottom", "right", "top"])
        .map(|(ends, name)| {
            let [start, end] = ends.map(|(u, v)| Point2::new(u, v));
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#counted-ring-{name}")).unwrap(),
                id.clone(),
                SketchGeometry::line(start, end).unwrap(),
            )
        })
        .collect();
        (sketch_with_loops(id, &[]), entities)
    }

    /// A ring that the pieces do not close, and one with a side that no cuts
    /// divide into its counted pieces, are traced once.
    #[test]
    fn a_ring_whose_near_cuts_change_nothing_is_charged_once() {
        let (sketch, entities) = sides();
        for (pieces, reads) in [([1, 1], true), ([1, 2], false)] {
            let ring: CountedMembers = entities
                .iter()
                .zip([[1, 1], pieces, [1, 1]])
                .map(|(entity, pieces)| {
                    let use_ = SketchEntityUse {
                        entity: entity.id().clone(),
                        reversed: false,
                    };
                    (use_, pieces)
                })
                .collect();
            let once = ProfileGeometryWork::with_arrangement_work(BUDGET);
            let traced = ProfileGeometryWork::with_arrangement_work(BUDGET);
            crate::test_support::with_decode_context(|ctx| {
                let curves = ring_curves(&ring, &entities, &once).unwrap();
                let context = (&sketch, entities.as_slice(), &once, ctx);
                let edges = ring_edges(&ring, &curves, context, (TOLERANCE, false)).unwrap();
                assert_eq!(matches!(edges, RingEdges::Named(_)), reads);
                assert!(!near_cuts_differ(&ring, &curves, TOLERANCE));
                let loops = loops_of_rings(
                    std::slice::from_ref(&ring),
                    &sketch,
                    &entities,
                    (TOLERANCE, Flags::WithLoop),
                    &traced,
                    ctx,
                );
                assert!(loops.unwrap().is_none());
            });
            assert!(once.arrangement.remaining() < BUDGET);
            assert_eq!(
                traced.arrangement.remaining(),
                once.arrangement.remaining(),
                "{pieces:?}"
            );
        }
    }
}
