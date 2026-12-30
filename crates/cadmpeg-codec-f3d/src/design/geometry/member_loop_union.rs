// SPDX-License-Identifier: Apache-2.0
//! Preserve a complete exterior loop across subdivisions by other sketch curves.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    box_holds, curve_arrangement_faces, CodecError, DecodeContext, ExcludedIsland, Point2,
    ProfileBoundary, ProfileGeometryWork, SketchArrangementFace,
};
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::sketches::SketchGeometry;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::numeric::planar::boxes_overlap;
use std::borrow::Cow;
use std::collections::HashSet;

pub(super) fn validate_twin_circle_coincident(
    ring: &super::ArrangementRing,
    entities: &[crate::design::sketches::SketchEntity],
    members: &[(crate::design::sketches::SketchEntityUse, [u32; 2])],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    Ok(
        incidence::validate_twin_circle_coincident(ring, entities, members, tolerance, work, ctx)?
            .is_some(),
    )
}

mod incidence;

pub(in crate::design) fn first_region_pieces_lie_on_boundary(
    entities: &[crate::design::sketches::SketchEntity],
    first: &[(cadmpeg_ir::design::ids::SketchEntityId, [u32; 2])],
    boundary: &[crate::design::profiles::SketchProfileBoundaryUse],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let named = first.iter().map(|(id, _)| id).collect::<HashSet<_>>();
    let selected = entities
        .iter()
        .filter(|entity| named.contains(entity.id()))
        .cloned()
        .collect::<Vec<_>>();
    if selected.len() != named.len() {
        return Ok(false);
    }
    let members = first
        .iter()
        .map(|(id, fields)| {
            (
                crate::design::sketches::SketchEntityUse {
                    entity: id.clone(),
                    reversed: false,
                },
                *fields,
            )
        })
        .collect::<Vec<_>>();
    Ok(incidence::validate(
        &selected,
        &members,
        boundary,
        tolerance,
        work,
        ctx,
        incidence::BoundaryMatch::CoveredByBoundary,
    )?
    .is_some())
}

/// The faces inside `rings`, where only lines, arcs, and circles bound them.
/// In a sketch with a curve that is none of these, no point, and no
/// construction, they are searched among the curves near the rings. Such a
/// sketch gives none where a ring names such a curve, or where it holds text.
pub(in crate::design) fn resolve_rings(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    rings: &[Vec<(crate::design::sketches::SketchEntityUse, [u32; 2])>],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    assume_twin_circles: bool,
) -> Result<Option<Vec<crate::design::profiles::SketchProfileRegion>>, CodecError> {
    let resolve = |sketch: &_, entities: &_, work: &_| {
        faces_inside(
            sketch,
            entities,
            rings,
            tolerance,
            work,
            ctx,
            assume_twin_circles,
        )
    };
    if supports_entities(sketch, entities) {
        return resolve(sketch, entities, work);
    }
    let named = rings
        .iter()
        .flatten()
        .map(|(use_, _)| use_.entity.clone())
        .collect::<HashSet<_>>();
    let is_refused = |entity: &crate::design::sketches::SketchEntity| {
        !supports_entity(sketch, entity)
            && (named.contains(entity.id()) || matches!(&entity.geometry, SketchGeometry::Text(_)))
    };
    if entities.iter().any(is_refused) {
        return Ok(None);
    }
    let (sketch, entities) = match super::arrangement_focus(sketch, entities, &named, tolerance) {
        Some((sketch, entities)) => (Cow::Owned(sketch), Cow::Owned(entities)),
        None => (Cow::Borrowed(sketch), Cow::Borrowed(entities)),
    };
    // This search takes no work from the selections after it.
    let own_work = work.with_isolated_flags();
    let regions = resolve(&sketch, &entities, &own_work)?;
    work.note(own_work.notes.get());
    Ok(regions)
}

