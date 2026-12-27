// SPDX-License-Identifier: Apache-2.0
//! The BREP stream of the entities that a body operand selects, where the
//! history of its scope is that of another stream.

use super::binding_histories::scope_index;
use super::body_recipe_operands::{
    body_recipe_operand_state_indexes, recipe_identity, recipes_by_id,
};
use super::brep_source::historical_brep_source;
use super::{finalized_documents, projection_was_finalized};
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, DesignComponentNamingSpace};
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use std::collections::HashMap;

pub(crate) fn bind(
    operands: &mut [DesignBodyRecipeOperand],
    recipes: &[ConstructionRecipe],
    scopes: &[DesignParameterScope],
    naming_spaces: &[DesignComponentNamingSpace],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) {
    if projection_was_finalized(histories) {
        return;
    }
    let finalized = finalized_documents(histories);
    let is_finalized = |id: &str| finalized.contains(document_prefix(id));
    for operand in operands.iter_mut() {
        if !is_finalized(&operand.id) {
            operand.resolved_brep_source = None;
        }
    }
    if histories.len() < 2 {
        return;
    }
    let scopes = scope_index(scopes);
    let recipes = recipes_by_id(recipes);
    let mut read = Vec::new();
    let mut copies = Vec::new();
    for (position, operand) in operands.iter().enumerate() {
        if is_finalized(&operand.id)
            || (operand.resolved_body_slot.is_none() && operand.resolved_face_slot.is_none())
        {
            continue;
        }
        match body_recipe_operand_state_indexes(operand, &scopes, naming_spaces, histories) {
            Some((history, _, _)) => read.push((position, history)),
            None => copies.push(position),
        }
    }
    if !copies.is_empty() {
        let mut by_identity = HashMap::new();
        for &(position, history) in &read {
            let operand = &operands[position];
            if operand.resolved_body_slot.is_none() {
                continue;
            }
            if let Some(identity) = recipe_identity(operand, &recipes) {
                by_identity
                    .entry(identity)
                    .and_modify(|held: &mut Option<usize>| {
                        *held = held.filter(|held| *held == history);
                    })
                    .or_insert(Some(history));
            }
        }
        read.extend(copies.into_iter().filter_map(|position| {
            let identity = recipe_identity(&operands[position], &recipes)?;
            Some((position, by_identity.get(&identity).copied().flatten()?))
        }));
    }
    for (position, history) in read {
        let operand = &mut operands[position];
        let bound = scopes
            .get(&(native_stream(&operand.id), operand.scope_record_index))
            .copied()
            .flatten()
            .and_then(|scope| scope_histories.get(&scope.id));
        let Some(bound) = bound.and_then(|bound| historical_brep_source(bound)) else {
            continue;
        };
        operand.resolved_brep_source = historical_brep_source(&histories[history].id)
            .filter(|source| *source != bound)
            .map(str::to_owned);
    }
}

#[cfg(test)]
mod tests;
