// SPDX-License-Identifier: Apache-2.0
//! State a whole Sketch loop whose curves run past their crossings by the
//! pieces between them.

use super::ScopedExtrudeProfileResolution;
use crate::design::geometry::{analytic_segment_intersections, atomic_sketch_regions};
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity};
use cadmpeg_core::CodecError;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;

/// `profile` with each crossing loop trimmed. `None` when no loop is.
pub(super) fn trimmed(
    profile: &PlanarProfileRef,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let mut regions = match profile {
        PlanarProfileRef::SketchRegions {
            sketch: id,
            regions,
        } if *id == sketch.id => regions.as_slice().to_vec(),
        PlanarProfileRef::SketchProfiles {
            sketch: id,
            profiles,
        } if *id == sketch.id => {
            let [index] = profiles.as_slice() else {
                return Ok(None);
            };
            SketchProfileRegion::loops(*index, Vec::new())
                .into_iter()
                .collect()
        }
        _ => return Ok(None),
    };
    let mut any = false;
    for region in &mut regions {
        if let Some(trimmed) = trimmed_loop(region, sketch, resolution)? {
            *region = trimmed;
            any = true;
        }
    }
    if !any {
        return Ok(None);
    }
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok())
}

/// The only area of a loop without holes that every curve of the loop bounds,
/// when curves of the loop cross each other away from their ends.
fn trimmed_loop(
    region: &SketchProfileRegion,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<SketchProfileRegion>, CodecError> {
    let SketchProfileRegion::Loops { loops } = region else {
        return Ok(None);
    };
    let uses = usize::try_from(loops.outer())
        .ok()
        .and_then(|index| sketch.profiles.get(index))
        .filter(|_| loops.holes().is_empty());
    let Some(uses) = uses else {
        return Ok(None);
    };
    let curves = uses
        .iter()
        .map(|use_| {
            resolution
                .profile_work
                .find_entity(resolution.entities, &use_.entity)
        })
        .collect::<Option<Vec<_>>>();
    let Some(curves) = curves else {
        return Ok(None);
    };
    let segments = curves
        .iter()
        .map(|curve| curve.geometry.segment())
        .collect::<Option<Vec<_>>>();
    if !segments.is_some_and(|segments| cross(&segments, resolution.linear_tolerance)) {
        return Ok(None);
    }
    let own = curves.into_iter().cloned().collect::<Vec<SketchEntity>>();
    let Some(faces) = atomic_sketch_regions(
        sketch,
        &own,
        resolution.linear_tolerance,
        resolution.profile_work,
        resolution.ctx,
    )?
    else {
        return Ok(None);
    };
    // Rounding at a tangent joint can look like a crossing, but it makes no
    // second face.
    if faces.len() < 2 {
        return Ok(None);
    }
    let mut around = faces.iter().filter(|face| {
        uses.iter()
            .all(|use_| face.boundary.iter().any(|part| part.entity == use_.entity))
    });
    let (Some(face), None) = (around.next(), around.next()) else {
        return Ok(None);
    };
    if face.encloses_island() || face.island_absence_assumed {
        return Ok(None);
    }
    Ok(SketchProfileRegion::trimmed(face.boundary.clone(), Vec::new()).ok())
}

/// Whether two of `segments` cross away from the ends of both.
fn cross(segments: &[PlanarSegment], tolerance: f64) -> bool {
    segments.iter().enumerate().any(|(index, left)| {
        segments[..index].iter().any(|right| {
            let [(a, b), (c, d)] = [left.ends(), right.ends()];
            analytic_segment_intersections(left, right)
                .into_iter()
                .flatten()
                .flatten()
                .any(|point| {
                    [a, b, c, d]
                        .iter()
                        .all(|end| (point.u - end.u).hypot(point.v - end.v) > tolerance)
                })
        })
    })
}
