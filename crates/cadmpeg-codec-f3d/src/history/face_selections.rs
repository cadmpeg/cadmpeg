// SPDX-License-Identifier: Apache-2.0
//! Feature face selections, entity face groups, and hole face selections.

use super::binding_histories::history_state_indexes;
use crate::history_records::states::{
    bound_history_state_pair, effective_scope_previous_history_state_id, history_state_pair,
    unique_history_state_pair,
};
use crate::history_records::AsmHistory;
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub(super) struct FaceSelectionState {
    pub(super) previous_state_id: i64,
    pub(super) history: usize,
    pub(super) state: usize,
    pub(super) previous: usize,
}

/// The state pairs of every history that holds the state pair of an unbound
/// scope, when more than one does. A scope bound to a history has its state
/// from `scope_selection_state` instead.
pub(super) fn unbound_selection_candidates(
    scope: &crate::records::feature::scope::DesignParameterScope,
    scope_histories: &HashMap<String, String>,
    histories: &[AsmHistory],
) -> Vec<FaceSelectionState> {
    if scope_histories.contains_key(&scope.id) {
        return Vec::new();
    }
    let (Some(state_id), Some(previous_state_id)) = (
        scope.history_state_id(),
        effective_scope_previous_history_state_id(scope, histories),
    ) else {
        return Vec::new();
    };
    let candidates = histories
        .iter()
        .filter_map(|history| history_state_pair(history, state_id, previous_state_id, false))
        .filter(|(_, state, _)| {
            state
                .transition
                .as_ref()
                .is_some_and(|transition| transition.previous_state_id == Some(previous_state_id))
        })
        .filter_map(|(history, state, previous)| {
            let (history_index, state_index) = history_state_indexes(histories, history, state)?;
            let (_, previous_index) = history_state_indexes(histories, history, previous)?;
            Some(FaceSelectionState {
                previous_state_id,
                history: history_index,
                state: state_index,
                previous: previous_index,
            })
        })
        .collect::<Vec<_>>();
    if candidates.len() > 1 {
        candidates
    } else {
        Vec::new()
    }
}

/// The state pair of an extrusion, whose states a chain of transitions can
/// connect.
pub(super) fn extrude_selection_state(
    scope: &crate::records::feature::scope::DesignParameterScope,
    scope_histories: &HashMap<String, String>,
    histories: &[AsmHistory],
) -> Option<FaceSelectionState> {
    scope_selection_state(
        scope,
        scope_histories,
        histories,
        |history, [state, previous]| chain_connects(histories, history, state, previous),
    )
}

/// The state pair of a scope. `spans` accepts a state that does not follow
/// its preceding state in one transition.
pub(super) fn scope_selection_state(
    scope: &crate::records::feature::scope::DesignParameterScope,
    scope_histories: &HashMap<String, String>,
    histories: &[AsmHistory],
    spans: impl Fn(&AsmHistory, [i64; 2]) -> bool,
) -> Option<FaceSelectionState> {
    let state_id = scope.history_state_id()?;
    let previous_state_id = effective_scope_previous_history_state_id(scope, histories)?;
    // A scope bound to a history reads that history; other scopes need a
    // state pair that only one history holds.
    let (history, state, previous) = if scope_histories.contains_key(&scope.id) {
        bound_history_state_pair(
            &scope.id,
            state_id,
            previous_state_id,
            scope_histories,
            histories,
        )
    } else {
        unique_history_state_pair(histories, state_id, previous_state_id)
    }?;
    if state
        .transition
        .as_ref()
        .is_none_or(|transition| transition.previous_state_id != Some(previous_state_id))
        && !spans(history, [state_id, previous_state_id])
    {
        return None;
    }
    let (history_index, state_index) = history_state_indexes(histories, history, state)?;
    let (_, previous_index) = history_state_indexes(histories, history, previous)?;
    Some(FaceSelectionState {
        previous_state_id,
        history: history_index,
        state: state_index,
        previous: previous_index,
    })
}

fn chain_connects(
    histories: &[AsmHistory],
    history: &AsmHistory,
    state_id: i64,
    previous_state_id: i64,
) -> bool {
    super::output_chain::OutputChain::resolve(
        histories,
        state_id,
        previous_state_id,
        Some(&history.id),
    )
    .is_some()
}
