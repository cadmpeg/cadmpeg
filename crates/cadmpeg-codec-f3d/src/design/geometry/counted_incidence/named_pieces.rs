// SPDX-License-Identifier: Apache-2.0
//! Trace the closed loops of the pieces that the entries of stored rings name.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    collect_coincident_cuts, collect_contact_cuts, collect_crossing_cuts, collect_near_cuts,
    CountedMembers, CurvePieces,
};
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::geometry::{
    collinear_line_segments, curve_part, line_or_arc_point, point_distance, sketch_geometry_point,
    ProfileBoundary, ProfileGeometryWork, FULL_CIRCLE_SPAN_TOLERANCE,
};
use crate::design::profiles::SketchProfileBoundaryUse;
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::boxes_overlap;
use cadmpeg_ir::numeric::planar::segment::{loop_winding, PlanarSegment};
use cadmpeg_ir::scalar::covers_full_turn;
use cadmpeg_ir::scalar::DirectedParameterRange;
use std::f64::consts::TAU;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::design) enum Flags {
    WithLoop,
    LinesAgainst,
}

/// How the curves of a ring cut one another.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cuts {
    Crossings,
    /// The crossings, or the ends where two curves have none.
    Near,
    /// As `Near`, and an arc meets a line that touches it at the contact alone.
    Contacts,
}

/// Orders in which the cuts are tried until a curve has the pieces that its
/// entries count. A later order is for a ring that an earlier one leaves open.
type CutOrders = &'static [&'static [Cuts]];

const AS_CROSSED: CutOrders = &[
    &[Cuts::Crossings, Cuts::Near],
    &[Cuts::Near, Cuts::Crossings],
];
const AS_TOUCHED: CutOrders = &[
    &[Cuts::Crossings, Cuts::Near, Cuts::Contacts],
    &[Cuts::Near, Cuts::Crossings, Cuts::Contacts],
    &[Cuts::Contacts, Cuts::Near, Cuts::Crossings],
];

pub(in crate::design) struct RegionLoops {
    pub(in crate::design) outer: Vec<SketchProfileBoundaryUse>,
    pub(in crate::design) holes: Vec<Vec<SketchProfileBoundaryUse>>,
    pub(in crate::design) coincident: bool,
}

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
        let reading = (tolerance, flags, AS_TOUCHED);
        let traced = loops_of_ring(ring, index == 0, sketch, entities, reading, work, ctx)?;
        let Traced::Loops(traced) = traced else {
            return Ok(None);
        };
        loops.extend(traced);
    }
    Ok(separate_loops(&loops, tolerance, work))
}

/// As [`loops_of_rings`], where a ring that does not close can have curves that were changed after the pick: today they have
/// another number of pieces than their entries count.
///
/// Such a curve bounds the ring with one or more pieces of today, or it no
/// longer lies on the ring. The pieces are adjacent when the curve has one
/// entry. `None` when these choices close no loop or more than one, when a
/// choice is not read, when a changed curve divides the area of the loop, or
/// when every curve of a ring was changed. With more than
/// [`MAX_CHANGED_RING_CHOICES`] choices, the one with every piece of today is
/// tried alone: every other choice names a part of its edges, and a part of a
/// closed loop closes none.
pub(in crate::design) fn loops_of_changed_rings(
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
        let reading = (tolerance, flags, AS_TOUCHED);
        match loops_of_ring(ring, exterior, sketch, entities, reading, work, ctx)? {
            Traced::Loops(traced) => {
                loops.extend(traced);
                continue;
            }
            Traced::Open | Traced::Miscounted => {}
            Traced::Unread => return Ok(None),
        }
        let Some(choices) = ChangedCurves::of(ring, entities, tolerance, work) else {
            return Ok(None);
        };
        let mut found: Option<Vec<Edge<'_>>> = None;
        for number in 0..choices.count {
            let Some(ring) = choices.ring(number) else {
                return Ok(None);
            };
            let reading = (tolerance, flags, AS_CROSSED);
            let traced = match loops_of_ring(&ring, exterior, sketch, entities, reading, work, ctx)?
            {
                Traced::Loops(traced) => traced,
                Traced::Open | Traced::Miscounted => continue,
                Traced::Unread => return Ok(None),
            };
            let Ok([walk]) = <[Vec<Edge<'_>>; 1]>::try_from(traced) else {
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
            if choices.is_limited {
                work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
            }
            return Ok(None);
        };
        // The pick can be either part of a divided area.
        if choices.divide(&walk, tolerance) != Some(false) {
            return Ok(None);
        }
        loops.push(walk);
    }
    Ok(separate_loops(&loops, tolerance, work))
}

