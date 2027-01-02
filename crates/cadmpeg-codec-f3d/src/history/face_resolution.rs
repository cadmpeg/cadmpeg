// SPDX-License-Identifier: Apache-2.0
//! Draft, pattern, split, thread, and legacy face resolution.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::body_closures::stable_ref;
use super::brep_source::{
    active_brep_face_matches_source, entity_in_brep_source, historical_brep_source,
};
use super::face_boundaries::face_boundary_contexts_for_slots;
use super::topology_cache::TopologyQueryCache;
use super::{EPS_HISTORY_CYCLIC_POINT_SUBSEQUENCE_E12, EPS_HISTORY_SURFACE_RADIUS_E9};
use crate::design::decode::own_reference::precedes_closing_table;
use cadmpeg_f3d_native::history_records::body_index::CompleteBodyIndex;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistory};
use std::collections::{BTreeSet, HashSet};
use std::hash::BuildHasher;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum DraftSurfaceGeometry {
    Plane {
        origin: cadmpeg_ir::math::Point3,
        normal: cadmpeg_ir::math::Vector3,
    },
    Cylinder {
        origin: cadmpeg_ir::math::Point3,
        axis: cadmpeg_ir::math::Vector3,
        radius: f64,
    },
    Axis {
        origin: cadmpeg_ir::math::Point3,
        direction: cadmpeg_ir::math::Vector3,
        radius: Option<f64>,
    },
}

pub(super) fn draft_surface_geometry_in(
    state: &super::state_index::StateIndex,
    topology: &cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
    face: i64,
) -> Option<DraftSurfaceGeometry> {
    let carrier = state.face_surfaces(topology).sole(face)?.carrier;
    if let Some(plane) = state.surface_planes(topology).first(carrier) {
        return Some(DraftSurfaceGeometry::Plane {
            origin: plane.origin,
            normal: plane.normal,
        });
    }
    if let Some(cylinder) = state.surface_cylinders(topology).first(carrier) {
        return Some(DraftSurfaceGeometry::Cylinder {
            origin: cylinder.origin,
            axis: cylinder.axis,
            radius: cylinder.radius,
        });
    }
    state
        .surface_axes(topology)
        .first(carrier)
        .map(|axis| DraftSurfaceGeometry::Axis {
            origin: axis.origin,
            direction: axis.direction,
            radius: state
                .surface_radii(topology)
                .first(carrier)
                .map(|radius| radius.radius),
        })
}

pub(super) fn draft_surface_geometry(
    topology: &cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
    face: i64,
) -> Option<DraftSurfaceGeometry> {
    let carrier = super::topology_rows::surface_of_face(topology, face)?;
    if let Some(plane) = topology
        .surface_planes
        .iter()
        .find(|surface| surface.surface == carrier)
    {
        return Some(DraftSurfaceGeometry::Plane {
            origin: plane.origin,
            normal: plane.normal,
        });
    }
    if let Some(cylinder) = topology
        .surface_cylinders
        .iter()
        .find(|surface| surface.surface == carrier)
    {
        return Some(DraftSurfaceGeometry::Cylinder {
            origin: cylinder.origin,
            axis: cylinder.axis,
            radius: cylinder.radius,
        });
    }
    topology
        .surface_axes
        .iter()
        .find(|surface| surface.surface == carrier)
        .map(|axis| DraftSurfaceGeometry::Axis {
            origin: axis.origin,
            direction: axis.direction,
            radius: topology
                .surface_radii
                .iter()
                .find(|radius| radius.surface == carrier)
                .map(|radius| radius.radius),
        })
}

/// Whether `face` lies on a plane before and after a transition, and the plane
/// turns. A face beside a drafted face keeps its plane while its edges move.
pub(super) fn plane_turns(
    preceding: &AsmHistoricalTopology,
    result: &AsmHistoricalTopology,
    face: i64,
) -> bool {
    let normal = |topology: &AsmHistoricalTopology| match draft_surface_geometry(topology, face) {
        Some(DraftSurfaceGeometry::Plane { normal, .. }) => {
            cadmpeg_ir::scalar::UnitVector3::normalized(normal)
        }
        _ => None,
    };
    normal(preceding)
        .zip(normal(result))
        .is_some_and(|(before, after)| {
            cadmpeg_ir::topology::parallel::directions(
                before,
                after,
                super::EPS_HISTORY_PARALLEL_DIRECTIONS_E7,
            )
            .is_none()
        })
}

