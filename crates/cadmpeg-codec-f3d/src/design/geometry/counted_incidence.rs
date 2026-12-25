// SPDX-License-Identifier: Apache-2.0
//! Check counted member pieces against the partition of a member ring.

pub(in crate::design) mod named_pieces;

use super::curve_pieces::CurvePieces;
use super::{
    point_distance, sketch_geometry_point, ArrangementCurveKind, ArrangementRing, CodecError,
    Point2, ProfileGeometryWork,
};
use crate::design::sketches::{SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::nurbs::crossings::PlanarSpans;
use cadmpeg_ir::math::planar::segment::PlanarSegment;
use cadmpeg_ir::math::planar::{line_circle_touch, line_projection_parameter};

use std::collections::HashSet;
use std::f64::consts::TAU;

/// Members of a ring, each with the piece numbers that it counts.
type CountedMembers = Vec<(SketchEntityUse, [u32; 2])>;

/// Angular tolerance in radians for treating an arc span as a full circle.
const FULL_CIRCLE_SPAN_TOLERANCE: f64 = 1.0e-9;

/// Minimum curve parameter span below which an interval is treated as
/// degenerate in coincident-overlap matching.
const MIN_PARAMETER_SPAN_TOLERANCE: f64 = 1.0e-9;

/// Minimum fractional overlap relative to a piece's parameter span so
/// endpoint-only contacts are not treated as coincident overlaps.
const MIN_OVERLAP_FRACTION_TOLERANCE: f64 = 1.0e-6;

/// Normalized `[0, 1]` coverage gap tolerance when checking that fragments and
/// counted members mutually cover each other.
pub(super) const COVERAGE_GAP_TOLERANCE: f64 = 1.0e-4;

/// Whether each member `(use, [k, n])` names a distinct fragment of `ring`
/// with its curve and direction, and that fragment is piece `k` of the `n`
/// pieces into which the other curves of the ring cut the curve. An end point
/// of one curve on another curve cuts that curve. Pieces
/// follow the curve's parameter direction. The first piece of a circle
/// holds angle zero, or ends there.
pub(super) fn ring_holds(
    ring: &ArrangementRing,
    members: &[(SketchEntityUse, [u32; 2])],
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    ring_holds_with_seams(ring, members, entities, tolerance, work, ctx, true)
}

/// Whether the other curves of a ring cut one of its curves into the pieces
/// that the ring counts, and the ring names only some of them. Such a ring runs
/// around a part of each loop that uses the whole curve. A count that differs
/// from the pieces of today is older than the curves and states no part. The
/// pieces of a curve whose crossings are not read are taken as counted.
pub(in crate::design) fn leaves_out_pieces(
    ring: &[(&SketchEntityId, [u32; 2])],
    entities: &[SketchEntity],
    tolerance: f64,
) -> bool {
    let names_every_piece = |curve: &SketchEntityId, count: u32| {
        (1..=count).all(|ordinal| ring.contains(&(curve, [ordinal, count])))
    };
    ring.iter()
        .filter(|(curve, [_, count])| *count > 1 && !names_every_piece(curve, *count))
        .any(|(curve, [_, count])| {
            pieces_in_ring(curve, ring, entities, tolerance)
                .is_none_or(|pieces| u32::try_from(pieces) == Ok(*count))
        })
}

/// The number of pieces into which the other curves of `ring` cut `curve`.
/// `None` when the crossings of one of them are not read.
fn pieces_in_ring(
    curve: &SketchEntityId,
    ring: &[(&SketchEntityId, [u32; 2])],
    entities: &[SketchEntity],
    tolerance: f64,
) -> Option<usize> {
    let find = |id: &SketchEntityId| entities.iter().find(|entity| entity.id() == id);
    let entity = find(curve)?;
    let kind = ArrangementCurveKind::of(entity)?;
    let mut cuts = Vec::new();
    let mut met = HashSet::from([curve]);
    for (other, _) in ring {
        if met.insert(other)
            && !kind.meet(
                &ArrangementCurveKind::of(find(other)?)?,
                tolerance,
                &mut cuts,
            )
        {
            return None;
        }
    }
    Some(CurvePieces::of(entity, &cuts, tolerance)?.ranges.len())
}

pub(super) fn ring_holds_without_circle_seams(
    ring: &ArrangementRing,
    members: &[(SketchEntityUse, [u32; 2])],
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    ring_holds_with_seams(ring, members, entities, tolerance, work, ctx, false)
}

fn ring_holds_with_seams(
    ring: &ArrangementRing,
    members: &[(SketchEntityUse, [u32; 2])],
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    use_circle_seams: bool,
) -> Result<bool, CodecError> {
    let has_coincident = ring
        .fragments
        .iter()
        .any(|fragment| !fragment.coincident.is_empty());
    if !has_coincident && ring.fragments.len() != members.len() {
        return Ok(false);
    }
    if has_coincident
        && !members.iter().all(|(member, _)| {
            ring.fragments.iter().any(|fragment| {
                if fragment.coincident.is_empty() {
                    fragment.names(member)
                } else {
                    fragment.names_entity(&member.entity)
                }
            })
        })
    {
        return Ok(false);
    }
    let mut curves = Vec::<&SketchEntity>::new();
    for entity_id in ring.fragments.iter().flat_map(|fragment| {
        std::iter::once(&fragment.curve.entity)
            .chain(fragment.coincident.iter().map(|use_| &use_.entity))
    }) {
        if curves.iter().any(|curve| curve.id() == entity_id) {
            continue;
        }
        let Some(entity) = entities.iter().find(|entity| entity.id() == entity_id) else {
            return Ok(false);
        };
        curves.push(entity);
    }
    if !curves
        .len()
        .checked_mul(curves.len())
        .and_then(|count| count.checked_add(members.len().checked_mul(members.len())?))
        .is_some_and(|count| work.arrangement.charge_by(count))
    {
        work.arrangement_skipped.set(true);
        return Ok(false);
    }
    let mut entries = Vec::new();
    for curve in &curves {
        let Some(entry) = ArrangementCurveKind::of(curve) else {
            return Ok(false);
        };
        entries.push(entry);
    }

    let mut member_pieces = Vec::with_capacity(members.len());
    let mut seen_pieces = Vec::with_capacity(members.len());
    for (member, [ordinal, count]) in members {
        let Some(curve_index) = curves.iter().position(|curve| curve.id() == &member.entity) else {
            return Ok(false);
        };
        if seen_pieces.contains(&(curve_index, *ordinal, *count)) {
            return Ok(false);
        }
        seen_pieces.push((curve_index, *ordinal, *count));
        let mut cuts = Vec::new();
        let mut circle_seams = Vec::new();
        for (other_index, other) in entries.iter().enumerate() {
            if other_index == curve_index {
                continue;
            }
            if let (
                true,
                ArrangementCurveKind::Analytic(left),
                ArrangementCurveKind::Analytic(right),
            ) = (has_coincident, &entries[curve_index], other)
            {
                if collect_coincident_cuts(left, right, tolerance, &mut cuts, &mut circle_seams) {
                    continue;
                }
            }
            if !entries[curve_index].meet(other, tolerance, &mut cuts) {
                return Ok(false);
            }
            if let (ArrangementCurveKind::Analytic(left), ArrangementCurveKind::Analytic(right)) =
                (&entries[curve_index], other)
            {
                cuts.extend(end_points_on(left, right, tolerance));
            }
        }
        let Some(mut pieces) = CurvePieces::of(curves[curve_index], &cuts, tolerance) else {
            return Ok(false);
        };
        if use_circle_seams
            && usize::try_from(*count).ok() != Some(pieces.ranges.len())
            && !circle_seams.is_empty()
        {
            cuts.extend(circle_seams);
            let Some(with_seams) = CurvePieces::of(curves[curve_index], &cuts, tolerance) else {
                return Ok(false);
            };
            pieces = with_seams;
        }
        if usize::try_from(*count).ok() != Some(pieces.ranges.len()) {
            let crossings = cuts.len();
            for (other_index, other) in entries.iter().enumerate() {
                if let (
                    true,
                    ArrangementCurveKind::Analytic(left),
                    ArrangementCurveKind::Analytic(right),
                ) = (other_index != curve_index, &entries[curve_index], other)
                {
                    collect_touching_ends(left, right, tolerance, &mut cuts);
                }
            }
            if cuts.len() > crossings {
                let Some(with_ends) = CurvePieces::of(curves[curve_index], &cuts, tolerance) else {
                    return Ok(false);
                };
                pieces = with_ends;
            }
        }
        let Some(piece) = pieces.numbered(*ordinal, *count) else {
            return Ok(false);
        };
        member_pieces.push((
            curve_index,
            piece,
            pieces.parameter_tolerance,
            pieces.periodic,
        ));
    }

    if !has_coincident {
        let mut claimed = vec![false; ring.fragments.len()];
        for ((member, _), &(curve_index, piece, parameter_tolerance, periodic)) in
            members.iter().zip(&member_pieces)
        {
            let entity = curves[curve_index];
            let full_periodic_turn =
                periodic && (piece[1] - piece[0] - TAU).abs() <= parameter_tolerance;
            let mut matched_fragment = None;
            for (index, fragment) in ring.fragments.iter().enumerate() {
                if claimed[index] || fragment.curve != *member {
                    continue;
                }
                let Some([low, high]) = fragment.range else {
                    continue;
                };
                let ok = if full_periodic_turn {
                    (high - low - TAU).abs() <= parameter_tolerance
                } else {
                    same_curve_param(
                        entity,
                        low,
                        piece[0],
                        periodic,
                        parameter_tolerance,
                        tolerance,
                        ctx,
                    )? && same_curve_param(
                        entity,
                        high,
                        piece[1],
                        periodic,
                        parameter_tolerance,
                        tolerance,
                        ctx,
                    )?
                };
                if ok {
                    matched_fragment = Some(index);
                    break;
                }
            }
            let Some(fragment) = matched_fragment else {
                return Ok(false);
            };
            claimed[fragment] = true;
        }
        return Ok(true);
    }

    let mut frag_covered: Vec<Vec<[f64; 2]>> = vec![Vec::new(); ring.fragments.len()];
    let mut member_covered: Vec<Vec<[f64; 2]>> = vec![Vec::new(); members.len()];
    for (frag_index, fragment) in ring.fragments.iter().enumerate() {
        let Some([f_lo, f_hi]) = fragment.range else {
            return Ok(false);
        };
        let Some(frag_curve_idx) = curves
            .iter()
            .position(|curve| curve.id() == &fragment.curve.entity)
        else {
            return Ok(false);
        };
        let frag_entity = curves[frag_curve_idx];
        for (mem_index, ((member, _), &(mem_curve_idx, piece, param_tol, periodic))) in
            members.iter().zip(&member_pieces).enumerate()
        {
            let named = if fragment.coincident.is_empty() {
                fragment.names(member)
            } else {
                fragment.names_entity(&member.entity)
            };
            if !named {
                continue;
            }
            if frag_curve_idx == mem_curve_idx {
                let full_turn = periodic && (piece[1] - piece[0] - TAU).abs() <= param_tol;
                if full_turn && (f_hi - f_lo - TAU).abs() <= param_tol {
                    frag_covered[frag_index].push([0.0, 1.0]);
                    member_covered[mem_index].push([0.0, 1.0]);
                    continue;
                }
                if same_curve_param(
                    frag_entity,
                    f_lo,
                    piece[0],
                    periodic,
                    param_tol,
                    tolerance,
                    ctx,
                )? && same_curve_param(
                    frag_entity,
                    f_hi,
                    piece[1],
                    periodic,
                    param_tol,
                    tolerance,
                    ctx,
                )? {
                    frag_covered[frag_index].push([0.0, 1.0]);
                    member_covered[mem_index].push([0.0, 1.0]);
                    continue;
                }
            }
            for overlap in coincident_interval_overlap(
                frag_entity,
                [f_lo, f_hi],
                curves[mem_curve_idx],
                piece,
                tolerance,
                ctx,
            )? {
                frag_covered[frag_index].push(overlap.0);
                member_covered[mem_index].push(overlap.1);
            }
        }
    }
    Ok(frag_covered
        .iter()
        .all(|spans| unit_interval_covered(spans, COVERAGE_GAP_TOLERANCE))
        && member_covered
            .iter()
            .all(|spans| unit_interval_covered(spans, COVERAGE_GAP_TOLERANCE)))
}

/// `ring` with its members restated in the partition that its curves have now,
/// where a line of the ring was lengthened after its pieces were counted.
///
/// Such a line ended at a corner of the ring. Now it has a free end, which no
/// other curve of the ring touches, and one more piece at that end. `None`
/// when no line of the ring has another number of pieces than its members
/// count, or when the free ends of a line do not account for the difference.
pub(in crate::design) fn members_of_lengthened_lines(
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
        work.arrangement_skipped.set(true);
        return None;
    }
    let mut curves = Vec::<(&SketchEntity, PlanarSegment)>::new();
    for (use_, _) in ring {
        if curves.iter().any(|(curve, _)| curve.id() == &use_.entity) {
            continue;
        }
        let curve = work.find_entity(entities, &use_.entity)?;
        curves.push((curve, full_segment(curve)?));
    }
    let mut members = ring.to_vec();
    let mut lengthened = false;
    for (index, (curve, segment)) in curves.iter().enumerate() {
        let PlanarSegment::Line { start, end } = segment else {
            continue;
        };
        let mut cuts = Vec::new();
        let mut free = [true, true];
        for (other_index, (_, other)) in curves.iter().enumerate() {
            if other_index == index {
                continue;
            }
            if !collect_coincident_cuts(segment, other, tolerance, &mut cuts, &mut Vec::new()) {
                collect_crossing_cuts(segment, other, tolerance, &mut cuts);
            }
            for (point, free) in [start, end].into_iter().zip(&mut free) {
                *free &= other.distance(*point) > tolerance;
            }
        }
        let partition = CurvePieces::of(curve, &cuts, tolerance)?;
        let pieces = u32::try_from(partition.ranges.len()).ok()?;
        let mut stored = None;
        for (_, [ordinal, count]) in members
            .iter_mut()
            .filter(|(use_, _)| &use_.entity == curve.id())
        {
            let counted = *stored.get_or_insert(*count) == *count;
            if !counted || *ordinal == 0 || *ordinal > *count {
                return None;
            }
            let before = match (pieces.checked_sub(*count), free) {
                (Some(0), _) => continue,
                (Some(1), [false, true]) => 0,
                (Some(1), [true, false]) | (Some(2), [true, true]) => 1,
                _ => return None,
            };
            *ordinal += before;
            *count = pieces;
            lengthened = true;
        }
    }
    lengthened.then_some(members)
}

