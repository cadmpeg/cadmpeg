// SPDX-License-Identifier: Apache-2.0
//! Check counted member pieces against the partition of a member ring.

use super::nurbs_intersections::{
    nurbs_analytic_intersections, nurbs_nurbs_intersections, point_on_nurbs_segment,
    split_parameters_for_nodes, NurbsSpans,
};
use super::{
    analytic_segment_intersections, arrangement_split_parameters_with_context, point_distance,
    profile_use_segment, sketch_geometry_parameter_range, sketch_geometry_point,
    sketch_geometry_speed_bound, ArrangementRing, CodecError, Point2, ProfileBoundarySegment,
    ProfileGeometryWork,
};
use crate::design::sketches::{SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::planar::line_projection_parameter;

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

enum RingCurveEntry {
    Analytic(ProfileBoundarySegment),
    Nurbs(NurbsSpans),
}

fn ring_curve_entry(entity: &SketchEntity) -> Option<RingCurveEntry> {
    if let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = &entity.geometry {
        return NurbsSpans::build(curve).map(RingCurveEntry::Nurbs);
    }
    full_segment(entity).map(RingCurveEntry::Analytic)
}

/// Whether each member `(use, [k, n])` names a distinct fragment of `ring`
/// with its curve and direction, and that fragment is piece `k` of the `n`
/// pieces into which the other curves of the ring cut the curve. Pieces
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
        let Some(entry) = ring_curve_entry(curve) else {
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
            match (&entries[curve_index], other) {
                (RingCurveEntry::Analytic(left), RingCurveEntry::Analytic(right)) => {
                    let coincident_pair = has_coincident
                        && collect_coincident_cuts(
                            left,
                            right,
                            tolerance,
                            &mut cuts,
                            &mut circle_seams,
                        );
                    if !coincident_pair {
                        collect_crossing_cuts(left, right, tolerance, &mut cuts);
                    }
                }
                (RingCurveEntry::Nurbs(spans), RingCurveEntry::Analytic(segment))
                | (RingCurveEntry::Analytic(segment), RingCurveEntry::Nurbs(spans)) => {
                    let Some(points) =
                        nurbs_analytic_intersections(spans, None, segment, tolerance)
                    else {
                        return Ok(false);
                    };
                    cuts.extend(points);
                }
                (RingCurveEntry::Nurbs(ls), RingCurveEntry::Nurbs(rs)) => {
                    let Some(points) = nurbs_nurbs_intersections(ls, None, rs, None, tolerance)
                    else {
                        return Ok(false);
                    };
                    cuts.extend(points);
                }
            }
        }
        let Some(mut curve_piece_list) = curve_pieces(curves[curve_index], &cuts, tolerance, ctx)?
        else {
            return Ok(false);
        };
        if use_circle_seams
            && usize::try_from(*count).ok() != Some(curve_piece_list.pieces.len())
            && !circle_seams.is_empty()
        {
            cuts.extend(circle_seams);
            let Some(with_seams) = curve_pieces(curves[curve_index], &cuts, tolerance, ctx)? else {
                return Ok(false);
            };
            curve_piece_list = with_seams;
        }
        let Some(piece) = usize::try_from(*ordinal)
            .ok()
            .and_then(|ordinal| ordinal.checked_sub(1))
            .and_then(|index| curve_piece_list.pieces.get(index).copied())
        else {
            return Ok(false);
        };
        if usize::try_from(*count).ok() != Some(curve_piece_list.pieces.len()) {
            return Ok(false);
        }
        member_pieces.push((
            curve_index,
            piece,
            curve_piece_list.parameter_tolerance,
            curve_piece_list.periodic,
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
    ctx: &DecodeContext<'_>,
) -> Result<Option<CountedMembers>, CodecError> {
    if !ring
        .len()
        .checked_mul(ring.len())
        .is_some_and(|count| work.arrangement.charge_by(count))
    {
        work.arrangement_skipped.set(true);
        return Ok(None);
    }
    let mut curves = Vec::<(&SketchEntity, ProfileBoundarySegment)>::new();
    for (use_, _) in ring {
        if curves.iter().any(|(curve, _)| curve.id() == &use_.entity) {
            continue;
        }
        let Some(curve) = work.find_entity(entities, &use_.entity) else {
            return Ok(None);
        };
        let Some(segment) = full_segment(curve) else {
            return Ok(None);
        };
        curves.push((curve, segment));
    }
    let mut members = ring.to_vec();
    let mut lengthened = false;
    for (index, (curve, segment)) in curves.iter().enumerate() {
        let ProfileBoundarySegment::Line { start, end } = segment else {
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
                *free &= super::point_boundary_segment_distance(*point, other) > tolerance;
            }
        }
        let Some(partition) = curve_pieces(curve, &cuts, tolerance, ctx)? else {
            return Ok(None);
        };
        let Ok(pieces) = u32::try_from(partition.pieces.len()) else {
            return Ok(None);
        };
        let mut stored = None;
        for (_, [ordinal, count]) in members
            .iter_mut()
            .filter(|(use_, _)| &use_.entity == curve.id())
        {
            let counted = *stored.get_or_insert(*count) == *count;
            if !counted || *ordinal == 0 || *ordinal > *count {
                return Ok(None);
            }
            let before = match (pieces.checked_sub(*count), free) {
                (Some(0), _) => continue,
                (Some(1), [false, true]) => 0,
                (Some(1), [true, false]) | (Some(2), [true, true]) => 1,
                _ => return Ok(None),
            };
            *ordinal += before;
            *count = pieces;
            lengthened = true;
        }
    }
    Ok(lengthened.then_some(members))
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
    left: &ProfileBoundarySegment,
    right: &ProfileBoundarySegment,
    tolerance: f64,
    cuts: &mut Vec<Point2>,
) {
    let found = cuts.len();
    if let Some(points) = analytic_segment_intersections(left, right) {
        cuts.extend(points.into_iter().flatten());
    }
    if cuts.len() == found {
        cuts.extend(super::segment_roundoff_touch_point(left, right, tolerance));
    }
}

fn collect_coincident_cuts(
    left: &ProfileBoundarySegment,
    right: &ProfileBoundarySegment,
    tolerance: f64,
    cuts: &mut Vec<Point2>,
    circle_seams: &mut Vec<Point2>,
) -> bool {
    match (left, right) {
        (
            ProfileBoundarySegment::Line { start: a0, end: a1 },
            ProfileBoundarySegment::Line { start: b0, end: b1 },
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
            ProfileBoundarySegment::Arc {
                center: c1,
                radius: r1,
                ..
            },
            ProfileBoundarySegment::Arc {
                center: c2,
                radius: r2,
                start_angle,
                end_angle,
            },
        ) => {
            if point_distance(*c1, *c2) <= tolerance && (r1.get() - r2.get()).abs() <= tolerance {
                let r = r2.get();
                if (end_angle - start_angle).abs() >= TAU - FULL_CIRCLE_SPAN_TOLERANCE {
                    circle_seams.push(Point2::new(
                        c2.u + r * start_angle.cos(),
                        c2.v + r * start_angle.sin(),
                    ));
                } else {
                    cuts.push(Point2::new(
                        c2.u + r * start_angle.cos(),
                        c2.v + r * start_angle.sin(),
                    ));
                    cuts.push(Point2::new(
                        c2.u + r * end_angle.cos(),
                        c2.v + r * end_angle.sin(),
                    ));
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
            let (Some(fs), Some(ms)) =
                (NurbsSpans::build(frag_curve), NurbsSpans::build(mem_curve))
            else {
                return Ok(Vec::new());
            };
            let f_span = (f_hi - f_lo).abs();
            let m_span = (m_hi - m_lo).abs();
            if f_span <= MIN_PARAMETER_SPAN_TOLERANCE || m_span <= MIN_PARAMETER_SPAN_TOLERANCE {
                return Ok(Vec::new());
            }
            let mut f_params = Vec::new();
            let mut m_params = Vec::new();
            if point_on_nurbs_segment(&ms, [m_lo, m_hi], f0, 2.0 * tolerance) {
                f_params.push(f_lo);
            }
            if point_on_nurbs_segment(&ms, [m_lo, m_hi], f1, 2.0 * tolerance) {
                f_params.push(f_hi);
            }
            if point_on_nurbs_segment(&fs, [f_lo, f_hi], m0, 2.0 * tolerance) {
                if let Some(params) =
                    split_parameters_for_nodes(frag_curve, [f_lo, f_hi], &[m0], 2.0 * tolerance)
                {
                    f_params.extend(params.into_iter().filter(|&p| {
                        sketch_geometry_point(&frag_entity.geometry, p, ctx)
                            .ok()
                            .flatten()
                            .is_some_and(|pt| point_distance(pt, m0) <= 2.0 * tolerance)
                    }));
                }
            }
            if point_on_nurbs_segment(&fs, [f_lo, f_hi], m1, 2.0 * tolerance) {
                if let Some(params) =
                    split_parameters_for_nodes(frag_curve, [f_lo, f_hi], &[m1], 2.0 * tolerance)
                {
                    f_params.extend(params.into_iter().filter(|&p| {
                        sketch_geometry_point(&frag_entity.geometry, p, ctx)
                            .ok()
                            .flatten()
                            .is_some_and(|pt| point_distance(pt, m1) <= 2.0 * tolerance)
                    }));
                }
            }
            f_params.sort_by(f64::total_cmp);
            let (Some(&fo_lo), Some(&fo_hi)) = (f_params.first(), f_params.last()) else {
                return Ok(Vec::new());
            };
            if fo_hi - fo_lo <= MIN_OVERLAP_FRACTION_TOLERANCE * f_span {
                return Ok(Vec::new());
            }
            let (Some(p_lo), Some(p_hi), Some(p_mid)) = (
                sketch_geometry_point(&frag_entity.geometry, fo_lo, ctx)?,
                sketch_geometry_point(&frag_entity.geometry, fo_hi, ctx)?,
                sketch_geometry_point(&frag_entity.geometry, 0.5 * (fo_lo + fo_hi), ctx)?,
            ) else {
                return Ok(Vec::new());
            };
            if !point_on_nurbs_segment(&ms, [m_lo, m_hi], p_mid, 2.0 * tolerance) {
                return Ok(Vec::new());
            }
            if point_distance(p_lo, m0) <= 2.0 * tolerance {
                m_params.push(m_lo);
            } else if point_distance(p_lo, m1) <= 2.0 * tolerance {
                m_params.push(m_hi);
            } else if let Some(params) =
                split_parameters_for_nodes(mem_curve, [m_lo, m_hi], &[p_lo], 2.0 * tolerance)
            {
                m_params.extend(params.into_iter().filter(|&p| {
                    sketch_geometry_point(&mem_entity.geometry, p, ctx)
                        .ok()
                        .flatten()
                        .is_some_and(|pt| point_distance(pt, p_lo) <= 2.0 * tolerance)
                }));
            }
            if point_distance(p_hi, m0) <= 2.0 * tolerance {
                m_params.push(m_lo);
            } else if point_distance(p_hi, m1) <= 2.0 * tolerance {
                m_params.push(m_hi);
            } else if let Some(params) =
                split_parameters_for_nodes(mem_curve, [m_lo, m_hi], &[p_hi], 2.0 * tolerance)
            {
                m_params.extend(params.into_iter().filter(|&p| {
                    sketch_geometry_point(&mem_entity.geometry, p, ctx)
                        .ok()
                        .flatten()
                        .is_some_and(|pt| point_distance(pt, p_hi) <= 2.0 * tolerance)
                }));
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

/// The segment of a whole line, circular arc, or circle.
fn full_segment(entity: &SketchEntity) -> Option<ProfileBoundarySegment> {
    match entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) => {
            Some(ProfileBoundarySegment::Arc {
                center: center.get(),
                radius,
                start_angle: 0.0,
                end_angle: TAU,
            })
        }
        SketchGeometry::Curve(PlanarCurve::Line { .. } | PlanarCurve::Arc { .. }) => {
            profile_use_segment(entity, false)
        }
        _ => None,
    }
}

/// The ordered parameter intervals of a curve's pieces.
struct CurvePieces {
    pieces: Vec<[f64; 2]>,
    parameter_tolerance: f64,
    /// The parameter is an angle modulo a full turn.
    periodic: bool,
}

/// The pieces into which the points `cuts` divide `entity`.
fn curve_pieces(
    entity: &SketchEntity,
    cuts: &[Point2],
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<CurvePieces>, CodecError> {
    if let SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) = entity.geometry {
        let center = center.get();
        let parameter_tolerance = tolerance / radius.get().max(tolerance);
        let mut angles = cuts
            .iter()
            .map(|point| {
                (point.v - center.v)
                    .atan2(point.u - center.u)
                    .rem_euclid(TAU)
            })
            .collect::<Vec<_>>();
        angles.sort_by(f64::total_cmp);
        angles.dedup_by(|right, left| *right - *left <= parameter_tolerance);
        if let (Some(first), Some(last)) = (angles.first().copied(), angles.last().copied()) {
            if angles.len() > 1 && first + TAU - last <= parameter_tolerance {
                angles.pop();
            }
        }
        let pieces = match angles.as_slice() {
            [] => vec![[0.0, TAU]],
            [first, ..] => {
                let mut pieces = Vec::new();
                if let Some(last) = angles.last().copied() {
                    if *first <= parameter_tolerance {
                        // A node at angle 0 starts the first piece.
                        pieces.extend(angles.windows(2).map(|pair| [pair[0], pair[1]]));
                        pieces.push([last, TAU]);
                    } else {
                        pieces.push([last, first + TAU]);
                        pieces.extend(angles.windows(2).map(|pair| [pair[0], pair[1]]));
                    }
                }
                pieces
            }
        };
        return Ok(Some(CurvePieces {
            pieces,
            parameter_tolerance,
            periodic: true,
        }));
    }
    let Some(range) = sketch_geometry_parameter_range(&entity.geometry) else {
        return Ok(None);
    };
    let Some(speed) = sketch_geometry_speed_bound(&entity.geometry, range) else {
        return Ok(None);
    };
    let Some(parameters) =
        arrangement_split_parameters_with_context(&entity.geometry, range, cuts, tolerance, ctx)?
    else {
        return Ok(None);
    };
    let pieces = parameters
        .windows(2)
        .map(|pair| [pair[0], pair[1]])
        .collect();
    Ok(Some(CurvePieces {
        pieces,
        parameter_tolerance: tolerance / speed.max(tolerance),
        periodic: false,
    }))
}
