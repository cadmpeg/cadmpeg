// SPDX-License-Identifier: Apache-2.0
//! Divide whole-loop regions into the atomic regions of the sketch's loop
//! nesting.

use super::{
    certified_curve_pieces, nested_or_apart, padded_bounds, profile_boundaries, provably_disjoint,
    strict_nesting, ProfileBoundary, ProfileGeometryWork,
};
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::SketchGeometry;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::numeric::planar::boxes_overlap;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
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
                related[position + 1..]
                    .iter()
                    .all(|right| clear(*left, *right))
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
    let enters_outer = entities
        .iter()
        .filter(|e| {
            e.sketch == sketch.id
                && !e.construction
                && !used.contains(e.id())
                && matches!(
                    &e.geometry,
                    SketchGeometry::Curve(curve) if !matches!(curve, PlanarCurve::Point(_))
                )
        })
        .any(|e| {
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
                pieces.iter().any(|p| {
                    p.samples()
                        .into_iter()
                        .any(|pt| boundaries[o].contains_point(pt) == Some(true))
                })
            })
        });
    if enters_outer {
        LoopDivision::Refused
    } else {
        LoopDivision::Divided(atomic)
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