pub(super) fn resolve_draft_face_by_surface_transition(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    preceding: &cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
    result: &cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
    withdrawn: &[i64],
) -> Option<i64> {
    if operand.recipe_kind
        != cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
        || !matches!(
            crate::design::decode::operands::face_recipe_program_kind(&operand.recipe_program),
            Some(crate::design::decode::operands::FaceRecipeProgramKind::Counted { .. })
        )
        || operand.recipe_nodes.is_empty()
    {
        return None;
    }
    let mut candidate_slots = FastSet::default();
    for face in operand
        .candidate_faces
        .iter()
        .filter_map(|face| stable_ref(face.as_str()))
    {
        candidate_slots.insert(face);
    }
    if candidate_slots.is_empty() {
        return None;
    }
    let mut alternate_slots = BTreeSet::new();
    for face in operand
        .recipe_references
        .iter()
        .flat_map(|reference| &reference.alternate_selector_faces)
        .filter_map(|face| stable_ref(face.as_str()))
        .filter(|face| candidate_slots.contains(face))
    {
        alternate_slots.insert(face);
    }
    let mut exact_slots = BTreeSet::new();
    for face in operand
        .recipe_references
        .iter()
        .flat_map(|reference| &reference.candidate_faces)
        .filter_map(|face| stable_ref(face.as_str()))
        .filter(|face| candidate_slots.contains(face))
    {
        exact_slots.insert(face);
    }
    let has_alternates = !alternate_slots.is_empty();
    let candidates = if has_alternates {
        alternate_slots
    } else {
        exact_slots
    };
    if candidates.is_empty() {
        return None;
    }
    if !has_alternates {
        let mut faces = candidates.iter();
        let face = faces.next().copied()?;
        if faces.next().is_some() {
            return None;
        }
        return (preceding.faces.contains(&face)
            && result.faces.contains(&face)
            && !withdrawn.contains(&face))
        .then_some(face);
    }
    let mut changed = None;
    let preceding_state = super::state_index::StateIndex::standalone();
    let result_state = super::state_index::StateIndex::standalone();
    let preceding_faces = preceding_state.faces(preceding);
    let result_faces = result_state.faces(result);
    for face in candidates
        .into_iter()
        .filter(|face| preceding_faces.contains(*face) && result_faces.contains(*face))
        .filter(|face| {
            draft_surface_geometry_in(&preceding_state, preceding, *face)
                .zip(draft_surface_geometry_in(&result_state, result, *face))
                .is_some_and(|(before, after)| before != after)
        })
    {
        if changed.replace(face).is_some() {
            return None;
        }
    }
    changed.filter(|face| !withdrawn.contains(face))
}

fn surface_radius_tolerance(scale: f64) -> f64 {
    EPS_HISTORY_SURFACE_RADIUS_E9 * (1.0 + scale.abs())
}

fn same_surface_radius(expected: f64, radius: f64) -> bool {
    (expected - radius).abs() <= surface_radius_tolerance(expected.abs().max(radius.abs()))
}

pub(super) fn resolve_pattern_face_by_surface_radius<S: BuildHasher>(
    candidates: &[cadmpeg_ir::ids::FaceId],
    preceding: &cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
    result: &cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
    changed_faces: &HashSet<i64, S>,
) -> Option<i64> {
    let mut candidate_faces = FastSet::default();
    for face in candidates
        .iter()
        .filter_map(|face| stable_ref(face.as_str()))
    {
        candidate_faces.insert(face);
    }
    if candidate_faces.is_empty() {
        return None;
    }
    let mut result_radius: Option<f64> = None;
    let mut bound_candidates = FastSet::default();
    for binding in result
        .face_surfaces
        .iter()
        .filter(|binding| candidate_faces.contains(&binding.entity))
    {
        if !bound_candidates.insert(binding.entity) {
            return None;
        }
        let mut radii = result
            .surface_radii
            .iter()
            .filter(|radius| radius.surface == binding.carrier);
        let radius = radii.next().map(|radius| radius.radius)?;
        if radii.next().is_some() || !radius.is_finite() || radius <= 0.0 {
            return None;
        }
        match result_radius {
            None => result_radius = Some(radius),
            Some(expected) if same_surface_radius(expected, radius) => {}
            Some(_) => return None,
        }
    }
    if bound_candidates != candidate_faces {
        return None;
    }
    let result_radius = result_radius?;
    let mut matches = preceding
        .face_surfaces
        .iter()
        .filter(|binding| changed_faces.contains(&binding.entity))
        .filter_map(|binding| {
            let mut radii = preceding
                .surface_radii
                .iter()
                .filter(|radius| radius.surface == binding.carrier);
            let radius = radii.next()?;
            (radii.next().is_none()
                && radius.radius.is_finite()
                && radius.radius > 0.0
                && same_surface_radius(result_radius, radius.radius))
            .then_some(binding.entity)
        });
    let face = matches.next()?;
    matches.next().is_none().then_some(face)
}

