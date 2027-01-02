// SPDX-License-Identifier: Apache-2.0
//! Check counted member pieces against the partition of a member ring.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(in crate::design) mod named_pieces;

use super::curve_pieces::CurvePieces;
use super::{
    collinear_line_segments, on_same_circle, point_distance, sketch_geometry_point,
    ArrangementCurveKind, ArrangementRing, CodecError, Point2, ProfileGeometryWork,
    FULL_CIRCLE_SPAN_TOLERANCE,
};
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::sketches::{SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::nurbs::crossings::PlanarSpans;
use cadmpeg_ir::numeric::planar::segment::{spans_cover, PlanarSegment};
use cadmpeg_ir::numeric::planar::{
    circle_touch, line_circle_touch, line_projection_parameter, same_circle,
};
use cadmpeg_ir::scalar::FinitePoint2;
use std::collections::HashSet;
use std::f64::consts::TAU;

type CountedMembers = Vec<(SketchEntityUse, [u32; 2])>;

const MIN_PARAMETER_SPAN_TOLERANCE: f64 = 1.0e-9;

const MIN_OVERLAP_FRACTION_TOLERANCE: f64 = 1.0e-6;

pub(super) const COVERAGE_GAP_TOLERANCE: f64 = 1.0e-4;

#[derive(Clone, Copy)]
pub(super) enum CircleSeams {
    Include,
    Omit,
}

pub(super) fn ring_holds(
    ring: &ArrangementRing,
    members: &[(SketchEntityUse, [u32; 2])],
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    seams: CircleSeams,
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
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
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
        if matches!(seams, CircleSeams::Include)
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
        let runs = |[low, high]: [f64; 2]| {
            ring.fragments.iter().any(|fragment| {
                fragment.curve.entity == member.entity
                    && fragment
                        .range
                        .is_some_and(|[from, to]| (low..=high).contains(&f64::midpoint(from, to)))
            })
        };
        let Some(piece) = pieces
            .numbered(*ordinal, *count)
            .or_else(|| pieces.numbered_through_ends(*ordinal, *count, runs))
        else {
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
            let mut matched_fragment = None;
            for (index, fragment) in ring.fragments.iter().enumerate() {
                if claimed[index] || fragment.curve != *member {
                    continue;
                }
                let Some(range) = fragment.range else {
                    continue;
                };
                if runs_piece(
                    entity,
                    range,
                    piece,
                    periodic,
                    parameter_tolerance,
                    tolerance,
                    ctx,
                )? {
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

    let fragments = ring
        .fragments
        .iter()
        .map(|fragment| {
            let range = fragment.range?;
            let entity = curves
                .iter()
                .copied()
                .find(|curve| curve.id() == &fragment.curve.entity)?;
            Some((fragment, entity, range))
        })
        .collect::<Option<Vec<_>>>();
    let Some(fragments) = fragments else {
        return Ok(false);
    };
    let pieces = members
        .iter()
        .zip(&member_pieces)
        .map(|((member, _), &(curve_index, span, param_tol, periodic))| {
            (member, curves[curve_index], span, param_tol, periodic)
        })
        .collect::<Vec<_>>();
    fragments_cover_pieces(
        &fragments,
        &pieces,
        tolerance,
        ctx,
        |(_, entity, span, ..)| (*entity, *span),
        |fragment, (member, ..)| {
            if fragment.coincident.is_empty() {
                fragment.names(member)
            } else {
                fragment.names_entity(&member.entity)
            }
        },
        |entity, range, (_, piece_entity, span, param_tol, periodic)| {
            if entity.id() == piece_entity.id() {
                runs_piece(entity, range, *span, *periodic, *param_tol, tolerance, ctx)
            } else {
                Ok(false)
            }
        },
    )
}

fn runs_piece(
    entity: &SketchEntity,
    [low, high]: [f64; 2],
    piece: [f64; 2],
    periodic: bool,
    parameter_tolerance: f64,
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    if periodic
        && piece[1] > piece[0]
        && cadmpeg_ir::scalar::is_full_turn(piece[1] - piece[0], parameter_tolerance)
    {
        return Ok(high > low && cadmpeg_ir::scalar::is_full_turn(high - low, parameter_tolerance));
    }
    Ok(same_curve_param(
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
    )?)
}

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

/// Whether the fragments of a face ring and the resolved member pieces cover
/// each other completely over `[0, 1]`.
pub(super) fn fragments_cover_pieces<'a, P>(
    fragments: &[(&super::ArrangementFragment, &SketchEntity, [f64; 2])],
    pieces: &[P],
    tolerance: f64,
    ctx: &DecodeContext<'_>,
    piece_of: impl Fn(&P) -> (&'a SketchEntity, [f64; 2]),
    names: impl Fn(&super::ArrangementFragment, &P) -> bool,
    same_piece: impl Fn(&SketchEntity, [f64; 2], &P) -> Result<bool, CodecError>,
) -> Result<bool, CodecError> {
    let mut frag_covered: Vec<Vec<[f64; 2]>> = vec![Vec::new(); fragments.len()];
    let mut piece_covered: Vec<Vec<[f64; 2]>> = vec![Vec::new(); pieces.len()];
    for (frag_index, &(fragment, frag_entity, frag_range)) in fragments.iter().enumerate() {
        for (piece_index, piece) in pieces.iter().enumerate() {
            if !names(fragment, piece) {
                continue;
            }
            if same_piece(frag_entity, frag_range, piece)? {
                frag_covered[frag_index].push([0.0, 1.0]);
                piece_covered[piece_index].push([0.0, 1.0]);
                continue;
            }
            let (piece_entity, piece_span) = piece_of(piece);
            for overlap in coincident_interval_overlap(
                frag_entity,
                frag_range,
                piece_entity,
                piece_span,
                tolerance,
                ctx,
            )? {
                frag_covered[frag_index].push(overlap.0);
                piece_covered[piece_index].push(overlap.1);
            }
        }
    }
    Ok(frag_covered
        .iter_mut()
        .chain(&mut piece_covered)
        .all(|spans| spans_cover(spans, [0.0, 1.0], COVERAGE_GAP_TOLERANCE)))
}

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
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        return None;
    }
    let mut curves = Vec::<(&SketchEntity, PlanarSegment)>::new();
    for (use_, _) in ring {
        if curves.iter().any(|(curve, _)| curve.id() == &use_.entity) {
            continue;
        }
        let curve = work.find_entity(entities, &use_.entity)?;
        curves.push((curve, curve.geometry.whole_segment()?));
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
            *ordinal = ordinal.checked_add(before)?;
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
        let difference = f64::rem_euclid(left - right, TAU);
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
/// `tolerance` count as none: the one point where a circle touches a line or
/// another circle, else the crossings and the ends of `right` on `left`.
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

/// Where a whole circle touches a line or another whole circle within
/// `tolerance`. By the rounding of the circle the two can miss each other or
/// cross at two points near each other.
fn whole_circle_touch(
    left: &PlanarSegment,
    right: &PlanarSegment,
    tolerance: f64,
) -> Option<Point2> {
    match (left, right) {
        (PlanarSegment::Line { start, end }, circle)
        | (circle, PlanarSegment::Line { start, end }) => {
            let (center, radius) = whole_circle(circle)?;
            let (along, point) = line_circle_touch(*start, *end, center, radius, tolerance)?;
            (0.0..=1.0).contains(&along.get()).then(|| point.get())
        }
        (left, right) => {
            let (center, radius) = whole_circle(left)?;
            let (other_center, other_radius) = whole_circle(right)?;
            circle_touch(center, radius, other_center, other_radius, tolerance)
                .map(FinitePoint2::get)
        }
    }
}

/// As [`collect_near_cuts`], where a line that touches an open arc within
/// `tolerance` meets it at the contact alone. The ends of the one on the other
/// mark the contact. When rounding makes the two cross beside it, the crossings
/// count as none.
fn collect_contact_cuts(
    left: &PlanarSegment,
    right: &PlanarSegment,
    tolerance: f64,
    cuts: &mut Vec<Point2>,
) {
    let Some(foot) = open_arc_touch(left, right, tolerance) else {
        collect_near_cuts(left, right, tolerance, cuts);
        return;
    };
    let ends_on = |of: &PlanarSegment, on: &PlanarSegment| {
        let (start, end) = of.ends();
        [start, end]
            .into_iter()
            .filter(|point| on.distance(*point) <= tolerance)
            .collect::<Vec<_>>()
    };
    let ends = ends_on(right, left);
    if !ends.is_empty() {
        cuts.extend(ends);
    } else if !ends_on(left, right).is_empty() {
        // The contact is an end of `left` and divides it nowhere.
    } else if [left, right]
        .iter()
        .all(|segment| segment.distance(foot) <= tolerance)
    {
        cuts.push(foot);
    } else {
        collect_near_cuts(left, right, tolerance, cuts);
    }
}

/// The point where the infinite line through a segment touches the circle of
/// an open arc within `tolerance`.
fn open_arc_touch(left: &PlanarSegment, right: &PlanarSegment, tolerance: f64) -> Option<Point2> {
    let ((line @ PlanarSegment::Line { .. }, arc) | (arc, line @ PlanarSegment::Line { .. })) =
        (left, right)
    else {
        return None;
    };
    let PlanarSegment::Arc { center, radius, .. } = arc else {
        return None;
    };
    if whole_circle(arc).is_some() {
        return None;
    }
    let (start, end) = line.ends();
    line_circle_touch(start, end, *center, radius.get(), tolerance).map(|(_, foot)| foot.get())
}

/// The center and the radius of an arc that is a whole circle.
fn whole_circle(segment: &PlanarSegment) -> Option<(Point2, f64)> {
    match *segment {
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } if (end_angle - start_angle).abs() >= TAU - FULL_CIRCLE_SPAN_TOLERANCE => {
            Some((center, radius.get()))
        }
        _ => None,
    }
}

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
    let (start, end) = right.ends();
    match right {
        PlanarSegment::Line { .. } => {
            if collinear_line_segments(left, right, tolerance).is_none() {
                return false;
            }
        }
        PlanarSegment::Arc {
            start_angle,
            end_angle,
            ..
        } => {
            if !on_same_circle(left, right, tolerance) {
                return false;
            }
            if (end_angle - start_angle).abs() >= TAU - FULL_CIRCLE_SPAN_TOLERANCE {
                circle_seams.push(start);
                return true;
            }
        }
    }
    cuts.extend([start, end]);
    true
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
            if line_dist(m0) > tolerance || line_dist(m1) > tolerance {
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
            if !same_circle(
                (center.get(), radius.get()),
                (oc.get(), or.get()),
                tolerance,
            ) {
                return Ok(Vec::new());
            }
            let c = center.get();
            let d_f = (f_hi - f_lo).abs();
            let d_m = (m_hi - m_lo).abs();
            if d_f <= MIN_PARAMETER_SPAN_TOLERANCE || d_m <= MIN_PARAMETER_SPAN_TOLERANCE {
                return Ok(Vec::new());
            }
            let phi0 = f64::rem_euclid((f0.v - c.v).atan2(f0.u - c.u), TAU);
            let theta0 = f64::rem_euclid((m0.v - c.v).atan2(m0.u - c.u), TAU);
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

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

    fn line_entity(sketch: &SketchId, name: &str, v: f64) -> SketchEntity {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
            sketch.clone(),
            SketchGeometry::line(Point2::new(0.0, v), Point2::new(10.0, v)).unwrap(),
        )
    }

    #[test]
    fn coincident_interval_overlap_uses_single_tolerance_for_lines() {
        let sketch = SketchId::mint("synthetic:test:id#collinear-tol").unwrap();
        let tolerance = 1.0e-3;
        let base = line_entity(&sketch, "base", 0.0);
        let near = line_entity(&sketch, "near", 0.5 * tolerance);
        let far = line_entity(&sketch, "far", 1.5 * tolerance);
        crate::test_support::with_decode_context(|ctx| {
            let near_overlap =
                coincident_interval_overlap(&base, [0.0, 1.0], &near, [0.0, 1.0], tolerance, ctx)
                    .unwrap();
            assert!(!near_overlap.is_empty());
            let far_overlap =
                coincident_interval_overlap(&base, [0.0, 1.0], &far, [0.0, 1.0], tolerance, ctx)
                    .unwrap();
            assert!(far_overlap.is_empty());
        });
    }
}
