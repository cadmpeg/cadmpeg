// SPDX-License-Identifier: Apache-2.0
//! Faces that a `DeleteFace` group selects, from the faces that its operation
//! deletes.

use super::face_boundaries::{face_turnover_across_state_chain, FaceTurnover};
use super::face_recipe::MAX_FACE_RECIPE_MATCH_WORK;
use super::fallback_face::Withdrawals;
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_core::matching;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::states::{histories_of_scope, scope_state_pair};
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistory, FamilySlots};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use std::collections::{BTreeSet, HashMap};

struct Member {
    record_index: u32,
    operands: Vec<usize>,
    face: Option<i64>,
    candidates: Option<BTreeSet<i64>>,
}

pub(super) fn bind_delete_face_groups(
    operands: &mut [DesignFaceOperand],
    scopes: &[DesignParameterScope],
    operand_groups: &[DesignConstructionOperandGroup],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
    withdrawals: &mut Withdrawals,
) {
    for scope in scopes
        .iter()
        .filter(|scope| scope.kind() == DesignFeatureKind::DeleteFace)
    {
        let Some(group) = face_group(scope, operand_groups) else {
            continue;
        };
        let Some(members) = members(group, operands, withdrawals) else {
            continue;
        };
        if members.iter().all(|member| member.face.is_some()) {
            continue;
        }
        let Some(faces) = remaining_faces(scope, &members, histories, scope_histories) else {
            continue;
        };
        let open = members
            .iter()
            .filter(|member| member.face.is_none())
            .collect::<Vec<_>>();
        let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        let faces = match assign(&open, &faces, &work) {
            Ok(Some(faces)) => faces,
            Ok(None) => continue,
            Err(BudgetExhausted) => {
                withdrawals.losses.push(
                    crate::loss::F3dLossCode::FaceRecipeMatchWorkExceeded.note(format!(
                        "Delete Face group {} exhausted MAX_FACE_RECIPE_MATCH_WORK while assigning the deleted faces to its members; its source recipes are retained.",
                        group.id
                    )),
                );
                continue;
            }
        };
        let selected = open
            .into_iter()
            .zip(faces)
            .map(|(member, face)| {
                for &index in &member.operands {
                    operands[index].resolved_face_slots = vec![face];
                    operands[index].resolved_active_face = None;
                }
                (member.record_index, face)
            })
            .collect::<Vec<_>>();
        withdrawals.losses.push(
            crate::loss::F3dLossCode::FeatureDeleteFaceTransitionFacesAssumed.note(format!(
                "Delete Face group {} selects deleted faces for the members that have no face from their recipes, as (member, face) {selected:?}: the operation deletes as many faces as the group has members, and each member is assumed to select one of them. A member takes one of its deleted candidates, and any other member the next face in slot order.",
                group.id
            )),
        );
    }
}

fn assign(
    members: &[&Member],
    faces: &BTreeSet<i64>,
    work: &WorkBudget,
) -> Result<Option<Vec<i64>>, BudgetExhausted> {
    let candidates = members
        .iter()
        .filter_map(|member| member.candidates.as_ref())
        .collect::<Vec<_>>();
    let matching = matching::complete_within(
        candidates.len(),
        |item| candidates[item].intersection(faces).copied(),
        || work.charge().then_some(()).ok_or(BudgetExhausted),
    )?;
    let Some(matching) = matching else {
        return Ok(None);
    };
    let chosen = matching.into_partners();
    let taken = chosen.iter().copied().collect::<BTreeSet<_>>();
    let mut chosen = chosen.into_iter();
    let mut left = faces.difference(&taken).copied();
    Ok(members
        .iter()
        .map(|member| match member.candidates {
            Some(_) => chosen.next(),
            None => left.next(),
        })
        .collect())
}

fn face_group<'a>(
    scope: &DesignParameterScope,
    operand_groups: &'a [DesignConstructionOperandGroup],
) -> Option<&'a DesignConstructionOperandGroup> {
    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)?;
    let mut groups = operand_groups.iter().filter(|group| {
        group.scope_record_index == scope.record_index
            && cadmpeg_f3d_native::ids::native_stream(&group.id) == Some(stream)
    });
    let group = groups.next()?;
    (groups.next().is_none()
        && group.scope_reference_ordinal == 0
        && group.role() == DesignOperandRole::ROLE_0X10)
        .then_some(group)
}

fn members(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
    withdrawals: &Withdrawals,
) -> Option<Vec<Member>> {
    let stream = cadmpeg_f3d_native::ids::native_stream(&group.id)?;
    let mut by_record = FastMap::<u32, Vec<usize>>::default();
    for (index, operand) in operands.iter().enumerate() {
        if operand.scope_record_index == group.scope_record_index
            && operand.group_record_index() == Some(group.record_index)
            && cadmpeg_f3d_native::ids::native_stream(&operand.id) == Some(stream)
        {
            by_record
                .entry(operand.record_index())
                .or_default()
                .push(index);
        }
    }
    let mut seen = FastSet::default();
    group
        .members()
        .iter()
        .map(|member| member.value)
        .filter(|record| seen.insert(*record))
        .map(|record_index| {
            let held = by_record.remove(&record_index)?;
            let faces = held
                .iter()
                .flat_map(|&index| operands[index].resolved_face_slots.iter().copied())
                .collect::<BTreeSet<_>>();
            let kept = held
                .iter()
                .any(|&index| withdrawals.kept_readings.contains(&operands[index].id));
            let candidates = held.iter().find_map(|&index| {
                withdrawals
                    .deleted_candidates
                    .get(&operands[index].id)
                    .cloned()
            });
            (faces.len() <= 1 && !kept).then(|| Member {
                record_index,
                operands: held,
                face: faces.first().copied(),
                candidates,
            })
        })
        .collect()
}

fn remaining_faces(
    scope: &DesignParameterScope,
    members: &[Member],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Option<BTreeSet<i64>> {
    let (history, state, previous) = scope_state_pair(
        scope,
        histories_of_scope(&scope.id, scope_histories, histories),
    )?;
    let turnover = face_turnover_across_state_chain(history, state, previous.state_id)?;
    if turnover.deleted.len() != members.len() {
        return None;
    }
    let mut remaining = turnover.deleted.clone();
    if !members
        .iter()
        .filter_map(|member| member.face)
        .all(|face| remaining.remove(&face))
    {
        return None;
    }
    let preceding = history.topology(previous)?;
    let slots = FamilySlots::new(&preceding.faces);
    if !turnover.deleted.iter().all(|face| slots.contains(*face)) {
        return None;
    }
    if !turnover.inserted.is_empty() {
        let result = history.topology(state)?;
        if replaces_a_face(&turnover, &preceding, &result) {
            return None;
        }
    }
    Some(remaining)
}

fn replaces_a_face(
    turnover: &FaceTurnover,
    preceding: &AsmHistoricalTopology,
    result: &AsmHistoricalTopology,
) -> bool {
    let surfaces = |topology: &AsmHistoricalTopology, faces: &BTreeSet<i64>| {
        topology
            .face_surfaces
            .iter()
            .filter(|binding| faces.contains(&binding.entity))
            .map(|binding| binding.carrier)
            .collect::<FastSet<_>>()
    };
    !turnover.deleted.is_disjoint(&turnover.inserted)
        || !surfaces(preceding, &turnover.deleted)
            .is_disjoint(&surfaces(result, &turnover.inserted))
}

#[cfg(test)]
mod tests;
