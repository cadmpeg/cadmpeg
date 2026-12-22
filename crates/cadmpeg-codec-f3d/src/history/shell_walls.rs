// SPDX-License-Identifier: Apache-2.0
//! Removed faces of a `Shell` feature, from the faces that its transition walls.

use super::surface_rows::{Carrier, StateRows};
use crate::history_records::{AsmHistoricalTopology, AsmHistoricalTransition, AsmHistory};
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupEntity, DesignGroupSelection,
};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeSet, HashMap, HashSet};

const MM_PER_CM: f64 = 10.0;

/// Millimetres between a wall offset and the offset that the thickness states.
const SHELL_WALL_POSITION_TOLERANCE: f64 = 1.0e-6;
/// Cross product of two unit directions that a wall keeps parallel.
const SHELL_WALL_DIRECTION_TOLERANCE: f64 = 1.0e-9;

fn parallel(left: Vector3, right: Vector3) -> bool {
    match (left.unit(), right.unit()) {
        (Some(left), Some(right)) => left.cross(right).norm() <= SHELL_WALL_DIRECTION_TOLERANCE,
        _ => false,
    }
}

/// Whether `wall` is the wall of `face` at `offset`: a parallel plane at that
/// distance along the normal, or a cylinder on the same axis line whose radius
/// differs by that distance.
fn walls(face: Carrier<'_>, wall: Carrier<'_>, offset: f64) -> bool {
    let close = |value: f64| value.abs() <= SHELL_WALL_POSITION_TOLERANCE;
    match (face, wall) {
        (Carrier::Plane(face), Carrier::Plane(wall)) => {
            let Some(normal) = face.normal.unit() else {
                return false;
            };
            parallel(face.normal, wall.normal)
                && close(wall.origin.vector_from(face.origin).dot(normal).abs() - offset)
        }
        (Carrier::Cylinder(face), Carrier::Cylinder(wall)) => {
            let Some(axis) = face.axis.unit() else {
                return false;
            };
            parallel(face.axis, wall.axis)
                && wall.origin.vector_from(face.origin).cross(axis).norm()
                    <= SHELL_WALL_POSITION_TOLERANCE
                && close((wall.radius - face.radius).abs() - offset)
        }
        _ => false,
    }
}

