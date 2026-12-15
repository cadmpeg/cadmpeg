// SPDX-License-Identifier: Apache-2.0
//! The body slots that the body browser nodes of whole-body reference tails
//! name (§3.1).

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::ids::FeatureId;

use super::{entity_matches_slot, OperandKey};
use crate::design::decode::body_reference_tails::TailBodyNodes;
use crate::design_v11::read::takes_body_tails;
use crate::design_v11::records::Records;
use crate::history::face_resolution::historical_brep_source;
use crate::history_records::states::{
    effective_scope_previous_history_state_id, unique_history_state_pair,
};
use crate::ids::native_stream;
use crate::records::feature::combine::DesignCombineBodyNode;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::topology::construction::DesignConstructionOperandGroup;

/// The body slot of one browser node, with the state that holds the body.
pub(super) struct TailSlot {
    pub(super) slot: i64,
    /// Whether the slot is the one body that the creating transition
    /// inserts, with no stored number to confirm it.
    pub(super) assumed: bool,
    /// The feature after which the body is read. `None` reads the entering
    /// state of the consuming feature.
    pub(super) after: Option<FeatureId>,
    /// The ASM history that holds the slot.
    pub(super) history: String,
}

/// The browser nodes of the whole-body reference tails of the scopes of a
/// document, and the slots of those that bind.
#[derive(Default)]
pub(super) struct TailBodies<'a> {
    /// The consuming scope and the record of every browser node.
    pub(super) nodes: HashSet<OperandKey<'a>>,
    pub(super) slots: HashMap<OperandKey<'a>, TailSlot>,
}

impl<'a> TailBodies<'a> {
    /// Bind the nodes of the tails in `tails`. A consuming scope binds
    /// none of its nodes when two of them name one slot.
    pub(super) fn new(
        records: &'a Records,
        scope_histories: &HashMap<String, String>,
        prefix: &str,
        tails: &[TailBodyNodes],
    ) -> Self {
        let mut bound = Self::default();
        for scope in records
            .design_parameter_scopes
            .iter()
            .filter(|scope| takes_body_tails(scope))
        {
            let Some(stream) = native_stream(&scope.id) else {
                continue;
            };
            let members = records
                .design_construction_operand_groups
                .iter()
                .filter(|group| {
                    group.scope_record_index == scope.record_index
                        && native_stream(&group.id) == Some(stream)
                })
                .flat_map(DesignConstructionOperandGroup::members);
            let mut nodes = Vec::new();
            for member in members {
                let mut named = tails.iter().filter(|tail| {
                    native_stream(&tail.tail_id) == Some(stream)
                        && tail.tail_record_index == u64::from(member.value)
                });
                if let (Some(tail), None) = (named.next(), named.next()) {
                    nodes.extend(tail.nodes.iter());
                }
            }
            let slots = nodes
                .iter()
                .map(|node| {
                    node_slot(records, scope_histories, prefix, (scope, stream), node)
                        .map(|slot| (node.record_index, slot))
                })
                .collect::<Vec<_>>();
            for node in &nodes {
                bound
                    .nodes
                    .insert((stream, scope.record_index, node.record_index));
            }
            let found = slots.iter().flatten().collect::<Vec<_>>();
            let distinct = found
                .iter()
                .enumerate()
                .all(|(at, (_, slot))| found[..at].iter().all(|(_, held)| held.slot != slot.slot));
            if distinct {
                for (record, slot) in slots.into_iter().flatten() {
                    bound
                        .slots
                        .insert((stream, scope.record_index, record), slot);
                }
            }
        }
        bound
    }

    /// Whether the scope names browser nodes.
    pub(super) fn names_nodes(&self, stream: &str, scope_record_index: u32) -> bool {
        self.nodes
            .iter()
            .any(|(held, scope, _)| *held == stream && *scope == scope_record_index)
    }
}

/// The slot of `node`, the body that the transition into the state of its
/// creating scope inserts.
///
/// A consuming scope with a history state reads the slot in the history that
/// holds that state and the preceding state of the scope, and the slot is a
/// body of the preceding state. A scope with no history state reads the slot
/// in the history of the creating scope, for a node whose body-map pair
/// names no solved body.
fn node_slot(
    records: &Records,
    scope_histories: &HashMap<String, String>,
    prefix: &str,
    (scope, stream): (&DesignParameterScope, &str),
    node: &DesignCombineBodyNode,
) -> Option<TailSlot> {
    let mut creators = records.design_parameter_scopes.iter().filter(|candidate| {
        candidate.record_index == node.creating_scope_record_index
            && native_stream(&candidate.id) == Some(stream)
    });
    let (Some(creator), None) = (creators.next(), creators.next()) else {
        return None;
    };
    let creator_state = creator.history_state_id()?;
    let bound = scope_histories.get(&creator.id);
    let mut pairs = records.design_body_bindings.iter().filter(|pair| {
        pair.entity_suffix == u64::from(node.body_entity_suffix)
            && native_stream(pair.id()) == Some(stream)
    });
    let pair = match (pairs.next(), pairs.next()) {
        (Some(pair), None) => Some(pair),
        (None, _) => None,
        (Some(_), Some(_)) => return None,
    };
    let (history, previous, after) = match scope.history_state_id() {
        Some(state) => {
            let previous = effective_scope_previous_history_state_id(scope, &records.histories)?;
            let (history, _, previous) =
                unique_history_state_pair(&records.histories, state, previous)?;
            if bound.is_some_and(|held| *held != history.id) {
                return None;
            }
            (history, Some(previous), None)
        }
        None => {
            if !pair?.history_only {
                return None;
            }
            let held = records
                .histories
                .iter()
                .find(|history| Some(&history.id) == bound)?;
            (
                held,
                None,
                Some(crate::record_ids::neutral_feature_id(creator)),
            )
        }
    };
    let mut states = history
        .states()
        .iter()
        .filter(|state| state.state_id == creator_state);
    let (Some(state), None) = (states.next(), states.next()) else {
        return None;
    };
    let inserted = &state.transition.as_ref()?.topology.bodies.inserted;
    let source = historical_brep_source(&history.id);
    let named = pair
        .and_then(|pair| pair.body.as_ref())
        .map(|body| {
            let mut slots = inserted
                .iter()
                .copied()
                .filter(|slot| entity_matches_slot(body.as_str(), prefix, source, *slot));
            (slots.next(), slots.next())
        })
        .map(|(first, second)| first.filter(|_| second.is_none()));
    let (slot, assumed) = match (inserted.as_slice(), named) {
        ([slot], None) => (*slot, true),
        ([slot], Some(Some(named))) if named == *slot => (*slot, false),
        (_, Some(Some(named))) if inserted.len() > 1 => (named, false),
        _ => return None,
    };
    if let Some(previous) = previous {
        if !history.topology(previous)?.bodies.contains(&slot) {
            return None;
        }
    }
    Some(TailSlot {
        slot,
        assumed,
        after,
        history: history.id.clone(),
    })
}