fn same_curve_param(
    entity: &SketchEntity,
    left: f64,
    right: f64,
    periodic: bool,
    parameter_tolerance: f64,
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    if periodic {
        let difference = (left - right).rem_euclid(TAU);
        return Ok(difference.min(TAU - difference) <= parameter_tolerance);
    }
    if (left - right).abs() <= parameter_tolerance {
        return Ok(true);
    }
    if matches!(
        entity.geometry,
        SketchGeometry::Curve(PlanarCurve::Nurbs(_))
    ) {
        let (Some(lp), Some(rp)) = (
            sketch_geometry_point(&entity.geometry, left, ctx)?,
            sketch_geometry_point(&entity.geometry, right, ctx)?,
        ) else {
            return Ok(false);
        };
        return Ok(point_distance(lp, rp) <= 2.0 * tolerance);
    }
    Ok(false)
}

/// Collect the points where `right` crosses or touches `left`.
fn collect_crossing_cuts(
    left: &PlanarSegment,
    right: &PlanarSegment,
    tolerance: f64,
    cuts: &mut Vec<Point2>,
) {
    let right = ArrangementCurveKind::Analytic(*right);
    ArrangementCurveKind::Analytic(*left).meet(&right, tolerance, cuts);
}

/// Collect the ends of `right` that lie on `left` within `tolerance`, where no
/// crossing of the two is found. The end of an arc that touches a line can miss
/// the line by the rounding of its center and radius.
fn collect_touching_ends(
    left: &PlanarSegment,
    right: &PlanarSegment,
    tolerance: f64,
    cuts: &mut Vec<Point2>,
) {
    if let PlanarSegment::Arc {
        start_angle,
        end_angle,
        ..
    } = right
    {
        if (end_angle - start_angle).abs() >= TAU - FULL_CIRCLE_SPAN_TOLERANCE {
            return;
        }
    }
    let mut crossings = Vec::new();
    collect_crossing_cuts(left, right, tolerance, &mut crossings);
    if crossings.is_empty() {
        let (start, end) = right.ends();
        cuts.extend(
            [start, end]
                .into_iter()
                .filter(|point| left.distance(*point) <= tolerance),
        );
    }
}

