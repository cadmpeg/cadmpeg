// SPDX-License-Identifier: Apache-2.0
//! Resolve face-selection operands and extrude start planes.

use crate::design::dimensions::sketch_normal_sign;
use crate::design::parameters::design_angle_unit;
use crate::design::profiles::PlanarProfileRef;
use crate::ids::native_stream;
use crate::records::{
    feature::{
        extrude::{DesignExtrudeExtent, DesignExtrudePrologue},
        scope::DesignParameterScope,
    },
    parameters::DesignParameter,
    sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity},
    sketch_placement::DesignSketchPlacement,
    topology::{
        body_recipe::DesignBodyRecipeOperand, construction::DesignConstructionOperandGroup,
        extrude_selection::DesignOperandRole, face::DesignFaceOperand,
    },
};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::{HashMap, HashSet};

/// The faces that a feature input selects.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FaceSelection {
    /// Faces of the decoded topology, with the native selection.
    Resolved {
        faces: Vec<cadmpeg_ir::ids::FaceId>,
        native: String,
    },
    /// Distinct faces of the feature's input topology, with the native
    /// selection.
    Historical {
        state: cadmpeg_ir::ids::FeatureInputTopologyId,
        faces: Vec<cadmpeg_ir::ids::HistoricalFaceId>,
        native: String,
    },
    /// The faces of the input topology that history proves for part of the
    /// native selection, and the native members that it does not prove.
    HistoricalPartial {
        state: cadmpeg_ir::ids::FeatureInputTopologyId,
        faces: Vec<cadmpeg_ir::ids::HistoricalFaceId>,
        unresolved: Vec<String>,
        native: String,
    },
    /// The native selection only.
    Native(String),
}

impl FaceSelection {
    /// Nonempty distinct `faces` of `state`, or `None`.
    pub(crate) fn historical(
        state: cadmpeg_ir::ids::FeatureInputTopologyId,
        faces: Vec<cadmpeg_ir::ids::HistoricalFaceId>,
        native: String,
    ) -> Option<Self> {
        (!faces.is_empty() && distinct(&faces) && !native.trim().is_empty()).then_some(
            Self::Historical {
                state,
                faces,
                native,
            },
        )
    }

    /// Distinct `faces` of `state` and nonempty, nonblank, distinct
    /// `unresolved` members, or `None`.
    pub(crate) fn historical_partial(
        state: cadmpeg_ir::ids::FeatureInputTopologyId,
        faces: Vec<cadmpeg_ir::ids::HistoricalFaceId>,
        unresolved: Vec<String>,
        native: String,
    ) -> Option<Self> {
        (distinct(&faces)
            && !unresolved.is_empty()
            && unresolved.iter().all(|member| !member.trim().is_empty())
            && distinct(&unresolved)
            && !native.trim().is_empty())
        .then_some(Self::HistoricalPartial {
            state,
            faces,
            unresolved,
            native,
        })
    }
}

fn distinct<T: Eq + std::hash::Hash>(members: &[T]) -> bool {
    let mut seen = HashSet::with_capacity(members.len());
    members.iter().all(|member| seen.insert(member))
}

const EPS_FACE_RESOLVE_SKETCH_CURVE_IS_SPATIAL_E9: f64 = 1.0e-9;

fn face_slot_id(slot: i64) -> Result<cadmpeg_ir::ids::FaceId, CodecError> {
    cadmpeg_ir::ids::FaceId::try_from(format!("f3d:brep:entity#{slot}"))
        .map_err(CodecError::malformed)
}

/// Admit the legacy reference-aware face-target frame that omits its zero
/// `Side1Offset` owner and parameter.
pub(crate) fn extrude_omits_zero_side_one_offset(
    scope: &DesignParameterScope,
    prologue: &DesignExtrudePrologue,
    side_one_offset_count: usize,
) -> bool {
    side_one_offset_count == 0
        && ((scope.class_tag.as_str() == "330"
            && scope.paired_class_tag.as_str() == "258"
            && scope.frame_length() == 476)
            || (scope.class_tag.as_str() == "375"
                && scope.paired_class_tag.as_str() == "260"
                && matches!(scope.frame_length(), 477 | 481))
            || (scope.class_tag.as_str() == "335"
                && scope.paired_class_tag.as_str() == "266"
                && scope.frame_length() == 513)
            || (scope.class_tag.as_str() == "404"
                && scope.paired_class_tag.as_str() == "262"
                && scope.frame_length() == 535))
        && matches!(
            prologue,
            DesignExtrudePrologue::ReferenceAware {
                extent: DesignExtrudeExtent::OneSidedToFace,
                ..
            }
        )
}

pub(super) fn resolved_face_group(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
) -> Result<Option<FaceSelection>, CodecError> {
    let Some(stream) = native_stream(&group.id) else {
        return Ok(None);
    };
    let mut faces = Vec::new();
    for record_index in group.members().iter().map(|member| &member.value) {
        let mut matches = operands.iter().filter(|operand| {
            native_stream(&operand.id) == Some(stream)
                && operand.scope_record_index == group.scope_record_index
                && operand.record_index() == *record_index
        });
        let Some(operand) = matches.next() else {
            return Ok(None);
        };
        if matches.next().is_some() {
            return Ok(None);
        }
        if operand.resolved_active_face.is_none()
            && operand.resolved_face_slots.is_empty()
            && operand.alternate_selector_candidate_faces.is_empty()
            && (!operand.preceding_candidate_faces.is_empty()
                || !operand.changed_candidate_faces.is_empty()
                || !operand.historical_support_contexts.is_empty())
        {
            return Ok(None);
        }
        let Some(operand_faces) = resolved_face_operand(operand)? else {
            return Ok(None);
        };
        for face in operand_faces {
            if !faces.contains(&face) {
                faces.push(face);
            }
        }
    }
    if faces.is_empty() {
        return Ok(None);
    }
    let native = group.id.clone();
    Ok(Some(FaceSelection::Resolved { faces, native }))
}

/// The state and the faces of it that the body recipes of `group` select.
pub(crate) fn body_recipe_faces(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    operands: &[DesignBodyRecipeOperand],
) -> Option<(i64, Vec<i64>)> {
    if group.scope_record_index != scope.record_index
        || group.extrude_role().is_some()
        || group.members().is_empty()
    {
        return None;
    }
    let stream = native_stream(&group.id)?;
    if native_stream(&scope.id) != Some(stream) {
        return None;
    }
    let mut faces = Vec::new();
    let mut state_id = None;
    let mut member_records = HashSet::new();
    for (ordinal, record_index) in group
        .members()
        .iter()
        .map(|member| &member.value)
        .enumerate()
    {
        if !member_records.insert(*record_index) {
            return None;
        }
        let ordinal = u32::try_from(ordinal).ok()?;
        let mut matches = operands.iter().filter(|operand| {
            native_stream(&operand.id) == Some(stream)
                && operand.scope_record_index == group.scope_record_index
                && operand.owner.group() == Some((group.record_index, ordinal))
                && operand.record_index() == *record_index
        });
        let operand = matches.next()?;
        if matches.next().is_some()
            || operand.references().is_empty()
            || operand.resolved_body_slot.is_none()
            || operand.resolved_body_face_slots.is_empty()
        {
            return None;
        }
        let operand_state_id = operand.resolved_body_state_id?;
        match state_id {
            None => state_id = Some(operand_state_id),
            Some(expected) if expected == operand_state_id => {}
            Some(_) => return None,
        }
        for face in &operand.resolved_body_face_slots {
            if !faces.contains(face) {
                faces.push(*face);
            }
        }
    }
    Some((state_id?, faces))
}

/// The preceding state of `scope` and the faces of it that the operands of
/// `group` select.
pub(crate) fn group_faces(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
) -> Option<(i64, Vec<i64>)> {
    let slots = historical_face_group_slots(group, operands, FaceGroupMembers::Resolved)?;
    Some((scope.previous_history_state_id()?, slots))
}

/// Return the top-level profile groups of one Extrude operand hierarchy.
///
/// A profile group named by another profile group's member table is a child
/// selection, not an additional profile consumed by the Extrude. The complete
/// hierarchy must be acyclic, and each child can have exactly one parent.
pub(crate) fn extrude_profile_group_roots<'a>(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    groups: &'a [DesignConstructionOperandGroup],
) -> Result<Option<Vec<&'a DesignConstructionOperandGroup>>, CodecError> {
    use crate::records::topology::extrude_selection::DesignExtrudeOperandRole;

    let Some(stream) = native_stream(&scope.id) else {
        return Ok(None);
    };
    let mut profile_groups = Vec::new();
    for group in groups.iter().filter(|group| {
        native_stream(&group.id) == Some(stream)
            && group.scope_record_index == scope.record_index
            && group.extrude_role() == Some(DesignExtrudeOperandRole::Profile)
    }) {
        profile_groups.push(group);
    }
    profile_groups.sort_by(|left, right| {
        left.scope_reference_ordinal
            .cmp(&right.scope_reference_ordinal)
    });
    if profile_groups.windows(2).any(|groups| {
        groups[0].scope_reference_ordinal == groups[1].scope_reference_ordinal
            || groups[0].record_index == groups[1].record_index
    }) {
        return Ok(None);
    }

    let mut groups_by_record = HashMap::new();
    for group in &profile_groups {
        // discarded-value: duplicate record indices are rejected by the length check below.
        let _ = groups_by_record.insert(group.record_index, *group);
    }
    if groups_by_record.len() != profile_groups.len() {
        return Ok(None);
    }
    let mut parent_by_child = HashMap::new();
    for parent in &profile_groups {
        for member in parent.members().iter().map(|member| &member.value) {
            let Some(child) = groups_by_record.get(member) else {
                continue;
            };
            if child.scope_reference_ordinal <= parent.scope_reference_ordinal {
                return Ok(None);
            }
            if parent_by_child
                .insert(child.record_index, parent.record_index)
                .is_some()
            {
                return Ok(None);
            }
        }
    }
    let mut roots = Vec::new();
    for group in profile_groups
        .iter()
        .copied()
        .filter(|group| !parent_by_child.contains_key(&group.record_index))
    {
        roots.push(group);
    }
    if !profile_groups.is_empty() && roots.is_empty() {
        return Ok(None);
    }

    let mut visited = HashSet::new();
    for root in &roots {
        if !visit_extrude_profile_group(ctx, root, &groups_by_record, &mut visited)? {
            return Ok(None);
        }
    }
    if visited.len() != profile_groups.len() {
        return Ok(None);
    }
    Ok(Some(roots))
}