/// Faces of the input state that a `Shell` feature removes, sorted.
///
/// The shell walls every face that it keeps with a face at the wall offset,
/// and it opens every removed face, so the transition updates or deletes it.
/// When every face that the transition updates or deletes has a plane or
/// cylinder row, the changed faces without a wall therefore hold the removed
/// faces, so a set with one face per distinct member is the selection.
fn removed_face_selection(
    members: &[u32],
    offset: f64,
    transition: &AsmHistoricalTransition,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<Vec<i64>> {
    if offset <= SHELL_WALL_POSITION_TOLERANCE {
        return None;
    }
    let input_rows = StateRows::new(input);
    let output_rows = StateRows::new(output);
    let mut output_carriers = Vec::new();
    for &face in &output.faces {
        if let Some(carrier) = output_rows.carrier(face) {
            output_carriers.push(carrier);
        }
    }
    let changed = transition
        .topology
        .faces
        .updated
        .iter()
        .chain(&transition.topology.faces.deleted)
        .copied()
        .collect::<BTreeSet<_>>();
    let mut removed = Vec::new();
    for face in changed {
        let carrier = input_rows.carrier(face)?;
        if !output_carriers
            .iter()
            .any(|wall| walls(carrier, *wall, offset))
        {
            removed.push(face);
        }
    }
    let distinct_members = members.iter().collect::<HashSet<_>>().len();
    (!removed.is_empty() && removed.len() == distinct_members).then_some(removed)
}

/// The role-`0x10` group, input state ID, and transition-derived removed face
/// slots of one `Shell` scope, where its thickness and transition prove them.
pub(crate) struct ShellWallSelection {
    scope_id: String,
    group_index: usize,
    previous_state_id: i64,
    faces: Vec<i64>,
}

fn find_shell_wall_selection(
    scope: &DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
    scope_histories: &HashMap<String, String>,
    histories: &[AsmHistory],
) -> Option<ShellWallSelection> {
    let DesignScopePayload::Shell(Some(stored)) = scope.payload() else {
        return None;
    };
    let inside = stored.thickness.get();
    let outside = stored
        .wall_slots
        .as_ref()
        .and_then(|slots| slots.outside.as_ref());
    if outside.is_some_and(|outside| outside.thickness.get().to_bits() != inside.to_bits()) {
        return None;
    }
    let stream = native_stream(&scope.id)?;
    let held =
        |id: &str, record: u32| native_stream(id) == Some(stream) && record == scope.record_index;
    let mut matching = groups.iter().enumerate().filter(|(_, group)| {
        group.role() == DesignOperandRole::ROLE_0X10
            && !group.members().is_empty()
            && held(&group.id, group.scope_record_index)
    });
    let ((group_index, group), None) = (matching.next()?, matching.next()) else {
        return None;
    };
    let members = group
        .members()
        .iter()
        .map(|member| member.value)
        .collect::<Vec<_>>();
    let found = super::face_selections::scope_selection_state(
        scope,
        scope_histories,
        histories,
        |_, _| false,
    )?;
    let history = &histories[found.history];
    let previous = &history.states()[found.previous];
    let state = &history.states()[found.state];
    let faces = removed_face_selection(
        &members,
        inside * MM_PER_CM,
        state.transition.as_ref()?,
        &*history.topology(previous)?,
        &*history.topology(state)?,
    )?;
    Some(ShellWallSelection {
        scope_id: scope.id.clone(),
        group_index,
        previous_state_id: previous.state_id,
        faces,
    })
}

fn all_members_have_unique_resolved_face(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
) -> bool {
    let Some(stream) = native_stream(&group.id) else {
        return false;
    };
    group.members().iter().enumerate().all(|(ordinal, member)| {
        let Ok(ordinal) = u32::try_from(ordinal) else {
            return false;
        };
        let mut matching = operands.iter().filter(|operand| {
            native_stream(&operand.id) == Some(stream)
                && operand.scope_record_index == group.scope_record_index
                && operand.group_record_index() == Some(group.record_index)
                && operand.group_member_ordinal() == Some(ordinal)
                && operand.record_index() == member.value
        });
        let (Some(operand), None) = (matching.next(), matching.next()) else {
            return false;
        };
        operand.resolved_face_slots.len() == 1
    })
}

/// Bind each `Shell` removed-face group whose recipes do not resolve to the
/// removed faces proven by wall comparison across its input-to-output transition,
/// returning the computed selections for reuse when reporting wall-vs-recipe losses.
pub(crate) fn bind_shell_wall_selections(
    scopes: &[DesignParameterScope],
    groups: &mut [DesignConstructionOperandGroup],
    operands: &[DesignFaceOperand],
    scope_histories: &HashMap<String, String>,
    histories: &[AsmHistory],
) -> Vec<ShellWallSelection> {
    let mut selections = Vec::new();
    for scope in scopes {
        let Some(selection) = find_shell_wall_selection(scope, groups, scope_histories, histories)
        else {
            continue;
        };
        let group = &mut groups[selection.group_index];
        if group.selected.is_none() && !all_members_have_unique_resolved_face(group, operands) {
            let filled = match selection.faces.as_slice() {
                [slot] => Some(*slot),
                _ => None,
            };
            let member_slots = group.members().iter().map(|_| filled).collect();
            group.selected = Some(DesignGroupSelection {
                entity: DesignGroupEntity::Face,
                state_id: selection.previous_state_id,
                slots: selection.faces.clone(),
                member_slots,
                inferred: false,
                member_evidence: Vec::new(),
            });
        }
        selections.push(selection);
    }
    selections
}

/// A loss for each Shell scope whose face recipes and whose walls select
/// different removed faces, reusing selections from [`bind_shell_wall_selections`].
pub(crate) fn losses_from_selections(
    selections: &[ShellWallSelection],
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignFaceOperand],
) -> Vec<LossNote> {
    selections
        .iter()
        .filter_map(|selection| {
            let group = groups.get(selection.group_index)?;
            let recipes = crate::design::face_resolve::historical_face_group_slots(
                group,
                operands,
                crate::design::face_resolve::FaceGroupMembers::Resolved,
            )?
            .into_iter()
            .collect::<BTreeSet<_>>();
            if recipes.is_empty() {
                return None;
            }
            dispute(&selection.scope_id, &recipes, &selection.faces)
        })
        .collect()
}

/// A loss for each Shell scope whose face recipes and whose walls select
/// different removed faces.
#[cfg(test)]
pub(crate) fn losses(
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    operands: &[DesignFaceOperand],
    scope_histories: &HashMap<String, String>,
    histories: &[AsmHistory],
) -> Vec<LossNote> {
    let selections: Vec<_> = scopes
        .iter()
        .filter_map(|scope| find_shell_wall_selection(scope, groups, scope_histories, histories))
        .collect();
    losses_from_selections(&selections, groups, operands)
}

fn dispute(scope: &str, recipes: &BTreeSet<i64>, walls: &[i64]) -> Option<LossNote> {
    (*recipes != walls.iter().copied().collect()).then(|| {
        F3dLossCode::FeatureShellRemovedFacesAssumed.note(format!(
            "Shell {scope} has recipe removed faces {recipes:?} and wall-derived removed faces {walls:?}; the recipe faces are retained (DR-223)."
        ))
    })
}

#[cfg(test)]
mod tests;
