// SPDX-License-Identifier: Apache-2.0
//! Validate line and arc fragment ordinals against the participating curve graph.

use super::super::counted_incidence::{
    coincident_interval_overlap, unit_interval_covered, COVERAGE_GAP_TOLERANCE,
};
use super::super::curve_pieces::{circle_angles, circle_pieces, numbered, CurvePieces};
use super::super::{
    point_distance, sketch_entity_endpoints, sketch_geometry_point, ArrangementCurveKind,
    CodecError, DecodeContext, Point2, ProfileGeometryWork,
};
use crate::design::profiles::SketchProfileBoundaryUse;
use crate::design::sketches::{SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::planar::segment::PlanarSegment;
use cadmpeg_ir::math::point_grid::PointGrid;

use std::collections::HashSet;

/// How the member pieces were read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PieceReading {
    /// Every piece count equals the pieces of the member-list partition.
    Stored,
    /// A circle with a coincident twin took an assumed node at angle pi.
    CoincidentCircleAssumed,
}

/// The reading of the member pieces when each lies on one edge of
/// `boundary`. With `assume_twin_circles`, a circle with a coincident twin
/// can take [`twin_circle_piece`].
pub(super) fn validate(
    entities: &[SketchEntity],
    members: &[(SketchEntityUse, [u32; 2])],
    boundary: &[SketchProfileBoundaryUse],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    assume_twin_circles: bool,
) -> Result<Option<PieceReading>, CodecError> {
    let Some((pieces, reading)) = member_pieces(
        entities,
        members,
        boundary.len(),
        tolerance,
        work,
        ctx,
        assume_twin_circles,
    )?
    else {
        return Ok(None);
    };
    let Some(edges) = boundary_edges(entities, boundary, ctx)? else {
        return Ok(None);
    };
    let lie_on_edges = pieces.iter().all(|piece| {
        let PlanarSegment::Line { start: a, end: b } = piece else {
            return is_arc_edge(piece, &edges, tolerance);
        };
        edges.iter().any(|edge| {
            let PlanarSegment::Line { start: c, end: d } = edge else {
                return false;
            };
            (point_distance(*a, *c) <= tolerance && point_distance(*b, *d) <= tolerance)
                || (point_distance(*a, *d) <= tolerance && point_distance(*b, *c) <= tolerance)
        })
    });
    Ok(lie_on_edges.then_some(reading))
}

/// Whether `piece` is an arc with the extent of one arc edge on its circle,
/// in either traversal direction. A full-turn piece is an edge when the arc
/// edges on its circle together make one turn.
fn is_arc_edge(piece: &PlanarSegment, edges: &[PlanarSegment], tolerance: f64) -> bool {
    use std::f64::consts::TAU;
    let PlanarSegment::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    } = piece
    else {
        return false;
    };
    let angular = tolerance / radius.get();
    let extent = |from: f64, to: f64| (from.min(to).rem_euclid(TAU), (to - from).abs());
    let (start, sweep) = extent(*start_angle, *end_angle);
    let on_circle = edges
        .iter()
        .filter_map(|edge| {
            let PlanarSegment::Arc {
                center: other,
                radius: other_radius,
                start_angle: from,
                end_angle: to,
            } = edge
            else {
                return None;
            };
            (point_distance(*center, *other) <= tolerance
                && (radius.get() - other_radius.get()).abs() <= tolerance)
                .then(|| extent(*from, *to))
        })
        .collect::<Vec<_>>();
    if sweep >= TAU - angular {
        let turn = on_circle
            .iter()
            .map(|(_, other_sweep)| other_sweep)
            .sum::<f64>();
        return (turn - TAU).abs() <= angular;
    }
    on_circle.iter().any(|(other_start, other_sweep)| {
        let offset = (start - other_start).rem_euclid(TAU);
        (sweep - other_sweep).abs() <= angular && (offset <= angular || TAU - offset <= angular)
    })
}

/// Whether the piece that each member names lies on the boundary: the
/// boundary edges on the piece's carrier cover its whole extent.
pub(super) fn lie_on_boundary(
    entities: &[SketchEntity],
    members: &[(SketchEntityUse, [u32; 2])],
    boundary: &[SketchProfileBoundaryUse],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let Some((pieces, _)) = member_pieces(
        entities,
        members,
        boundary.len(),
        tolerance,
        work,
        ctx,
        false,
    )?
    else {
        return Ok(false);
    };
    let Some(edges) = boundary_edges(entities, boundary, ctx)? else {
        return Ok(false);
    };
    Ok(pieces
        .iter()
        .all(|piece| piece_is_covered(piece, &edges, tolerance)))
}

