// SPDX-License-Identifier: Apache-2.0
//! History lookup for the linked scopes of one timeline item.

use super::body_recipe_operands::{recipes_by_id, LastBodyLinks};
use super::brep_source::{entity_in_brep_source, historical_brep_source};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistory};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, DesignComponentNamingSpace};
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_ir::report::loss::LossNote;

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
            let pair = cadmpeg_f3d_native::history_records::states::state_pair_by(
                history,
                state_id,
                previous_state_id,
                require_direct,
                cadmpeg_f3d_native::history_records::states::transition_or_header_previous_state_id,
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

pub(crate) fn inferred_history_losses(
    operands: &[DesignBodyRecipeOperand],
    recipes: &[ConstructionRecipe],
    scopes: &[DesignParameterScope],
    naming_spaces: &[DesignComponentNamingSpace],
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
                    operand, scopes, naming_spaces, histories,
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