/// Collect the points where `right` divides `left` when distances up to
/// `tolerance` count as none: the one point where a line touches a circle, else
/// the crossings and the ends of `right` on `left`.
fn collect_near_cuts(
    left: &PlanarSegment,
    right: &PlanarSegment,
    tolerance: f64,
    cuts: &mut Vec<Point2>,
) {
    if let Some(point) = whole_circle_touch(left, right, tolerance) {
        cuts.push(point);
        return;
    }
    collect_crossing_cuts(left, right, tolerance, cuts);
    collect_touching_ends(left, right, tolerance, cuts);
}

/// Where a line touches a whole circle within `tolerance`. By the rounding of
/// the circle the line can miss it or cross it at two points near each other.
fn whole_circle_touch(
    left: &PlanarSegment,
    right: &PlanarSegment,
    tolerance: f64,
) -> Option<Point2> {
    let ((PlanarSegment::Line { start, end }, circle)
    | (circle, PlanarSegment::Line { start, end })) = (left, right)
    else {
        return None;
    };
    let PlanarSegment::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    } = circle
    else {
        return None;
    };
    if (end_angle - start_angle).abs() < TAU - FULL_CIRCLE_SPAN_TOLERANCE {
        return None;
    }
    let (along, point) = line_circle_touch(*start, *end, *center, radius.get(), tolerance)?;
    (0.0..=1.0).contains(&along.get()).then(|| point.get())
}