/// The loops of one ring, and one loop for an exterior ring.
fn loops_of_ring<'a>(
    ring: &[(SketchEntityUse, [u32; 2])],
    exterior: bool,
    sketch: &Sketch,
    entities: &'a [SketchEntity],
    (tolerance, flags, orders): (f64, Flags, CutOrders),
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Traced<'a>, CodecError> {
    let Some(curves) = ring_curves(ring, entities, work) else {
        return Ok(Traced::Unread);
    };
    let trace = |order: &[Cuts]| -> Result<Traced<'a>, CodecError> {
        let context = (sketch, entities, work, ctx);
        let edges = match ring_edges(ring, &curves, context, (tolerance, order))? {
            RingEdges::Named(edges) => edges,
            RingEdges::TooShort => return Ok(Traced::Open),
            RingEdges::Miscounted => return Ok(Traced::Miscounted),
            RingEdges::Unread => return Ok(Traced::Unread),
        };
        Ok(directed_loops(edges, exterior, flags, tolerance)
            .filter(|loops| !exterior || loops.len() == 1)
            .map_or(Traced::Open, Traced::Loops))
    };
    let Some((first, later)) = orders.split_first() else {
        return Ok(Traced::Open);
    };
    let mut traced = trace(first)?;
    for (tried, order) in (1..).zip(later) {
        if !matches!(traced, Traced::Open) {
            break;
        }
        let is_new = orders[..tried]
            .iter()
            .all(|earlier| orders_differ(ring, &curves, [*earlier, *order], tolerance));
        if is_new {
            traced = trace(order)?;
        }
    }
    Ok(traced)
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

/// The largest number of entry choices that are compared for one ring.
// resource-cap: MAX_CHANGED_RING_CHOICES = 4
pub(in crate::design::geometry) const MAX_CHANGED_RING_CHOICES: usize = 256;

/// The entries that a ring can have today, where some of its curves have
/// another number of pieces than their entries count.
struct ChangedCurves {
    /// The entries of the other curves.
    kept: CountedMembers,
    /// The entries that each changed curve can have.
    choices: Vec<Vec<CountedMembers>>,
    /// The number of combinations of these choices.
    count: usize,
    /// Whether there are more than [`MAX_CHANGED_RING_CHOICES`] combinations.
    /// `choices` then has every piece of each changed curve alone.
    is_limited: bool,
    /// The middle of each piece of a changed curve that joins two points of
    /// the other curves, or that is a full circle.
    joining: Vec<Point2>,
}

