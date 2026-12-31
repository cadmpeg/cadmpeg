// SPDX-License-Identifier: Apache-2.0
//! Divide whole-loop regions into the atomic regions of the sketch's loop
//! nesting.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    analytic_segment_intersections, certified_curve_pieces, certified_pieces_separated,
    nested_or_apart, padded_bounds, profile_boundaries, provably_disjoint, strict_nesting,
    CertifiedPiece, ProfileBoundary, ProfileGeometryWork,
};
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::{directed_angle_parameter, on_circle, PlanarSegment};
use cadmpeg_ir::numeric::planar::{boxes_overlap, line_projection_parameter};
use std::collections::HashSet;

#[derive(Debug, PartialEq)]
pub(in crate::design) enum LoopDivision {
    Divided(Vec<SketchProfileRegion>),
    Unchanged,
    Refused,
}

pub(in crate::design) fn atomic_loop_regions(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    regions: &[SketchProfileRegion],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> LoopDivision {
    if !regions
        .iter()
        .any(|region| matches!(region, SketchProfileRegion::Loops { .. }))
    {
        return LoopDivision::Unchanged;
    }
    let Some(boundaries) = profile_boundaries(sketch, entities, tolerance, work) else {
        return LoopDivision::Unchanged;
    };
    if boundaries.len() <= 1 {
        return LoopDivision::Unchanged;
    }
    if boundaries.iter().any(ProfileBoundary::meets_itself) {
        return LoopDivision::Refused;
    }
    let nesting = strict_nesting(&boundaries);
    let mut divided = false;
    let mut outers = Vec::new();
    let mut atomic = Vec::new();
    for region in regions {
        let SketchProfileRegion::Loops { loops } = region else {
            push_distinct(&mut atomic, region.clone());
            continue;
        };
        let Some(outer) = index(loops.outer(), boundaries.len()) else {
            return LoopDivision::Unchanged;
        };
        let mut holes = Vec::new();
        for hole in loops.holes() {
            let Some(hole) = index(*hole, boundaries.len()) else {
                return LoopDivision::Unchanged;
            };
            if !nesting.contains(outer, hole) {
                return LoopDivision::Unchanged;
            }
            holes.push(hole);
        }
        let related = (0..boundaries.len())
            .filter(|candidate| *candidate == outer || nesting.contains(outer, *candidate))
            .collect::<Vec<_>>();
        let covered = related
            .iter()
            .copied()
            .filter(|candidate| {
                !holes
                    .iter()
                    .any(|hole| candidate == hole || nesting.contains(*hole, *candidate))
            })
            .collect::<Vec<_>>();
        let atomic_region = covered == [outer] && {
            holes.sort_unstable();
            holes == nesting.inside(outer)
        };
        if atomic_region {
            push_distinct(&mut atomic, region.clone());
            continue;
        }
        let clear = |left, right| nested_or_apart(&nesting, &boundaries, left, right);
        let decided = (0..boundaries.len()).all(|other| other == outer || clear(outer, other))
            && related.iter().enumerate().all(|(position, left)| {
                position
                    .checked_add(1_usize)
                    .and_then(|start| related.get(start..))
                    .is_some_and(|rest| rest.iter().all(|right| clear(*left, *right)))
            });
        if !decided {
            return LoopDivision::Unchanged;
        }
        outers.push(outer);
        for face in covered {
            let Some(face_index) = u32::try_from(face).ok() else {
                return LoopDivision::Unchanged;
            };
            let mut children = Vec::new();
            for child in nesting.inside(face) {
                let Some(child) = u32::try_from(*child).ok() else {
                    return LoopDivision::Unchanged;
                };
                children.push(child);
            }
            let Some(face_region) = SketchProfileRegion::loops(face_index, children).ok() else {
                return LoopDivision::Unchanged;
            };
            push_distinct(&mut atomic, face_region);
        }
        divided = true;
    }
    if !divided {
        return LoopDivision::Unchanged;
    }
    let used: HashSet<_> = sketch
        .profiles
        .iter()
        .flatten()
        .map(|u| &u.entity)
        .collect();
    let unlooped: Vec<_> = work
        .sketch_members(sketch, entities)
        .into_iter()
        .filter(|e| {
            !e.construction
                && !used.contains(e.id())
                && matches!(
                    &e.geometry,
                    SketchGeometry::Curve(curve) if !matches!(curve, PlanarCurve::Point(_))
                )
        })
        .collect();
    let enters_outer = unlooped.iter().any(|e| {
        let overlapping: Vec<_> = match padded_bounds(&e.geometry, tolerance) {
            Some(bounds) => outers
                .iter()
                .copied()
                .filter(|&o| boxes_overlap(bounds, boundaries[o].bounds, tolerance))
                .collect(),
            None => outers.clone(),
        };
        if overlapping.is_empty() {
            return false;
        }
        let Some(pieces) = certified_curve_pieces(&e.geometry, None, tolerance, work) else {
            return true;
        };
        overlapping.into_iter().any(|o| {
            pieces
                .iter()
                .any(|piece| piece_enters_boundary(piece, &boundaries[o]))
        }) && !stands_alone(e, &pieces, &unlooped, &boundaries, tolerance, work)
    });
    if enters_outer {
        LoopDivision::Refused
    } else {
        LoopDivision::Divided(atomic)
    }
}

/// Whether `curve` is one open line or arc that provably meets no loop and no
/// other curve of `unlooped`, so it bounds no region.
fn stands_alone(
    curve: &SketchEntity,
    pieces: &[CertifiedPiece],
    unlooped: &[&SketchEntity],
    boundaries: &[ProfileBoundary],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> bool {
    let ([CertifiedPiece::Exact(segment)], Some(bounds)) =
        (pieces, padded_bounds(&curve.geometry, tolerance))
    else {
        return false;
    };
    let (start, end) = segment.ends();
    (end.u - start.u).hypot(end.v - start.v) > tolerance
        && boundaries
            .iter()
            .all(|boundary| certified_pieces_separated(pieces, &boundary.pieces, tolerance))
        && unlooped
            .iter()
            .filter(|other| other.id() != curve.id())
            .all(|other| {
                padded_bounds(&other.geometry, tolerance)
                    .is_some_and(|other| !boxes_overlap(bounds, other, tolerance))
                    || certified_curve_pieces(&other.geometry, None, tolerance, work)
                        .is_some_and(|other| certified_pieces_separated(pieces, &other, tolerance))
            })
}

const MIN_INTERIOR_SPAN_PARAM: f64 = 1.0e-12;

fn piece_enters_boundary(piece: &CertifiedPiece, boundary: &ProfileBoundary) -> bool {
    if certified_pieces_separated(
        std::slice::from_ref(piece),
        &boundary.pieces,
        boundary.tolerance,
    ) {
        return boundary.contains_point(piece.start()) == Some(true);
    }
    let CertifiedPiece::Exact(segment) = piece else {
        return true;
    };
    let mut cuts = vec![0.0_f64, 1.0_f64];
    for other in &boundary.pieces {
        let CertifiedPiece::Exact(other_seg) = other else {
            return true;
        };
        let Some(hits) = analytic_segment_intersections(segment, other_seg) else {
            return true;
        };
        for point in hits.into_iter().flatten() {
            if let Some(t) = segment_parameter(segment, point) {
                cuts.push(t);
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.windows(2).any(|pair| {
        if pair[1] - pair[0] <= MIN_INTERIOR_SPAN_PARAM {
            return false;
        }
        let mid = 0.5 * (pair[0] + pair[1]);
        segment_point_at(segment, mid).is_none_or(|pt| boundary.contains_point(pt) == Some(true))
    })
}

fn segment_parameter(segment: &PlanarSegment, point: Point2) -> Option<f64> {
    match segment {
        PlanarSegment::Line { start, end } => {
            let t = line_projection_parameter(*start, *end, point)?.get();
            (0.0..=1.0).contains(&t).then_some(t)
        }
        PlanarSegment::Arc {
            center,
            start_angle,
            end_angle,
            ..
        } => {
            let angle = (point.v - center.v).atan2(point.u - center.u);
            directed_angle_parameter(angle, *start_angle, *end_angle)
        }
    }
}

fn segment_point_at(segment: &PlanarSegment, t: f64) -> Option<Point2> {
    match segment {
        PlanarSegment::Line { start, end } => {
            let point = Point2::new(
                start.u + t * (end.u - start.u),
                start.v + t * (end.v - start.v),
            );
            point.is_finite().then_some(point)
        }
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let point = on_circle(
                *center,
                radius.get(),
                start_angle + t * (end_angle - start_angle),
            );
            point.is_finite().then_some(point)
        }
    }
}

/// Whether every two of `loops`, closed loops of lines and arcs on one plane,
/// provably lie apart: they do not meet, and neither is inside the other. One
/// arc alone is a full circle.
pub(in crate::design) fn loops_lie_apart(loops: Vec<Vec<PlanarSegment>>, tolerance: f64) -> bool {
    loops
        .into_iter()
        .map(|segments| ProfileBoundary::of_segments(segments, tolerance))
        .collect::<Option<Vec<_>>>()
        .is_some_and(|boundaries| provably_disjoint(&boundaries))
}

fn index(profile: u32, len: usize) -> Option<usize> {
    usize::try_from(profile).ok().filter(|index| *index < len)
}

/// Arrange one multi-curve `outer` loop with the circle loops `cyl_loops`:
/// circles strictly inside `outer` become its holes, and if a circle strictly
/// contains `outer` then that circle becomes the exterior with `outer` as its
/// hole.
pub(in crate::design) fn region_with_cylinder_loops(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    outer: u32,
    cyl_loops: &[u32],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<SketchProfileRegion> {
    let boundaries = profile_boundaries(sketch, entities, tolerance, work)?;
    let nesting = strict_nesting(&boundaries);
    let outer_idx = index(outer, boundaries.len())?;
    let direct_children = nesting.inside(outer_idx);
    let mut holes = Vec::new();
    let mut enclosing = Vec::new();
    for &cyl in cyl_loops {
        if cyl == outer {
            continue;
        }
        let cyl_idx = index(cyl, boundaries.len())?;
        if direct_children.contains(&cyl_idx) {
            holes.push(cyl);
        } else if nesting.contains(cyl_idx, outer_idx) {
            enclosing.push(cyl_idx);
        }
    }
    if let Some(&ext_idx) = enclosing.iter().find(|&&cand| {
        !enclosing
            .iter()
            .any(|&other| other != cand && nesting.contains(cand, other))
    }) {
        if enclosing.len() == 1
            || enclosing
                .iter()
                .all(|&other| other == ext_idx || nesting.contains(other, ext_idx))
        {
            let ext = u32::try_from(ext_idx).ok()?;
            return SketchProfileRegion::loops(ext, vec![outer]).ok();
        }
    }
    (!holes.is_empty())
        .then(|| SketchProfileRegion::loops(outer, holes).ok())
        .flatten()
}

fn push_distinct(regions: &mut Vec<SketchProfileRegion>, region: SketchProfileRegion) {
    if !regions.contains(&region) {
        regions.push(region);
    }
}

#[cfg(test)]
mod tests;