fn visit_extrude_profile_group(
    ctx: &DecodeContext<'_>,
    group: &DesignConstructionOperandGroup,
    groups_by_record: &HashMap<u32, &DesignConstructionOperandGroup>,
    visited: &mut HashSet<u32>,
) -> Result<bool, CodecError> {
    let _depth = Some((ctx.enter_nested("f3d Extrude profile hierarchy"))?);
    if !visited.insert(group.record_index) {
        return Ok(false);
    }
    for member in group.members().iter().map(|member| &member.value) {
        if let Some(child) = groups_by_record.get(member) {
            if !visit_extrude_profile_group(ctx, child, groups_by_record, visited)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Resolve each member of an Extrude profile group to one exact leaf operand.
///
/// Direct members name face operands. A member can instead name a child
/// profile group when that complete child hierarchy contains exactly one leaf
/// operand. This preserves the parent member cardinality used by historical
/// selection proofs.
pub(crate) fn extrude_profile_group_operand_indices(
    ctx: &DecodeContext<'_>,
    root: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignFaceOperand],
) -> Result<Option<Vec<usize>>, CodecError> {
    use crate::records::topology::extrude_selection::DesignExtrudeOperandRole;

    let Some(stream) = native_stream(&root.id) else {
        return Ok(None);
    };
    let mut profile_groups = Vec::new();
    for group in groups.iter().filter(|group| {
        native_stream(&group.id) == Some(stream)
            && group.scope_record_index == root.scope_record_index
            && group.extrude_role() == Some(DesignExtrudeOperandRole::Profile)
    }) {
        profile_groups.push(group);
    }
    let mut groups_by_record = HashMap::new();
    for group in &profile_groups {
        // discarded-value: duplicate record indices are rejected by the length check below.
        let _ = groups_by_record.insert(group.record_index, *group);
    }
    if groups_by_record.len() != profile_groups.len()
        || groups_by_record.get(&root.record_index).copied() != Some(root)
    {
        return Ok(None);
    }

    let mut visited_groups = HashSet::new();
    collect_extrude_profile_group_operands(
        ctx,
        root,
        stream,
        &groups_by_record,
        operands,
        &mut visited_groups,
    )
}

fn collect_extrude_profile_group_operands(
    ctx: &DecodeContext<'_>,
    group: &DesignConstructionOperandGroup,
    stream: &str,
    groups_by_record: &HashMap<u32, &DesignConstructionOperandGroup>,
    operands: &[DesignFaceOperand],
    visited_groups: &mut HashSet<u32>,
) -> Result<Option<Vec<usize>>, CodecError> {
    let _depth = Some((ctx.enter_nested("f3d Extrude leaf hierarchy"))?);
    if group.members().is_empty() || !visited_groups.insert(group.record_index) {
        return Ok(None);
    }
    let mut indices = Vec::new();
    for (ordinal, record_index) in group
        .members()
        .iter()
        .map(|member| &member.value)
        .enumerate()
    {
        let Some(ordinal) = u32::try_from(ordinal).ok() else {
            return Ok(None);
        };
        let mut direct = operands
            .iter()
            .enumerate()
            .filter(|(_, operand)| {
                native_stream(&operand.id) == Some(stream)
                    && operand.scope_record_index == group.scope_record_index
                    && operand.group_record_index() == Some(group.record_index)
                    && operand.group_member_ordinal() == Some(ordinal)
                    && operand.record_index() == *record_index
            })
            .map(|(index, _)| index);
        let first = direct.next();
        let second = direct.next();
        let child = groups_by_record.get(record_index).copied();
        let index = match ((first, second), child) {
            ((Some(index), None), None) => index,
            ((None, None), Some(child))
                if child.scope_reference_ordinal > group.scope_reference_ordinal =>
            {
                let child_indices = collect_extrude_profile_group_operands(
                    ctx,
                    child,
                    stream,
                    groups_by_record,
                    operands,
                    visited_groups,
                )?;
                let Some(child_indices) = child_indices else {
                    return Ok(None);
                };
                let [index] = child_indices.as_slice() else {
                    return Ok(None);
                };
                *index
            }
            _ => return Ok(None),
        };
        if indices.contains(&index) {
            return Ok(None);
        }
        indices.push(index);
    }
    Ok(Some(indices))
}

/// Whether every root member is one exact paired-reference face subgroup.
pub(crate) fn is_paired_extrude_profile_aggregate(
    root: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignFaceOperand],
) -> bool {
    use crate::records::{
        recipes::ConstructionRecipeKind, topology::extrude_selection::DesignExtrudeOperandRole,
    };

    let Some(stream) = native_stream(&root.id) else {
        return false;
    };
    !root.members().is_empty()
        && root
            .members()
            .iter()
            .map(|member| &member.value)
            .all(|record_index| {
                let mut children = groups.iter().filter(|group| {
                    native_stream(&group.id) == Some(stream)
                        && group.scope_record_index == root.scope_record_index
                        && group.record_index == *record_index
                        && group.scope_reference_ordinal > root.scope_reference_ordinal
                        && group.extrude_role() == Some(DesignExtrudeOperandRole::Profile)
                });
                let Some(child) = children.next() else {
                    return false;
                };
                if children.next().is_some() {
                    return false;
                }
                let [crate::records::identity::Located {
                    value: operand_record_index,
                    ..
                }] = child.members()
                else {
                    return false;
                };
                let mut leaves =
                    operands.iter().filter(|operand| {
                        native_stream(&operand.id) == Some(stream)
                    && operand.scope_record_index == root.scope_record_index
                    && operand.group_record_index() == Some(child.record_index)
                    && operand.group_member_ordinal() == Some(0)
                    && operand.record_index() == *operand_record_index
                    && operand.recipe_kind == ConstructionRecipeKind::BoundedFace
                    && crate::design::decode::dimension_frames::is_paired_recipe_reference_frame(
                        &operand.recipe_prefix_bytes,
                    )
                    });
                matches!((leaves.next(), leaves.next()), (Some(_), None))
            })
}

/// Resolve one top-level Extrude profile group through its exact leaf operands.
///
/// A complete active bounded-face lane is represented directly when the
/// operand has no historical lane. Otherwise the selected faces must be
/// proven in the consuming feature's preceding topology.
pub(crate) fn resolved_extrude_profile_face_group(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    root: &DesignConstructionOperandGroup,
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignFaceOperand],
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(indices) = extrude_profile_group_operand_indices(ctx, root, groups, operands)? else {
        return Ok(None);
    };
    if let Some(faces) = resolved_extrude_profile_active_faces(&indices, operands) {
        return Ok(Some(PlanarProfileRef::Faces(faces)));
    }
    let mut faces = Vec::new();
    for index in indices {
        let Some(operand) = operands.get(index) else {
            return Ok(None);
        };
        let slots = &operand.resolved_face_slots;
        if slots.is_empty() {
            return Ok(None);
        }
        for slot in slots {
            if !faces.contains(slot) {
                faces.push(*slot);
            }
        }
    }
    Ok(scope.previous_history_state_id().and_then(|state| {
        PlanarProfileRef::historical_faces(state, faces, vec![root.id.clone()]).ok()
    }))
}

fn resolved_extrude_profile_active_faces(
    indices: &[usize],
    operands: &[DesignFaceOperand],
) -> Option<Vec<cadmpeg_ir::ids::FaceId>> {
    let mut faces = Vec::new();
    for index in indices {
        let operand = operands.get(*index)?;
        if operand.recipe_kind != crate::records::recipes::ConstructionRecipeKind::BoundedFace
            || operand.candidate_faces.is_empty()
            || !operand.unreferenced_candidate_faces.is_empty()
            || !operand.alternate_selector_candidate_faces.is_empty()
            || !operand.preceding_candidate_faces.is_empty()
            || !operand.changed_candidate_faces.is_empty()
            || !operand.historical_support_contexts.is_empty()
            || !operand.resolved_face_slots.is_empty()
            || operand.resolved_active_face.is_some()
        {
            return None;
        }
        let Some(crate::design::decode::operands::FaceRecipeProgramKind::Counted { header_value }) =
            crate::design::decode::operands::face_recipe_program_kind(&operand.recipe_program)
        else {
            return None;
        };
        if operand.recipe_nodes.len() != header_value {
            return None;
        }
        for face in &operand.candidate_faces {
            if !faces.contains(face) {
                faces.push(face.clone());
            }
        }
    }
    (!faces.is_empty()).then_some(faces)
}

pub(crate) fn resolved_historical_face_group(
    scope: &DesignParameterScope,
    previous_state_id: Option<i64>,
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
) -> Option<FaceSelection> {
    let faces = historical_face_group_slots(group, operands, FaceGroupMembers::Resolved)?;
    let previous_state_id = previous_state_id?;
    historical_face_selection_in_state(scope, group, previous_state_id, faces)
}

fn historical_face_selection_in_state(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    previous_state_id: i64,
    faces: Vec<i64>,
) -> Option<FaceSelection> {
    let native = group.id.clone();
    historical_face_selection_with_native(scope, previous_state_id, faces, native)
}

pub(crate) fn historical_face_selection_with_native(
    scope: &DesignParameterScope,
    previous_state_id: i64,
    faces: Vec<i64>,
    native: String,
) -> Option<FaceSelection> {
    if faces.is_empty() {
        return None;
    }
    let feature = crate::record_ids::neutral_feature_id(scope);
    let prefix = crate::ids::feature_input_prefix(&feature, previous_state_id);
    let mut historical_faces = Vec::new();
    for face in faces {
        let id = crate::ids::history_input_face_id(&prefix, face);
        historical_faces.push(id);
    }
    let fallback_native = native.clone();
    Some(
        FaceSelection::historical(
            crate::ids::feature_input_topology_id(&feature, previous_state_id),
            historical_faces,
            native,
        )
        .unwrap_or(FaceSelection::Native(fallback_native)),
    )
}

/// Resolve `SplitFace` target groups whose bounded-face member run can include
/// complete nested support recipes without their own active candidate lanes.
/// A nested support recipe contributes only when history proves its preceding
/// face slots. An unresolved support recipe remains a context member. Every
/// other member must prove its preceding face slots, and at least one member
/// must contribute a face.
pub(super) fn resolved_historical_split_face_target_group(
    scope: &DesignParameterScope,
    previous_state_id: Option<i64>,
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
) -> Option<FaceSelection> {
    if scope.kind() != crate::records::feature::scope::DesignFeatureKind::SplitFace
        || group.role() != DesignOperandRole::ROLE_0X10
    {
        return None;
    }
    let faces = historical_face_group_slots(group, operands, FaceGroupMembers::SplitFaceContext)?;
    let previous_state_id = previous_state_id?;
    historical_face_selection_in_state(scope, group, previous_state_id, faces)
}

/// Resolve a `SplitFace` target from the operation transition when the member
/// recipes do not provide a complete per-member proof.
///
/// A `SplitFace` transition keeps each selected input face at the same stable
/// slot and marks it `updated`. The target group is complete only when that
/// updated-face set has the same cardinality as the group, every updated slot
/// is present in at least one member's preceding candidate lane, and all
/// members have a nonempty preceding lane. Members with no updated candidate
/// are context records and do not add a target face.
pub(crate) fn resolved_historical_split_face_target_group_with_updated_faces(
    scope: &DesignParameterScope,
    previous_state_id: Option<i64>,
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
    updated_face_slots: &[i64],
) -> Option<FaceSelection> {
    if scope.kind() != crate::records::feature::scope::DesignFeatureKind::SplitFace
        || group.role() != DesignOperandRole::ROLE_0X10
    {
        return None;
    }
    if let Some(selection) =
        resolved_historical_split_face_target_group(scope, previous_state_id, group, operands)
    {
        return Some(selection);
    }
    let faces = split_face_updated_target_slots(scope, group, operands, updated_face_slots)?;
    let previous_state_id = previous_state_id?;
    if faces.is_empty() {
        return None;
    }
    let feature = crate::record_ids::neutral_feature_id(scope);
    let prefix = crate::ids::feature_input_prefix(&feature, previous_state_id);
    let mut historical_faces = Vec::new();
    for face in faces {
        historical_faces.push(crate::ids::history_input_face_id(&prefix, face));
    }
    let native = group.id.clone();
    let fallback_native = native.clone();
    Some(
        FaceSelection::historical(
            crate::ids::feature_input_topology_id(&feature, previous_state_id),
            historical_faces,
            native,
        )
        .unwrap_or(FaceSelection::Native(fallback_native)),
    )
}

fn split_face_updated_target_slots(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
    updated_face_slots: &[i64],
) -> Option<Vec<i64>> {
    if scope.kind() != crate::records::feature::scope::DesignFeatureKind::SplitFace
        || group.role() != DesignOperandRole::ROLE_0X10
        || updated_face_slots.is_empty()
        || updated_face_slots.len() != group.members().len()
    {
        return None;
    }
    let mut updated = HashSet::new();
    for slot in updated_face_slots {
        updated.insert(*slot);
    }
    if updated.len() != updated_face_slots.len() {
        return None;
    }
    let stream = native_stream(&group.id)?;
    let mut represented = HashSet::new();
    let mut faces = Vec::new();
    for (ordinal, record_index) in group
        .members()
        .iter()
        .map(|member| &member.value)
        .enumerate()
    {
        let ordinal = u32::try_from(ordinal).ok()?;
        let mut matches = operands.iter().filter(|operand| {
            native_stream(&operand.id) == Some(stream)
                && operand.scope_record_index == group.scope_record_index
                && operand.group_record_index() == Some(group.record_index)
                && operand.group_member_ordinal() == Some(ordinal)
                && operand.record_index() == *record_index
                && operand.recipe_kind
                    == crate::records::recipes::ConstructionRecipeKind::BoundedFace
        });
        let operand = matches.next()?;
        if matches.next().is_some() || operand.preceding_candidate_faces.is_empty() {
            return None;
        }
        for face in &operand.preceding_candidate_faces {
            let slot = face
                .as_str()
                .rsplit_once('#')
                .and_then(|(_, slot)| slot.parse().ok())?;
            if updated.contains(&slot) && represented.insert(slot) {
                faces.push(slot);
            }
        }
    }
    (represented == updated).then_some(faces)
}

#[derive(Clone, Copy)]
pub(crate) enum FaceGroupMembers {
    Resolved,
    SplitFaceContext,
}

pub(crate) fn historical_face_group_slots(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
    members: FaceGroupMembers,
) -> Option<Vec<i64>> {
    let stream = native_stream(&group.id)?;
    let mut faces = Vec::new();
    let mut contributing_members = 0;
    for (ordinal, record_index) in group
        .members()
        .iter()
        .map(|member| &member.value)
        .enumerate()
    {
        let ordinal = u32::try_from(ordinal).ok()?;
        let mut matches = operands.iter().filter(|operand| {
            native_stream(&operand.id) == Some(stream)
                && operand.scope_record_index == group.scope_record_index
                && operand.group_record_index() == Some(group.record_index)
                && operand.group_member_ordinal() == Some(ordinal)
                && operand.record_index() == *record_index
        });
        let operand = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let mut candidate_slots = None;
        if operand.resolved_face_slots.is_empty() {
            if matches!(members, FaceGroupMembers::SplitFaceContext) {
                if let Some(slots) = split_face_complete_candidate_slots(operand) {
                    candidate_slots = Some(slots);
                } else if is_split_face_context_member(operand) {
                    continue;
                } else {
                    return None;
                }
            } else {
                return None;
            }
        }
        let member_slots = candidate_slots
            .as_deref()
            .unwrap_or(&operand.resolved_face_slots);
        contributing_members += 1;
        for face in member_slots {
            if !faces.contains(face) {
                faces.push(*face);
            }
        }
    }
    (contributing_members > 0 && !faces.is_empty()).then_some(faces)
}

