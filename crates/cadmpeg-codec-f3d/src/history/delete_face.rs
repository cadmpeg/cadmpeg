// SPDX-License-Identifier: Apache-2.0
//! Faces that a `DeleteFace` group selects, from the faces that its operation
//! deletes.

use super::face_boundaries::{face_turnover_across_state_chain, FaceTurnover};
use super::face_recipe::MAX_FACE_RECIPE_MATCH_WORK;
use super::fallback_face::Withdrawals;
use crate::history_records::states::{
    bound_history_state_pair, bound_scope_history, effective_scope_previous_history_state_id,
    unique_history_state_pair,
};
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory, FamilySlots};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

/// One distinct member of a group: its record index, its operands, the face
/// that they select, and the deleted faces that its recipe leaves as
/// candidates.
struct Member {
    record_index: u32,
    operands: Vec<usize>,
    face: Option<i64>,
    candidates: Option<BTreeSet<i64>>,
}

/// Select the deleted faces for the members of each `DeleteFace` group that
/// the operand rules leave without a face, under a loss. A recipe that names a
/// kept face contradicts the count of its group, which then stays native.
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

/// One face of `faces` for each of `members`, which are as many. The members
/// with candidates each take one of them, and the others take what is left in
/// increasing slot order. `None` where the candidates allow no such assignment.
fn assign(
    members: &[&Member],
    faces: &BTreeSet<i64>,
    work: &WorkBudget,
) -> Result<Option<Vec<i64>>, BudgetExhausted> {
    let mut chosen = vec![None; members.len()];
    let mut owners = BTreeMap::<i64, usize>::new();
    for (start, member) in members.iter().enumerate() {
        if member.candidates.is_none() {
            continue;
        }
        // Search a free face through the faces that earlier members can swap.
        let mut found_by = BTreeMap::<i64, usize>::new();
        let mut queue = VecDeque::from([start]);
        let mut free = None;
        'search: while let Some(at) = queue.pop_front() {
            for &face in members[at].candidates.iter().flatten() {
                if !work.charge_by(1) {
                    return Err(BudgetExhausted);
                }
                if !faces.contains(&face) || found_by.contains_key(&face) {
                    continue;
                }
                found_by.insert(face, at);
                if let Some(&owner) = owners.get(&face) {
                    queue.push_back(owner);
                } else {
                    free = Some(face);
                    break 'search;
                }
            }
        }
        let Some(mut face) = free else {
            return Ok(None);
        };
        while let Some(&at) = found_by.get(&face) {
            owners.insert(face, at);
            let Some(previous) = chosen[at].replace(face) else {
                break;
            };
            face = previous;
        }
    }
    let mut left = faces
        .iter()
        .copied()
        .filter(|face| !owners.contains_key(face));
    Ok(chosen
        .into_iter()
        .map(|face| face.or_else(|| left.next()))
        .collect())
}

/// The sole operand group of `scope`, where it is a face group.
fn face_group<'a>(
    scope: &DesignParameterScope,
    operand_groups: &'a [DesignConstructionOperandGroup],
) -> Option<&'a DesignConstructionOperandGroup> {
    let stream = crate::ids::native_stream(&scope.id)?;
    let mut groups = operand_groups.iter().filter(|group| {
        group.scope_record_index == scope.record_index
            && crate::ids::native_stream(&group.id) == Some(stream)
    });
    let group = groups.next()?;
    (groups.next().is_none()
        && group.scope_reference_ordinal == 0
        && group.role() == DesignOperandRole::ROLE_0X10)
        .then_some(group)
}

/// The distinct members of `group` in stored order. `None` where a member has
/// no operand, selects several faces, or has a recipe that names a kept face.
fn members(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
    withdrawals: &Withdrawals,
) -> Option<Vec<Member>> {
    let stream = crate::ids::native_stream(&group.id)?;
    let mut by_record = HashMap::<u32, Vec<usize>>::new();
    for (index, operand) in operands.iter().enumerate() {
        if operand.scope_record_index == group.scope_record_index
            && operand.group_record_index() == Some(group.record_index)
            && crate::ids::native_stream(&operand.id) == Some(stream)
        {
            by_record
                .entry(operand.record_index())
                .or_default()
                .push(index);
        }
    }
    let mut seen = HashSet::new();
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

/// The faces that the operation of `scope` deletes and that no member of
/// `members` selects yet, in increasing slot order.
fn remaining_faces(
    scope: &DesignParameterScope,
    members: &[Member],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Option<BTreeSet<i64>> {
    let (history, state, previous) = state_pair(scope, histories, scope_histories)?;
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

/// Whether an inserted face is a deleted face again: under the same slot, or
/// under a new slot on the same surface. The healing of a neighbour face can
/// rebuild it this way.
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
            .collect::<HashSet<_>>()
    };
    !turnover.deleted.is_disjoint(&turnover.inserted)
        || !surfaces(preceding, &turnover.deleted)
            .is_disjoint(&surfaces(result, &turnover.inserted))
}

/// The history of `scope`, the state that it makes and the state before it.
fn state_pair<'a>(
    scope: &DesignParameterScope,
    histories: &'a [AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Option<(&'a AsmHistory, &'a AsmDeltaState, &'a AsmDeltaState)> {
    let state_id = scope.history_state_id()?;
    if scope_histories.contains_key(&scope.id) {
        let bound = bound_scope_history(&scope.id, scope_histories, histories)?;
        let previous =
            effective_scope_previous_history_state_id(scope, std::slice::from_ref(bound))?;
        bound_history_state_pair(&scope.id, state_id, previous, scope_histories, histories)
    } else {
        let previous = effective_scope_previous_history_state_id(scope, histories)?;
        unique_history_state_pair(histories, state_id, previous)
    }
}

#[cfg(test)]
mod tests;
