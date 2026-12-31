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
    let open = operand.resolved_face_slots.is_empty() && operand.resolved_active_face.is_none();
    (open && transition.scope.kind() == DesignFeatureKind::Loft)
        .then(|| select(operand, transition))
        .flatten()
}

/// The one preceding face that repeats every name of the first prefix operand
/// of `operand` in full, where the operation deletes that face.
pub(super) fn named(
    operand: &DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
) -> Result<Option<i64>, BudgetExhausted> {
    let deleted = face_deletions_across_state_chain(
        transition.history,
        transition.state,
        transition.previous.state_id,
    );
    let Some(deleted) = deleted else {
        return Ok(None);
    };
    let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
    deleted_face_with_every_name(operand, transition.topology, &deleted, &work)
}

/// Selects the face that [`named`] gives for `operand`, which no other rule
/// gives a single face.
pub(super) fn select(
    operand: &mut DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
) -> Option<LossNote> {
    match named(operand, transition) {
        Ok(face) => {
            let face = face?;
            operand.resolved_face_slots = vec![face];
            operand.recipe_face_bindings = None;
            Some(F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
                "Face operand {} selects preceding face {face}, the only one that repeats every name of the first prefix operand of its recipe: no other rule selects a single face, and the operation deletes this one.",
                operand.id
            )).about(&operand.id))
        }
        Err(BudgetExhausted) => Some(work_exceeded(operand)),
    }
}

pub(super) fn work_exceeded(operand: &DesignFaceOperand) -> LossNote {
    search_exhausted(
        &operand.id,
        "comparing the faces that repeat the names of its first prefix operand",
    )
}

/// The loss of `operand`, whose recipe gives no face because the search for it
/// ran out of work `while_doing`.
pub(super) fn search_exhausted(operand: &str, while_doing: &str) -> LossNote {
    F3dLossCode::FaceRecipeMatchWorkExceeded
        .note(format!(
            "Operand {operand} exhausted MAX_FACE_RECIPE_MATCH_WORK while {while_doing}; its source recipe is retained."
        ))
        .about(operand)
}