fn split_face_complete_candidate_slots(operand: &DesignFaceOperand) -> Option<Vec<i64>> {
    complete_counted_face_recipe(operand)?;
    let faces = if let Some(face) = &operand.resolved_active_face {
        std::slice::from_ref(face)
    } else {
        let candidates = face_operand_candidates(operand);
        if operand.alternate_selector_candidate_faces.is_empty()
            && operand.unreferenced_candidate_faces.is_empty()
            && candidates.len() != 1
        {
            return None;
        }
        candidates
    };
    let mut slots = Vec::new();
    for face in faces {
        let slot = face
            .as_str()
            .rsplit_once('#')
            .and_then(|(_, slot)| slot.parse::<i64>().ok())?;
        slots.push(slot);
    }
    let mut preceding = HashSet::new();
    for face in &operand.preceding_candidate_faces {
        if let Some(slot) = face
            .as_str()
            .rsplit_once('#')
            .and_then(|(_, slot)| slot.parse::<i64>().ok())
        {
            preceding.insert(slot);
        }
    }
    (!slots.is_empty() && slots.iter().all(|slot| preceding.contains(slot))).then_some(slots)
}

/// Whether the recipe has nodes and each one has two endpoint clauses and
/// valid operand ordinals.
fn every_node_has_valid_operand_ordinals(operand: &DesignFaceOperand) -> bool {
    use crate::records::topology::face::{prefix_operand_count, prefix_operand_ordinals};
    if operand.recipe_nodes.is_empty() {
        return false;
    }
    let Some(ordinals) = prefix_operand_ordinals(&operand.recipe_references) else {
        return false;
    };
    let operand_count = prefix_operand_count(&ordinals);
    operand.recipe_nodes.iter().all(|node| {
        node.recipe_structure
            .as_ref()
            .is_some_and(|structure| structure.has_operand_ordinals_below(operand_count))
    })
}

fn is_split_face_context_member(operand: &DesignFaceOperand) -> bool {
    operand.recipe_kind == crate::records::recipes::ConstructionRecipeKind::BoundedFace
        && crate::design::decode::operands::face_recipe_program_kind(&operand.recipe_program)
            .is_some_and(|kind| {
                matches!(
                    kind,
                    crate::design::decode::operands::FaceRecipeProgramKind::Counted { .. }
                )
            })
        && every_node_has_valid_operand_ordinals(operand)
        && face_operand_candidates(operand).is_empty()
        && operand.alternate_selector_candidate_faces.is_empty()
        && operand.preceding_candidate_faces.is_empty()
        && operand.changed_candidate_faces.is_empty()
        && operand.recipe_references.iter().any(|reference| {
            !reference.candidate_faces.is_empty() || !reference.alternate_selector_faces.is_empty()
        })
}

fn resolved_face_operand(
    operand: &DesignFaceOperand,
) -> Result<Option<Vec<cadmpeg_ir::ids::FaceId>>, CodecError> {
    if let Some(face) = &operand.resolved_active_face {
        return Ok(Some(vec![face.clone()]));
    }
    if !operand.resolved_face_slots.is_empty() {
        let active_candidates = || {
            operand
                .candidate_faces
                .iter()
                .chain(&operand.unreferenced_candidate_faces)
                .chain(&operand.alternate_selector_candidate_faces)
        };
        let mut faces = Vec::new();
        for slot in &operand.resolved_face_slots {
            let face = if active_candidates().next().is_none() {
                face_slot_id(*slot)?
            } else {
                let Some(face) = active_candidates().find(|face| {
                    face.as_str()
                        .rsplit_once('#')
                        .and_then(|(_, ordinal)| ordinal.parse::<i64>().ok())
                        == Some(*slot)
                }) else {
                    return Ok(None);
                };
                face.clone()
            };
            faces.push(face);
        }
        return Ok(Some(faces));
    }
    let candidates = face_operand_candidates(operand);
    if !operand.alternate_selector_candidate_faces.is_empty() {
        return Ok(Some(candidates.to_vec()));
    }
    if operand.recipe_kind == crate::records::recipes::ConstructionRecipeKind::Face {
        let mut referenced = Vec::new();
        for reference in &operand.recipe_references {
            for face in &reference.candidate_faces {
                if !referenced.contains(face) {
                    referenced.push(face.clone());
                }
            }
        }
        if !referenced.is_empty() {
            return Ok(Some(referenced));
        }
    }
    if !operand.unreferenced_candidate_faces.is_empty()
        && complete_counted_face_recipe(operand).is_some()
    {
        return Ok(Some(candidates.to_vec()));
    }
    let [face] = candidates else { return Ok(None) };
    Ok(Some(vec![face.clone()]))
}

fn complete_counted_face_recipe(operand: &DesignFaceOperand) -> Option<usize> {
    if operand.recipe_kind != crate::records::recipes::ConstructionRecipeKind::BoundedFace {
        return None;
    }
    let Some(crate::design::decode::operands::FaceRecipeProgramKind::Counted { header_value }) =
        crate::design::decode::operands::face_recipe_program_kind(&operand.recipe_program)
    else {
        return None;
    };
    if !every_node_has_valid_operand_ordinals(operand) {
        return None;
    }
    if operand.recipe_nodes.len() == header_value {
        return Some(header_value);
    }
    let boundaries = unique_preceding_face_boundaries(&operand.historical_support_contexts)?;
    (boundary_edge_count(boundaries)? == header_value).then_some(header_value)
}

/// Return the result-face lane of a legacy bounded-face recipe.
///
/// Older Extrude envelopes do not carry a separate lane ordinal. The
/// construction recipe's source `record_index` is the Design reference used
/// to build the aggregate result-face candidate lane. All persistent recipe
/// references carrying that Design reference therefore belong to the lane,
/// regardless of their position among context references. The rule is
/// admitted only when the counted envelope and node run are complete, the
/// operand has no alternate or unreferenced lane, and the selected references
/// agree with the aggregate candidate set.
pub(crate) fn legacy_face_recipe_reference_candidates(
    operand: &DesignFaceOperand,
    recipe_record_index: i32,
) -> Option<Vec<cadmpeg_ir::ids::FaceId>> {
    if operand.recipe_kind != crate::records::recipes::ConstructionRecipeKind::BoundedFace
        || !matches!(
            crate::design::decode::operands::face_recipe_program_kind(&operand.recipe_program),
            Some(crate::design::decode::operands::FaceRecipeProgramKind::Counted { .. })
        )
        || operand.recipe_nodes.is_empty()
        || !operand.unreferenced_candidate_faces.is_empty()
        || !operand.alternate_selector_candidate_faces.is_empty()
    {
        return None;
    }
    let mut candidates = Vec::new();
    for face in operand
        .recipe_references
        .iter()
        .filter(|reference| reference.design_reference == i64::from(recipe_record_index))
        .flat_map(|reference| {
            if reference.candidate_faces.is_empty() {
                reference.alternate_selector_faces.iter()
            } else {
                reference.candidate_faces.iter()
            }
        })
    {
        candidates.push(face.clone());
    }
    candidates.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    candidates.dedup();
    if !operand.candidate_faces.is_empty() {
        let mut active = HashSet::new();
        for face in &operand.candidate_faces {
            active.insert(face);
        }
        let mut selected = HashSet::new();
        for face in &candidates {
            selected.insert(face);
        }
        if active != selected {
            return None;
        }
    }
    (!candidates.is_empty()).then_some(candidates)
}

pub(crate) fn extrude_start_prefix_face(operand: &DesignFaceOperand) -> Option<i64> {
    if operand.recipe_kind != crate::records::recipes::ConstructionRecipeKind::BoundedFace {
        return None;
    }
    let [selected, boundary, support] = operand.recipe_references.as_slice() else {
        return None;
    };
    if !selected.candidate_edges.is_empty()
        || !boundary.candidate_faces.is_empty()
        || !support.candidate_edges.is_empty()
    {
        return None;
    }
    if [selected, boundary, support].iter().any(|reference| {
        reference.selector != 1
            || reference.design_reference != selected.design_reference
            || !reference.alternate_selector_faces.is_empty()
            || !reference.alternate_selector_edges.is_empty()
    }) {
        return None;
    }
    let [face] = selected.candidate_faces.as_slice() else {
        return None;
    };
    let [edge] = boundary.candidate_edges.as_slice() else {
        return None;
    };
    let [_] = support.candidate_faces.as_slice() else {
        return None;
    };
    let slot = face.as_str().rsplit_once('#')?.1.parse::<i64>().ok()?;
    let edge = edge.as_str().rsplit_once('#')?.1.parse::<i64>().ok()?;
    let mut contexts = operand
        .historical_support_contexts
        .iter()
        .filter(|context| {
            context.active_face_slot == slot && context.preceding_face_slots == [slot]
        });
    let context = contexts.next()?;
    if contexts.next().is_some() {
        return None;
    }
    let boundaries = valid_preceding_face_boundaries(context)?;
    boundaries
        .iter()
        .any(|boundary| {
            boundary.loops.iter().any(|loop_| {
                loop_
                    .boundary
                    .coedges()
                    .any(|coedge| coedge.edge_slot == edge)
            })
        })
        .then_some(slot)
}

pub(crate) fn resolve_face_operand_history_candidates(operand: &DesignFaceOperand) -> Option<i64> {
    let Some(direct) = unique_face_operand_history_candidate(operand) else {
        return resolve_face_operand_support_candidate(operand);
    };
    if !historical_face_operand_candidate_iter(operand).any(|candidate| candidate == direct)
        && (!has_nested_bounded_face_history_candidates(operand)
            || !operand
                .recipe_references
                .iter()
                .flat_map(|reference| {
                    reference
                        .candidate_faces
                        .iter()
                        .chain(&reference.alternate_selector_faces)
                })
                .any(|candidate| candidate == direct))
    {
        return None;
    }
    direct.as_str().rsplit_once('#')?.1.parse().ok()
}

pub(crate) fn resolve_face_operand_history_candidate_from(
    operand: &DesignFaceOperand,
    candidates: &[cadmpeg_ir::ids::FaceId],
) -> Option<i64> {
    let Some(direct) = unique_face_operand_history_candidate(operand) else {
        return resolve_face_operand_support_candidate(operand);
    };
    candidates
        .contains(direct)
        .then(|| direct.as_str().rsplit_once('#')?.1.parse().ok())
        .flatten()
}

fn unique_face_operand_history_candidate(
    operand: &DesignFaceOperand,
) -> Option<&cadmpeg_ir::ids::FaceId> {
    match operand.preceding_candidate_faces.as_slice() {
        [face] => Some(face),
        _ => match operand.changed_candidate_faces.as_slice() {
            [face] => Some(face),
            _ => None,
        },
    }
}

pub(crate) fn resolve_bounded_face_history_candidates(
    operand: &DesignFaceOperand,
) -> Option<Vec<i64>> {
    if operand.recipe_kind != crate::records::recipes::ConstructionRecipeKind::BoundedFace {
        return None;
    }
    if let Some(candidate) = convergent_effective_face_support(operand) {
        return Some(candidate);
    }
    let header_value = complete_counted_face_recipe(operand)?;
    bounded_face_candidate_by_boundary_cardinality(
        header_value,
        &operand.historical_support_contexts,
    )
}

pub(crate) fn resolve_stable_bounded_face_history_set(
    operand: &DesignFaceOperand,
) -> Option<Vec<i64>> {
    complete_counted_face_recipe(operand)?;
    let mut active_faces = Vec::new();
    for face in &operand.preceding_candidate_faces {
        let slot = face
            .as_str()
            .rsplit_once('#')
            .and_then(|(_, slot)| slot.parse::<i64>().ok())?;
        if active_faces.contains(&slot) {
            return None;
        }
        active_faces.push(slot);
    }
    stable_face_support_set(&active_faces, &operand.historical_support_contexts)
}

