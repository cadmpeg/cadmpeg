// SPDX-License-Identifier: Apache-2.0
//! Removed faces of a `Shell` feature, from the faces that its transition walls.

use crate::history_records::surface_rows::{Carrier, StateRows};
use crate::history_records::{AsmHistoricalTopology, AsmHistoricalTransition, AsmHistory};
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupEntity, DesignGroupSelection,
};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::geometry::parallel;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeSet, HashMap, HashSet};

const MM_PER_CM: f64 = 10.0;

/// Millimetres between a wall offset and the offset that the thickness states.
const SHELL_WALL_POSITION_TOLERANCE: f64 = 1.0e-6;
/// Sine of the angle between two directions that a wall keeps parallel.
const SHELL_WALL_DIRECTION_TOLERANCE: f64 = 1.0e-9;

/// Whether `wall` is the wall of `face` at `offset`: a parallel plane at that
/// distance along the normal, or a cylinder on the same axis line whose radius
/// differs by that distance.
fn walls(face: Carrier<'_>, wall: Carrier<'_>, offset: f64) -> bool {
    let close = |value: f64| value.abs() <= SHELL_WALL_POSITION_TOLERANCE;
    match (face, wall) {
        (Carrier::Plane(face), Carrier::Plane(wall)) => {
            let planes = face.point_normal().zip(wall.point_normal());
            planes
                .and_then(|(face, wall)| {
                    parallel::planes(face, wall, SHELL_WALL_DIRECTION_TOLERANCE)
                })
                .is_some_and(|(_, distance)| close(distance.abs() - offset))
        }
        (Carrier::Cylinder(face), Carrier::Cylinder(wall)) => {
            let axes = face.axis_line().zip(wall.axis_line());
            close((wall.radius - face.radius).abs() - offset)
                && axes
                    .and_then(|(face, wall)| {
                        parallel::lines(face, wall, SHELL_WALL_DIRECTION_TOLERANCE)
                    })
                    .is_some_and(|(_, distance)| close(distance))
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

pub(super) struct ShellWallJob {
    pub(super) entry_index: usize,
    pub(super) state_index: usize,
    scope_id: String,
    group_index: usize,
    previous_state_id: i64,
    members: Vec<u32>,
    offset: f64,
}

pub(super) struct ShellWallPlan {
    count: usize,
}

pub(super) fn prepare_shell_wall_selections(
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    scope_histories: &HashMap<String, String>,
    histories: &[AsmHistory],
) -> (ShellWallPlan, Vec<(usize, usize, ShellWallJob)>) {
    let mut jobs = Vec::new();
    let mut entry_index = 0usize;
    for scope in scopes {
        let DesignScopePayload::Shell(Some(stored)) = scope.payload() else {
            continue;
        };
        let inside = stored.thickness.get();
        if stored
            .outside
            .as_ref()
            .is_some_and(|outside| outside.thickness.get().to_bits() != inside.to_bits())
        {
            continue;
        }
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let held = |id: &str, record: u32| {
            native_stream(id) == Some(stream) && record == scope.record_index
        };
        let mut matching = groups.iter().enumerate().filter(|(_, group)| {
            group.role() == DesignOperandRole::ROLE_0X10
                && !group.members().is_empty()
                && held(&group.id, group.scope_record_index)
        });
        let (Some((group_index, group)), None) = (matching.next(), matching.next()) else {
            continue;
        };
        let Some(found) = super::face_selections::scope_selection_state(
            scope,
            scope_histories,
            histories,
            |_, _| false,
        ) else {
            continue;
        };
        let history = &histories[found.history];
        let previous = &history.states()[found.previous];
        let state = &history.states()[found.state];
        if state.transition.is_none() {
            continue;
        }
        let members = group
            .members()
            .iter()
            .map(|member| member.value)
            .collect::<Vec<_>>();
        jobs.push((
            found.history,
            found.previous,
            ShellWallJob {
                entry_index,
                state_index: found.state,
                scope_id: scope.id.clone(),
                group_index,
                previous_state_id: previous.state_id,
                members,
                offset: inside * MM_PER_CM,
            },
        ));
        entry_index += 1;
    }
    (ShellWallPlan { count: entry_index }, jobs)
}

pub(super) fn visit_shell_wall_job(
    history: &AsmHistory,
    previous_topology: &AsmHistoricalTopology,
    output_topology: Option<&AsmHistoricalTopology>,
    job: &ShellWallJob,
) -> Option<(usize, ShellWallSelection)> {
    let state = history.states().get(job.state_index)?;
    let transition = state.transition.as_ref()?;
    let owned;
    let output = match output_topology {
        Some(topo) => topo,
        None => {
            owned = history.topology(state)?;
            &owned
        }
    };
    let faces = removed_face_selection(
        &job.members,
        job.offset,
        transition,
        previous_topology,
        output,
    )?;
    Some((
        job.entry_index,
        ShellWallSelection {
            scope_id: job.scope_id.clone(),
            group_index: job.group_index,
            previous_state_id: job.previous_state_id,
            faces,
        },
    ))
}

pub(super) fn finish_shell_wall_selections(
    plan: &ShellWallPlan,
    outcomes: impl IntoIterator<Item = (usize, ShellWallSelection)>,
    groups: &mut [DesignConstructionOperandGroup],
    operands: &[DesignFaceOperand],
) -> Vec<ShellWallSelection> {
    let mut slots: Vec<Option<ShellWallSelection>> = (0..plan.count).map(|_| None).collect();
    for (entry_index, selection) in outcomes {
        if let Some(slot) = slots.get_mut(entry_index) {
            *slot = Some(selection);
        }
    }
    let mut selections = Vec::new();
    for selection in slots.into_iter().flatten() {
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

#[cfg(test)]
fn find_shell_wall_selection(
    scope: &DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
    scope_histories: &HashMap<String, String>,
    histories: &[AsmHistory],
) -> Option<ShellWallSelection> {
    let (plan, jobs) = prepare_shell_wall_selections(
        std::slice::from_ref(scope),
        groups,
        scope_histories,
        histories,
    );
    let (history_index, previous_index, job) = jobs.into_iter().next()?;
    let history = &histories[history_index];
    let previous = history.topology(&history.states()[previous_index])?;
    let mut out = Vec::new();
    if let Some(found) = visit_shell_wall_job(history, &previous, None, &job) {
        out.push(found);
    }
    let _ = plan;
    out.into_iter().next().map(|(_, s)| s)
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
#[cfg(test)]
pub(crate) fn bind_shell_wall_selections(
    scopes: &[DesignParameterScope],
    groups: &mut [DesignConstructionOperandGroup],
    operands: &[DesignFaceOperand],
    scope_histories: &HashMap<String, String>,
    histories: &[AsmHistory],
) -> Vec<ShellWallSelection> {
    let (plan, jobs) = prepare_shell_wall_selections(scopes, groups, scope_histories, histories);
    let batches = super::binding_histories::visit_histories_with_topology(
        super::binding_histories::BindingHistories::Shared(histories),
        jobs,
        true,
        |all,
         history_index,
         _previous_index,
         topology,
         group,
         out: &mut Vec<(usize, ShellWallSelection)>| {
            let Some(history) = all.get(history_index) else {
                return;
            };
            for job in group {
                if let Some(found) = visit_shell_wall_job(history, topology, None, &job) {
                    out.push(found);
                }
            }
        },
    );
    finish_shell_wall_selections(&plan, batches.into_iter().flatten(), groups, operands)
}

/// A loss for each Shell scope whose face recipes and whose walls select
/// different removed faces, reusing selections from `bind_shell_wall_selections`.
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