fn faces_inside(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    rings: &[Vec<(crate::design::sketches::SketchEntityUse, [u32; 2])>],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    assume_twin_circles: bool,
) -> Result<Option<Vec<crate::design::profiles::SketchProfileRegion>>, CodecError> {
    use crate::design::profiles::SketchProfileRegion;
    let mut assumed = false;
    if let [program] = rings {
        let resolved = resolve_program(
            sketch,
            entities,
            program,
            tolerance,
            work,
            ctx,
            assume_twin_circles,
        )?;
        return Ok(resolved.map(|(regions, reading, _)| {
            if reading == incidence::PieceReading::CoincidentCircleAssumed {
                work.note(ProfileNotes::COINCIDENT_CIRCLE_PIECE);
            }
            regions
        }));
    }
    let mut ring_faces = Vec::new();
    for program in rings {
        let named = program
            .iter()
            .map(|(use_, _)| &use_.entity)
            .collect::<HashSet<_>>();
        let selected = entities
            .iter()
            .filter(|entity| named.contains(entity.id()))
            .cloned()
            .collect::<Vec<_>>();
        let Some((regions, reading, faces)) = resolve_program(
            sketch,
            &selected,
            program,
            tolerance,
            work,
            ctx,
            assume_twin_circles,
        )?
        else {
            return Ok(None);
        };
        assumed |= reading == incidence::PieceReading::CoincidentCircleAssumed;
        if regions.len() != 1 || faces.len() != 1 {
            return Ok(None);
        }
        ring_faces.extend(faces);
    }
    let Some(loops) = ring_faces
        .iter()
        .map(|face| ProfileBoundary::new(face.pieces.clone(), tolerance))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let mut exteriors = Vec::new();
    for (index, outer) in ring_faces.iter().enumerate() {
        let others = || (0..ring_faces.len()).filter(move |other| *other != index);
        if !others().all(|other| box_holds(loops[index].bounds, loops[other].bounds, 0.0)) {
            continue;
        }
        for other in others() {
            if !charge_pair(work, &outer.polyline, &ring_faces[other].polyline, 2) {
                return Ok(None);
            }
        }
        if others().all(|other| loops[index].strictly_contains(&loops[other])) {
            exteriors.push(index);
        }
    }
    let [exterior] = exteriors.as_slice() else {
        return Ok(None);
    };
    let holes = ring_faces
        .iter()
        .zip(&loops)
        .enumerate()
        .filter(|(index, _)| index != exterior)
        .map(|(_, hole)| hole)
        .collect::<Vec<_>>();
    for (index, (left, left_loop)) in holes.iter().enumerate() {
        let Some(rest) = index
            .checked_add(1_usize)
            .and_then(|start| holes.get(start..))
        else {
            continue;
        };
        for (right, right_loop) in rest {
            if !boxes_overlap(left_loop.bounds, right_loop.bounds, 0.0) {
                continue;
            }
            if !charge_pair(work, &left.polyline, &right.polyline, 5) {
                return Ok(None);
            }
            if !left_loop.is_provably_disjoint(right_loop) {
                return Ok(None);
            }
        }
    }
    let hole_ids = rings
        .iter()
        .enumerate()
        .filter(|(index, _)| index != exterior)
        .flat_map(|(_, ring)| ring.iter().map(|(use_, _)| &use_.entity))
        .collect::<HashSet<_>>();
    let exterior_entities = entities
        .iter()
        .filter(|entity| !hole_ids.contains(entity.id()))
        .cloned()
        .collect::<Vec<_>>();
    let Some((mut regions, _, faces)) = resolve_program(
        sketch,
        &exterior_entities,
        &rings[*exterior],
        tolerance,
        work,
        ctx,
        assume_twin_circles,
    )?
    else {
        return Ok(None);
    };
    for (hole, hole_loop) in holes {
        let mut owners = Vec::new();
        for (index, region) in regions.iter().enumerate() {
            let SketchProfileRegion::Trimmed { outer_boundary, .. } = region else {
                return Ok(None);
            };
            let Some(face) = faces
                .iter()
                .find(|face| face.ring.boundary.as_slice() == outer_boundary.as_slice())
            else {
                return Ok(None);
            };
            if !face
                .polyline
                .len()
                .checked_mul(hole.polyline.len())
                .is_some_and(|cost| work.arrangement.charge_by(cost))
            {
                work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
                return Ok(None);
            }
            let Some(face_loop) = ProfileBoundary::new(face.pieces.clone(), tolerance) else {
                return Ok(None);
            };
            if face_loop.strictly_contains(hole_loop)
                && hole
                    .polyline
                    .iter()
                    .all(|point| face.holds(*point, tolerance) == Some(true))
            {
                owners.push(index);
            }
        }
        let [owner] = owners.as_slice() else {
            return Ok(None);
        };
        let SketchProfileRegion::Trimmed {
            hole_boundaries, ..
        } = &mut regions[*owner]
        else {
            return Ok(None);
        };
        let Ok(boundary) = hole.ring.boundary.clone().try_into() else {
            return Ok(None);
        };
        hole_boundaries.push(boundary);
    }
    if assumed {
        work.note(ProfileNotes::COINCIDENT_CIRCLE_PIECE);
    }
    Ok(Some(regions))
}