/// Whether the edges on the carrier of `piece` cover its extent.
fn piece_is_covered(piece: &PlanarSegment, edges: &[PlanarSegment], tolerance: f64) -> bool {
    let (length, spans) = match piece {
        PlanarSegment::Line { start: a, end: b } => {
            let length = point_distance(*a, *b);
            if length <= tolerance {
                return false;
            }
            let (du, dv) = ((b.u - a.u) / length, (b.v - a.v) / length);
            let along = |point: Point2| (point.u - a.u) * du + (point.v - a.v) * dv;
            let across = |point: Point2| ((point.u - a.u) * dv - (point.v - a.v) * du).abs();
            let spans = edges
                .iter()
                .filter_map(|edge| {
                    let PlanarSegment::Line { start: c, end: d } = edge else {
                        return None;
                    };
                    (across(*c) <= tolerance && across(*d) <= tolerance).then(|| {
                        let (from, to) = (along(*c), along(*d));
                        [from.min(to), from.max(to)]
                    })
                })
                .collect::<Vec<_>>();
            (length, spans)
        }
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let sweep = end_angle - start_angle;
            let length = sweep.abs();
            if length * radius.get() <= tolerance {
                return false;
            }
            let direction = sweep.signum();
            let along =
                |angle: f64| ((angle - start_angle) * direction).rem_euclid(std::f64::consts::TAU);
            let mut spans = Vec::new();
            for edge in edges {
                let PlanarSegment::Arc {
                    center: other,
                    radius: other_radius,
                    start_angle: from,
                    end_angle: to,
                } = edge
                else {
                    continue;
                };
                if point_distance(*center, *other) > tolerance
                    || (radius.get() - other_radius.get()).abs() > tolerance
                {
                    continue;
                }
                let first = if direction > 0.0 {
                    from.min(*to)
                } else {
                    from.max(*to)
                };
                let lo = along(first);
                let extent = (to - from).abs();
                for shift in [0.0, -std::f64::consts::TAU] {
                    spans.push([lo + shift, lo + extent + shift]);
                }
            }
            return spans_cover(length, spans, tolerance / radius.get());
        }
    };
    spans_cover(length, spans, tolerance)
}

/// Whether the spans, clipped to `[0, length]`, cover it without a gap above
/// `tolerance`.
fn spans_cover(length: f64, spans: Vec<[f64; 2]>, tolerance: f64) -> bool {
    let mut spans: Vec<[f64; 2]> = spans
        .into_iter()
        .map(|[from, to]| [from.max(0.0), to.min(length)])
        .filter(|[from, to]| to - from > tolerance)
        .collect();
    spans.sort_by(|left, right| left[0].total_cmp(&right[0]));
    let mut reach = 0.0_f64;
    for [from, to] in spans {
        if from > reach + tolerance {
            return false;
        }
        reach = reach.max(to);
    }
    reach >= length - tolerance
}

