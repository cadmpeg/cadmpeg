// SPDX-License-Identifier: Apache-2.0
//! Divide whole-loop regions into the atomic regions of the sketch's loop
//! nesting.

use super::{
    nested_or_apart, profile_boundary, strict_nesting, CodecError, DecodeContext, ProfileBoundary,
    ProfileEntities, ProfileGeometryWork,
};
use crate::design::profiles::SketchProfileRegion;
use cadmpeg_ir::math::planar::segment::PlanarSegment;

/// The atomic whole-loop regions that cover `regions`, when a region holds a
/// sketch loop that its hole list does not account for.
///
/// An atomic region is a loop minus the loops directly inside it. A
/// whole-loop region covers each loop that is its exterior loop or lies
/// inside it, except a hole loop and the loops inside a hole loop. Every hole
/// lies inside its exterior loop, and every two loops that a divided region
/// relates lie one inside the other or apart. `None` when every region is
/// already atomic or when the loop boundaries do not decide the division.
pub(in crate::design) fn atomic_loop_regions(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    regions: &[SketchProfileRegion],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<SketchProfileRegion>>, CodecError> {
    if !regions
        .iter()
        .any(|region| matches!(region, SketchProfileRegion::Loops { .. }))
    {
        return Ok(None);
    }
    let mut boundaries = Vec::new();
    let sources = ProfileEntities::new(entities);
    for profile in &sketch.profiles {
        let Some(boundary) = profile_boundary(profile, &sources, tolerance, work, ctx)? else {
            return Ok(None);
        };
        boundaries.push(boundary);
    }
    let nesting = strict_nesting(&boundaries);
    let mut divided = false;
    let mut atomic = Vec::new();
    for region in regions {
        let SketchProfileRegion::Loops { loops } = region else {
            push_distinct(&mut atomic, region.clone());
            continue;
        };
        let Some(outer) = index(loops.outer(), boundaries.len()) else {
            return Ok(None);
        };
        let mut holes = Vec::new();
        for hole in loops.holes() {
            let Some(hole) = index(*hole, boundaries.len()) else {
                return Ok(None);
            };
            if !nesting.contains(outer, hole) {
                return Ok(None);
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
            return Ok(None);
        }
        for face in covered {
            let Ok(face_index) = u32::try_from(face) else {
                return Ok(None);
            };
            let mut children = Vec::new();
            for child in nesting.inside(face) {
                let Ok(child) = u32::try_from(*child) else {
                    return Ok(None);
                };
                children.push(child);
            }
            let Ok(face_region) = SketchProfileRegion::loops(face_index, children) else {
                return Ok(None);
            };
            push_distinct(&mut atomic, face_region);
        }
        divided = true;
    }
    Ok(divided.then_some(atomic))
}

/// Whether every two of `loops`, closed loops of lines and arcs on one plane,
/// provably lie apart: they do not meet, and neither is inside the other. One
/// arc alone is a full circle.
pub(in crate::design) fn loops_lie_apart(loops: Vec<Vec<PlanarSegment>>) -> bool {
    let boundaries = loops
        .into_iter()
        .map(|segments| match segments.as_slice() {
            [PlanarSegment::Arc { center, radius, .. }] => ProfileBoundary::Circle {
                center: *center,
                radius: *radius,
            },
            _ => ProfileBoundary::CircularArcLoop(segments),
        })
        .collect::<Vec<_>>();
    boundaries.iter().enumerate().all(|(index, left)| {
        boundaries[index + 1..]
            .iter()
            .all(|right| left.is_provably_disjoint(right))
    })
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