pub(in crate::design) fn resolve(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    program: &[(crate::design::sketches::SketchEntityUse, [u32; 2])],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<crate::design::profiles::SketchProfileRegion>>, CodecError> {
    if !supports_entities(sketch, entities) {
        return Ok(None);
    }
    let resolved = resolve_program(sketch, entities, program, tolerance, work, ctx, false)?;
    Ok(resolved.map(|(regions, _, _)| regions))
}

type ProgramResolution = (
    Vec<crate::design::profiles::SketchProfileRegion>,
    incidence::PieceReading,
    Vec<SketchArrangementFace>,
);

fn resolve_program(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    program: &[(crate::design::sketches::SketchEntityUse, [u32; 2])],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    assume_twin_circles: bool,
) -> Result<Option<ProgramResolution>, CodecError> {
    let unsupported = entities
        .iter()
        .filter(|entity| !supports_entity(sketch, entity))
        .map(crate::design::sketches::SketchEntity::id)
        .collect::<HashSet<_>>();
    let members = program
        .iter()
        .map(|(use_, _)| use_.clone())
        .collect::<Vec<_>>();
    let named = members
        .iter()
        .map(|use_| &use_.entity)
        .collect::<HashSet<_>>();
    let all_selected = named.len() == entities.len()
        && entities
            .iter()
            .all(|entity| entity.sketch == sketch.id && named.contains(entity.id()));
    let selected: Cow<'_, [crate::design::sketches::SketchEntity]> = if all_selected {
        Cow::Borrowed(entities)
    } else {
        let filtered = entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id && named.contains(entity.id()))
            .cloned()
            .collect::<Vec<_>>();
        if filtered.len() != named.len() {
            return Ok(None);
        }
        Cow::Owned(filtered)
    };
    let selected_faces = geometric!(curve_arrangement_faces(
        sketch, &selected, tolerance, work, ctx, true
    )?);
    let mut selection = None;
    for face in &selected_faces {
        let has_coincident = face.ring.shared_fragments() != 0;
        let exact_match = face.ring.has_curves(&members) && face.ring.matches_members(&members);
        let matched = exact_match
            || (has_coincident && face.ring.matches_counted_coincident_members(&members));
        if !matched
            || face.holes.as_ref().is_none_or(|holes| !holes.is_empty())
            || face.excluded_island != ExcludedIsland::Absent
        {
            continue;
        }
        let mut reading = if exact_match {
            incidence::validate(
                &selected,
                program,
                &face.ring.boundary,
                tolerance,
                work,
                ctx,
                incidence::BoundaryMatch::ExactEdge {
                    assume_twin_circles,
                },
            )?
        } else {
            None
        };
        if reading.is_none() && has_coincident {
            if super::counted_incidence::ring_holds(
                &face.ring,
                program,
                &selected,
                tolerance,
                work,
                ctx,
                super::counted_incidence::CircleSeams::Omit,
            )? {
                reading = Some(incidence::PieceReading::Stored);
            } else if assume_twin_circles {
                reading = incidence::validate_twin_circle_coincident(
                    &face.ring, &selected, program, tolerance, work, ctx,
                )?;
            }
        }
        let Some(reading) = reading else {
            continue;
        };
        if selection.replace((face, reading)).is_some() {
            return Ok(None);
        }
    }
    let (selection, reading) = geometric!(selection);
    let owned_faces = if all_selected {
        None
    } else {
        Some(geometric!(curve_arrangement_faces(
            sketch, entities, tolerance, work, ctx, true
        )?))
    };
    let faces = owned_faces.as_deref().unwrap_or(selected_faces.as_slice());
    let mut regions = Vec::new();
    for face in faces {
        if !boxes_overlap(face.bounds, selection.bounds, tolerance) {
            continue;
        }
        if face.excluded_island != ExcludedIsland::Absent {
            return Ok(None);
        }
        let Some(inside) = interior_side(face, selection, tolerance, work) else {
            return Ok(None);
        };
        if inside {
            if face.ring.curves().any(|id| unsupported.contains(id))
                || face.holes.as_ref().is_none_or(|holes| !holes.is_empty())
            {
                return Ok(None);
            }
            regions.push(geometric!(
                crate::design::profiles::SketchProfileRegion::trimmed(
                    face.ring.boundary.clone(),
                    Vec::new(),
                )
                .ok()
            ));
        }
    }
    let faces = owned_faces.unwrap_or(selected_faces);
    Ok((!regions.is_empty()).then_some((regions, reading, faces)))
}