fn boundary_edges(
    entities: &[SketchEntity],
    boundary: &[SketchProfileBoundaryUse],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<PlanarSegment>>, CodecError> {
    let mut edges = Vec::new();
    for use_ in boundary {
        let Some(entity) = entities.iter().find(|entity| entity.id() == &use_.entity) else {
            return Ok(None);
        };
        let [a, b] = use_.parameter_range.endpoints();
        let edge = match &entity.geometry {
            SketchGeometry::Curve(PlanarCurve::Line { .. }) => {
                let Some(a) = sketch_geometry_point(&entity.geometry, a, ctx)? else {
                    return Ok(None);
                };
                let Some(b) = sketch_geometry_point(&entity.geometry, b, ctx)? else {
                    return Ok(None);
                };
                PlanarSegment::Line { start: a, end: b }
            }
            SketchGeometry::Curve(
                PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
            ) => PlanarSegment::Arc {
                center: center.get(),
                radius: *radius,
                start_angle: a,
                end_angle: b,
            },
            _ => return Ok(None),
        };
        edges.push(edge);
    }
    Ok(Some(edges))
}

/// The piece of a circle with a coincident twin when its `count` exceeds the
/// nodes at `angles` by one, after inserting a node at angle pi.
fn twin_circle_piece_at_pi(
    angles: &[f64],
    ordinal: u32,
    count: u32,
    tolerance: f64,
) -> Option<[f64; 2]> {
    use std::f64::consts::PI;
    if angles.is_empty()
        || usize::try_from(count).ok() != angles.len().checked_add(1)
        || angles.iter().any(|angle| angle_at_pi(*angle, tolerance))
    {
        return None;
    }
    let mut nodes = angles.to_vec();
    nodes.insert(nodes.partition_point(|angle| *angle < PI), PI);
    numbered(&circle_pieces(&nodes, tolerance), ordinal, count)
}

fn angle_at_pi(angle: f64, tolerance: f64) -> bool {
    use std::f64::consts::{PI, TAU};
    let offset = (angle - PI).rem_euclid(TAU);
    offset.min(TAU - offset) <= tolerance
}

/// The piece of a circle with a coincident twin when its `count` exceeds the
/// nodes at `angles` by one: the piece of the partition that also has a
/// node at angle pi, when that node bounds neither end of the piece.
fn twin_circle_piece(angles: &[f64], ordinal: u32, count: u32, tolerance: f64) -> Option<[f64; 2]> {
    let piece = twin_circle_piece_at_pi(angles, ordinal, count, tolerance)?;
    (!piece.iter().any(|end| angle_at_pi(*end, tolerance))).then_some(piece)
}

/// Merge two consecutive circle pieces of one twin circle whose shared end is
/// the assumed node at angle pi so that neither outer end lies at pi.
fn merge_pi_adjacent_circle_pieces(
    first: [f64; 2],
    second: [f64; 2],
    tolerance: f64,
) -> Option<[f64; 2]> {
    use std::f64::consts::TAU;
    let try_join = |left: [f64; 2], right: [f64; 2]| -> Option<[f64; 2]> {
        if !angle_at_pi(left[1], tolerance) || !angle_at_pi(right[0], tolerance) {
            return None;
        }
        let span = (left[1] - left[0]) + (right[1] - right[0]);
        if span <= tolerance || span >= TAU - tolerance {
            return None;
        }
        let merged = [left[0], left[0] + span];
        (!merged.iter().any(|end| angle_at_pi(*end, tolerance))).then_some(merged)
    };
    try_join(first, second).or_else(|| try_join(second, first))
}

/// Validate a coincident member ring when a circle with a coincident twin uses
/// an assumed node at angle pi, requiring every piece bounded by pi to pair
/// with the adjacent piece on the same circle so that the assumed node cancels.
pub(super) fn validate_twin_circle_coincident(
    ring: &super::super::ArrangementRing,
    entities: &[SketchEntity],
    members: &[(SketchEntityUse, [u32; 2])],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<PieceReading>, CodecError> {
    if !entities
        .len()
        .checked_mul(entities.len())
        .and_then(|count| count.checked_add(members.len().checked_mul(ring.fragments.len())?))
        .is_some_and(|count| work.arrangement.charge_by(count))
    {
        work.arrangement_skipped.set(true);
        return Ok(None);
    }
    let Some(nodes) = arrangement_nodes(entities, tolerance, ctx)? else {
        return Ok(None);
    };
    let mut resolved: Vec<(&SketchEntity, [f64; 2])> = Vec::new();
    let mut pending_pi: Vec<(&SketchEntity, [f64; 2], f64)> = Vec::new();
    let mut used_assumed_pi = false;
    let mut used = HashSet::new();
    for (member, [ordinal, count]) in members {
        if !used.insert((&member.entity, ordinal)) {
            return Ok(None);
        }
        let Some(entity) = entities.iter().find(|entity| entity.id() == &member.entity) else {
            return Ok(None);
        };
        if let SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) = &entity.geometry {
            let angles = circle_angles(nodes.points(), center.get(), *radius, tolerance);
            let angular = tolerance / radius.get();
            if let Some(span) = numbered(&circle_pieces(&angles, angular), *ordinal, *count) {
                resolved.push((entity, span));
                continue;
            }
            if !has_coincident_twin(entity, [*ordinal, *count], entities, members, tolerance) {
                return Ok(None);
            }
            let Some(span) = twin_circle_piece_at_pi(&angles, *ordinal, *count, angular) else {
                return Ok(None);
            };
            used_assumed_pi = true;
            if span.iter().any(|end| angle_at_pi(*end, angular)) {
                pending_pi.push((entity, span, angular));
            } else {
                resolved.push((entity, span));
            }
            continue;
        }
        let Some(span) = CurvePieces::of(entity, nodes.points(), tolerance)
            .and_then(|pieces| pieces.numbered(*ordinal, *count))
        else {
            return Ok(None);
        };
        resolved.push((entity, span));
    }
    if !used_assumed_pi {
        return Ok(None);
    }
    let mut paired = vec![false; pending_pi.len()];
    for i in 0..pending_pi.len() {
        if paired[i] {
            continue;
        }
        let (entity_i, span_i, angular_i) = pending_pi[i];
        let mut match_index = None;
        for j in (i + 1)..pending_pi.len() {
            if paired[j] {
                continue;
            }
            let (entity_j, span_j, _) = pending_pi[j];
            if entity_j.id() != entity_i.id() {
                continue;
            }
            if let Some(merged) = merge_pi_adjacent_circle_pieces(span_i, span_j, angular_i) {
                if match_index.replace((j, merged)).is_some() {
                    return Ok(None);
                }
            }
        }
        let Some((j, merged)) = match_index else {
            return Ok(None);
        };
        paired[i] = true;
        paired[j] = true;
        resolved.push((entity_i, merged));
    }
    let mut frag_covered: Vec<Vec<[f64; 2]>> = vec![Vec::new(); ring.fragments.len()];
    let mut piece_covered: Vec<Vec<[f64; 2]>> = vec![Vec::new(); resolved.len()];
    for (frag_index, fragment) in ring.fragments.iter().enumerate() {
        let Some([f_lo, f_hi]) = fragment.range else {
            return Ok(None);
        };
        let Some(frag_entity) = entities
            .iter()
            .find(|entity| entity.id() == &fragment.curve.entity)
        else {
            return Ok(None);
        };
        for (piece_index, (piece_entity, piece_span)) in resolved.iter().enumerate() {
            let named = if fragment.coincident.is_empty() {
                fragment.curve.entity == *piece_entity.id()
            } else {
                fragment.names_entity(piece_entity.id())
            };
            if !named {
                continue;
            }
            for overlap in coincident_interval_overlap(
                frag_entity,
                [f_lo, f_hi],
                piece_entity,
                *piece_span,
                tolerance,
                ctx,
            )? {
                frag_covered[frag_index].push(overlap.0);
                piece_covered[piece_index].push(overlap.1);
            }
        }
    }
    let covered = frag_covered
        .iter()
        .chain(&piece_covered)
        .all(|spans| unit_interval_covered(spans, COVERAGE_GAP_TOLERANCE));
    Ok(covered.then_some(PieceReading::CoincidentCircleAssumed))
}

/// The ends of the open curves of `entities` and the points at which two
/// curves meet. `None` when the crossings of a curve are not read.
fn arrangement_nodes(
    entities: &[SketchEntity],
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<PointGrid<Point2, 2>>, CodecError> {
    let mut nodes = PointGrid::<_, 2>::new(tolerance);
    let mut curves = Vec::with_capacity(entities.len());
    for entity in entities {
        let Some(curve) = ArrangementCurveKind::of(entity) else {
            return Ok(None);
        };
        curves.push(curve);
        for end in sketch_entity_endpoints(entity, ctx)?.into_iter().flatten() {
            nodes.weld(end);
        }
    }
    let mut met = Vec::new();
    for (index, left) in curves.iter().enumerate() {
        for right in &curves[index + 1..] {
            if !left.meet(right, tolerance, &mut met) {
                return Ok(None);
            }
            for point in met.drain(..) {
                nodes.weld(point);
            }
        }
    }
    Ok(Some(nodes))
}

/// Whether another member names a circle with the center and radius of the
/// circle `entity` and the words `fields`.
fn has_coincident_twin(
    entity: &SketchEntity,
    fields: [u32; 2],
    entities: &[SketchEntity],
    members: &[(SketchEntityUse, [u32; 2])],
    tolerance: f64,
) -> bool {
    let SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) = &entity.geometry else {
        return false;
    };
    members.iter().any(|(other, other_fields)| {
        other.entity != *entity.id()
            && *other_fields == fields
            && entities.iter().any(|candidate| {
                candidate.id() == &other.entity
                    && matches!(
                        &candidate.geometry,
                        SketchGeometry::Curve(PlanarCurve::Circle {
                            center: other_center,
                            radius: other_radius,
                        }) if point_distance(center.get(), other_center.get()) <= tolerance
                            && (radius.get() - other_radius.get()).abs() <= tolerance
                    )
            })
    })
}

/// The piece each member names: piece `ordinal` (counted from 1 along the
/// curve's stored direction) of the `count` pieces into which the other
/// curves of `entities` divide the member's line or arc. A circle that no
/// other curve touches is one piece. A circle whose coincident twin has a
/// member with the same words and whose count exceeds its nodes by one
/// takes [`twin_circle_piece`] when `assume_twin_circles` is set. `None` when
/// an entity is another kind of curve, a member repeats a piece, or an ordinal
/// or count disagrees with the division.
fn member_pieces(
    entities: &[SketchEntity],
    members: &[(SketchEntityUse, [u32; 2])],
    boundary_len: usize,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    assume_twin_circles: bool,
) -> Result<Option<(Vec<PlanarSegment>, PieceReading)>, CodecError> {
    if entities.iter().any(|entity| {
        !matches!(
            &entity.geometry,
            SketchGeometry::Curve(
                PlanarCurve::Line { .. } | PlanarCurve::Arc { .. } | PlanarCurve::Circle { .. }
            )
        )
    }) {
        return Ok(None);
    }
    if !entities
        .len()
        .checked_mul(entities.len())
        .and_then(|count| count.checked_add(members.len().checked_mul(boundary_len)?))
        .is_some_and(|count| work.arrangement.charge_by(count))
    {
        work.arrangement_skipped.set(true);
        return Ok(None);
    }
    let Some(nodes) = arrangement_nodes(entities, tolerance, ctx)? else {
        return Ok(None);
    };
    let mut pieces = Vec::new();
    let mut reading = PieceReading::Stored;
    let mut used = HashSet::new();
    for (member, [ordinal, count]) in members {
        if !used.insert((&member.entity, ordinal)) {
            return Ok(None);
        }
        let Some(entity) = entities.iter().find(|entity| entity.id() == &member.entity) else {
            return Ok(None);
        };
        if let SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) = &entity.geometry {
            let angles = circle_angles(nodes.points(), center.get(), *radius, tolerance);
            let angular = tolerance / radius.get();
            let piece = match numbered(&circle_pieces(&angles, angular), *ordinal, *count) {
                Some(piece) => Some(piece),
                None if assume_twin_circles
                    && has_coincident_twin(
                        entity,
                        [*ordinal, *count],
                        entities,
                        members,
                        tolerance,
                    ) =>
                {
                    reading = PieceReading::CoincidentCircleAssumed;
                    twin_circle_piece(&angles, *ordinal, *count, angular)
                }
                None => None,
            };
            let Some([start_angle, end_angle]) = piece else {
                return Ok(None);
            };
            pieces.push(PlanarSegment::Arc {
                center: center.get(),
                radius: *radius,
                start_angle,
                end_angle,
            });
            continue;
        }
        let Some(span) = CurvePieces::of(entity, nodes.points(), tolerance)
            .and_then(|pieces| pieces.numbered(*ordinal, *count))
        else {
            return Ok(None);
        };
        if let SketchGeometry::Curve(PlanarCurve::Arc { center, radius, .. }) = &entity.geometry {
            pieces.push(PlanarSegment::Arc {
                center: center.get(),
                radius: *radius,
                start_angle: span[0],
                end_angle: span[1],
            });
        } else {
            let Some(a) = sketch_geometry_point(&entity.geometry, span[0], ctx)? else {
                return Ok(None);
            };
            let Some(b) = sketch_geometry_point(&entity.geometry, span[1], ctx)? else {
                return Ok(None);
            };
            pieces.push(PlanarSegment::Line { start: a, end: b });
        }
    }
    Ok(Some((pieces, reading)))
}

#[cfg(test)]
mod tests;