impl ChangedCurves {
    /// `None` when no curve or every curve was changed, or when the entries of a
    /// changed curve have different directions.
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
            work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
            return None;
        }
        let curves = ring_curves(ring, entities, work)?;
        let mut changed = Vec::new();
        let mut joining = Vec::new();
        for (index, (curve, _)) in curves.iter().enumerate() {
            let as_stored = |pieces: &CurvePieces| named_directions(ring, curve, pieces).is_some();
            let crossings = pieces_among(&curves, index, Cuts::Crossings, tolerance)?;
            let near_cuts = pieces_among(&curves, index, Cuts::Near, tolerance);
            if !as_stored(&crossings) && near_cuts.as_ref().is_none_or(|cuts| !as_stored(cuts)) {
                changed.push((curve.id(), u32::try_from(crossings.ranges.len()).ok()?));
                joining.extend(joining_middles(&curves, index, &near_cuts?, tolerance)?);
            }
        }
        if changed.is_empty() || changed.len() == curves.len() {
            return None;
        }
        let mut kept = ring.to_vec();
        let mut named = Vec::new();
        let mut choices = Vec::new();
        let mut count = Some(1_usize);
        for (curve, pieces) in changed {
            let entries = ring
                .iter()
                .map(|(use_, _)| use_)
                .filter(|use_| &use_.entity == curve)
                .collect::<Vec<_>>();
            let (entry, further) = entries.split_first()?;
            if further.iter().any(|other| other.reversed != entry.reversed) {
                return None;
            }
            let members = |ordinals: Vec<u32>| {
                ordinals
                    .into_iter()
                    .map(|ordinal| ((*entry).clone(), [ordinal, pieces]))
                    .collect::<CountedMembers>()
            };
            named.push(vec![members((1..=pieces).collect())]);
            let limit = count.and_then(|count| MAX_CHANGED_RING_CHOICES.checked_div(count));
            let sets = limit.and_then(|limit| {
                if further.is_empty() {
                    adjacent_pieces(pieces, limit)
                } else {
                    sets_of_pieces(pieces, limit)
                }
            });
            count = sets
                .as_ref()
                .zip(count)
                .and_then(|(sets, count)| count.checked_mul(sets.len()));
            choices.extend(sets.map(|sets| sets.into_iter().map(members).collect::<Vec<_>>()));
            kept.retain(|(use_, _)| &use_.entity != curve);
        }
        let is_limited = count.is_none();
        Some(Self {
            kept,
            choices: if is_limited { named } else { choices },
            count: count.unwrap_or(1),
            is_limited,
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
                && loop_winding(*middle, segments.iter().copied()) != 0
        }))
    }

    /// The ring with the combination `number` of the choices.
    fn ring(&self, mut number: usize) -> Option<CountedMembers> {
        let mut ring = self.kept.clone();
        for choices in &self.choices {
            let index = number.checked_rem(choices.len())?;
            ring.extend_from_slice(choices.get(index)?);
            number = number.checked_div(choices.len())?;
        }
        Some(ring)
    }
}

/// No piece, and each run of adjacent pieces of a curve with `pieces` pieces.
/// `None` when these are more than `limit`.
fn adjacent_pieces(pieces: u32, limit: usize) -> Option<Vec<Vec<u32>>> {
    let runs = pieces
        .checked_mul(pieces.checked_add(1_u32)?)?
        .checked_div(2_u32)?;
    if usize::try_from(runs).ok()? >= limit {
        return None;
    }
    let mut sets = vec![Vec::new()];
    for first in 1..=pieces {
        sets.extend((first..=pieces).map(|last| (first..=last).collect()));
    }
    Some(sets)
}

/// Each set of pieces of a curve with `pieces` pieces, first the empty one.
/// `None` when these are more than `limit`.
fn sets_of_pieces(pieces: u32, limit: usize) -> Option<Vec<Vec<u32>>> {
    let sets = 1_usize.checked_shl(pieces)?;
    if sets > limit {
        return None;
    }
    let held = |set: usize| {
        (1..=pieces).filter(move |ordinal| {
            ordinal
                .checked_sub(1_u32)
                .and_then(|shift| set.checked_shr(shift))
                .is_some_and(|shifted| shifted & 1 == 1)
        })
    };
    Some((0..sets).map(|set| held(set).collect()).collect())
}

/// The middles of those `pieces` of the curve at `index` that end at other
/// `curves` on both sides, or that are a full circle.
fn joining_middles(
    curves: &[RingCurve<'_>],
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
        let closed = pieces.periodic && covers_full_turn(high - low, FULL_CIRCLE_SPAN_TOLERANCE);
        if joins || closed {
            middles.push(line_or_arc_point(geometry, f64::midpoint(low, high))?);
        }
    }
    Some(middles)
}

/// A curve that entries of a ring name, and the whole of it.
type RingCurve<'a> = (&'a SketchEntity, PlanarSegment);

enum Traced<'a> {
    Loops(Vec<Vec<Edge<'a>>>),
    /// The pieces do not close the ring.
    Open,
    /// No cuts give each curve the pieces that its entries count.
    Miscounted,
    /// A curve is not read, or the work budget is exhausted.
    Unread,
}

enum RingEdges<'a> {
    Named(Vec<Edge<'a>>),
    /// A named piece is no longer than the tolerance.
    TooShort,
    /// As [`Traced::Miscounted`].
    Miscounted,
    /// As [`Traced::Unread`].
    Unread,
}

struct Edge<'a> {
    curve: &'a SketchEntity,
    range: [f64; 2],
    reversed: bool,
    ends: [Point2; 2],
    middle: Point2,
    closed: bool,
    entries: [bool; 2],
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
        curves.push((curve, curve.geometry.whole_segment()?));
    }
    Some(curves)
}

