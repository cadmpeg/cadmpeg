// SPDX-License-Identifier: Apache-2.0
//! History lookup for the linked scopes of one timeline item.

use super::body_recipe_operands::{recipes_by_id, LastBodyLinks};
use super::brep_source::{entity_in_brep_source, historical_brep_source};
use crate::history_records::{AsmDeltaState, AsmHistory};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::recipes::ConstructionRecipe;
use crate::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_ir::report::loss::LossNote;

/// The state pair of the one history whose BREP holds every candidate face of
/// `operand`, when several histories store the pair.
pub(super) fn operand_brep_history_state_pair<'a>(
    operand: &DesignBodyRecipeOperand,
    histories: &'a [AsmHistory],
    state_id: i64,
    previous_state_id: i64,
) -> Option<(&'a AsmHistory, &'a AsmDeltaState, &'a AsmDeltaState)> {
    let faces = operand
        .references()
        .iter()
        .flat_map(|reference| reference.candidate_faces.iter())
        .collect::<Vec<_>>();
    if faces.is_empty() {
        return None;
    }
    for require_direct in [true, false] {
        let mut pairs = histories.iter().filter_map(|history| {
            let pair = crate::history_records::states::state_pair_by(
                history,
                state_id,
                previous_state_id,
                require_direct,
                crate::history_records::states::transition_or_header_previous_state_id,
            )?;
            let source = historical_brep_source(&pair.2.id)?;
            faces
                .iter()
                .all(|face| entity_in_brep_source(face.as_str(), source))
                .then_some(pair)
        });
        if let Some(pair) = pairs.next() {
            return pairs.next().is_none().then_some(pair);
        }
    }
    None
}

/// One loss for each body-recipe operand whose history the BREP of its
/// candidate faces selects, with the position of the operand. An operand whose
/// recipe names the last link of one body in that same history has no loss.
pub(crate) fn inferred_history_losses(
    operands: &[DesignBodyRecipeOperand],
    recipes: &[ConstructionRecipe],
    scopes: &[DesignParameterScope],
    histories: &[AsmHistory],
) -> Vec<(usize, LossNote)> {
    let recipes = recipes_by_id(recipes);
    let links = std::cell::OnceCell::new();
    operands
        .iter()
        .enumerate()
        .filter_map(|(position, operand)| {
            let ((history, state, previous), inferred) =
                super::body_recipe_operands::body_recipe_operand_history_pair(
                    operand, scopes, histories,
                )?;
            let linked = || {
                links
                    .get_or_init(|| LastBodyLinks::new(histories))
                    .select(operand, &recipes)
                    .is_some_and(|link| {
                        !link.length_assumed && histories[link.history].id == history.id
                    })
            };
            (inferred && !linked()).then(|| {
                let loss = F3dLossCode::HistoricalBodyRecipeHistoryInferred.note(format!(
                    "body-recipe operand {}: its state pair {} -> {} occurs in several histories; it reads {}, whose BREP holds every candidate face of the operand.",
                    operand.id, previous.state_id, state.state_id, history.id
                ));
                (position, loss)
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