/// The whole line, arc, or circle of `entity`. `None` for any other curve.
fn full_segment(entity: &SketchEntity) -> Option<PlanarSegment> {
    if matches!(
        entity.geometry,
        SketchGeometry::Curve(PlanarCurve::Nurbs(_))
    ) {
        return None;
    }
    match ArrangementCurveKind::of(entity)? {
        ArrangementCurveKind::Analytic(segment) => Some(segment),
        ArrangementCurveKind::Nurbs { .. } => None,
    }
}

/// The end points of `other` that lie on `curve` within `tolerance`. A full
/// circle has no end point.
fn end_points_on(
    curve: &PlanarSegment,
    other: &PlanarSegment,
    tolerance: f64,
) -> impl Iterator<Item = Point2> {
    let closed = matches!(
        other,
        PlanarSegment::Arc { start_angle, end_angle, .. }
            if (end_angle - start_angle).abs() >= TAU - FULL_CIRCLE_SPAN_TOLERANCE
    );
    let (start, end) = other.ends();
    [start, end]
        .map(|point| (!closed && curve.distance(point) <= tolerance).then_some(point))
        .into_iter()
        .flatten()
}

fn collect_coincident_cuts(
    left: &PlanarSegment,
    right: &PlanarSegment,
    tolerance: f64,
    cuts: &mut Vec<Point2>,
    circle_seams: &mut Vec<Point2>,
) -> bool {
    match (left, right) {
        (
            PlanarSegment::Line { start: a0, end: a1 },
            PlanarSegment::Line { start: b0, end: b1 },
        ) => {
            let len = point_distance(*a0, *a1);
            if len <= tolerance {
                return false;
            }
            let line_dist = |p: Point2| {
                ((p.u - a0.u) * (a1.v - a0.v) - (p.v - a0.v) * (a1.u - a0.u)).abs() / len
            };
            if line_dist(*b0) <= tolerance && line_dist(*b1) <= tolerance {
                cuts.push(*b0);
                cuts.push(*b1);
                return true;
            }
            false
        }
        (
            PlanarSegment::Arc {
                center: c1,
                radius: r1,
                ..
            },
            PlanarSegment::Arc {
                center: c2,
                radius: r2,
                start_angle,
                end_angle,
            },
        ) => {
            if point_distance(*c1, *c2) <= tolerance && (r1.get() - r2.get()).abs() <= tolerance {
                let (start, end) = right.ends();
                if (end_angle - start_angle).abs() >= TAU - FULL_CIRCLE_SPAN_TOLERANCE {
                    circle_seams.push(start);
                } else {
                    cuts.push(start);
                    cuts.push(end);
                }
                return true;
            }
            false
        }
        _ => false,
    }
}