/// The pieces into which the other `curves` cut the one at `index`.
fn pieces_among(
    curves: &[RingCurve<'_>],
    index: usize,
    kind: Cuts,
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
        match kind {
            Cuts::Crossings => collect_crossing_cuts(segment, other, tolerance, &mut cuts),
            Cuts::Near => collect_near_cuts(segment, other, tolerance, &mut cuts),
            Cuts::Contacts => collect_contact_cuts(segment, other, tolerance, &mut cuts),
        }
    }
    CurvePieces::of(curve, &cuts, tolerance)
}

/// The entries of `ring`, where a curve that the ring lists with all of its
/// pieces has all the pieces that the other curves of the ring cut it into. A
/// curve that left the ring can have cut it into others. `None` when a curve is
/// not read.
pub(in crate::design) fn members_of_whole_curves(
    ring: &[(SketchEntityUse, [u32; 2])],
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<CountedMembers> {
    if !ring
        .len()
        .checked_mul(ring.len())
        .is_some_and(|count| work.arrangement.charge_by(count))
    {
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        return None;
    }
    let curves = ring_curves(ring, entities, work)?;
    let mut members = CountedMembers::new();
    for (index, (curve, _)) in curves.iter().enumerate() {
        let entries = ring
            .iter()
            .filter(|(use_, _)| &use_.entity == curve.id())
            .cloned()
            .collect::<Vec<_>>();
        let (first, [_, count]) = entries.first()?.clone();
        let mut ordinals = entries
            .iter()
            .map(|(_, [ordinal, _])| *ordinal)
            .collect::<Vec<_>>();
        ordinals.sort_unstable();
        let whole = ordinals.into_iter().eq(1..=count)
            && entries
                .iter()
                .all(|(use_, [_, other])| *other == count && use_.reversed == first.reversed);
        if whole {
            let partition = pieces_among(&curves, index, Cuts::Crossings, tolerance)?;
            let pieces = u32::try_from(partition.ranges.len()).ok()?;
            members.extend((1..=pieces).map(|ordinal| (first.clone(), [ordinal, pieces])));
        } else {
            members.extend(entries);
        }
    }
    Some(members)
}

/// The number of pieces into which the curves of `ring` cut each other, by their
/// crossings, by near ends, and by contacts. `None` when a curve is not read.
pub(in crate::design) fn piece_counts(
    ring: &[(SketchEntityUse, [u32; 2])],
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<(SketchEntityId, [u32; 3])>> {
    if !ring
        .len()
        .checked_mul(ring.len())
        .is_some_and(|count| work.arrangement.charge_by(count))
    {
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        return None;
    }
    let curves = ring_curves(ring, entities, work)?;
    curves
        .iter()
        .enumerate()
        .map(|(index, (curve, _))| {
            let count = |kind| {
                let partition = pieces_among(&curves, index, kind, tolerance)?;
                u32::try_from(partition.ranges.len()).ok()
            };
            let crossings = count(Cuts::Crossings)?;
            let [near, contacts] =
                [Cuts::Near, Cuts::Contacts].map(|kind| count(kind).unwrap_or(crossings));
            Some((curve.id().clone(), [crossings, near, contacts]))
        })
        .collect()
}

/// A part of a curve that an entry of a ring names.
pub(in crate::design) struct NamedPart {
    pub(in crate::design) curve: SketchEntityId,
    /// Whether the entry runs against its curve, with the area of the ring on
    /// the right of the curve.
    pub(in crate::design) reversed: bool,
    range: [f64; 2],
    periodic: bool,
}

impl NamedPart {
    pub(in crate::design) fn holds(&self, parameter: f64) -> bool {
        let [low, high] = self.range;
        let turn = if self.periodic { TAU } else { 0.0 };
        [parameter - turn, parameter, parameter + turn]
            .into_iter()
            .any(|parameter| (low..=high).contains(&parameter))
    }
}

/// What the entries of a ring name.
#[derive(Default)]
pub(in crate::design) struct NamedParts {
    pub(in crate::design) parts: Vec<NamedPart>,
    /// The curves that today have another number of pieces in the ring than
    /// their entries count, or whose pieces are not read.
    pub(in crate::design) unread: Vec<SketchEntityId>,
}

/// The parts of the curves of a Sketch that the entries of `ring` name. An
/// entry counts the pieces into which the curves of its ring cut a curve. A
/// curve that was one piece is named from end to end. `None` when the work
/// budget is exhausted.
pub(in crate::design) fn parts_of_ring(
    ring: &[(SketchEntityUse, [u32; 2])],
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<NamedParts> {
    if !ring
        .len()
        .checked_mul(ring.len())
        .is_some_and(|count| work.arrangement.charge_by(count))
    {
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        return None;
    }
    let mut held = Vec::<&SketchEntity>::new();
    for (use_, _) in ring {
        if held.iter().all(|curve| curve.id() != &use_.entity) {
            let entity = work.find_entity(entities, &use_.entity);
            held.extend(entity.filter(|entity| !entity.construction));
        }
    }
    let curves = held
        .iter()
        .filter_map(|curve| Some((*curve, curve.geometry.whole_segment()?)))
        .collect::<Vec<RingCurve<'_>>>();
    let mut named = NamedParts::default();
    for curve in held {
        let read = parts_of_curve(ring, curve, &curves, tolerance);
        match read {
            Some(parts) => named.parts.extend(parts),
            None => named.unread.push(curve.id().clone()),
        }
    }
    Some(named)
}

/// The parts of `curve` that the entries of `ring` name. `None` when the curves
/// do not cut it into the pieces that the entries count, or when their near cuts
/// divide it at other places than their crossings.
fn parts_of_curve(
    ring: &[(SketchEntityUse, [u32; 2])],
    curve: &SketchEntity,
    curves: &[RingCurve<'_>],
    tolerance: f64,
) -> Option<Vec<NamedPart>> {
    let part = |range: [f64; 2], periodic: bool, reversed: bool| NamedPart {
        curve: curve.id().clone(),
        reversed,
        range,
        periodic,
    };
    let mut entries = ring.iter().filter(|(use_, _)| &use_.entity == curve.id());
    if let (Some((use_, [1, 1])), None) = (entries.next(), entries.next()) {
        let whole = CurvePieces::of(curve, &[], tolerance)?;
        let ranges = whole.ranges.iter();
        return Some(
            ranges
                .map(|range| part(*range, whole.periodic, use_.reversed))
                .collect(),
        );
    }
    let index = curves
        .iter()
        .position(|(other, _)| other.id() == curve.id())?;
    let read = |order| named_pieces(ring, curves, index, (tolerance, order));
    let (partition, directions) = match (read(AS_CROSSED[0]), read(AS_CROSSED[1])) {
        (Some(crossing), Some(near)) => {
            let [left, right] = [&crossing.0, &near.0];
            let agree = left
                .ranges
                .iter()
                .flatten()
                .zip(right.ranges.iter().flatten())
                .all(|(a, b)| (a - b).abs() <= left.parameter_tolerance);
            agree.then_some(crossing)?
        }
        (crossing, near) => crossing.or(near)?,
    };
    let named = partition.ranges.iter().zip(directions);
    Some(
        named
            .filter_map(|(range, reversed)| Some(part(*range, partition.periodic, reversed?)))
            .collect(),
    )
}

/// The pieces of the curve `index` of `curves`, and the direction in which an
/// entry of `ring` names each one, by the first cuts of `order` that give it
/// the number of pieces that its entries count. `None` when none does.
fn named_pieces(
    ring: &[(SketchEntityUse, [u32; 2])],
    curves: &[RingCurve<'_>],
    index: usize,
    (tolerance, order): (f64, &[Cuts]),
) -> Option<(CurvePieces, Vec<Option<bool>>)> {
    let (curve, _) = curves.get(index)?;
    order.iter().find_map(|kind| {
        let partition = pieces_among(curves, index, *kind, tolerance)?;
        let named = named_directions(ring, curve, &partition)?;
        Some((partition, named))
    })
}

/// The piece that the one entry of `curve` in `ring` names. `None` when the
/// ring has several entries of the curve, when a curve is not read, or when the
/// curves do not cut `curve` into the pieces that the entry counts.
pub(in crate::design) fn named_piece(
    ring: &[(SketchEntityUse, [u32; 2])],
    curve: &SketchEntityId,
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<PlanarSegment> {
    if !ring
        .len()
        .checked_mul(ring.len())
        .is_some_and(|count| work.arrangement.charge_by(count))
    {
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        return None;
    }
    let curves = ring_curves(ring, entities, work)?;
    let index = curves.iter().position(|(held, _)| held.id() == curve)?;
    let (partition, named) = named_pieces(ring, &curves, index, (tolerance, AS_TOUCHED[0]))?;
    let mut listed = partition
        .ranges
        .iter()
        .zip(&named)
        .filter(|(_, entry)| entry.is_some());
    let (Some((&range, _)), None) = (listed.next(), listed.next()) else {
        return None;
    };
    curve_part(&curves[index].0.geometry, range)
}

/// Whether two orders of the cuts divide a curve of the ring at different
/// parameters. In a ring without such a curve they change nothing.
fn orders_differ(
    ring: &[(SketchEntityUse, [u32; 2])],
    curves: &[RingCurve<'_>],
    orders: [&[Cuts]; 2],
    tolerance: f64,
) -> bool {
    (0..curves.len()).any(|index| {
        let [left, right] = orders.map(|order| {
            named_pieces(ring, curves, index, (tolerance, order)).map(|(pieces, _)| pieces.ranges)
        });
        left != right
    })
}

/// The edges that the entries of `ring` name.
///
/// The first cuts of `order` divide the curves. A curve that then has another
/// number of pieces than its entries count takes the next ones. The numbers of
/// the crossings and of the near cuts can also agree by chance: a line that
/// crosses one circle twice where it touches it, and misses another one that it
/// touches, has as many pieces as with one cut at each.
fn ring_edges<'a>(
    ring: &[(SketchEntityUse, [u32; 2])],
    curves: &[RingCurve<'a>],
    (sketch, entities, work, ctx): (
        &Sketch,
        &'a [SketchEntity],
        &ProfileGeometryWork,
        &DecodeContext<'_>,
    ),
    (tolerance, order): (f64, &[Cuts]),
) -> Result<RingEdges<'a>, CodecError> {
    let mut edges = Vec::<Edge<'a>>::new();
    for (index, &(curve, segment)) in curves.iter().enumerate() {
        let read = named_pieces(ring, curves, index, (tolerance, order));
        let Some((partition, mut named)) = read else {
            return Ok(RingEdges::Miscounted);
        };
        let charged = edges
            .len()
            .checked_add(entities.len())
            .and_then(|count| count.checked_mul(partition.ranges.len()))
            .and_then(|count| count.checked_add(curves.len()))
            .is_some_and(|count| work.arrangement.charge_by(count));
        if !charged {
            work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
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
            let closed =
                partition.periodic && covers_full_turn(high - low, FULL_CIRCLE_SPAN_TOLERANCE);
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
        let Some(next) = index.checked_add(1_usize) else {
            continue;
        };
        if named.get(index).is_some_and(Option::is_some)
            && named.get(next).is_some_and(Option::is_none)
            && !ends_edge(*node)
        {
            let value = named[index];
            if let Some(slot) = named.get_mut(next) {
                *slot = value;
            }
        }
    }
    for (index, node) in nodes.iter().enumerate().rev() {
        let Some(next) = index.checked_add(1_usize) else {
            continue;
        };
        if named.get(next).is_some_and(Option::is_some)
            && named.get(index).is_some_and(Option::is_none)
            && !ends_edge(*node)
        {
            let value = named[next];
            if let Some(slot) = named.get_mut(index) {
                *slot = value;
            }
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
            Some(curve) => match entity.geometry.whole_segment() {
                Some(segment) => {
                    segment.distance(node) <= tolerance
                        && collinear_line_segments(line, &segment, tolerance).is_none()
                }
                None => curve
                    .bounds()
                    .is_none_or(|bounds| boxes_overlap(bounds, [node, node], tolerance)),
            },
        })
}

fn near(left: Point2, right: Point2, tolerance: f64) -> bool {
    point_distance(left, right) <= 2.0 * tolerance
}

/// The loops that `edges` make, an exterior one counterclockwise and a hole
/// clockwise. `None` when a node does not have exactly two ends of edges, or
/// when a loop runs against an entry that `flags` does not accept.
fn directed_loops(
    mut edges: Vec<Edge<'_>>,
    exterior: bool,
    flags: Flags,
    tolerance: f64,
) -> Option<Vec<Vec<Edge<'_>>>> {
    edges.reverse();
    let open = edges.iter().filter(|edge| !edge.closed);
    let joints =
        PointGrid::<Point2, 2>::of(2.0 * tolerance, open.flat_map(|edge| edge.ends)).joints();
    let mut joints = joints.chunks_exact(2);
    let ends = edges
        .iter()
        .enumerate()
        .map(|(index, edge)| {
            if edge.closed {
                return Some([(true, index); 2]);
            }
            let pair = joints.next()?;
            Some([(false, pair[0]), (false, pair[1])])
        })
        .collect::<Option<Vec<_>>>()?;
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
            for edge in walk.iter().filter(|edge| !edge.entries[0]) {
                if flags == Flags::WithLoop
                    || !matches!(edge.segment()?, PlanarSegment::Line { .. })
                {
                    return None;
                }
            }
            Some(walk)
        })
        .collect()
}

fn separate_loops(
    loops: &[Vec<Edge<'_>>],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<RegionLoops> {
    let count = loops.iter().map(Vec::len).sum::<usize>();
    if !count
        .checked_mul(count)
        .is_some_and(|count| work.arrangement.charge_by(count))
    {
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        return None;
    }
    let certified = loops
        .iter()
        .map(|walk| {
            let segments = walk.iter().map(Edge::segment).collect::<Option<Vec<_>>>()?;
            ProfileBoundary::of_segments(segments, tolerance)
        })
        .collect::<Option<Vec<_>>>()?;
    let (outer, holes) = certified.split_first()?;
    let apart = holes.iter().enumerate().all(|(index, hole)| {
        outer.strictly_contains(hole)
            && index
                .checked_add(1_usize)
                .and_then(|start| holes.get(start..))
                .is_some_and(|rest| rest.iter().all(|other| hole.is_provably_disjoint(other)))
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
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::scalar::{Angle, Length};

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
                let edges =
                    ring_edges(&ring, &curves, context, (TOLERANCE, AS_TOUCHED[0])).unwrap();
                assert_eq!(matches!(edges, RingEdges::Named(_)), reads);
                assert!(AS_TOUCHED[1..].iter().all(|order| {
                    !orders_differ(&ring, &curves, [AS_TOUCHED[0], *order], TOLERANCE)
                }));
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

    /// Three sides of a rectangle, and a line and an arc between the two
    /// uprights, each of which can be the fourth side.
    fn two_tops() -> (Sketch, Vec<SketchEntity>) {
        let id = SketchId::mint("synthetic:test:id#changed-ring").unwrap();
        let line = |[from, to]: [(f64, f64); 2]| {
            SketchGeometry::line(Point2::new(from.0, from.1), Point2::new(to.0, to.1)).unwrap()
        };
        let arc = SketchGeometry::arc(
            Point2::new(5.0, 7.0),
            Length::new(34.0_f64.sqrt()).unwrap(),
            Angle::new(0.4).unwrap(),
            Angle::new(std::f64::consts::PI - 0.4).unwrap(),
        )
        .unwrap();
        let entities = [
            ("bottom", line([(0.0, 0.0), (10.0, 0.0)])),
            ("right", line([(10.0, 0.0), (10.0, 12.0)])),
            ("left", line([(0.0, 12.0), (0.0, 0.0)])),
            ("line", line([(11.0, 10.0), (-1.0, 10.0)])),
            ("arc", arc),
        ]
        .into_iter()
        .map(|(name, geometry)| {
            let entity = format!("synthetic:test:id#changed-ring-{name}");
            SketchEntity::new(SketchEntityId::mint(entity).unwrap(), id.clone(), geometry)
        })
        .collect();
        (sketch_with_loops(id, &[]), entities)
    }

    fn changed_ring(entities: &[SketchEntity]) -> CountedMembers {
        let stored = [[1, 1], [1, 2], [2, 2], [1, 1], [1, 1]];
        entities
            .iter()
            .zip(stored)
            .map(|(entity, pieces)| {
                let use_ = SketchEntityUse {
                    entity: entity.id().clone(),
                    reversed: false,
                };
                (use_, pieces)
            })
            .collect()
    }

    #[test]
    fn a_changed_ring_is_read_when_one_choice_closes() {
        let (sketch, entities) = two_tops();
        let is_read = |curves: usize, budget: usize| {
            let ring = changed_ring(&entities[..curves]);
            let work = ProfileGeometryWork::with_arrangement_work(budget);
            let loops = crate::test_support::with_decode_context(|ctx| {
                loops_of_changed_rings(
                    &[ring],
                    &sketch,
                    &entities,
                    (TOLERANCE, Flags::WithLoop),
                    &work,
                    ctx,
                )
            })
            .unwrap();
            (loops.is_some(), budget - work.arrangement.remaining())
        };
        assert!(is_read(4, BUDGET).0);
        let (both, used) = is_read(5, BUDGET);
        assert!(!both);
        for budget in [used / 2, used - 1] {
            assert!(!is_read(5, budget).0, "{budget}");
        }
    }

    /// The bottom line of three cells is cut into three pieces in the ring of
    /// the middle cell, and into two in the ring of the first one.
    #[test]
    fn an_entry_counts_the_pieces_among_the_curves_of_its_ring() {
        let id = SketchId::mint("synthetic:test:id#ring-parts").unwrap();
        let entities = [
            [(0.0, 0.0), (12.0, 0.0)],
            [(0.0, 1.0), (0.0, 0.0)],
            [(4.0, 0.0), (4.0, 1.0)],
            [(8.0, 0.0), (8.0, 1.0)],
        ]
        .into_iter()
        .zip(["bottom", "left", "first", "second"])
        .map(|(ends, name)| {
            let [start, end] = ends.map(|(u, v)| Point2::new(u, v));
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#ring-parts-{name}")).unwrap(),
                id.clone(),
                SketchGeometry::line(start, end).unwrap(),
            )
        })
        .collect::<Vec<_>>();
        let named_at = |entries: &[(usize, bool, [u32; 2])], parameter: f64| {
            let ring = entries
                .iter()
                .map(|(index, reversed, piece)| {
                    let use_ = SketchEntityUse {
                        entity: entities[*index].id().clone(),
                        reversed: *reversed,
                    };
                    (use_, *piece)
                })
                .collect::<CountedMembers>();
            let work = ProfileGeometryWork::with_arrangement_work(BUDGET);
            let named = parts_of_ring(&ring, &entities, TOLERANCE, &work).unwrap();
            let on_bottom = named
                .parts
                .iter()
                .filter(|part| part.curve == *entities[0].id() && part.holds(parameter))
                .map(|part| part.reversed)
                .collect::<Vec<_>>();
            (on_bottom, named.unread.len())
        };
        let middle = [(0, true, [2, 3]), (2, true, [1, 1]), (3, false, [1, 1])];
        assert_eq!(named_at(&middle, 0.5), (vec![true], 0));
        assert_eq!(named_at(&middle, 0.2), (Vec::new(), 0));
        let first = [(0, false, [1, 2]), (2, false, [1, 1]), (1, false, [1, 1])];
        assert_eq!(named_at(&first, 0.2), (vec![false], 0));
        assert_eq!(named_at(&first, 0.5), (Vec::new(), 0));
        let whole = [(0, false, [1, 1]), (2, false, [1, 1])];
        assert_eq!(named_at(&whole, 0.9), (vec![false], 0));
        let changed = [(0, false, [2, 3]), (2, false, [1, 1])];
        assert_eq!(named_at(&changed, 0.5), (Vec::new(), 1));
        let work = ProfileGeometryWork::with_arrangement_work(0);
        let use_ = SketchEntityUse {
            entity: entities[0].id().clone(),
            reversed: false,
        };
        assert!(parts_of_ring(&[(use_, [1, 1])], &entities, TOLERANCE, &work).is_none());
    }

    #[test]
    fn an_exhausted_budget_is_no_wrong_count_of_pieces() {
        let (sketch, entities) = two_tops();
        let ring = changed_ring(&entities);
        let trace = |work: &ProfileGeometryWork| {
            let reading = (TOLERANCE, Flags::WithLoop, AS_TOUCHED);
            crate::test_support::with_decode_context(|ctx| {
                loops_of_ring(&ring, true, &sketch, &entities, reading, work, ctx)
            })
            .unwrap()
        };
        let work = ProfileGeometryWork::with_arrangement_work(BUDGET);
        assert!(matches!(trace(&work), Traced::Miscounted));
        let exhausted = ProfileGeometryWork::with_arrangement_work(0);
        assert!(matches!(trace(&exhausted), Traced::Unread));
    }
}
