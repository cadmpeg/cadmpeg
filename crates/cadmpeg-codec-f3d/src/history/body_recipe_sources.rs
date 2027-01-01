// SPDX-License-Identifier: Apache-2.0
//! The BREP stream of the entities that a body operand selects, where the
//! history of its scope is not known to be that of this stream.

use super::binding_histories::scope_index;
use super::body_recipe_operands::{
    body_link_length_assumed, body_recipe_operand_state_indexes, recipe_identity, recipes_by_id,
    LastBodyLinks, LinkedBody,
};
use super::brep_source::historical_brep_source;
use super::{finalized_documents, projection_was_finalized};
use crate::design::scope_histories::HistoryDraft;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::states::history_state_pair;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, DesignComponentNamingSpace};
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashMap;

pub(crate) fn bind(
    operands: &mut [DesignBodyRecipeOperand],
    recipes: &[ConstructionRecipe],
    scopes: &[DesignParameterScope],
    naming_spaces: &[DesignComponentNamingSpace],
    histories: &[AsmHistory],
    scope_histories: &HistoryDraft,
) -> Vec<LossNote> {
    if projection_was_finalized(histories) {
        return Vec::new();
    }
    let finalized = finalized_documents(histories);
    let is_finalized = |id: &str| finalized.contains(document_prefix(id));
    for operand in operands.iter_mut() {
        if !is_finalized(&operand.id) {
            operand.resolved_brep_source = None;
        }
    }
    if histories.len() < 2 {
        return Vec::new();
    }
    let several_histories = |id: &str| {
        let document = document_prefix(id);
        histories
            .iter()
            .filter(|history| document_prefix(&history.id) == document)
            .nth(1)
            .is_some()
    };
    let scopes_by_key = scope_index(scopes);
    let recipes = recipes_by_id(recipes);
    let mut read = Vec::new();
    let mut copies = Vec::new();
    for (position, operand) in operands.iter().enumerate() {
        if is_finalized(&operand.id)
            || (operand.resolved_body_slot.is_none() && operand.resolved_face_slot.is_none())
            || !several_histories(&operand.id)
        {
            continue;
        }
        match body_recipe_operand_state_indexes(operand, &scopes_by_key, naming_spaces, histories) {
            Some((history, _, _)) => read.push((position, history, true)),
            None => copies.push(position),
        }
    }
    if !copies.is_empty() {
        let mut by_identity = HashMap::new();
        for &(position, history, _) in &read {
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
            Some((
                position,
                by_identity.get(&identity).copied().flatten()?,
                false,
            ))
        }));
    }
    let links = std::cell::OnceCell::new();
    let mut linked_slots = HashMap::new();
    let mut losses = Vec::new();
    for (position, history, by_state) in read {
        let operand = &mut operands[position];
        let Some(scope) = scopes_by_key
            .get(&(native_stream(&operand.id), operand.scope_record_index))
            .copied()
            .flatten()
        else {
            continue;
        };
        let held = &histories[history];
        let bound = scope_histories.of(&scope.id);
        let source = historical_brep_source(&held.id).filter(|source| {
            bound
                .and_then(historical_brep_source)
                .is_none_or(|bound| bound != *source)
        });
        if by_state {
            let Some(source) = source else {
                continue;
            };
            let committer = match committer(scopes, scope, held, scope_histories) {
                Committer::Other if bound.is_none() => Committer::Unknown,
                committer => committer,
            };
            if committer != Committer::Scope {
                let linked = links
                    .get_or_init(|| LastBodyLinks::new(histories))
                    .select_in(history, operand, &recipes);
                let slot = linked.map(|linked| linked.body);
                losses.extend(length_assumed(operand, linked));
                losses.extend(
                    (committer == Committer::Unknown)
                        .then(|| state_assumed(operand, source, slot))
                        .flatten(),
                );
                if committer == Committer::Other
                    || slot.is_some_and(|slot| operand.resolved_body_slot != Some(slot))
                {
                    select_linked(operand, slot);
                    if let Some(identity) = recipe_identity(operand, &recipes) {
                        linked_slots.insert(identity, linked);
                    }
                }
            }
        } else if let Some(linked) = recipe_identity(operand, &recipes)
            .and_then(|identity| linked_slots.get(&identity).copied())
        {
            losses.extend(length_assumed(operand, linked));
            select_linked(operand, linked.map(|linked| linked.body));
        }
        if operand.resolved_body_slot.is_some() || operand.resolved_face_slot.is_some() {
            operand.resolved_brep_source = source.map(str::to_owned);
        }
    }
    losses
}

/// The loss of an operand that the body link `linked` decides, where the stored
/// length of that link is not the length of its Design id.
fn length_assumed(
    operand: &DesignBodyRecipeOperand,
    linked: Option<LinkedBody>,
) -> Option<LossNote> {
    linked?
        .length_assumed
        .then(|| body_link_length_assumed(&operand.id))
}

/// The loss of an operand whose state another scope can commit, where its Design
/// link does not confirm the body of that state.
fn state_assumed(
    operand: &DesignBodyRecipeOperand,
    source: &str,
    linked: Option<i64>,
) -> Option<LossNote> {
    if linked.is_some() && operand.resolved_body_slot == linked {
        return None;
    }
    let selected = linked.map_or_else(
        || "the entity that it reads in the state before it".to_owned(),
        |slot| format!("body slot {slot}, which the Design link of its recipe names"),
    );
    Some(F3dLossCode::HistoricalBodyRecipeHistoryInferred.note(format!(
        "body-recipe operand {} of scope {}: the history of {source} holds the state of the scope, and another scope can be the one that commits this state there; the operand is assumed to select {selected}",
        operand.id, operand.scope_record_index
    )))
}

/// Gives `operand` the body that its Design link names in any state.
fn select_linked(operand: &mut DesignBodyRecipeOperand, slot: Option<i64>) {
    operand.resolved_face_slot = None;
    operand.resolved_body_state_id = None;
    operand.resolved_body_slot = slot;
    operand.disputed_body_slot = None;
    operand.resolved_body_face_slots.clear();
}

/// The scope that commits a state to a history.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Committer {
    /// The scope that stores the state, as no other scope can.
    Scope,
    Other,
    /// The history of one of the scopes that can commit the state is not known.
    Unknown,
}

/// What commits the state of `scope` to `history`. The states are numbered in
/// each history, so a state that another scope commits there is not that of
/// `scope`.
fn committer(
    scopes: &[DesignParameterScope],
    scope: &DesignParameterScope,
    history: &AsmHistory,
    scope_histories: &HistoryDraft,
) -> Committer {
    let mut committer = Committer::Scope;
    for other in scopes {
        if other.id == scope.id || other.history_state_id() != scope.history_state_id() {
            continue;
        }
        match scope_histories.of(&other.id) {
            Some(bound) if bound == history.id => return Committer::Other,
            None if can_commit(other, history) => committer = Committer::Unknown,
            Some(_) | None => {}
        }
    }
    committer
}

/// Whether `history` holds the states that `scope` stores.
fn can_commit(scope: &DesignParameterScope, history: &AsmHistory) -> bool {
    document_prefix(&scope.id) == document_prefix(&history.id)
        && scope.history_state_id().is_some_and(|state| {
            scope.previous_history_state_id().is_none_or(|previous| {
                history_state_pair(history, state, previous, false).is_some()
            })
        })
}

#[cfg(test)]
mod tests;
