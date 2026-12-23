// SPDX-License-Identifier: Apache-2.0
//! Faces that a `DeleteFace` group selects, from the faces that its operation
//! deletes.

use super::face_boundaries::{face_turnover_across_state_chain, FaceTurnover};
use crate::history_records::states::{
    bound_history_state_pair, bound_scope_history, effective_scope_previous_history_state_id,
    unique_history_state_pair,
};
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory, FamilySlots};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::DesignFaceOperand;
use std::collections::{BTreeSet, HashMap, HashSet};

/// One distinct member of a group: its record index, its operands, and the
/// face that they select.
struct Member {
    record_index: u32,
    operands: Vec<usize>,
    face: Option<i64>,
}

/// Select the deleted faces for the members of each `DeleteFace` group that
/// the operand rules leave without a face, under a loss.
pub(super) fn bind_delete_face_groups(
    operands: &mut [DesignFaceOperand],
    scopes: &[DesignParameterScope],
    operand_groups: &[DesignConstructionOperandGroup],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
    withdrawals: &mut super::fallback_face::Withdrawals,
) {
    for scope in scopes
        .iter()
        .filter(|scope| scope.kind() == DesignFeatureKind::DeleteFace)
    {
        let Some(group) = face_group(scope, operand_groups) else {
            continue;
        };
        let Some(members) = members(group, operands) else {
            continue;
        };
        if members.iter().all(|member| member.face.is_some()) {
            continue;
        }
        let Some(faces) = remaining_faces(scope, &members, histories, scope_histories) else {
            continue;
        };
        let open = members.iter().filter(|member| member.face.is_none());
        let selected = open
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
                "Delete Face group {} selects deleted faces for the members that no recipe binds, as (member, face) {selected:?}: the operation deletes as many faces as the group has members, and each member is assumed to select one of them, in increasing face-slot order.",
                group.id
            )),
        );
    }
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
    (groups.next().is_none() && group.role() == DesignOperandRole::ROLE_0X10).then_some(group)
}

/// The distinct members of `group` in stored order. `None` where a member has
/// no operand or selects several faces.
fn members(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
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
            (faces.len() <= 1).then(|| Member {
                record_index,
                operands: held,
                face: faces.first().copied(),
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
    if !turnover.inserted.is_empty()
        && replaces_a_face(&turnover, &preceding, &history.topology(state)?)
    {
        return None;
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