pub(super) fn resolve_split_tool_face(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    topology: &cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
) -> Option<i64> {
    if operand.group_record_index().is_some()
        || operand.group_member_ordinal().is_some()
        || operand.scope_reference_ordinal != 1
        || operand.recipe_kind != cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::Face
        || operand.recipe_program != [0, -1]
    {
        return None;
    }
    let [reference] = operand.recipe_references.as_slice() else {
        return None;
    };
    let candidates = super::selection::faces_in_topology(&reference.candidate_faces, topology);
    let [face] = candidates.as_slice() else {
        return None;
    };
    stable_ref(face.as_str())
}

use crate::design::face_resolve::effective_faces;

pub(super) fn resolve_thread_face_by_transition<S: BuildHasher>(
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    candidates: &[cadmpeg_ir::ids::FaceId],
    history: &AsmHistory,
    topology: &AsmHistoricalTopology,
    changed_faces: &HashSet<i64, S>,
) -> Option<(i64, bool)> {
    let construction = scope.thread_construction()?;
    let source = historical_brep_source(&history.id)?;
    let mut source_candidates = candidates
        .iter()
        .filter(|face| active_brep_face_matches_source(face, source));
    source_candidates.next()?;
    if source_candidates.next().is_some() {
        return None;
    }
    let minimum_radius = construction.diameters.minor() * 5.0;
    let maximum_radius = construction.diameters.major() * 5.0;
    if !minimum_radius.is_finite() || !maximum_radius.is_finite() {
        return None;
    }
    let tolerance = surface_radius_tolerance(maximum_radius);
    let cylinders = topology
        .faces
        .iter()
        .copied()
        .filter(|face| changed_faces.contains(face))
        .filter_map(|face| {
            let carrier = super::topology_rows::surface_of_face(topology, face)?;
            let mut cylinders = topology
                .surface_cylinders
                .iter()
                .filter(|cylinder| cylinder.surface == carrier);
            let cylinder = cylinders.next()?;
            cylinders
                .next()
                .is_none()
                .then_some((face, cylinder.radius))
        })
        .filter(|(_, radius)| radius + tolerance >= minimum_radius)
        .collect::<Vec<_>>();
    let sole = |admitted: Vec<i64>| {
        let face = *admitted.first()?;
        admitted
            .iter()
            .all(|candidate| *candidate == face)
            .then_some(face)
    };
    let within = cylinders
        .iter()
        .filter(|(_, radius)| *radius <= maximum_radius + tolerance)
        .map(|(face, _)| *face)
        .collect::<Vec<_>>();
    if !within.is_empty() {
        return sole(within).map(|face| (face, false));
    }
    if construction.external() != Some(true) {
        return None;
    }
    sole(cylinders.iter().map(|(face, _)| *face).collect()).map(|face| (face, true))
}

pub(super) fn grouped_reference_face_candidate<S: BuildHasher>(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    changed_faces: &HashSet<i64, S>,
) -> Option<cadmpeg_ir::ids::FaceId> {
    if operand.recipe_kind
        != cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
        || !crate::design::decode::dimension_frames::is_grouped_recipe_reference_frame(
            &operand.recipe_prefix_bytes,
        )
        || precedes_closing_table(&operand.recipe_prefix_bytes)
    {
        return None;
    }
    let mut candidates = operand
        .recipe_references
        .iter()
        .map(|reference| reference.design_reference)
        .filter(|reference| {
            topology.faces.contains(reference) && changed_faces.contains(reference)
        });
    let face = candidates.next()?;
    candidates
        .all(|candidate| candidate == face)
        .then(|| cadmpeg_f3d_native::ids::brep_face_id(face))
}

