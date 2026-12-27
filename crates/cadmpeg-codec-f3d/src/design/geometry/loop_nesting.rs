// SPDX-License-Identifier: Apache-2.0
//! Divide whole-loop regions into the atomic regions of the sketch's loop
//! nesting.

use super::{
    nested_or_apart, profile_boundaries, provably_disjoint, strict_nesting, ProfileBoundary,
    ProfileGeometryWork,
};
use crate::design::profiles::SketchProfileRegion;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;

pub(in crate::design) fn atomic_loop_regions(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    regions: &[SketchProfileRegion],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<SketchProfileRegion>> {
    if !regions
        .iter()
        .any(|region| matches!(region, SketchProfileRegion::Loops { .. }))
    {
        return None;
    }
    let boundaries = profile_boundaries(sketch, entities, tolerance, work)?;
    let nesting = strict_nesting(&boundaries);
    let mut divided = false;
    let mut atomic = Vec::new();
    for region in regions {
        let SketchProfileRegion::Loops { loops } = region else {
            push_distinct(&mut atomic, region.clone());
            continue;
        };
        let outer = index(loops.outer(), boundaries.len())?;
        let mut holes = Vec::new();
        for hole in loops.holes() {
            let hole = index(*hole, boundaries.len())?;
            if !nesting.contains(outer, hole) {
                return None;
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
            return None;
        }
        for face in covered {
            let face_index = u32::try_from(face).ok()?;
            let mut children = Vec::new();
            for child in nesting.inside(face) {
                let child = u32::try_from(*child).ok()?;
                children.push(child);
            }
            let face_region = SketchProfileRegion::loops(face_index, children).ok()?;
            push_distinct(&mut atomic, face_region);
        }
        divided = true;
    }
    divided.then_some(atomic)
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

fn push_distinct(regions: &mut Vec<SketchProfileRegion>, region: SketchProfileRegion) {
    if !regions.contains(&region) {
        regions.push(region);
    }
}

#[cfg(test)]
mod tests;
