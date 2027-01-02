// SPDX-License-Identifier: Apache-2.0
//! Take the named face that an Extrude starts at, where the recipe of its start
//! member selects none and the stored states show one
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use cadmpeg_f3d_native::history_records::fast_map::FastSet;

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;

use super::extrude_target::{
    aligned, changed_faces, exact_plane, profile_frame, sole_face_member_by_id, Inputs,
};
use super::face_boundaries::face_changes_across_state_chain;
use super::face_recipe::own_name::{faces_with_every_name, named_faces};
use super::face_recipe::MAX_FACE_RECIPE_MATCH_WORK;
use super::face_selections::scope_selection_state;
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::sketches::Sketch;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_f3d_native::history_records::{AsmHistoricalPlane, AsmHistoricalTopology};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

struct Travel {
    sweep: Vector3,
    length: f64,
    offset: f64,
}

impl Travel {
    fn of(extrusion: &Extrusion<'_>, sketches: &[Sketch], offset: f64) -> Option<Self> {
        let TravelSides::One(TravelEnd::Distance { length, .. }) = extrusion.travel.sides else {
            return None;
        };
        Some(Self {
            sweep: profile_frame(&extrusion.profile, sketches)?
                .normal
                .get()
                .unit()?,
            length: extrusion.travel.sign()? * length,
            offset,
        })
    }
}

struct Change<'a> {
    before: &'a AsmHistoricalTopology,
    changed: &'a FastSet<i64>,
    caps: Vec<&'a AsmHistoricalPlane>,
    linear_tolerance: f64,
    angular_tolerance: f64,
}

impl Change<'_> {
    /// Whether the Extrude changes `face`, and runs from its plane, moved by the
    /// start offset along its outward normal, to a stored plane.
    fn starts_at(&self, face: i64, travel: &Travel) -> Option<bool> {
        let plane = exact_plane(self.before, face)?;
        let across = |plane: &AsmHistoricalPlane| {
            aligned(plane.normal, travel.sweep, self.angular_tolerance)
        };
        let outward = self.before.outward_normal(face)?.unit()?;
        let start = plane.origin.translated(outward, travel.offset);
        let has_cap = self.caps.iter().copied().any(|cap| {
            let height = cap.origin.vector_from(start).dot(travel.sweep);
            across(cap) && (height - travel.length).abs() <= self.linear_tolerance
        });
        Some(self.changed.contains(&face) && across(plane) && has_cap)
    }
}

pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    sketches: &[Sketch],
    input: &mut Inputs<'_>,
) -> Vec<LossNote> {
    extrusions
        .iter()
        .filter_map(|extrusion| bind_start(extrusion, sketches, input))
        .collect()
}

fn bind_start(
    extrusion: &Extrusion<'_>,
    sketches: &[Sketch],
    input: &mut Inputs<'_>,
) -> Option<LossNote> {
    let TravelStart::Faces { group, offset } = &extrusion.travel.start else {
        return None;
    };
    if input.places.contains_key(group) {
        return None;
    }
    let operand = sole_face_member_by_id(group, input.groups, input.operands)?;
    if !operand.resolved_face_slots.is_empty() || operand.resolved_active_face.is_some() {
        return None;
    }
    let state = scope_selection_state(
        extrusion.scope,
        input.scope_histories.of(&extrusion.scope.id),
        input.histories,
        |_, _| true,
    )?;
    let history = &input.histories[state.history];
    let current = &history.states()[state.state];
    let previous = &history.states()[state.previous];
    let before = history.topology(previous)?;
    let changed = face_changes_across_state_chain(history, current, previous.state_id)?;
    let from_cap = Travel::of(extrusion, sketches, *offset).and_then(|travel| {
        let after = history.topology(current)?;
        let change = Change {
            before: &before,
            changed: &changed,
            caps: changed_faces(history, current, previous)?
                .into_iter()
                .filter_map(|face| exact_plane(&after, face))
                .collect(),
            linear_tolerance: input.linear_tolerance,
            angular_tolerance: input.angular_tolerance,
        };
        sole(
            named_faces(operand, &before)
                .into_iter()
                .filter(|face| change.starts_at(*face, &travel) == Some(true)),
        )
    });
    let Some(face) = from_cap else {
        let moved = offset.abs() > input.linear_tolerance;
        return bind_changed_namesake(operand, &before, &changed, moved);
    };
    operand.resolved_face_slots = vec![face];
    Some(F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
        "Extrude start {} selects preceding face {face} by the names of the first prefix operand of its recipe: no complete face boundary confirms the selection, the Extrude changes this face, and one of its planes lies at the stored distance from there (DR-335).",
        operand.id
    )).about(&operand.id))
}

/// Selects the one face that repeats every name of the recipe's own face and
/// that the Extrude changes. An Extrude that starts at a distance from its start
/// face, `moved`, can change another piece of that face, so then no second face
/// can repeat the names.
fn bind_changed_namesake(
    operand: &mut DesignFaceOperand,
    before: &AsmHistoricalTopology,
    changed: &FastSet<i64>,
    moved: bool,
) -> Option<LossNote> {
    let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
    let namesakes = match faces_with_every_name(operand, before, &work) {
        Ok(namesakes) => namesakes,
        Err(BudgetExhausted) => return Some(super::deleted_named_face::work_exceeded(operand)),
    };
    if moved && namesakes.len() > 1 {
        return None;
    }
    let face = sole(namesakes.into_iter().filter(|face| changed.contains(face)))?;
    operand.resolved_face_slots = vec![face];
    Some(F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
        "Extrude start {} selects preceding face {face}, the only face that repeats every name of the first prefix operand of its recipe and that the Extrude changes: no complete face boundary and no plane at the stored distance confirm the selection (DR-335).",
        operand.id
    )).about(&operand.id))
}

#[cfg(test)]
mod tests;
