// SPDX-License-Identifier: Apache-2.0
//! The scopes that produce the bodies a feature names in its input state.

use std::collections::BTreeSet;

use super::body_selections::{
    combine_recipe_family_tool_slots, singleton_body_revision_across_state_chain,
    singleton_revised_input_body_across_state_chain, unique_feature_history_states,
};
use super::generated_bodies::{inserts_body, updates_body};
use super::history_states::{effective_scope_previous_history_state_id, unique_history_state_pair};
use crate::design::feature_project::scope_order::ScopeHistoryGraph;
use crate::history_records::AsmHistory;
use crate::ids::native_stream;
use crate::native::F3dNative;
use crate::records::feature::combine::DesignCombineForm;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

/// The scopes of the features that produce the bodies that `scope` names.
///
/// The state of the history of `scope` that inserts a body produces it, and so
/// does the last state before the result of `scope` that inserts or updates
/// it. A `Combine` takes a body as that last state left it. It names a tool of
/// another history by the scope that creates the tool. A pattern or a removal
/// of a body that its history does not insert takes the one state of any
/// history that inserts it.
pub(crate) fn read<'a>(
    native: &'a F3dNative,
    graph: &ScopeHistoryGraph<'_>,
    scope: &DesignParameterScope,
) -> Vec<&'a DesignParameterScope> {
    let stream = native_stream(&scope.id);
    let kind = scope.kind();
    let history = graph
        .history_id(scope)
        .and_then(|id| native.asm_histories.iter().find(|history| history.id == id));
    let mut produced = Vec::new();
    for slot in slots(native, graph, scope, history) {
        let written = history.and_then(|history| {
            state_scope(native, graph, history, last_writer(history, scope, slot)?)
        });
        let inserted = history
            .and_then(|history| state_scope(native, graph, history, inserter([history], slot)?));
        let anywhere = || {
            let state = inserter(&native.asm_histories, slot)?;
            let mut scopes = native.design_parameter_scopes.iter().filter(|scope| {
                native_stream(&scope.id) == stream && scope.history_state_id() == Some(state)
            });
            let found = scopes.next()?;
            scopes.next().is_none().then_some(found)
        };
        match kind {
            DesignFeatureKind::Combine => produced.extend(written.or(inserted)),
            DesignFeatureKind::Move | DesignFeatureKind::ReverseNormal => {
                produced.extend(written.into_iter().chain(inserted));
            }
            _ => produced.extend(written.into_iter().chain(inserted.or_else(anywhere))),
        }
    }
    let created = scope
        .combine_operation()
        .into_iter()
        .flat_map(|operation| operation.tools.iter())
        .filter_map(|tool| creator(native, stream, tool.body_node?.creating_scope_record_index));
    produced.extend(created);
    produced
}

/// The scope of `stream` that the browser node of a body names as its creator.
fn creator<'a>(
    native: &'a F3dNative,
    stream: Option<&str>,
    record: u32,
) -> Option<&'a DesignParameterScope> {
    native
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.record_index == record && native_stream(&scope.id) == stream)
}

/// The bodies that `scope` names: those that its operands resolve, the one
/// body that a `Move` or a `Combine` revises, and those that the browser nodes
/// or the recipe families of a `Combine` name.
fn slots(
    native: &F3dNative,
    graph: &ScopeHistoryGraph<'_>,
    scope: &DesignParameterScope,
    history: Option<&AsmHistory>,
) -> BTreeSet<i64> {
    let stream = native_stream(&scope.id);
    let mut slots = native
        .design_body_recipe_operands
        .iter()
        .filter(|operand| {
            operand.scope_record_index == scope.record_index && native_stream(&operand.id) == stream
        })
        .filter_map(|operand| operand.resolved_body_slot)
        .collect::<BTreeSet<_>>();
    let combine = scope.combine_operation();
    if let Some((operation, history)) = combine
        .filter(|operation| operation.form == DesignCombineForm::OperandLists)
        .zip(history)
    {
        let nodes = operation.tools.iter().map(|tool| tool.body_node);
        let nodes = nodes.chain([operation.target_body_node]).flatten();
        slots.extend(nodes.filter_map(|node| {
            let creator = creator(native, stream, node.creating_scope_record_index)?;
            (graph.history_id(creator) == Some(history.id.as_str())).then_some(())?;
            created_body(history, creator.history_state_id()?)
        }));
    }
    if combine.is_none() && scope.kind() != DesignFeatureKind::Move {
        return slots;
    }
    let histories = &native.asm_histories;
    let pair = scope.history_state_id().and_then(|state| {
        let previous = effective_scope_previous_history_state_id(scope, histories)?;
        Some((
            previous,
            unique_history_state_pair(histories, state, previous)?,
        ))
    });
    let Some((previous, (history, state, _))) = pair else {
        return slots;
    };
    let states = unique_feature_history_states(history);
    let Some(operation) = combine else {
        slots.extend(singleton_body_revision_across_state_chain(
            history, state, previous, &states,
        ));
        return slots;
    };
    let target = singleton_revised_input_body_across_state_chain(history, state, previous, &states);
    slots.extend(target);
    let tools = operation
        .tools
        .iter()
        .map(|tool| tool.record_index)
        .collect::<Vec<_>>();
    let family = stream.zip(target).and_then(|(stream, target)| {
        combine_recipe_family_tool_slots(
            (stream, scope.record_index),
            &tools,
            previous,
            target,
            &native.design_body_recipe_operands,
            &native.construction_recipes,
        )
    });
    slots.extend(family.into_iter().flatten());
    slots
}

/// The one body that `state` of `history` inserts.
fn created_body(history: &AsmHistory, state: i64) -> Option<i64> {
    let mut states = history.states().iter().filter(|row| row.state_id == state);
    let (Some(state), None) = (states.next(), states.next()) else {
        return None;
    };
    match state.transition.as_ref()?.topology.bodies.inserted[..] {
        [slot] => Some(slot),
        _ => None,
    }
}

/// The one state of `histories` that inserts the body `slot`.
fn inserter<'a>(histories: impl IntoIterator<Item = &'a AsmHistory>, slot: i64) -> Option<i64> {
    let mut states = histories
        .into_iter()
        .flat_map(AsmHistory::states)
        .filter(|state| inserts_body(state, slot));
    let state = states.next()?;
    states.next().is_none().then_some(state.state_id)
}

/// The last state before the result of `scope` that inserts or updates the
/// body `slot`.
fn last_writer(history: &AsmHistory, scope: &DesignParameterScope, slot: i64) -> Option<i64> {
    let result = scope.history_state_id()?;
    let states = history
        .states_oldest_first()?
        .into_iter()
        .filter_map(|state| history.states().get(state))
        .collect::<Vec<_>>();
    let end = states.iter().position(|state| state.state_id == result)?;
    states[..end]
        .iter()
        .rev()
        .find(|state| inserts_body(state, slot) || updates_body(state, slot))
        .map(|state| state.state_id)
}

/// The one scope whose result is `state` of `history`.
fn state_scope<'a>(
    native: &'a F3dNative,
    graph: &ScopeHistoryGraph<'_>,
    history: &AsmHistory,
    state: i64,
) -> Option<&'a DesignParameterScope> {
    let mut scopes = native.design_parameter_scopes.iter().filter(|scope| {
        scope.history_state_id() == Some(state)
            && graph.history_id(scope) == Some(history.id.as_str())
    });
    let scope = scopes.next()?;
    scopes.next().is_none().then_some(scope)
}
