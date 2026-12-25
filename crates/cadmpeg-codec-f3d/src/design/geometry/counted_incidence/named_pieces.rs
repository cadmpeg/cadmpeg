// SPDX-License-Identifier: Apache-2.0
//! Trace the closed loops of the pieces that the entries of stored rings name.

use super::{
    collect_coincident_cuts, collect_crossing_cuts, collect_near_cuts, full_segment,
    CountedMembers, CurvePieces, FULL_CIRCLE_SPAN_TOLERANCE,
};
use crate::design::geometry::{
    arrangement_focus_bounds, bounds_meet, certified_pieces_separated, collinear_line_segments,
    line_or_arc_point, point_distance, point_in_segment_loop, sketch_geometry_point,
    CertifiedProfileLoop, ProfileGeometryWork,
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
        let reading = (tolerance, flags);
        let Some(traced) = loops_of_ring(ring, index == 0, sketch, entities, reading, work, ctx)?
        else {
            return Ok(None);
        };
        loops.extend(traced);
    }
    Ok(separate_loops(&loops, work))
}

/// As [`loops_of_rings`] with [`Flags::WithLoop`], where a ring that does not
/// close can have curves that were changed after the pick: today they have
/// another number of pieces than their entries count.
///
/// Such a curve bounds the ring with one or more adjacent pieces of today, or
/// it no longer lies on the ring. `None` when these choices close no loop or
/// more than one, when a changed curve divides the area of the loop, or when
/// half of the curves of a ring or more were changed.
pub(in crate::design) fn loops_of_changed_rings(
    rings: &[CountedMembers],
    sketch: &Sketch,
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<RegionLoops>, CodecError> {
    let reading = (tolerance, Flags::WithLoop);
    let mut loops = Vec::new();
    for (index, ring) in rings.iter().enumerate() {
        let exterior = index == 0;
        if let Some(traced) = loops_of_ring(ring, exterior, sketch, entities, reading, work, ctx)? {
            loops.extend(traced);
            continue;
        }
        let Some(choices) = ChangedCurves::of(ring, entities, tolerance, work) else {
            return Ok(None);
        };
        let mut found: Option<Vec<Edge<'_>>> = None;
        for number in 0..choices.count {
            let ring = choices.ring(number);
            let traced = loops_of_ring(&ring, exterior, sketch, entities, reading, work, ctx)?;
            let Some(Ok([walk])) = traced.map(<[Vec<Edge<'_>>; 1]>::try_from) else {
                continue;
            };
            // A closed curve makes a loop without the other curves of the ring.
            if walk.len() < 2 {
                continue;
            }
            match &found {
                None => found = Some(walk),
                Some(known) if same_walk(known, &walk, tolerance) => {}
                Some(_) => return Ok(None),
            }
        }
        let Some(walk) = found else {
            return Ok(None);
        };
        // The pick can be either part of a divided area.
        if choices.divide(&walk, tolerance) != Some(false) {
            return Ok(None);
        }
        loops.push(walk);
    }
    Ok(separate_loops(&loops, work))
}

/// The loops of one ring, and one loop for an exterior ring.
fn loops_of_ring<'a>(
    ring: &[(SketchEntityUse, [u32; 2])],
    exterior: bool,
    sketch: &Sketch,
    entities: &'a [SketchEntity],
    (tolerance, flags): (f64, Flags),
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Vec<Edge<'a>>>>, CodecError> {
    for near_first in [false, true] {
        let edges = ring_edges(ring, sketch, entities, (tolerance, near_first), work, ctx)?;
        let traced = edges
            .and_then(|edges| directed_loops(edges, exterior, flags, tolerance))
            .filter(|loops| !exterior || loops.len() == 1);
        if traced.is_some() {
            return Ok(traced);
        }
    }
    Ok(None)
}

/// Whether two walks have the same edges.
fn same_walk(left: &[Edge<'_>], right: &[Edge<'_>], tolerance: f64) -> bool {
    left.len() == right.len()
        && left.iter().all(|edge| {
            right
                .iter()
                .any(|other| near(edge.middle, other.middle, tolerance))
        })
}

/// The largest number of entry choices that are tried for one ring.
// resource-cap: MAX_CHANGED_RING_CHOICES = 4
const MAX_CHANGED_RING_CHOICES: usize = 256;

/// The entries that a ring can have today, where some of its curves have
/// another number of pieces than their entries count.
struct ChangedCurves {
    /// The entries of the other curves.
    kept: CountedMembers,
    /// The entries that each changed curve can have. The first choice has none.
    choices: Vec<Vec<CountedMembers>>,
    /// The number of combinations of these choices.
    count: usize,
    /// The middle of each piece of a changed curve that joins two points of
    /// the other curves, or that is a full circle.
    joining: Vec<Point2>,
}

impl ChangedCurves {
    /// `None` when no curve was changed, when half of the curves or more were
    /// changed, when a changed curve has several entries, or when there are
    /// more than [`MAX_CHANGED_RING_CHOICES`] combinations.
    fn of(
        ring: &[(SketchEntityUse, [u32; 2])],
        entities: &[SketchEntity],
        tolerance: f64,
        work: &ProfileGeometryWork,
    ) -> Option<Self> {
        if !ring
            .len()
            .checked_mul(ring.len())
            .is_some_and(|count| work.arrangement.charge_by(count))
        {
            work.arrangement_skipped.set(true);
            return None;
        }
        let curves = ring_curves(ring, entities, work)?;
        let mut changed = Vec::new();
        let mut joining = Vec::new();
        for (index, (curve, _)) in curves.iter().enumerate() {
            let as_stored = |pieces: &CurvePieces| named_directions(ring, curve, pieces).is_some();
            let crossings = pieces_among(&curves, index, false, tolerance)?;
            let near_cuts = pieces_among(&curves, index, true, tolerance);
            if !as_stored(&crossings) && !near_cuts.as_ref().is_some_and(as_stored) {
                changed.push((curve.id(), u32::try_from(crossings.ranges.len()).ok()?));
                joining.extend(joining_middles(&curves, index, &near_cuts?, tolerance)?);
            }
        }
        if changed.is_empty() || changed.len().checked_mul(2)? >= curves.len() {
            return None;
        }
        let mut kept = ring.to_vec();
        let mut choices = Vec::new();
        let mut count = 1_usize;
        for (curve, pieces) in changed {
            let mut entries = ring.iter().filter(|(use_, _)| &use_.entity == curve);
            let (Some((entry, _)), None) = (entries.next(), entries.next()) else {
                return None;
            };
            let runs_of_pieces = pieces.checked_mul(pieces.checked_add(1)?)? / 2;
            count = count.checked_mul(usize::try_from(runs_of_pieces).ok()?.checked_add(1)?)?;
            if count > MAX_CHANGED_RING_CHOICES {
                work.arrangement_skipped.set(true);
                return None;
            }
            let runs = (1..=pieces).flat_map(|first| {
                (first..=pieces).map(move |last| {
                    (first..=last)
                        .map(|ordinal| (entry.clone(), [ordinal, pieces]))
                        .collect::<CountedMembers>()
                })
            });
            choices.push(std::iter::once(Vec::new()).chain(runs).collect::<Vec<_>>());
            kept.retain(|(use_, _)| &use_.entity != curve);
        }
        Some(Self {
            kept,
            choices,
            count,
            joining,
        })
    }

    /// Whether a piece of a changed curve divides the area inside `walk`.
    fn divide(&self, walk: &[Edge<'_>], tolerance: f64) -> Option<bool> {
        let segments = walk.iter().map(Edge::segment).collect::<Option<Vec<_>>>()?;
        Some(self.joining.iter().any(|middle| {
            segments
                .iter()
                .all(|segment| segment.distance(*middle) > tolerance)
                && point_in_segment_loop(*middle, segments.iter().copied())
        }))
    }

    /// The ring with the combination `number` of the choices.
    fn ring(&self, mut number: usize) -> CountedMembers {
        let mut ring = self.kept.clone();
        for choices in &self.choices {
            ring.extend_from_slice(&choices[number % choices.len()]);
            number /= choices.len();
        }
        ring
    }
}

/// The curves that `ring` names, each one once. `None` for construction
/// geometry and for a curve other than a line, an arc, or a circle.
fn ring_curves<'a>(
    ring: &[(SketchEntityUse, [u32; 2])],
    entities: &'a [SketchEntity],
    work: &ProfileGeometryWork,
) -> Option<Vec<(&'a SketchEntity, PlanarSegment)>> {
    let mut curves = Vec::<(&SketchEntity, PlanarSegment)>::new();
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

/// The pieces into which the other `curves` cut the one at `index`, at their
/// crossings or at their near cuts.
fn pieces_among(
    curves: &[(&SketchEntity, PlanarSegment)],
    index: usize,
    near: bool,
    tolerance: f64,
) -> Option<CurvePieces> {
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
    CurvePieces::of(curve, &cuts, tolerance)
}

/// The middles of those `pieces` of the curve at `index` that end at other
/// `curves` on both sides, or that are a full circle.
fn joining_middles(
    curves: &[(&SketchEntity, PlanarSegment)],
    index: usize,
    pieces: &CurvePieces,
    tolerance: f64,
) -> Option<Vec<Point2>> {
    let geometry = curves.get(index)?.0.geometry.curve()?;
    let mut middles = Vec::new();
    for &[low, high] in &pieces.ranges {
        let ends = [
            line_or_arc_point(geometry, low)?,
            line_or_arc_point(geometry, high)?,
        ];
        let joins = ends.iter().all(|end| {
            curves
                .iter()
                .enumerate()
                .any(|(other, (_, segment))| other != index && segment.distance(*end) <= tolerance)
        });
        let closed = pieces.periodic && high - low >= TAU - FULL_CIRCLE_SPAN_TOLERANCE;
        if joins || closed {
            middles.push(line_or_arc_point(geometry, f64::midpoint(low, high))?);
        }
    }
    Some(middles)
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
    let Some(curves) = ring_curves(ring, entities, work) else {
        return Ok(None);
    };
    let mut edges = Vec::<Edge<'a>>::new();
    for (index, &(curve, segment)) in curves.iter().enumerate() {
        let read = |near: bool| {
            let partition = pieces_among(&curves, index, near, tolerance)?;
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
