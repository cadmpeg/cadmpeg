// SPDX-License-Identifier: Apache-2.0
//! Validate line and arc fragment ordinals against the participating curve graph.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::counted_incidence::fragments_cover_pieces;
use super::super::curve_pieces::{circle_angles, circle_pieces, numbered, CurvePieces};
use super::super::{
    boundary_use_carrier, curve_part, on_same_circle, point_distance, sketch_entity_endpoints,
    ArrangementCurveKind, CodecError, DecodeContext, Point2, ProfileGeometryWork,
};
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::profiles::SketchProfileBoundaryUse;
use crate::design::sketches::{SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::numeric::planar::same_circle;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use cadmpeg_ir::scalar::covers_full_turn;
use cadmpeg_ir::scalar::is_full_turn;

use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PieceReading {
    Stored,
    CoincidentCircleAssumed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BoundaryMatch {
    ExactEdge { assume_twin_circles: bool },
    CoveredByBoundary,
}

pub(super) fn validate(
    entities: &[SketchEntity],
    members: &[(SketchEntityUse, [u32; 2])],
    boundary: &[SketchProfileBoundaryUse],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    boundary_match: BoundaryMatch,
) -> Result<Option<PieceReading>, CodecError> {
    let assume_twin_circles = matches!(
        boundary_match,
        BoundaryMatch::ExactEdge {
            assume_twin_circles: true
        }
    );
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
    let Some(edges) = boundary
        .iter()
        .map(|use_| boundary_use_carrier(use_, entities, Some(work)))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let matched = match boundary_match {
        BoundaryMatch::ExactEdge { .. } => {
            pieces.iter().all(|piece| is_edge(piece, &edges, tolerance))
        }
        BoundaryMatch::CoveredByBoundary => pieces
            .iter()
            .all(|piece| piece.covered_by(&edges, tolerance)),
    };
    Ok(matched.then_some(reading))
}

/// Whether `piece` has the points of one edge, in either traversal direction.
/// A full-turn piece is an edge when the arc edges on its circle together make
/// one turn.
fn is_edge(piece: &PlanarSegment, edges: &[PlanarSegment], tolerance: f64) -> bool {
    use std::f64::consts::TAU;
    if let PlanarSegment::Arc {
        radius,
        start_angle,
        end_angle,
        ..
    } = piece
    {
        let angular = tolerance / radius.get();
        if covers_full_turn(end_angle - start_angle, angular) {
            let turn = edges
                .iter()
                .filter_map(|edge| match edge {
                    PlanarSegment::Arc {
                        start_angle: from,
                        end_angle: to,
                        ..
                    } if on_same_circle(piece, edge, tolerance) => Some((to - from).abs()),
                    _ => None,
                })
                .sum::<f64>();
            return is_full_turn(turn, angular);
        }
    }
    edges.iter().any(|edge| {
        piece.same_points(edge, |point, other| {
            point_distance(point, other) <= tolerance
        })
    })
}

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
    let offset = f64::rem_euclid(angle - PI, TAU);
    offset.min(TAU - offset) <= tolerance
}

fn twin_circle_piece(angles: &[f64], ordinal: u32, count: u32, tolerance: f64) -> Option<[f64; 2]> {
    let piece = twin_circle_piece_at_pi(angles, ordinal, count, tolerance)?;
    (!piece.iter().any(|end| angle_at_pi(*end, tolerance))).then_some(piece)
}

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
        if span <= tolerance || covers_full_turn(span, tolerance) {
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
    let Some(nodes) = charged_arrangement_nodes(
        entities,
        members.len(),
        ring.fragments.len(),
        tolerance,
        work,
        ctx,
    )?
    else {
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
        let Some(j_start) = i.checked_add(1_usize) else {
            continue;
        };
        for j in j_start..pending_pi.len() {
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
    let Some(fragments) = ring
        .fragments
        .iter()
        .map(|fragment| {
            let range = fragment.range?;
            let entity = entities
                .iter()
                .find(|entity| entity.id() == &fragment.curve.entity)?;
            Some((fragment, entity, range))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let covered = fragments_cover_pieces(
        &fragments,
        &resolved,
        tolerance,
        ctx,
        |piece| *piece,
        |fragment, (piece_entity, _)| {
            if fragment.coincident.is_empty() {
                fragment.curve.entity == *piece_entity.id()
            } else {
                fragment.names_entity(piece_entity.id())
            }
        },
        |_, _, _| Ok(false),
    )?;
    Ok(covered.then_some(PieceReading::CoincidentCircleAssumed))
}

fn charged_arrangement_nodes(
    entities: &[SketchEntity],
    members_len: usize,
    target_len: usize,
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<PointGrid<Point2, 2>>, CodecError> {
    if !entities
        .len()
        .checked_mul(entities.len())
        .and_then(|count| count.checked_add(members_len.checked_mul(target_len)?))
        .is_some_and(|count| work.arrangement.charge_by(count))
    {
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        return Ok(None);
    }
    arrangement_nodes(entities, tolerance, ctx)
}

fn arrangement_nodes(
    entities: &[SketchEntity],
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<PointGrid<Point2, 2>>, CodecError> {
    let mut ends = Vec::new();
    let mut curves = Vec::with_capacity(entities.len());
    for entity in entities {
        let Some(curve) = ArrangementCurveKind::of(entity) else {
            return Ok(None);
        };
        curves.push(curve);
        ends.extend(sketch_entity_endpoints(entity, ctx)?.into_iter().flatten());
    }
    let joints = PointGrid::<_, 2>::of(tolerance, ends.iter().copied()).joints();
    let firsts = ends
        .into_iter()
        .zip(joints)
        .enumerate()
        .filter(|(number, (_, joint))| number == joint)
        .map(|(_, (end, _))| end);
    let mut nodes = PointGrid::<_, 2>::of(tolerance, firsts);
    let mut met = Vec::new();
    for (index, left) in curves.iter().enumerate() {
        let Some(rest) = index
            .checked_add(1_usize)
            .and_then(|start| curves.get(start..))
        else {
            continue;
        };
        for right in rest {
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
                        }) if same_circle(
                            (center.get(), radius.get()),
                            (other_center.get(), other_radius.get()),
                            tolerance,
                        )
                    )
            })
    })
}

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
    let Some(nodes) =
        charged_arrangement_nodes(entities, members.len(), boundary_len, tolerance, work, ctx)?
    else {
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
            let Some(piece) = piece else {
                return Ok(None);
            };
            let Some(segment) = curve_part(&entity.geometry, piece) else {
                return Ok(None);
            };
            pieces.push(segment);
            continue;
        }
        let Some(span) = CurvePieces::of(entity, nodes.points(), tolerance)
            .and_then(|pieces| pieces.numbered(*ordinal, *count))
        else {
            return Ok(None);
        };
        let Some(segment) = curve_part(&entity.geometry, span) else {
            return Ok(None);
        };
        pieces.push(segment);
    }
    Ok(Some((pieces, reading)))
}

#[cfg(test)]
mod tests;