/// Resolve the selected input faces of an unhealed `SurfaceDeleteFace`.
///
/// This operation changes the selected faces in place rather than preserving
/// a stable support set. The bounded recipe is still admissible only when its
/// complete historical lane proves one preceding face per active candidate,
/// every such face is changed by the operation, and each context has a
/// complete boundary. A changed-face count alone is not sufficient: unrelated
/// topology changes must not become a face selection.
pub(crate) fn resolve_surface_delete_face_history_set(
    operand: &DesignFaceOperand,
) -> Option<Vec<i64>> {
    counted_face_recipe_frame(operand)?;
    let active_faces = unique_stable_face_slots(&operand.preceding_candidate_faces)?;
    let changed_faces = unique_stable_face_slots(&operand.changed_candidate_faces)?;
    if active_faces.is_empty() || changed_faces != active_faces {
        return None;
    }
    if operand.historical_support_contexts.len() != active_faces.len() {
        return None;
    }
    let mut covered = HashSet::new();
    for context in &operand.historical_support_contexts {
        if !active_faces.contains(&context.active_face_slot)
            || context.preceding_face_slots != [context.active_face_slot]
            || context.changed_preceding_face_slots != [context.active_face_slot]
        {
            return None;
        }
        if !covered.insert(context.active_face_slot) {
            return None;
        }
        let boundaries = valid_preceding_face_boundaries(context)?;
        let [boundary] = boundaries else {
            return None;
        };
        if boundary.face_slot != context.active_face_slot {
            return None;
        }
    }
    (covered.len() == active_faces.len()).then_some(active_faces)
}

fn unique_stable_face_slots(faces: &[cadmpeg_ir::ids::FaceId]) -> Option<Vec<i64>> {
    let mut slots = Vec::new();
    for face in faces {
        let slot = face
            .as_str()
            .rsplit_once('#')
            .and_then(|(_, slot)| slot.parse::<i64>().ok())?;
        slots.push(slot);
    }
    if slots.iter().any(|slot| *slot < 0) {
        return None;
    }
    slots.sort_unstable_by(Ord::cmp);
    let unique = slots.windows(2).all(|pair| pair[0] != pair[1]);
    unique.then_some(slots)
}

fn counted_face_recipe_frame(operand: &DesignFaceOperand) -> Option<usize> {
    if operand.recipe_kind != crate::records::recipes::ConstructionRecipeKind::BoundedFace {
        return None;
    }
    let Some(crate::design::decode::operands::FaceRecipeProgramKind::Counted { header_value }) =
        crate::design::decode::operands::face_recipe_program_kind(&operand.recipe_program)
    else {
        return None;
    };
    if operand.recipe_nodes.len() != header_value
        || operand.recipe_nodes.is_empty()
        || operand
            .recipe_nodes
            .iter()
            .any(|node| !matches!(node.program.as_slice(), [-1, -1, 2, ..]))
    {
        return None;
    }
    Some(header_value)
}

fn stable_face_support_set(
    active_faces: &[i64],
    contexts: &[crate::records::topology::historical_context::DesignHistoricalFaceSupportContext],
) -> Option<Vec<i64>> {
    if active_faces.is_empty() || contexts.len() != active_faces.len() {
        return None;
    }
    let mut unique_active = HashSet::new();
    for face in active_faces {
        if !unique_active.insert(*face) {
            return None;
        }
    }
    let mut covered = HashSet::new();
    for context in contexts {
        if !active_faces.contains(&context.active_face_slot)
            || context.preceding_face_slots != [context.active_face_slot]
            || !context.changed_preceding_face_slots.is_empty()
        {
            return None;
        }
        if !covered.insert(context.active_face_slot) {
            return None;
        }
    }
    let mut result = Vec::new();
    for face in active_faces {
        result.push(*face);
    }
    Some(result)
}

fn convergent_effective_face_support(operand: &DesignFaceOperand) -> Option<Vec<i64>> {
    let active_faces = effective_historical_face_slots(
        face_operand_candidates(operand),
        &operand.historical_support_contexts,
    )?;
    convergent_face_support(&active_faces, &operand.historical_support_contexts)
}

/// Return candidate slots that have a complete historical support context.
///
/// A persistent-reference lane can contain revisions that are absent from the
/// retained history topology. Those revisions are not effective candidates for
/// the common-support rule. The history binder omits them when it builds the
/// support contexts, so the context-active set is the effective subset. Keep
/// the subset admission explicit and reject a context that is not in the
/// operand's candidate lane.
fn effective_historical_face_slots(
    candidates: &[cadmpeg_ir::ids::FaceId],
    contexts: &[crate::records::topology::historical_context::DesignHistoricalFaceSupportContext],
) -> Option<Vec<i64>> {
    let mut candidate_slots = Vec::new();
    for face in candidates {
        let slot = face
            .as_str()
            .rsplit_once('#')
            .and_then(|(_, slot)| slot.parse::<i64>().ok())?;
        candidate_slots.push(slot);
    }
    candidate_slots.sort_unstable_by(Ord::cmp);
    candidate_slots.dedup();

    let mut active_faces = Vec::new();
    for context in contexts {
        active_faces.push(context.active_face_slot);
    }
    active_faces.sort_unstable_by(Ord::cmp);
    active_faces.dedup();
    (!active_faces.is_empty()
        && active_faces
            .iter()
            .all(|slot| candidate_slots.binary_search(slot).is_ok()))
    .then_some(active_faces)
}

fn convergent_face_support(
    active_faces: &[i64],
    support_contexts: &[crate::records::topology::historical_context::DesignHistoricalFaceSupportContext],
) -> Option<Vec<i64>> {
    if active_faces.is_empty() {
        return None;
    }
    let mut contexts = support_contexts.iter();
    let first = contexts.next()?;
    let mut support = Vec::new();
    for slot in &first.preceding_face_slots {
        support.push(*slot);
    }
    support.sort_unstable_by(Ord::cmp);
    support.dedup();
    if support.is_empty() {
        return None;
    }
    let mut covered = Vec::new();
    covered.push(first.active_face_slot);
    for context in contexts {
        let mut candidate = Vec::new();
        for slot in &context.preceding_face_slots {
            candidate.push(*slot);
        }
        candidate.sort_unstable_by(Ord::cmp);
        candidate.dedup();
        if candidate != support {
            return None;
        }
        covered.push(context.active_face_slot);
    }
    covered.sort_unstable_by(Ord::cmp);
    covered.dedup();
    (covered == active_faces).then_some(support)
}

fn bounded_face_candidate_by_boundary_cardinality(
    header_value: usize,
    contexts: &[crate::records::topology::historical_context::DesignHistoricalFaceSupportContext],
) -> Option<Vec<i64>> {
    let mut selected: Option<Vec<i64>> = None;
    for context in contexts {
        let Some(boundaries) = valid_preceding_face_boundaries(context) else {
            continue;
        };
        if boundary_edge_count(boundaries.iter()) != Some(header_value) {
            continue;
        }
        let mut slots = Vec::new();
        for boundary in boundaries {
            slots.push(boundary.face_slot);
        }
        slots.sort_unstable_by(Ord::cmp);
        if selected.as_ref().is_some_and(|first| first != &slots) {
            return None;
        }
        selected.get_or_insert(slots);
    }
    if let Some(boundaries) = unique_preceding_face_boundaries(contexts) {
        let mut slots = Vec::new();
        let mut edge_count = Some(0usize);
        for boundary in boundaries {
            edge_count = edge_count.and_then(|count| {
                boundary.loops.iter().try_fold(count, |total, loop_| {
                    let edges = loop_.boundary.coedges().count();
                    (edges != 0).then(|| total.checked_add(edges)).flatten()
                })
            });
            slots.push(boundary.face_slot);
        }
        if edge_count == Some(header_value) {
            slots.sort_unstable_by(Ord::cmp);
            if selected.as_ref().is_some_and(|first| first != &slots) {
                return None;
            }
            selected.get_or_insert(slots);
        }
    }
    selected
}

fn valid_preceding_face_boundaries(
    context: &crate::records::topology::historical_context::DesignHistoricalFaceSupportContext,
) -> Option<&[crate::records::topology::historical_context::DesignHistoricalFaceBoundaryContext]> {
    let expected_faces = &context.preceding_face_slots;
    let boundaries = &context.preceding_face_boundaries;
    if expected_faces.is_empty() || boundaries.is_empty() {
        return None;
    }
    if boundaries.iter().enumerate().any(|(index, boundary)| {
        boundary.loops.is_empty()
            || !expected_faces.contains(&boundary.face_slot)
            || boundaries[..index]
                .iter()
                .any(|prior| prior.face_slot == boundary.face_slot)
    }) || expected_faces.iter().any(|face| {
        !boundaries
            .iter()
            .any(|boundary| boundary.face_slot == *face)
    }) {
        return None;
    }
    Some(boundaries)
}

fn unique_preceding_face_boundaries(
    contexts: &[crate::records::topology::historical_context::DesignHistoricalFaceSupportContext],
) -> Option<
    impl Iterator<
        Item = &crate::records::topology::historical_context::DesignHistoricalFaceBoundaryContext,
    >,
> {
    if contexts.is_empty() {
        return None;
    }
    for (index, context) in contexts.iter().enumerate() {
        if contexts[..index]
            .iter()
            .any(|prior| prior.active_face_slot == context.active_face_slot)
        {
            return None;
        }
        for boundary in valid_preceding_face_boundaries(context)? {
            if contexts[..index]
                .iter()
                .flat_map(|prior| &prior.preceding_face_boundaries)
                .any(|prior| prior.face_slot == boundary.face_slot && prior != boundary)
            {
                return None;
            }
        }
    }
    Some(
        contexts
            .iter()
            .enumerate()
            .flat_map(move |(index, context)| {
                context
                    .preceding_face_boundaries
                    .iter()
                    .filter(move |boundary| {
                        !contexts[..index]
                            .iter()
                            .flat_map(|prior| &prior.preceding_face_boundaries)
                            .any(|prior| prior.face_slot == boundary.face_slot)
                    })
            }),
    )
}

fn boundary_edge_count<'a>(
    boundaries: impl IntoIterator<Item = &'a crate::records::topology::historical_context::DesignHistoricalFaceBoundaryContext>,
) -> Option<usize> {
    boundaries.into_iter().try_fold(0usize, |total, boundary| {
        loop_edge_count(&boundary.loops)?.checked_add(total)
    })
}

/// Number of coedges in `loops`, when every loop has at least one.
fn loop_edge_count(
    loops: &[crate::records::topology::historical_context::DesignHistoricalFaceLoopContext],
) -> Option<usize> {
    loops.iter().try_fold(0usize, |total, loop_| {
        let count = loop_.boundary.coedges().count();
        (count != 0).then(|| total.checked_add(count)).flatten()
    })
}

pub(crate) fn extrude_termination_changed_support(operand: &DesignFaceOperand) -> Option<i64> {
    if operand.recipe_kind != crate::records::recipes::ConstructionRecipeKind::BoundedFace {
        return None;
    }
    let [node] = operand.recipe_nodes.as_slice() else {
        return None;
    };
    if !matches!(operand.recipe_program.as_slice(), [0, -1 | 0, 2, ..])
        || !node
            .recipe_structure
            .as_ref()?
            .has_valid_operand_ordinals(&operand.recipe_references)
    {
        return None;
    }
    let reference = operand.recipe_references.first()?;
    let active_faces = if reference.candidate_faces.is_empty() {
        &reference.alternate_selector_faces
    } else {
        &reference.candidate_faces
    };
    if active_faces.is_empty() {
        return None;
    }
    let mut selected = None;
    for face in active_faces {
        let slot = face.as_str().rsplit_once('#')?.1.parse::<i64>().ok()?;
        let mut contexts = operand
            .historical_support_contexts
            .iter()
            .filter(|context| context.active_face_slot == slot);
        let context = contexts.next()?;
        if contexts.next().is_some() || context.preceding_face_slots.is_empty() {
            return None;
        }
        for changed in &context.changed_preceding_face_slots {
            if !context.preceding_face_slots.contains(changed)
                || selected.is_some_and(|prior| prior != *changed)
            {
                return None;
            }
            selected = Some(*changed);
        }
    }
    selected
}

fn resolve_face_operand_support_candidate(operand: &DesignFaceOperand) -> Option<i64> {
    let reference = operand.recipe_references.first()?;
    let active_faces = if reference.candidate_faces.is_empty() {
        &reference.alternate_selector_faces
    } else {
        &reference.candidate_faces
    };
    if !active_faces.iter().any(|face| {
        face.as_str()
            .rsplit_once('#')
            .and_then(|(_, slot)| slot.parse::<i64>().ok())
            .is_some()
    }) {
        return None;
    }
    let mut candidate = None;
    for context in &operand.historical_support_contexts {
        if !active_faces.iter().any(|face| {
            face.as_str()
                .rsplit_once('#')
                .and_then(|(_, slot)| slot.parse::<i64>().ok())
                == Some(context.active_face_slot)
        }) {
            continue;
        }
        let slots = if context.changed_preceding_face_slots.is_empty() {
            &context.preceding_face_slots
        } else {
            &context.changed_preceding_face_slots
        };
        for slot in slots {
            if candidate.is_some_and(|first| first != *slot) {
                return None;
            }
            candidate = Some(*slot);
        }
    }
    candidate
}

pub(crate) fn face_operand_candidates(operand: &DesignFaceOperand) -> &[cadmpeg_ir::ids::FaceId] {
    if !operand.alternate_selector_candidate_faces.is_empty() {
        &operand.alternate_selector_candidate_faces
    } else if operand.unreferenced_candidate_faces.is_empty() {
        &operand.candidate_faces
    } else {
        &operand.unreferenced_candidate_faces
    }
}

