// SPDX-License-Identifier: Apache-2.0
//! Take the named face that an Extrude starts at, where the recipe of its start
//! member selects none and the stored states show one
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use cadmpeg_f3d_native::history_records::fast_map::FastSet;

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;

use super::extrude_target::{changed_faces, exact_plane, profile_frame, Inputs};
use super::face_boundaries::face_changes_across_state_chain;
use super::face_recipe::own_name::named_faces;
use super::face_selections::scope_selection_state;
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::sketches::Sketch;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::{AsmHistoricalPlane, AsmHistoricalTopology};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

struct Travel {
    sweep: Vector3,
    length: f64,
    offset: f64,
}

struct Change<'a> {
    before: &'a AsmHistoricalTopology,
    changed: FastSet<i64>,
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
            (plane.normal.dot(travel.sweep).abs() - 1.0).abs() <= self.angular_tolerance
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
    let TravelSides::One(TravelEnd::Distance { length, .. }) = extrusion.travel.sides else {
        return None;
    };
    if input.places.contains_key(group) {
        return None;
    }
    let travel = Travel {
        sweep: profile_frame(&extrusion.profile, sketches)?
            .normal
            .get()
            .unit()?,
        length: extrusion.travel.sign()? * length,
        offset: *offset,
    };
    let group = sole(input.groups.iter().filter(|held| held.id == *group))?;
    let [member] = group.members() else {
        return None;
    };
    let is_member = |operand: &&mut DesignFaceOperand| {
        operand.scope_record_index == group.scope_record_index
            && operand.group_record_index() == Some(group.record_index)
            && operand.record_index() == member.value
            && native_stream(&operand.id) == native_stream(&group.id)
    };
    let operand = sole(input.operands.iter_mut().filter(is_member))?;
    if !operand.resolved_face_slots.is_empty() || operand.resolved_active_face.is_some() {
        return None;
    }
    let state = scope_selection_state(
        extrusion.scope,
        input.scope_histories,
        input.histories,
        |_, _| true,
    )?;
    let history = &input.histories[state.history];
    let current = &history.states()[state.state];
    let previous = &history.states()[state.previous];
    let (before, after) = history.topology(previous).zip(history.topology(current))?;
    let change = Change {
        before: &before,
        changed: face_changes_across_state_chain(history, current, previous.state_id)?,
        caps: changed_faces(history, current, previous)?
            .into_iter()
            .filter_map(|face| exact_plane(&after, face))
            .collect(),
        linear_tolerance: input.linear_tolerance,
        angular_tolerance: input.angular_tolerance,
    };
    let face = sole(
        named_faces(operand, &before)
            .into_iter()
            .filter(|face| change.starts_at(*face, &travel) == Some(true)),
    )?;
    operand.resolved_face_slots = vec![face];
    Some(F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
        "Extrude start {} selects preceding face {face} by the names of the first prefix operand of its recipe: no complete face boundary confirms the selection, the Extrude changes this face, and one of its planes lies at the stored distance from there (DR-335).",
        operand.id
    )))
}

#[cfg(test)]
mod tests;