type SpanOverlap = ([f64; 2], [f64; 2]);

pub(super) fn coincident_interval_overlap(
    frag_entity: &SketchEntity,
    [f_lo, f_hi]: [f64; 2],
    mem_entity: &SketchEntity,
    [m_lo, m_hi]: [f64; 2],
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<SpanOverlap>, CodecError> {
    let (Some(f0), Some(f1), Some(m0), Some(m1)) = (
        sketch_geometry_point(&frag_entity.geometry, f_lo, ctx)?,
        sketch_geometry_point(&frag_entity.geometry, f_hi, ctx)?,
        sketch_geometry_point(&mem_entity.geometry, m_lo, ctx)?,
        sketch_geometry_point(&mem_entity.geometry, m_hi, ctx)?,
    ) else {
        return Ok(Vec::new());
    };
    match (&frag_entity.geometry, &mem_entity.geometry) {
        (
            SketchGeometry::Curve(PlanarCurve::Line { .. }),
            SketchGeometry::Curve(PlanarCurve::Line { .. }),
        ) => {
            let len = point_distance(f0, f1);
            if len <= tolerance {
                return Ok(Vec::new());
            }
            let line_dist = |p: Point2| {
                ((p.u - f0.u) * (f1.v - f0.v) - (p.v - f0.v) * (f1.u - f0.u)).abs() / len
            };
            if line_dist(m0) > 2.0 * tolerance || line_dist(m1) > 2.0 * tolerance {
                return Ok(Vec::new());
            }
            let (Some(t0), Some(t1)) = (
                line_projection_parameter(f0, f1, m0),
                line_projection_parameter(f0, f1, m1),
            ) else {
                return Ok(Vec::new());
            };
            let (t_lo, t_hi) = (t0.get().min(t1.get()), t0.get().max(t1.get()));
            let span = t_hi - t_lo;
            let o_lo = t_lo.max(0.0);
            let o_hi = t_hi.min(1.0);
            if span <= MIN_PARAMETER_SPAN_TOLERANCE || o_hi - o_lo <= MIN_OVERLAP_FRACTION_TOLERANCE
            {
                return Ok(Vec::new());
            }
            let m_span = [(o_lo - t_lo) / span, (o_hi - t_lo) / span];
            Ok(vec![([o_lo, o_hi], m_span)])
        }
        (
            SketchGeometry::Curve(
                PlanarCurve::Arc { center, radius, .. } | PlanarCurve::Circle { center, radius },
            ),
            SketchGeometry::Curve(
                PlanarCurve::Arc {
                    center: oc,
                    radius: or,
                    ..
                }
                | PlanarCurve::Circle {
                    center: oc,
                    radius: or,
                },
            ),
        ) => {
            if point_distance(center.get(), oc.get()) > tolerance
                || (radius.get() - or.get()).abs() > tolerance
            {
                return Ok(Vec::new());
            }
            let c = center.get();
            let d_f = (f_hi - f_lo).abs();
            let d_m = (m_hi - m_lo).abs();
            if d_f <= MIN_PARAMETER_SPAN_TOLERANCE || d_m <= MIN_PARAMETER_SPAN_TOLERANCE {
                return Ok(Vec::new());
            }
            let phi0 = (f0.v - c.v).atan2(f0.u - c.u).rem_euclid(TAU);
            let theta0 = (m0.v - c.v).atan2(m0.u - c.u).rem_euclid(TAU);
            let min_overlap = MIN_OVERLAP_FRACTION_TOLERANCE * d_f.min(d_m);
            let mut overlaps = Vec::new();
            for shift in [-TAU, 0.0, TAU] {
                let s0 = theta0 + shift;
                let s1 = s0 + d_m;
                let o_lo = s0.max(phi0);
                let o_hi = s1.min(phi0 + d_f);
                let o_len = o_hi - o_lo;
                if o_len > min_overlap {
                    overlaps.push((
                        [(o_lo - phi0) / d_f, (o_hi - phi0) / d_f],
                        [(o_lo - s0) / d_m, (o_hi - s0) / d_m],
                    ));
                }
            }
            Ok(overlaps)
        }
        (
            SketchGeometry::Curve(PlanarCurve::Nurbs(frag_curve)),
            SketchGeometry::Curve(PlanarCurve::Nurbs(mem_curve)),
        ) => {
            let (Some(fs), Some(ms)) = (
                PlanarSpans::build(frag_curve),
                PlanarSpans::build(mem_curve),
            ) else {
                return Ok(Vec::new());
            };
            let f_span = (f_hi - f_lo).abs();
            let m_span = (m_hi - m_lo).abs();
            if f_span <= MIN_PARAMETER_SPAN_TOLERANCE || m_span <= MIN_PARAMETER_SPAN_TOLERANCE {
                return Ok(Vec::new());
            }
            let near = 2.0 * tolerance;
            let parameters_at = |spans: &PlanarSpans, range: [f64; 2], point: Point2| {
                spans
                    .split_parameters(range, &[point], near)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(move |parameter| {
                        point_distance(spans.point_at(*parameter), point) <= near
                    })
                    .collect::<Vec<_>>()
            };
            let mut f_params = Vec::new();
            for (parameter, end) in [(f_lo, f0), (f_hi, f1)] {
                if ms.passes([m_lo, m_hi], end, near) {
                    f_params.push(parameter);
                }
            }
            for end in [m0, m1] {
                if fs.passes([f_lo, f_hi], end, near) {
                    f_params.extend(parameters_at(&fs, [f_lo, f_hi], end));
                }
            }
            f_params.sort_by(f64::total_cmp);
            let (Some(&fo_lo), Some(&fo_hi)) = (f_params.first(), f_params.last()) else {
                return Ok(Vec::new());
            };
            if fo_hi - fo_lo <= MIN_OVERLAP_FRACTION_TOLERANCE * f_span
                || !ms.passes([m_lo, m_hi], fs.point_at(0.5 * (fo_lo + fo_hi)), near)
            {
                return Ok(Vec::new());
            }
            let mut m_params = Vec::new();
            for point in [fs.point_at(fo_lo), fs.point_at(fo_hi)] {
                if point_distance(point, m0) <= near {
                    m_params.push(m_lo);
                } else if point_distance(point, m1) <= near {
                    m_params.push(m_hi);
                } else {
                    m_params.extend(parameters_at(&ms, [m_lo, m_hi], point));
                }
            }
            m_params.sort_by(f64::total_cmp);
            let (Some(&mo_lo), Some(&mo_hi)) = (m_params.first(), m_params.last()) else {
                return Ok(Vec::new());
            };
            if mo_hi - mo_lo <= MIN_OVERLAP_FRACTION_TOLERANCE * m_span {
                return Ok(Vec::new());
            }
            let f_norm = [(fo_lo - f_lo) / f_span, (fo_hi - f_lo) / f_span];
            let m_norm = [(mo_lo - m_lo) / m_span, (mo_hi - m_lo) / m_span];
            Ok(vec![(f_norm, m_norm)])
        }
        _ => Ok(Vec::new()),
    }
}

pub(super) fn unit_interval_covered(spans: &[[f64; 2]], eps: f64) -> bool {
    if spans.is_empty() {
        return false;
    }
    let mut sorted = spans.to_vec();
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut reach = 0.0f64;
    for [lo, hi] in sorted {
        if lo > reach + eps {
            return false;
        }
        reach = reach.max(hi);
    }
    reach >= 1.0 - eps
}
