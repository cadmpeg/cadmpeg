// SPDX-License-Identifier: Apache-2.0
//! The start face of a Hole by the names of its face selection, where neither
//! the selection nor the stored placement gives one face.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::hole::DesignPlacementFace;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::scalar::FiniteReal;

use super::{direct_hole_operand_position, drilling_direction, step_states, takes_entry};
use crate::design::scope_histories::ScopeHistories;
use crate::history::body_closures::bodies_touching_faces;
use crate::history::face_recipe::own_name::faces_with_every_name;
use crate::history::face_recipe::MAX_FACE_RECIPE_MATCH_WORK;
use cadmpeg_f3d_native::history_records::states::histories_of_scope;

pub(in crate::history) struct NamedStartJob {
    pub(in crate::history) target_index: usize,
    selection: usize,
    result_history_index: usize,
    result_state_index: usize,
    /// The entry points, or none where the Hole states no placement.
    points: Vec<[FiniteReal; 3]>,
    drilling: Option<[f64; 3]>,
}

/// The first direct face operand of a Hole, where it selects no face and the
/// carrier of the Hole names no selection of its own.
fn open_start(scope: &DesignParameterScope, operands: &[DesignFaceOperand]) -> Option<usize> {
    let position = direct_hole_operand_position(scope, operands)?;
    let operand = operands.get(position)?;
    (scope.hole_construction()?.face_selection.is_none()
        && operand.resolved_face_slots.is_empty()
        && operand.resolved_active_face.is_none())
    .then_some(position)
}

/// The face selection that the operand at `first` names as its nested record,
/// where that operand is a point-data record.
fn named_selection(operands: &[DesignFaceOperand], first: usize) -> Option<usize> {
    let point = operands.get(first)?;
    let stream = native_stream(&point.id)?;
    operands.iter().position(|operand| {
        operand.group.is_none()
            && operand.scope_record_index == point.scope_record_index
            && operand.record_index() == point.recipe_record_index()
            && native_stream(&operand.id) == Some(stream)
    })
}

/// The one face that the selection of the point-data record of an open start
/// resolves to.
pub(super) fn selected_face(
    scope: &DesignParameterScope,
    operands: &[DesignFaceOperand],
) -> Option<i64> {
    let selection = operands.get(named_selection(operands, open_start(scope, operands)?)?)?;
    match selection.resolved_face_slots.as_slice() {
        [slot] => Some(*slot),
        _ => None,
    }
}

pub(in crate::history) fn prepare(
    scopes: &[DesignParameterScope],
    operands: &[DesignFaceOperand],
    histories: &[AsmHistory],
    scope_histories: &ScopeHistories,
) -> Vec<(usize, usize, NamedStartJob)> {
    let job = |scope: &DesignParameterScope| {
        let target_index = open_start(scope, operands)?;
        let selection = named_selection(operands, target_index).unwrap_or(target_index);
        if operands.get(selection)?.resolved_face_slots.len() == 1 {
            return None;
        }
        let held = histories_of_scope(scope_histories.of(&scope.id), histories);
        let [before, after] = step_states(scope, histories, held)?;
        let (result_history_index, result_state_index) = after;
        let job = NamedStartJob {
            target_index,
            selection,
            result_history_index,
            result_state_index,
            points: scope
                .hole_construction()?
                .entry_points()
                .unwrap_or_default(),
            drilling: drilling_direction(scope),
        };
        Some((before.0, before.1, job))
    };
    scopes.iter().filter_map(job).collect()
}

/// The one plane face of `topology` that repeats every name of the selection
/// and takes the entry points. A selection that resolves to several faces
/// gives one of them. Of several such faces, the one on a body of which the
/// step updates or deletes a face.
pub(in crate::history) fn visit(
    all_histories: &[AsmHistory],
    topology: &AsmHistoricalTopology,
    operands: &[DesignFaceOperand],
    job: &NamedStartJob,
) -> Result<Option<DesignPlacementFace>, BudgetExhausted> {
    let changes = all_histories
        .get(job.result_history_index)
        .and_then(|history| history.states().get(job.result_state_index))
        .and_then(|result| result.transition.as_ref())
        .map(|transition| &transition.topology.faces);
    let (Some(changes), Some(selection)) = (changes, operands.get(job.selection)) else {
        return Ok(None);
    };
    let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
    let mut named = faces_with_every_name(selection, topology, &work)?;
    let resolved = &selection.resolved_face_slots;
    if !resolved.is_empty() {
        named.retain(|face| resolved.contains(face));
    }
    if named.is_empty() {
        return Ok(None);
    }
    let mut faces = topology
        .face_samples
        .iter()
        .filter(|sample| named.contains(&sample.face))
        .filter(|sample| takes_entry(sample, &job.points, job.drilling))
        .map(|sample| sample.face)
        .collect::<Vec<_>>();
    if faces.len() > 1 {
        let changed = changes
            .updated
            .iter()
            .chain(&changes.deleted)
            .copied()
            .collect::<Vec<_>>();
        let queries = std::iter::once(changed.as_slice())
            .chain(faces.chunks(1))
            .collect::<Vec<_>>();
        let Some(bodies) = bodies_touching_faces(topology, &queries) else {
            return Ok(None);
        };
        let Some((cut, owners)) = bodies.split_first() else {
            return Ok(None);
        };
        faces = faces
            .into_iter()
            .zip(owners)
            .filter(|(_, owners)| owners.iter().any(|body| cut.contains(body)))
            .map(|(face, _)| face)
            .collect();
    }
    Ok(match faces.as_slice() {
        [slot] => Some(DesignPlacementFace {
            slot: *slot,
            drilled: false,
            replaced: false,
            named: true,
        }),
        _ => None,
    })
}

#[cfg(test)]
mod tests;