pub(super) fn resolve_bounded_face_recipe_target<'a>(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    preceding: &'a cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
    result: &'a cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
    inserted_bodies: &[i64],
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Result<Option<i64>, cadmpeg_core::CodecError> {
    let Some(crate::design::decode::operands::FaceRecipeProgramKind::Counted { header_value }) =
        crate::design::decode::operands::face_recipe_program_kind(&operand.recipe_program)
    else {
        return Ok(None);
    };
    if operand.recipe_nodes.len() != header_value
        || !operand.recipe_nodes.iter().all(
            cadmpeg_f3d_native::records::topology::face::DesignFaceRecipeNode::has_two_side_clauses,
        )
    {
        return Ok(None);
    }
    let Some(ordinals) = cadmpeg_f3d_native::records::topology::face::prefix_operand_ordinals(
        &operand.recipe_references,
    ) else {
        return Ok(None);
    };
    let first_clause_len = ordinals.iter().take_while(|ordinal| **ordinal == 0).count();
    if first_clause_len == 0 {
        return Ok(None);
    }
    let first_clause = &operand.recipe_references[..first_clause_len];
    let topology_faces = cadmpeg_f3d_native::history_records::FamilySlots::new(&preceding.faces);
    let mut target_candidates = BTreeSet::new();
    for face in first_clause
        .first()
        .into_iter()
        .flat_map(effective_faces)
        .filter_map(|face| stable_ref(face.as_str()))
        .filter(|face| topology_faces.contains(*face))
    {
        target_candidates.insert(face);
    }
    for reference in first_clause.iter().skip(1) {
        let mut candidates = FastSet::default();
        for face in effective_faces(reference)
            .iter()
            .filter_map(|face| stable_ref(face.as_str()))
            .filter(|face| topology_faces.contains(*face))
        {
            candidates.insert(face);
        }
        target_candidates.retain(|face| candidates.contains(face));
    }
    let mut construction_faces = Vec::new();
    let result_bodies = CompleteBodyIndex::new(result);
    for body in inserted_bodies {
        if let Some([face]) = result_bodies
            .relation_faces(
                cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind::Body,
                *body,
            )
            .as_deref()
        {
            construction_faces.push(*face);
        }
    }
    if construction_faces.is_empty() {
        return Ok(None);
    }
    let mut face_loop_positions = |face,
                                   topology|
     -> Result<
        Option<(usize, Vec<cadmpeg_ir::math::Point3>)>,
        cadmpeg_core::CodecError,
    > {
        let contexts = face_boundary_contexts_for_slots(&[face], topology, topology_queries);
        let [context] = contexts.as_slice() else {
            return Ok(None);
        };
        let [loop_] = context.loops.as_slice() else {
            return Ok(None);
        };
        let cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalLoopBoundary::Positions(
            rows,
        ) = &loop_.boundary
        else {
            return Ok(None);
        };
        if rows.is_empty() {
            return Ok(None);
        }
        let positions = rows.iter().map(|row| row.position).collect::<Vec<_>>();
        Ok(Some((rows.len(), positions)))
    };
    let mut matches = Vec::new();
    for candidate in target_candidates {
        let Some((edge_count, candidate_points)) = face_loop_positions(candidate, preceding)?
        else {
            continue;
        };
        if edge_count != header_value {
            continue;
        }
        let mut matched = false;
        for face in &construction_faces {
            if let Some((construction_edge_count, construction_points)) =
                face_loop_positions(*face, result)?
            {
                if construction_edge_count >= edge_count
                    && cyclic_point_subsequence(&candidate_points, &construction_points)
                {
                    matched = true;
                    break;
                }
            }
        }
        if matched {
            matches.push(candidate);
        }
    }
    matches.sort_unstable_by(Ord::cmp);
    matches.dedup();
    let [face] = matches.as_slice() else {
        return Ok(None);
    };
    Ok(Some(*face))
}

pub(super) fn cyclic_point_subsequence(
    candidate: &[cadmpeg_ir::math::Point3],
    construction: &[cadmpeg_ir::math::Point3],
) -> bool {
    let coincident = |left: &cadmpeg_ir::math::Point3, right: &cadmpeg_ir::math::Point3| {
        let dx = left.x - right.x;
        let dy = left.y - right.y;
        let dz = left.z - right.z;
        dx.mul_add(dx, dy.mul_add(dy, dz * dz)) <= EPS_HISTORY_CYCLIC_POINT_SUBSEQUENCE_E12
    };
    let matches_orientation = |reverse: bool| {
        let first = if reverse {
            candidate.last()
        } else {
            candidate.first()
        };
        let Some(first) = first else {
            return false;
        };
        construction.iter().enumerate().any(|(start, point)| {
            if !coincident(first, point) {
                return false;
            }
            let mut next = construction
                .iter()
                .cycle()
                .skip(start)
                .skip(1)
                .take(construction.len());
            let mut step =
                |target: &cadmpeg_ir::math::Point3| next.any(|point| coincident(target, point));
            if reverse {
                candidate.iter().rev().skip(1).all(&mut step)
            } else {
                candidate.iter().skip(1).all(&mut step)
            }
        })
    };
    if candidate.is_empty() || candidate.len() > construction.len() {
        return false;
    }
    matches_orientation(false) || matches_orientation(true)
}