fn charge_pair(
    work: &ProfileGeometryWork,
    left: &[Point2],
    right: &[Point2],
    passes: usize,
) -> bool {
    let charged = left
        .len()
        .checked_mul(right.len())
        .and_then(|cost| cost.checked_mul(passes))
        .is_some_and(|cost| work.arrangement.charge_by(cost));
    if !charged {
        work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
    }
    charged
}

fn supports_entities(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
) -> bool {
    entities
        .iter()
        .all(|entity| supports_entity(sketch, entity))
}

fn supports_entity(
    sketch: &crate::design::sketches::Sketch,
    entity: &crate::design::sketches::SketchEntity,
) -> bool {
    entity.sketch != sketch.id
        || entity.construction
        || matches!(
            &entity.geometry,
            SketchGeometry::Curve(
                PlanarCurve::Line { .. }
                    | PlanarCurve::Point(_)
                    | PlanarCurve::Arc { .. }
                    | PlanarCurve::Circle { .. }
            )
        )
}

pub(super) fn interior_side(
    face: &SketchArrangementFace,
    selection: &SketchArrangementFace,
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<bool> {
    let n = face.polyline.len();
    if n < 3 {
        return None;
    }
    for index in 0..n {
        if !face
            .pieces
            .len()
            .checked_add(selection.pieces.len())
            .is_some_and(|count| work.arrangement.charge_by(count))
        {
            work.note(ProfileNotes::ARRANGEMENT_SKIPPED);
            return None;
        }
        let (Some(next), Some(next2)) = (
            index.checked_add(1_usize).and_then(|i| i.checked_rem(n)),
            index.checked_add(2_usize).and_then(|i| i.checked_rem(n)),
        ) else {
            return None;
        };
        let (Some(&a), Some(&b), Some(&c)) = (
            face.polyline.get(index),
            face.polyline.get(next),
            face.polyline.get(next2),
        ) else {
            return None;
        };
        let point = Point2::new(
            a.u / 3.0 + b.u / 3.0 + c.u / 3.0,
            a.v / 3.0 + b.v / 3.0 + c.v / 3.0,
        );
        if point.u.is_finite() && point.v.is_finite() && face.holds(point, tolerance) == Some(true)
        {
            if let Some(side) = selection.holds(point, tolerance) {
                return Some(side);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