/// Return the active face identities that can participate in historical
/// resolution. A single-face recipe names its selected face in the recipe
/// reference even when the broader persistent-tag set also contains faces
/// excluded from the operand's unreferenced candidate lane.
pub(crate) fn historical_face_operand_candidates(
    operand: &DesignFaceOperand,
) -> Vec<cadmpeg_ir::ids::FaceId> {
    if operand.recipe_kind == crate::records::recipes::ConstructionRecipeKind::Face {
        let mut referenced: Vec<_> = operand
            .recipe_references
            .iter()
            .flat_map(|reference| {
                reference
                    .candidate_faces
                    .iter()
                    .chain(&reference.alternate_selector_faces)
            })
            .cloned()
            .collect();
        referenced.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        referenced.dedup();
        if !referenced.is_empty() {
            return referenced;
        }
    }
    face_operand_candidates(operand).to_vec()
}

pub(crate) fn historical_face_operand_candidate_iter(
    operand: &DesignFaceOperand,
) -> impl Iterator<Item = &cadmpeg_ir::ids::FaceId> {
    let use_referenced = operand.recipe_kind
        == crate::records::recipes::ConstructionRecipeKind::Face
        && operand.recipe_references.iter().any(|reference| {
            !reference.candidate_faces.is_empty() || !reference.alternate_selector_faces.is_empty()
        });
    operand
        .recipe_references
        .iter()
        .flat_map(|reference| {
            reference
                .candidate_faces
                .iter()
                .chain(&reference.alternate_selector_faces)
        })
        .filter(move |_| use_referenced)
        .chain(
            face_operand_candidates(operand)
                .iter()
                .filter(move |_| !use_referenced),
        )
}

/// Return nested persistent-reference faces for a complete bounded-face
/// recipe whose own active candidate lanes are empty. The nested faces are
/// topology supports, not selected faces; callers must map them through the
/// historical support graph and prove a unique preceding target.
pub(crate) fn nested_bounded_face_history_candidates(
    operand: &DesignFaceOperand,
) -> Option<Vec<cadmpeg_ir::ids::FaceId>> {
    complete_counted_face_recipe(operand)?;
    if !operand.candidate_faces.is_empty()
        || !operand.unreferenced_candidate_faces.is_empty()
        || !operand.alternate_selector_candidate_faces.is_empty()
    {
        return None;
    }
    let mut candidates = Vec::new();
    for candidate in operand.recipe_references.iter().flat_map(|reference| {
        reference
            .candidate_faces
            .iter()
            .chain(&reference.alternate_selector_faces)
    }) {
        candidates.push(candidate.clone());
    }
    candidates.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    candidates.dedup();
    (!candidates.is_empty()).then_some(candidates)
}

fn has_nested_bounded_face_history_candidates(operand: &DesignFaceOperand) -> bool {
    complete_counted_face_recipe(operand).is_some()
        && operand.candidate_faces.is_empty()
        && operand.unreferenced_candidate_faces.is_empty()
        && operand.alternate_selector_candidate_faces.is_empty()
        && operand.recipe_references.iter().any(|reference| {
            !reference.candidate_faces.is_empty() || !reference.alternate_selector_faces.is_empty()
        })
}

/// Return active B-rep faces for the legacy `FromFace` envelope whose counted
/// bounded recipe contains support references but no active face lane.
///
/// This is a candidate-generation proof, not a selection proof. The caller
/// must reduce the returned faces to one plane coincident with the profile
/// sketch before binding it to the operand.
fn extrude_start_plane_geometry_candidates(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
    faces: &[cadmpeg_ir::topology::Face],
) -> Option<Vec<cadmpeg_ir::ids::FaceId>> {
    let [crate::records::identity::Located {
        value: record_index,
        ..
    }] = group.members()
    else {
        return None;
    };
    let mut matching = operands.iter().filter(|operand| {
        native_stream(&operand.id) == native_stream(&group.id)
            && operand.scope_record_index == group.scope_record_index
            && operand.record_index() == *record_index
    });
    let operand = matching.next()?;
    if matching.next().is_some()
        || !face_operand_candidates(operand).is_empty()
        || !operand.resolved_face_slots.is_empty()
        || operand.resolved_active_face.is_some()
        || !has_nested_bounded_face_history_candidates(operand)
    {
        return None;
    }
    Some(faces.iter().map(|face| face.id.clone()).collect())
}

/// The faces that `group` selects as a limit, by the faces of its operands.
pub(crate) fn selected_limit(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
) -> Result<FaceSelection, CodecError> {
    let previous = scope.previous_history_state_id();
    if let Some(selection) = resolved_historical_face_group(scope, previous, group, operands) {
        return Ok(selection);
    }
    let resolved = resolved_face_group(group, operands)?;
    Ok(resolved.unwrap_or_else(|| FaceSelection::Native(group.id.clone())))
}

/// Geometry and native records used to resolve selected-face Extrude inputs.
pub(crate) struct ExtrudeFaceResolution<'a> {
    pub(crate) faces: &'a [cadmpeg_ir::topology::Face],
    pub(crate) surfaces: &'a [cadmpeg_ir::geometry::Surface],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) operands: &'a mut [DesignFaceOperand],
    pub(crate) linear_tolerance: f64,
    pub(crate) angular_tolerance: f64,
}

/// The one face that the operands of the start group `group` show in the
/// plane of `sketch`.
pub(crate) fn extrude_start_plane_candidate(
    group: &DesignConstructionOperandGroup,
    resolution: &ExtrudeFaceResolution<'_>,
    sketch: &crate::design::sketches::Sketch,
) -> Option<cadmpeg_ir::ids::FaceId> {
    let stream = native_stream(&group.id)?;
    let mut candidates = Vec::new();
    for record_index in group.members().iter().map(|member| &member.value) {
        let mut matching_operands = resolution.operands.iter().filter(|operand| {
            native_stream(&operand.id) == Some(stream)
                && operand.scope_record_index == group.scope_record_index
                && operand.record_index() == *record_index
        });
        let Some(operand) = matching_operands.next() else {
            candidates.clear();
            break;
        };
        if matching_operands.next().is_some() {
            candidates.clear();
            break;
        }
        candidates.extend_from_slice(face_operand_candidates(operand));
    }
    candidates.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    candidates.dedup();
    if candidates.is_empty() {
        candidates =
            extrude_start_plane_geometry_candidates(group, resolution.operands, resolution.faces)?;
    }
    candidates.retain(|candidate| {
        face_coincident_with_sketch(
            candidate,
            sketch,
            resolution.faces,
            resolution.surfaces,
            resolution.linear_tolerance,
            resolution.angular_tolerance,
        )
    });
    <[_; 1]>::try_from(candidates).ok().map(|[face]| face)
}

/// The face that the end group `group` selects: the one planar candidate of
/// its operand that is parallel to the sweep direction and lies strictly ahead
/// of the profile plane.
///
/// Some bounded-face target operands retain only support references after
/// history projection.
pub(crate) fn extrude_target_plane_candidate(
    group: &DesignConstructionOperandGroup,
    resolution: &ExtrudeFaceResolution<'_>,
    sketch_origin: Point3,
    sweep_direction: Vector3,
) -> Option<cadmpeg_ir::ids::FaceId> {
    let [crate::records::identity::Located {
        value: record_index,
        ..
    }] = group.members()
    else {
        return None;
    };
    let stream = native_stream(&group.id)?;
    let mut matching_operands = resolution.operands.iter().filter(|operand| {
        native_stream(&operand.id) == Some(stream)
            && operand.scope_record_index == group.scope_record_index
            && operand.record_index() == *record_index
    });
    let operand = matching_operands.next()?;
    if matching_operands.next().is_some() {
        return None;
    }
    let direct = face_operand_candidates(operand);
    let referenced: HashSet<_> = operand
        .recipe_references
        .iter()
        .flat_map(|reference| {
            reference
                .candidate_faces
                .iter()
                .chain(&reference.alternate_selector_faces)
        })
        .collect();
    if !referenced.is_empty()
        && direct
            .iter()
            .any(|candidate| !referenced.contains(candidate))
    {
        return None;
    }
    let direction_length = sweep_direction.norm();
    let mut found = None;
    let mut ambiguous = false;
    let mut consider = |candidate: &cadmpeg_ir::ids::FaceId| {
        let Some((index, face)) = resolution
            .faces
            .iter()
            .enumerate()
            .find(|(_, face)| face.id == *candidate)
        else {
            return;
        };
        let Some(surface) = resolution
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
        else {
            return;
        };
        let Some(SolvedSurfaceGeometry::Plane(plane_surface)) = surface.geometry.solved() else {
            return;
        };
        let origin = plane_surface.origin().get();
        let normal = plane_surface.frame().axis().as_raw();
        if !parallel_vectors(*normal, sweep_direction, resolution.angular_tolerance) {
            return;
        }
        let distance = origin.vector_from(sketch_origin).dot(sweep_direction) / direction_length;
        if distance > resolution.linear_tolerance {
            if found.is_some_and(|previous| previous != index) {
                ambiguous = true;
            } else {
                found = Some(index);
            }
        }
    };
    if direct.is_empty() {
        if !has_nested_bounded_face_history_candidates(operand) {
            return None;
        }
        for reference in &operand.recipe_references {
            for candidate in reference
                .candidate_faces
                .iter()
                .chain(&reference.alternate_selector_faces)
            {
                consider(candidate);
            }
        }
    } else {
        for candidate in direct {
            consider(candidate);
        }
    }
    if ambiguous {
        return None;
    }
    let index = found?;
    Some(resolution.faces[index].id.clone())
}

pub(crate) fn retain_face_operand_resolution(
    group: &DesignConstructionOperandGroup,
    operands: &mut [DesignFaceOperand],
    face: &cadmpeg_ir::ids::FaceId,
) -> bool {
    let Some(stream) = native_stream(&group.id) else {
        return false;
    };
    let mut matches = operands.iter_mut().filter(|operand| {
        native_stream(&operand.id) == Some(stream)
            && operand.scope_record_index == group.scope_record_index
            && group
                .members()
                .iter()
                .any(|member| member.value == operand.record_index())
            && (face_operand_candidates(operand).contains(face)
                || (face_operand_candidates(operand).is_empty()
                    && operand.resolved_face_slots.is_empty()
                    && operand.resolved_active_face.is_none()
                    && has_nested_bounded_face_history_candidates(operand)))
    });
    let Some(operand) = matches.next() else {
        return false;
    };
    if matches.next().is_some() {
        return false;
    }
    let geometry_bound = face_operand_candidates(operand).is_empty()
        && operand.resolved_face_slots.is_empty()
        && operand.resolved_active_face.is_none()
        && has_nested_bounded_face_history_candidates(operand);
    if geometry_bound {
        operand.resolved_active_face = Some(face.clone());
        return true;
    }
    let Some(slot) = face
        .as_str()
        .rsplit_once('#')
        .and_then(|(_, slot)| slot.parse::<i64>().ok())
    else {
        return false;
    };
    if !operand.resolved_face_slots.is_empty() && operand.resolved_face_slots != [slot] {
        return false;
    }
    operand.resolved_face_slots = vec![slot];
    true
}

fn face_coincident_with_sketch(
    candidate: &cadmpeg_ir::ids::FaceId,
    sketch: &crate::design::sketches::Sketch,
    faces: &[cadmpeg_ir::topology::Face],
    surfaces: &[cadmpeg_ir::geometry::Surface],
    linear_tolerance: f64,
    angular_tolerance: f64,
) -> bool {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    let Some(face) = faces.iter().find(|face| face.id == *candidate) else {
        return false;
    };
    let Some(surface) = surfaces.iter().find(|surface| surface.id == face.surface) else {
        return false;
    };
    let Some(SolvedSurfaceGeometry::Plane(plane_surface)) = surface.geometry.solved() else {
        return false;
    };
    let origin = plane_surface.origin().get();
    let normal = plane_surface.frame().axis().as_raw();
    let crate::design::sketches::SketchFrame {
        origin: sketch_origin,
        normal: sketch_normal,
        ..
    } = sketch.frame;
    parallel_vectors(*normal, sketch_normal.get(), angular_tolerance)
        && point_plane_distance(origin, sketch_origin.get(), sketch_normal.get())
            <= linear_tolerance
}

fn parallel_vectors(left: Vector3, right: Vector3, tolerance: f64) -> bool {
    let left_length = left.norm();
    let right_length = right.norm();
    let cross_length = left.cross(right).norm();
    left_length > 0.0
        && right_length > 0.0
        && cross_length <= tolerance * left_length * right_length
}

fn point_plane_distance(point: Point3, origin: Point3, normal: Vector3) -> f64 {
    let normal_length = normal.norm();
    if normal_length == 0.0 {
        return f64::INFINITY;
    }
    point.vector_from(origin).dot(normal).abs() / normal_length
}