#[derive(Debug, PartialEq)]
pub(super) enum LegacyFaceResolution {
    Historical(i64),
    Active(cadmpeg_ir::ids::FaceId),
}

pub(super) fn select_legacy_extrude_face_candidate<S: BuildHasher>(
    mut candidates: Vec<cadmpeg_ir::ids::FaceId>,
    topology: &AsmHistoricalTopology,
    changed_faces: &HashSet<i64, S>,
    history_source: Option<&str>,
) -> Option<LegacyFaceResolution> {
    for changed_only in [true, false] {
        let mut faces = candidates.iter().filter(|face| {
            stable_ref(face.as_str()).is_some_and(|slot| {
                topology.faces.contains(&slot) && (!changed_only || changed_faces.contains(&slot))
            })
        });
        let face = faces.next();
        if faces.next().is_none() {
            let Some(face) = face else {
                continue;
            };
            if let Some(slot) = stable_ref(face.as_str()) {
                return Some(LegacyFaceResolution::Historical(slot));
            }
        }
    }
    if let Some(source) = history_source {
        let unique_index = {
            let mut matches = candidates
                .iter()
                .enumerate()
                .filter(|(_, face)| entity_in_brep_source(face.as_str(), source));
            let first = matches.next().map(|(index, _)| index);
            first.filter(|_| matches.next().is_none())
        };
        if let Some(index) = unique_index {
            return Some(LegacyFaceResolution::Active(candidates.swap_remove(index)));
        }
    }
    if candidates.len() == 1 {
        candidates.pop().map(LegacyFaceResolution::Active)
    } else {
        None
    }
}

pub(super) fn resolve_direct_face_recipe_clauses<S: BuildHasher>(
    references: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
    topology: &cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
    changed_faces: &HashSet<i64, S>,
) -> Vec<i64> {
    let mut clauses = Vec::<(
        u64,
        u64,
        Vec<&cadmpeg_f3d_native::records::dimensions::DesignRecipeReference>,
    )>::new();
    for reference in references {
        let key = (reference.selector_offset, reference.token_offset);
        if let Some((_, _, references)) = clauses
            .iter_mut()
            .find(|(selector, token, _)| (*selector, *token) == key)
        {
            references.push(reference);
        } else {
            let grouped = vec![reference];
            clauses.push((key.0, key.1, grouped));
        }
    }
    let topology_faces = cadmpeg_f3d_native::history_records::FamilySlots::new(&topology.faces);
    let mut resolved = Vec::new();
    for (_, _, references) in clauses {
        let mut intersection = None::<FastSet<i64>>;
        for reference in references {
            let candidates = effective_faces(reference);
            let mut eligible = FastSet::default();
            for face in candidates
                .iter()
                .filter_map(|face| stable_ref(face.as_str()))
                .filter(|face| topology_faces.contains(*face) && changed_faces.contains(face))
            {
                eligible.insert(face);
            }
            let candidates = eligible;
            if candidates.is_empty() {
                return Vec::new();
            }
            intersection = Some(match intersection {
                None => candidates,
                Some(mut intersection) => {
                    intersection.retain(|face| candidates.contains(face));
                    intersection
                }
            });
        }
        let Some(intersection) = intersection else {
            return Vec::new();
        };
        let mut candidates = intersection.into_iter();
        let Some(face) = candidates.next() else {
            return Vec::new();
        };
        if candidates.next().is_some() {
            return Vec::new();
        }
        if !resolved.contains(&face) {
            resolved.push(face);
        }
    }
    resolved
}

pub(crate) fn datum_referenced_faces<'a>(
    program: &[i32],
    candidates: &'a [cadmpeg_ir::ids::FaceId],
    unreferenced: &[cadmpeg_ir::ids::FaceId],
    alternate: &[cadmpeg_ir::ids::FaceId],
    past: &'a [cadmpeg_ir::ids::FaceId],
) -> Option<Vec<(i64, &'a str)>> {
    if program != [0, -1] || !alternate.is_empty() {
        return None;
    }
    let faces = candidates
        .iter()
        .filter(|face| !unreferenced.contains(face))
        .chain(past)
        .map(|face| Some((stable_ref(face.as_str())?, face.as_str())))
        .collect::<Option<BTreeSet<_>>>()?;
    (!faces.is_empty()).then(|| faces.into_iter().collect())
}
