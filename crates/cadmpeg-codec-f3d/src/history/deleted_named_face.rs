// SPDX-License-Identifier: Apache-2.0
//! The deleted face that alone repeats the names of a face recipe in full.

use super::face_boundaries::face_deletions_across_state_chain;
use super::face_operand_history::FaceOperandTransition;
use super::face_recipe::{own_name::deleted_face_with_every_name, MAX_FACE_RECIPE_MATCH_WORK};
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::report::loss::LossNote;

/// Selects the face of a `Loft` section that no other rule selects.
pub(super) fn bind_loft_section(
    operand: &mut DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
) -> Option<LossNote> {
    (transition.scope.kind() == DesignFeatureKind::Loft)
        .then(|| select(operand, transition))
        .flatten()
}

/// Selects the one preceding face that repeats every name of the first prefix
/// operand of `operand` in full, where `operand` has no face and the operation
/// deletes that face.
pub(super) fn select(
    operand: &mut DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
) -> Option<LossNote> {
    if !operand.resolved_face_slots.is_empty() || operand.resolved_active_face.is_some() {
        return None;
    }
    let deleted = face_deletions_across_state_chain(
        transition.history,
        transition.state,
        transition.previous.state_id,
    )?;
    let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
    match deleted_face_with_every_name(operand, transition.topology, &deleted, &work) {
        Ok(face) => {
            let face = face?;
            operand.resolved_face_slots = vec![face];
            operand.recipe_face_bindings = None;
            Some(F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
                "Face operand {} selects preceding face {face}, the only one that repeats every name of the first prefix operand of its recipe: no other rule selects a face, and the operation deletes this one.",
                operand.id
            )))
        }
        Err(BudgetExhausted) => Some(work_exceeded(operand)),
    }
}

pub(super) fn work_exceeded(operand: &DesignFaceOperand) -> LossNote {
    F3dLossCode::FaceRecipeMatchWorkExceeded.note(format!(
        "Operand {} exhausted MAX_FACE_RECIPE_MATCH_WORK while comparing the faces that repeat the names of its first prefix operand; its source recipe is retained.",
        operand.id
    ))
}