pub(super) fn design_angle(parameter: &DesignParameter) -> Option<cadmpeg_ir::scalar::Angle> {
    (parameter
        .unit()
        .map(|field| field.value.as_str())
        .is_some_and(design_angle_unit))
    .then_some(cadmpeg_ir::scalar::Angle::new(
        parameter.evaluated_value().get(),
    )?)
}

/// The model-space origin of a sketch placement in the neutral unit. This is
/// the single source of the sketch frame origin: a sketch that measures its
/// coordinates from the foot of the design origin takes that foot instead of
/// the stored translation. `foot_origin` states that the placement is in the
/// set of `work_planes::foot_origin_placements`.
pub(crate) fn placement_origin(placement: &DesignSketchPlacement, foot_origin: bool) -> Point3 {
    let scale = placement_origin_scale(placement);
    let matrix = placement.transform();
    let stored = Point3::new(
        matrix[0][3] * scale,
        matrix[1][3] * scale,
        matrix[2][3] * scale,
    );
    if !foot_origin {
        return stored;
    }
    let (nx, ny, nz) = (matrix[0][2], matrix[1][2], matrix[2][2]);
    let distance = stored.x * nx + stored.y * ny + stored.z * nz;
    Point3::new(distance * nx, distance * ny, distance * nz)
}

/// The point of the plane that the sketch coordinates of a placement start
/// from, where the record states it: the foot of the design origin for a
/// placement in the set of `work_planes::foot_origin_placements`, and the
/// stored translation for a member frame or a translation at that foot.
pub(crate) fn placement_origin_kind(
    placement: &DesignSketchPlacement,
    foot_origin: bool,
) -> Option<cadmpeg_ir::design::ops::sketch::SketchOrigin> {
    use crate::records::sketch_placement::DesignSketchFrameForm;
    use cadmpeg_ir::design::ops::sketch::SketchOrigin;
    /// Largest distance in millimetres at which a stored translation is the
    /// foot of the design origin.
    const EPS_ORIGIN_AT_FOOT_MM: f64 = 1.0e-6;
    if foot_origin {
        return Some(SketchOrigin::DesignOriginFoot);
    }
    let stored = placement_origin(placement, false);
    let foot = placement_origin(placement, true);
    let at_foot = (stored.x - foot.x)
        .hypot(stored.y - foot.y)
        .hypot(stored.z - foot.z)
        <= EPS_ORIGIN_AT_FOOT_MM;
    let member = matches!(
        placement.frame.form(),
        DesignSketchFrameForm::MemberCompact { .. }
            | DesignSketchFrameForm::MemberTypedCompact { .. }
            | DesignSketchFrameForm::MemberNullExplicit { .. }
            | DesignSketchFrameForm::MemberExplicit { .. }
    );
    (member || at_foot).then_some(SketchOrigin::Stored)
}

/// A point of the sketch plane's coordinates in model space.
pub(crate) fn placement_point(
    placement: &DesignSketchPlacement,
    foot_origin: bool,
    point: &Point3,
) -> Point3 {
    let matrix = placement.transform();
    let origin = placement_origin(placement, foot_origin);
    Point3::new(
        matrix[0][0] * point.x + matrix[0][1] * point.y + matrix[0][2] * point.z + origin.x,
        matrix[1][0] * point.x + matrix[1][1] * point.y + matrix[1][2] * point.z + origin.y,
        matrix[2][0] * point.x + matrix[2][1] * point.y + matrix[2][2] * point.z + origin.z,
    )
}

/// A direction of the sketch plane's coordinates in model space.
pub(crate) fn placement_vector(placement: &DesignSketchPlacement, vector: &Vector3) -> Vector3 {
    let matrix = placement.transform();
    Vector3::new(
        matrix[0][0] * vector.x + matrix[0][1] * vector.y + matrix[0][2] * vector.z,
        matrix[1][0] * vector.x + matrix[1][1] * vector.y + matrix[1][2] * vector.z,
        matrix[2][0] * vector.x + matrix[2][1] * vector.y + matrix[2][2] * vector.z,
    )
}

/// Length scale from a placement's stored origin to the neutral length unit.
/// Frames with an explicit transform store its translation in centimetres, as
/// the `EntityGenesis`-flavor 213/341-byte frames and the member-run head
/// record of a feature-owned sketch do, while their sketch point and curve
/// records carry values ten times the centimetre value, so the origin scales
/// by ten to stay commensurate with the entities. The 329-byte explicit scope
/// frame is one of them: a sketch on the 5 mm top face of a Fusion screw head
/// stores a translation of 0.5. The compact frame has no translation, and the
/// 305/325 legacy frames keep the neutral unit.
fn placement_origin_scale(placement: &DesignSketchPlacement) -> f64 {
    use crate::records::sketch_placement::DesignSketchFrameForm;
    match placement.frame.form() {
        DesignSketchFrameForm::ScopeGenesisCompact
        | DesignSketchFrameForm::ScopeGenesisExplicit(_)
        | DesignSketchFrameForm::ScopeExplicit(_)
        | DesignSketchFrameForm::MemberCompact { .. }
        | DesignSketchFrameForm::MemberTypedCompact { .. }
        | DesignSketchFrameForm::MemberNullExplicit { .. }
        | DesignSketchFrameForm::MemberExplicit { .. } => 10.0,
        DesignSketchFrameForm::ScopeCompact
        | DesignSketchFrameForm::ScopeLegacy305(_)
        | DesignSketchFrameForm::ScopeLegacy325(_) => 1.0,
    }
}

pub(super) fn sketch_curve_is_spatial(curve: &SketchCurveIdentity, linear_tolerance: f64) -> bool {
    let planar_point = |point: &Point3| point.is_finite() && point.z.abs() <= linear_tolerance;
    match curve.geometry.as_ref() {
        Some(SketchCurveGeometry::Line { start, end, .. }) => {
            !(planar_point(start.as_raw()) && planar_point(end.as_raw()))
        }
        Some(SketchCurveGeometry::Arc {
            center,
            normal,
            reference_direction,
            ..
        }) => {
            !(planar_point(center.as_raw())
                && reference_direction.as_raw().z.abs()
                    <= EPS_FACE_RESOLVE_SKETCH_CURVE_IS_SPATIAL_E9
                && sketch_normal_sign(normal.as_raw()).is_some())
        }
        Some(SketchCurveGeometry::Ellipse {
            center,
            major_direction,
            minor_direction,
            ..
        }) => {
            !(planar_point(center.as_raw())
                && major_direction.as_raw().z.abs() <= EPS_FACE_RESOLVE_SKETCH_CURVE_IS_SPATIAL_E9
                && minor_direction.as_raw().z.abs() <= EPS_FACE_RESOLVE_SKETCH_CURVE_IS_SPATIAL_E9
                && sketch_normal_sign(&major_direction.as_raw().cross(*minor_direction.as_raw()))
                    .is_some())
        }
        Some(SketchCurveGeometry::Nurbs { geometry, .. }) => {
            geometry.poles().points().any(|point| !planar_point(point))
        }
        Some(SketchCurveGeometry::Conic { geometry, .. }) => {
            geometry.poles().points().any(|point| !planar_point(point))
        }
        None => false,
    }
}

pub(crate) fn direct_face_selection<'a>(
    scope: &DesignParameterScope,
    operands: impl IntoIterator<Item = &'a DesignFaceOperand>,
) -> Option<FaceSelection> {
    let mut matching = Vec::new();
    for operand in operands.into_iter().filter(|operand| {
        native_stream(&operand.id) == native_stream(&scope.id)
            && operand.scope_record_index == scope.record_index
    }) {
        matching.push(operand);
    }
    matching.sort_by(|left, right| {
        left.scope_reference_ordinal
            .cmp(&right.scope_reference_ordinal)
    });
    if matching.is_empty() {
        return None;
    }
    let mut members = Vec::new();
    for operand in &matching {
        members.push((operand.id.as_str(), operand.resolved_face_slots.as_slice()));
    }
    let feature_id = crate::record_ids::neutral_feature_id(scope);
    let historical_face = |previous_state_id, slot| {
        crate::ids::history_input_face_id(
            &crate::ids::feature_input_prefix(&feature_id, previous_state_id),
            slot,
        )
    };
    let faces = match scope.previous_history_state_id() {
        Some(previous_state_id) if members.iter().all(|(_, faces)| !faces.is_empty()) => {
            let mut resolved = Vec::new();
            for slot in members.iter().flat_map(|(_, faces)| faces.iter().copied()) {
                let face = historical_face(previous_state_id, slot);
                if !resolved.contains(&face) {
                    resolved.push(face);
                }
            }
            FaceSelection::historical(
                crate::ids::feature_input_topology_id(&feature_id, previous_state_id),
                resolved,
                scope.id.clone(),
            )
            .unwrap_or_else(|| FaceSelection::Native(scope.id.clone()))
        }
        Some(previous_state_id) if members.iter().any(|(_, faces)| !faces.is_empty()) => {
            let mut faces = Vec::new();
            let mut unresolved = Vec::new();
            for (identity, slots) in &members {
                if slots.is_empty() {
                    unresolved.push((*identity).to_owned());
                } else {
                    for slot in *slots {
                        let face = historical_face(previous_state_id, *slot);
                        if !faces.contains(&face) {
                            faces.push(face);
                        }
                    }
                }
            }
            FaceSelection::historical_partial(
                crate::ids::feature_input_topology_id(&feature_id, previous_state_id),
                faces,
                unresolved,
                scope.id.clone(),
            )
            .unwrap_or_else(|| FaceSelection::Native(scope.id.clone()))
        }
        _ => FaceSelection::Native(scope.id.clone()),
    };
    Some(faces)
}

#[cfg(test)]
pub(crate) mod tests {
    mod ellipse_planarity;
    mod extrude;

    use super::{
        bounded_face_candidate_by_boundary_cardinality, convergent_face_support,
        effective_historical_face_slots, legacy_face_recipe_reference_candidates,
        resolve_surface_delete_face_history_set, resolved_historical_face_group,
        resolved_historical_split_face_target_group_with_updated_faces, stable_face_support_set,
    };
    use crate::ids::feature_input_topology_id;
    use crate::record_ids::neutral_feature_id;
    use crate::records::topology::face::DesignFaceOperand;
    use crate::records::{
        dimensions::DesignRecipeReference,
        feature::scope::DesignParameterScope,
        topology::{
            construction::DesignConstructionOperandGroup, face::DesignFaceRecipeNode,
            historical_context::DesignHistoricalFaceBoundaryContext,
            historical_context::DesignHistoricalFaceLoopContext,
            historical_context::DesignHistoricalFaceSupportContext,
        },
    };
    use cadmpeg_core::serde_erase::json;

    use cadmpeg_ir::ids::FaceId;
    use cadmpeg_ir::ids::{ShellId, SurfaceId};
    use cadmpeg_ir::topology::{Face, Sense};

    fn face(slot: i64) -> FaceId {
        FaceId::mint(format!("f3d:brep:entity#{slot}")).expect("identity grammar")
    }

    fn legacy_face_candidate_limit_fixture() -> DesignFaceOperand {
        let mut operand: DesignFaceOperand = json::from_value(cadmpeg_core::json!({
            "id": "f3d:test:face-operand#200",
            "scope_record_index": 100,
            "scope_reference_ordinal": 0,
            "group_record_index": 150,
            "group_member_ordinal": 0,
            "record_index": 200,
            "byte_offset": 0,
            "class_tag": "346",
            "paired_byte_offset": 325,
            "paired_class_tag": "262",
            "recipe_record_index": 203,
            "recipe_record_byte_offset": 341,
            "recipe_id": "f3d:test:recipe#201",
            "recipe_prefix_offset": 352,
            "recipe_prefix_bytes": "",
            "recipe_references": [],
            "recipe_kind": "bounded_face",
            "recipe_program_offset": 0,
            "recipe_program": [0, -1, 1],
            "recipe_node_offsets": [0],
            "recipe_nodes": [{
                "byte_offset": 0,
                "end_byte_offset": 12,
                "program": [0, -1, 1],
                "recipe_structure": {
                    "root": 0,
                    "prelude": [0, 2],
                    "sides": [
                        {"field_count": 1, "header_value": 0, "payload_entry_count": 0, "payload_prefix": [], "scalars": [], "entries": []},
                        {"field_count": 1, "header_value": 0, "payload_entry_count": 0, "payload_prefix": [], "scalars": [], "entries": []}
                    ],
                    "postlude": []
                }
            }],
            "candidate_faces": ["f3d:brep:entity#10"],
            "next_record_index": 202,
            "next_byte_offset": 469
        })).unwrap();
        operand.recipe_references = vec![reference(10, "selected", 201)];
        operand
    }

    #[test]
    fn termination_support_selects_one_changed_predecessor() {
        let mut operand = legacy_face_candidate_limit_fixture();
        operand.recipe_program[2] = 2;
        for ordinal in 1..8 {
            let mut context_reference = reference(100 + ordinal, "context", 500 + ordinal);
            context_reference.selector_offset = u64::try_from(ordinal).unwrap();
            context_reference.token_offset = u64::try_from(ordinal).unwrap();
            operand.recipe_references.push(context_reference);
        }
        operand.recipe_references[0].candidate_faces = vec![face(70), face(80), face(90)];
        let structure = operand.recipe_nodes[0].recipe_structure.as_mut().unwrap();
        structure.prelude[0] = 2;
        for side in &mut structure.sides {
            side.scalars = vec![3, 4];
        }
        operand.historical_support_contexts = vec![
            support(70, &[(10, 4), (20, 4)]),
            support(80, &[(30, 4)]),
            support(90, &[(10, 4), (20, 4)]),
        ];
        operand.historical_support_contexts[2].changed_preceding_face_slots = vec![20];
        assert_eq!(
            super::extrude_termination_changed_support(&operand),
            Some(20)
        );
        operand.recipe_program[1] = 0;
        assert_eq!(
            super::extrude_termination_changed_support(&operand),
            Some(20)
        );
        operand.recipe_program[2] = 3;
        assert_eq!(super::extrude_termination_changed_support(&operand), None);
        operand.recipe_program[2] = 2;
        operand.historical_support_contexts[0].changed_preceding_face_slots = vec![10];
        assert_eq!(super::extrude_termination_changed_support(&operand), None);
        operand.historical_support_contexts[0]
            .changed_preceding_face_slots
            .clear();
        operand.historical_support_contexts.pop();
        assert_eq!(super::extrude_termination_changed_support(&operand), None);
        operand
            .historical_support_contexts
            .push(support(90, &[(10, 4), (20, 4)]));
        operand.historical_support_contexts[2].changed_preceding_face_slots = vec![20];
        operand.recipe_nodes[0].recipe_structure = None;
        assert_eq!(super::extrude_termination_changed_support(&operand), None);
    }

    #[test]
    fn counted_recipe_accepts_nodes_or_a_unique_preceding_boundary() {
        let mut operand = legacy_face_candidate_limit_fixture();
        operand.historical_support_contexts =
            vec![support(10, &[(100, 4)]), support(11, &[(100, 4)])];
        operand.recipe_program[2] = 4;
        assert_eq!(super::complete_counted_face_recipe(&operand), Some(4));
        operand.historical_support_contexts[1] = support(11, &[(100, 3)]);
        assert_eq!(super::complete_counted_face_recipe(&operand), None);
        operand.recipe_program[2] = 1;
        assert_eq!(super::complete_counted_face_recipe(&operand), Some(1));
    }

    #[test]
    fn a_counted_recipe_numbers_its_operands_once_for_all_nodes() {
        let mut operand = legacy_face_candidate_limit_fixture();
        let node = operand.recipe_nodes[0].clone();
        operand.recipe_nodes = vec![node; 5];
        operand.recipe_program[2] = 5;
        let numberings = crate::records::topology::face::count_prefix_numberings(|| {
            assert_eq!(super::complete_counted_face_recipe(&operand), Some(5));
        });
        assert_eq!(numberings, 1);
        operand.recipe_references[0].candidate_faces = std::mem::take(&mut operand.candidate_faces);
        let numberings = crate::records::topology::face::count_prefix_numberings(|| {
            assert!(super::is_split_face_context_member(&operand));
        });
        assert_eq!(numberings, 1);
    }

    #[test]
    fn a_node_with_one_endpoint_clause_leaves_the_counted_recipe_incomplete() {
        let mut operand = legacy_face_candidate_limit_fixture();
        assert_eq!(super::complete_counted_face_recipe(&operand), Some(1));
        let structure = operand.recipe_nodes[0].recipe_structure.as_mut().unwrap();
        structure.prelude[1] = 1;
        structure.sides.truncate(1);
        assert!(structure.has_boundary_edge_ordinals_below(1));
        assert_eq!(super::complete_counted_face_recipe(&operand), None);
    }

    #[test]
    fn complete_face_recipe_requires_grouped_zero_based_ordinals() {
        let mut operand = legacy_face_candidate_limit_fixture();
        let structure = operand.recipe_nodes[0].recipe_structure.as_mut().unwrap();
        structure.prelude[1] = 2;
        structure.sides[0].scalars = vec![0, 0];
        structure.sides[1].scalars = vec![0, 0];
        assert_eq!(super::complete_counted_face_recipe(&operand), Some(1));
        let source_program = operand.recipe_program.clone();
        let mut same_operand = operand.recipe_references[0].clone();
        same_operand.design_reference += 1;
        operand.recipe_references.push(same_operand);
        operand.recipe_nodes[0]
            .recipe_structure
            .as_mut()
            .unwrap()
            .root = 1;
        assert_eq!(super::complete_counted_face_recipe(&operand), None);
        assert_eq!(operand.recipe_program, source_program);
        operand.recipe_references[1].selector_offset += 25;
        operand.recipe_references[1].token_offset += 25;
        assert_eq!(super::complete_counted_face_recipe(&operand), Some(1));
        operand.recipe_nodes[0]
            .recipe_structure
            .as_mut()
            .unwrap()
            .prelude[1] = 0;
        assert_eq!(super::complete_counted_face_recipe(&operand), None);
    }

    #[test]
    fn legacy_face_recipe_reference_candidates_resolve_face() {
        {
            let operand = legacy_face_candidate_limit_fixture();
            assert_eq!(
                legacy_face_recipe_reference_candidates(&operand, 201),
                Some(vec![face(10)])
            );
        };
    }

    #[test]
    fn split_face_updated_transition_resolves_legacy_target_group() {
        fn operand(record_index: u32, ordinal: u32, preceding: &[i64]) -> DesignFaceOperand {
            let preceding = preceding.iter().copied().map(face).collect::<Vec<_>>();
            json::from_value(cadmpeg_core::json!({
                "id": format!("f3d:test:face-operand#{record_index}"),
                "scope_record_index": 100,
                "scope_reference_ordinal": 1,
                "group_record_index": 150,
                "group_member_ordinal": ordinal,
                "record_index": record_index,
                "byte_offset": 0,
                "class_tag": "277",
                "paired_byte_offset": 407,
                "paired_class_tag": "258",
                "recipe_record_index": record_index + 3,
                "recipe_record_byte_offset": 423,
                "recipe_id": format!("f3d:test:recipe#{record_index}"),
                "recipe_prefix_offset": 434,
                "recipe_prefix_bytes": "",
                "recipe_references": [],
                "recipe_kind": "bounded_face",
                "recipe_program_offset": 0,
                "recipe_program": [0, -1, 2],
                "recipe_node_offsets": [],
                "recipe_nodes": [],
                "candidate_faces": preceding,
                "preceding_candidate_faces": preceding,
                "next_record_index": record_index + 4,
                "next_byte_offset": 551
            }))
            .expect("legacy SplitFace target operand")
        }

        let scope: DesignParameterScope = json::from_value(cadmpeg_core::json!({
            "id": "f3d:test:scope#100",
            "byte_offset": 0,
            "class_tag": "277",
            "record_index": 100,
            "frame_length": 407,
            "kind": "SplitFace",
            "kind_offset": 65,
            "feature_ordinal": 1,
            "feature_ordinal_offset": 335,
            "history_state_id": 50,
            "history_state_id_offset": 57,
            "previous_history_state_id": 49,
            "previous_history_state_id_offset": 365,
            "reference_count_offset": 9,
            "reference_members": [150, 200, 201, 202],
            "reference_member_offsets": [14, 25, 36, 47],
            "paired_class_tag": "258",
            "paired_byte_offset": 407
        }))
        .expect("legacy SplitFace scope");
        let group: DesignConstructionOperandGroup = json::from_value(cadmpeg_core::json!({
            "id": "f3d:test:construction-group#150",
            "scope_record_index": 100,
            "scope_reference_ordinal": 1,
            "record_index": 150,
            "byte_offset": 0,
            "class_tag": "262",
            "members": [200, 201, 202],
            "member_offsets": [0, 11, 22],
            "frame": {
                "member_count_offset": 0,
                "opaque_index": 1,
                "opaque_index_offset": 18,
                "opaque_scalar": 0.0,
                "opaque_scalar_offset": 22,
                "variant": false
            },
            "role": 0x0000_0010_0000_0000_u64,
            "role_offset": 0,
            "paired_class_tag": "258",
            "paired_byte_offset": 0
        }))
        .expect("legacy SplitFace target group");
        let operands = vec![
            operand(200, 0, &[10, 20]),
            operand(201, 1, &[20, 30]),
            operand(202, 2, &[30]),
        ];

        let selection = resolved_historical_split_face_target_group_with_updated_faces(
            &scope,
            scope.previous_history_state_id(),
            &group,
            &operands,
            &[10, 20, 30],
        )
        .expect("updated target transition proof");
        let super::FaceSelection::Historical {
            state,
            faces,
            native,
        } = selection
        else {
            panic!("expected historical SplitFace target");
        };
        assert_eq!(
            state,
            feature_input_topology_id(&neutral_feature_id(&scope), 49)
        );
        assert_eq!(native.as_str(), group.id);
        assert_eq!(
            faces
                .iter()
                .map(|face| face.as_str().rsplit_once(':').unwrap().1)
                .collect::<Vec<_>>(),
            ["10", "20", "30"]
        );
        assert!(
            resolved_historical_split_face_target_group_with_updated_faces(
                &scope,
                scope.previous_history_state_id(),
                &group,
                &operands,
                &[10, 20]
            )
            .is_none()
        );
        assert!(
            resolved_historical_split_face_target_group_with_updated_faces(
                &scope,
                scope.previous_history_state_id(),
                &group,
                &operands,
                &[10, 20, 40]
            )
            .is_none()
        );
    }

    #[test]
    fn split_face_updated_target_slots_cover_updated_faces() {
        let scope = DesignParameterScope::empty(
            "f3d:test:scope#100",
            crate::records::feature::scope::DesignFeatureKind::SplitFace,
            100,
        );
        let group: DesignConstructionOperandGroup = json::from_value(cadmpeg_core::json!({
            "id": "f3d:test:construction-group#150",
            "scope_record_index": 100,
            "scope_reference_ordinal": 1,
            "record_index": 150,
            "byte_offset": 0,
            "class_tag": "262",
            "members": [200],
            "member_offsets": [0],
            "frame": {
                "member_count_offset": 0,
                "opaque_index": 1,
                "opaque_index_offset": 18,
                "opaque_scalar": 0.0,
                "opaque_scalar_offset": 22,
                "variant": false
            },
            "role": 0x0000_0010_0000_0000_u64,
            "role_offset": 0,
            "paired_class_tag": "258",
            "paired_byte_offset": 0
        }))
        .unwrap();
        let operand: DesignFaceOperand = json::from_value(cadmpeg_core::json!({
            "id": "f3d:test:face-operand#200",
            "scope_record_index": 100,
            "scope_reference_ordinal": 1,
            "group_record_index": 150,
            "group_member_ordinal": 0,
            "record_index": 200,
            "byte_offset": 0,
            "class_tag": "277",
            "paired_byte_offset": 407,
            "paired_class_tag": "258",
            "recipe_record_index": 203,
            "recipe_record_byte_offset": 423,
            "recipe_id": "f3d:test:recipe#200",
            "recipe_prefix_offset": 434,
            "recipe_prefix_bytes": "",
            "recipe_references": [],
            "recipe_kind": "bounded_face",
            "recipe_program_offset": 0,
            "recipe_program": [0, -1, 2],
            "recipe_node_offsets": [],
            "recipe_nodes": [],
            "candidate_faces": ["f3d:brep:entity#10"],
            "preceding_candidate_faces": ["f3d:brep:entity#10"],
            "next_record_index": 204,
            "next_byte_offset": 551
        }))
        .unwrap();
        assert_eq!(
            super::split_face_updated_target_slots(
                &scope,
                &group,
                std::slice::from_ref(&operand),
                &[10]
            ),
            Some(vec![10])
        );
    }

    fn reference(slot: i64, token: &str, design_reference: i64) -> DesignRecipeReference {
        DesignRecipeReference {
            selector: 1,
            selector_offset: 0,
            token: token.into(),
            token_integer: 0,
            token_offset: 0,
            design_reference,
            design_reference_offset: 0,
            candidate_faces: vec![face(slot)],
            candidate_edges: Vec::new(),
            alternate_selector_faces: Vec::new(),
            alternate_selector_edges: Vec::new(),
            operand_offset: None,
        }
    }

    fn loft_scope() -> DesignParameterScope {
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:test:scope#1811",
            "byte_offset": 0,
            "class_tag": "272",
            "record_index": 1811,
            "frame_length": 200,
            "kind": "Loft",
            "kind_offset": 87,
            "feature_ordinal": 1,
            "feature_ordinal_offset": 128,
            "history_state_id": 7,
            "history_state_id_offset": 79,
            "previous_history_state_id": 6,
            "previous_history_state_id_offset": 158,
            "reference_count_offset": 9,
            "reference_members": [1000, 1001, 1819, 1, 2, 3],
            "reference_member_offsets": [14, 25, 36, 47, 58, 69],
            "paired_class_tag": "274",
            "paired_byte_offset": 200
        }))
        .expect("Loft scope")
    }

    fn support(active: i64, faces: &[(i64, usize)]) -> DesignHistoricalFaceSupportContext {
        DesignHistoricalFaceSupportContext {
            active_face_slot: active,
            surface_slot: active + 1_000,
            preceding_face_slots: faces.iter().map(|(face, _)| *face).collect(),
            preceding_face_boundaries: faces
                .iter()
                .map(|(face, edge_count)| DesignHistoricalFaceBoundaryContext {
                    face_slot: *face,
                    loops: vec![DesignHistoricalFaceLoopContext {
                        loop_slot: face + 2_000,
                        boundary: crate::records::topology::historical_context::DesignHistoricalLoopBoundary::Coedges(
                            (0..*edge_count)
                                .map(|ordinal| {
                                    let coedge_slot = i64::try_from(ordinal).expect("test ordinal");
                                    crate::records::topology::historical_context::DesignHistoricalLoopCoedge {
                                        coedge_slot,
                                        edge_slot: coedge_slot + 10_000,
                                    }
                                })
                                .collect(),
                        ),
                    }],
                })
                .collect(),
            changed_preceding_face_slots: Vec::new(),
            preceding_surface: None,
        }
    }

    #[test]
    fn bounded_face_cardinality_resolves_one_complete_predecessor_set() {
        let contexts = [
            support(10, &[(100, 12)]),
            support(11, &[(101, 4), (102, 4)]),
            support(12, &[(101, 4), (102, 4)]),
        ];
        assert_eq!(
            bounded_face_candidate_by_boundary_cardinality(8, &contexts),
            Some(vec![101, 102])
        );
        assert_eq!(
            bounded_face_candidate_by_boundary_cardinality(12, &contexts),
            Some(vec![100])
        );
        assert_eq!(
            bounded_face_candidate_by_boundary_cardinality(20, &contexts),
            Some(vec![100, 101, 102])
        );
    }

    #[test]
    fn bounded_face_cardinality_rejects_conflicting_complete_sets() {
        let contexts = [support(10, &[(100, 4)]), support(11, &[(101, 4)])];
        assert_eq!(
            bounded_face_candidate_by_boundary_cardinality(4, &contexts),
            None
        );
    }

    #[test]
    fn effective_faces_resolve_only_with_complete_convergent_support() {
        let contexts = [
            support(10, &[(100, 4)]),
            support(11, &[(100, 4)]),
            support(12, &[(100, 4)]),
        ];
        assert_eq!(
            convergent_face_support(&[10, 11, 12], &contexts),
            Some(vec![100])
        );
        assert_eq!(convergent_face_support(&[10, 11, 12, 13], &contexts), None);

        let conflicting = [support(10, &[(100, 4)]), support(11, &[(101, 4)])];
        assert_eq!(convergent_face_support(&[10, 11], &conflicting), None);
    }

    #[test]
    fn effective_historical_faces_exclude_unmapped_revisions() {
        let contexts = [
            support(10, &[(100, 4)]),
            support(11, &[(100, 4)]),
            support(12, &[(100, 4)]),
        ];
        let candidates = [face(10), face(11), face(12), face(13)];
        assert_eq!(
            effective_historical_face_slots(&candidates, &contexts),
            Some(vec![10, 11, 12])
        );
        assert_eq!(
            effective_historical_face_slots(&[face(10), face(11)], &contexts),
            None
        );
    }

    #[test]
    fn stable_bounded_face_set_preserves_each_proven_predecessor() {
        let active_faces = [10, 11];
        let mut contexts = vec![support(10, &[(10, 4)]), support(11, &[(11, 4)])];

        assert_eq!(
            stable_face_support_set(&active_faces, &contexts),
            Some(vec![10, 11])
        );
        contexts[1].preceding_face_slots = vec![12];
        assert_eq!(stable_face_support_set(&active_faces, &contexts), None);
    }

    fn surface_delete_face_operand() -> DesignFaceOperand {
        let node = DesignFaceRecipeNode {
            byte_offset: 0,
            end_byte_offset: 12,
            program: vec![-1, -1, 2],
            recipe_structure: None,
        };
        let mut operand: DesignFaceOperand = json::from_value(cadmpeg_core::json!({
            "id": "f3d:test:surface-delete-face-operand#1",
            "scope_record_index": 10,
            "scope_reference_ordinal": 1,
            "group_record_index": 20,
            "group_member_ordinal": 0,
            "record_index": 21,
            "byte_offset": 0,
            "class_tag": "282",
            "paired_byte_offset": 12,
            "paired_class_tag": "259",
            "recipe_record_index": 24,
            "recipe_record_byte_offset": 24,
            "recipe_id": "f3d:test:recipe#22",
            "recipe_prefix_offset": 35,
            "recipe_prefix_bytes": "",
            "recipe_references": [],
            "recipe_kind": "bounded_face",
            "recipe_program_offset": 0,
            "recipe_program": [0, -1, 1],
            "recipe_node_offsets": [],
            "recipe_nodes": [],
            "next_record_index": 23,
            "next_byte_offset": 36,
            "candidate_faces": [
                "f3d:brep:entity#10",
                "f3d:brep:entity#11",
                "f3d:brep:entity#12"
            ],
            "preceding_candidate_faces": [
                "f3d:brep:entity#10",
                "f3d:brep:entity#11"
            ],
            "changed_candidate_faces": [
                "f3d:brep:entity#10",
                "f3d:brep:entity#11"
            ]
        }))
        .expect("surface-delete-face operand");
        operand.recipe_nodes = vec![node];
        operand.historical_support_contexts =
            vec![support(10, &[(10, 4)]), support(11, &[(11, 4)])];
        for context in &mut operand.historical_support_contexts {
            context.changed_preceding_face_slots = vec![context.active_face_slot];
        }
        operand
    }

    fn stable_bounded_face_operand() -> DesignFaceOperand {
        let mut operand = surface_delete_face_operand();
        for context in &mut operand.historical_support_contexts {
            context.changed_preceding_face_slots.clear();
        }
        let side = crate::records::topology::edge_recipe::DesignTopologyRecipeSide {
            header_value: 0,
            scalars: Vec::new(),
            payload_prefix: Vec::new(),
            entries: Vec::new(),
        };
        operand.recipe_nodes[0].recipe_structure =
            Some(crate::records::topology::face::DesignFaceRecipeStructure {
                root: 0,
                prelude: [0, 2],
                sides: vec![side.clone(), side],
                postlude_value: None,
            });
        operand
    }

    #[test]
    fn extrude_start_prefix_selects_the_face_that_owns_the_boundary() {
        let mut operand = stable_bounded_face_operand();
        let mut edge = reference(10, "edge", 9);
        edge.candidate_faces.clear();
        edge.candidate_edges =
            vec![cadmpeg_ir::ids::EdgeId::try_from("f3d:brep:entity#10000").expect("edge")];
        operand.recipe_references =
            vec![reference(10, "cap", 9), edge, reference(12, "support", 9)];
        operand.preceding_candidate_faces = vec![face(11)];
        assert_eq!(super::extrude_start_prefix_face(&operand), Some(10));
        operand.recipe_references[0].candidate_faces = vec![face(11)];
        assert_eq!(super::extrude_start_prefix_face(&operand), Some(11));
        operand.recipe_references[1].candidate_edges =
            vec![cadmpeg_ir::ids::EdgeId::try_from("f3d:brep:entity#20000").expect("edge")];
        assert_eq!(super::extrude_start_prefix_face(&operand), None);
    }

    #[test]
    fn face_support_candidate_requires_one_matching_predecessor() {
        let mut operand = stable_bounded_face_operand();
        operand.recipe_references = vec![reference(10, "selected", 1)];
        assert_eq!(
            super::resolve_face_operand_support_candidate(&operand),
            Some(10)
        );
        operand.recipe_references[0].candidate_faces.push(face(11));
        assert_eq!(
            super::resolve_face_operand_support_candidate(&operand),
            None
        );
        operand.recipe_references[0].candidate_faces.truncate(1);
        operand.historical_support_contexts[0].changed_preceding_face_slots = vec![12];
        assert_eq!(
            super::resolve_face_operand_support_candidate(&operand),
            Some(12)
        );
        operand.recipe_references[0].candidate_faces.clear();
        assert_eq!(
            super::resolve_face_operand_support_candidate(&operand),
            None
        );
    }

    #[test]
    fn historical_face_group_resolves_historical_selection() {
        let (mut operand, group, _) = start_geometry_fixture();
        operand.resolved_face_slots = vec![10];
        let scope = loft_scope();
        let selection = resolved_historical_face_group(
            &scope,
            scope.previous_history_state_id(),
            &group,
            std::slice::from_ref(&operand),
        )
        .unwrap();
        assert!(matches!(selection, super::FaceSelection::Historical { .. }));
    }

    #[test]
    fn surface_delete_face_history_set_requires_complete_changed_one_to_one_support() {
        let mut operand = surface_delete_face_operand();
        assert_eq!(
            resolve_surface_delete_face_history_set(&operand),
            Some(vec![10, 11])
        );

        operand.historical_support_contexts[1]
            .changed_preceding_face_slots
            .clear();
        assert_eq!(resolve_surface_delete_face_history_set(&operand), None);

        operand.historical_support_contexts[1].changed_preceding_face_slots = vec![11];
        operand.historical_support_contexts[1].preceding_face_slots = vec![10, 11];
        assert_eq!(resolve_surface_delete_face_history_set(&operand), None);
    }

    pub(crate) fn start_geometry_fixture(
    ) -> (DesignFaceOperand, DesignConstructionOperandGroup, Vec<Face>) {
        let operand: DesignFaceOperand = json::from_value(cadmpeg_core::json!({
            "id": "f3d:test:face-operand#200",
            "scope_record_index": 100,
            "scope_reference_ordinal": 0,
            "group_record_index": 150,
            "group_member_ordinal": 0,
            "record_index": 200,
            "byte_offset": 0,
            "class_tag": "271",
            "paired_byte_offset": 325,
            "paired_class_tag": "261",
            "recipe_record_index": 203,
            "recipe_record_byte_offset": 341,
            "recipe_id": "f3d:test:recipe#201",
            "recipe_prefix_offset": 352,
            "recipe_prefix_bytes": "",
            "recipe_references": [{
                "selector": 1,
                "selector_offset": 0,
                "token": "support",
                "token_offset": 0,
                "design_reference": 201,
                "design_reference_offset": 0,
                "candidate_faces": ["f3d:brep:entity#10"]
            }],
            "recipe_kind": "bounded_face",
            "recipe_program_offset": 0,
            "recipe_program": [0, -1, 1],
            "recipe_node_offsets": [0],
            "recipe_nodes": [{
                "byte_offset": 0,
                "end_byte_offset": 12,
                "program": [0, -1, 1],
                "recipe_structure": {
                    "root": 0,
                    "prelude": [0, 2],
                    "sides": [
                        {"field_count": 1, "header_value": 0, "scalars": [], "payload_prefix": [], "payload_entry_count": 0, "entries": []},
                        {"field_count": 1, "header_value": 0, "scalars": [], "payload_prefix": [], "payload_entry_count": 0, "entries": []}
                    ],
                    "postlude": []
                }
            }],
            "candidate_faces": [],
            "unreferenced_candidate_faces": [],
            "alternate_selector_candidate_faces": [],
            "preceding_candidate_faces": [],
            "changed_candidate_faces": [],
            "historical_support_contexts": [],
            "resolved_face_slots": [],
            "next_record_index": 202,
            "next_byte_offset": 469
        }))
        .expect("nested bounded-face operand");
        let group: DesignConstructionOperandGroup = json::from_value(cadmpeg_core::json!({
            "id": "f3d:test:construction-group#150",
            "scope_record_index": 100,
            "scope_reference_ordinal": 0,
            "record_index": 150,
            "byte_offset": 0,
            "class_tag": "338",
            "role": 0,
            "members": [200],
            "member_offsets": [0],
            "frame": {
                "member_count_offset": 0,
                "opaque_index": 1,
                "opaque_index_offset": 18,
                "opaque_scalar": 0.0,
                "opaque_scalar_offset": 22,
                "variant": false
            },
            "role_offset": 0,
            "paired_class_tag": "261",
            "paired_byte_offset": 0
        }))
        .expect("FromFace group");
        let faces = vec![Face {
            id: face(10),
            shell: ShellId::mint("test:model:shell#shell").expect("identity grammar"),
            surface: SurfaceId::mint("test:model:surface#surface").expect("identity grammar"),
            sense: Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        }];
        (operand, group, faces)
    }
}
