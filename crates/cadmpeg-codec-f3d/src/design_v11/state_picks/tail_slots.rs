// SPDX-License-Identifier: Apache-2.0
//! The body slots that the body browser nodes of whole-body reference tails
//! name (§3.1).

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;

use super::{entity_matches_slot, OperandKey};
use crate::design::decode::body_reference_tails::TailBodyNodes;
use crate::design_v11::read::takes_body_tails;
use crate::design_v11::records::{BodySlotIndex, IndexedHistoryBodySlots, Records};
use crate::history::face_resolution::historical_brep_source;
use crate::ids::native_stream;
use crate::records::bodies::DesignBodyBinding;
use crate::records::feature::combine::DesignCombineBodyNode;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;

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
    /// Multi-node operand tails where every node binds to a distinct slot.
    pub(super) multi_slots: HashMap<OperandKey<'a>, Vec<TailSlot>>,
}

impl<'a> TailBodies<'a> {
    /// Bind the nodes of the tails in `tails`. A consuming scope binds
    /// none of its nodes when two of them name one slot.
    pub(super) fn new(
        records: &'a Records,
        scope_histories: &HashMap<String, String>,
        prefix: &str,
        tails: &[TailBodyNodes],
        head_consumed: &BTreeMap<(String, u64), BodyId>,
    ) -> Self {
        let fallback;
        let body_slots = if records.body_slots.is_populated() || records.histories.is_empty() {
            &records.body_slots
        } else {
            fallback = BodySlotIndex::build(
                &records.histories,
                &records.design_parameter_scopes,
                &records.design_construction_operand_groups,
                Some(tails),
            );
            &fallback
        };
        let mut bound = Self::default();
        for scope in &records.design_parameter_scopes {
            let Some(stream) = native_stream(&scope.id) else {
                continue;
            };
            if takes_body_tails(scope) {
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
                        node_slot(
                            records,
                            body_slots,
                            scope_histories,
                            prefix,
                            head_consumed,
                            (scope, stream),
                            node,
                        )
                        .map(|slot| (node.record_index, slot))
                    })
                    .collect::<Vec<_>>();
                for node in &nodes {
                    bound
                        .nodes
                        .insert((stream, scope.record_index, node.record_index));
                }
                let found = slots.iter().flatten().collect::<Vec<_>>();
                let distinct = found.iter().enumerate().all(|(at, (_, slot))| {
                    found[..at].iter().all(|(_, held)| held.slot != slot.slot)
                });
                if distinct {
                    for (record, slot) in slots.into_iter().flatten() {
                        bound
                            .slots
                            .insert((stream, scope.record_index, record), slot);
                    }
                }
                continue;
            }
            let OperandTailNodes { single, multi } =
                operand_tail_nodes(records, scope, stream, tails);
            for (record, node) in single {
                if let Some(slot) = node_slot(
                    records,
                    body_slots,
                    scope_histories,
                    prefix,
                    head_consumed,
                    (scope, stream),
                    &node,
                ) {
                    bound
                        .slots
                        .insert((stream, scope.record_index, record), slot);
                }
            }
            for (record, nodes) in multi {
                let mut resolved = Vec::with_capacity(nodes.len());
                let mut seen_slots = HashSet::with_capacity(nodes.len());
                let mut complete = true;
                for node in &nodes {
                    let Some(slot) = node_slot(
                        records,
                        body_slots,
                        scope_histories,
                        prefix,
                        head_consumed,
                        (scope, stream),
                        node,
                    ) else {
                        complete = false;
                        break;
                    };
                    if !seen_slots.insert(slot.slot) {
                        complete = false;
                        break;
                    }
                    resolved.push(slot);
                }
                if complete && !resolved.is_empty() {
                    bound
                        .multi_slots
                        .insert((stream, scope.record_index, record), resolved);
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

struct OperandTailNodes {
    single: Vec<(u32, DesignCombineBodyNode)>,
    multi: Vec<(u32, Vec<DesignCombineBodyNode>)>,
}

fn push_tail_for(
    stream: &str,
    tails: &[TailBodyNodes],
    seen: &mut HashSet<u32>,
    out: &mut OperandTailNodes,
    record_index: u32,
) {
    if !seen.insert(record_index) {
        return;
    }
    let mut named = tails.iter().filter(|tail| {
        native_stream(&tail.tail_id) == Some(stream)
            && tail.tail_record_index == u64::from(record_index)
    });
    if let (Some(tail), None) = (named.next(), named.next()) {
        match tail.nodes.as_slice() {
            [] => {}
            [node] => out.single.push((record_index, *node)),
            nodes => out.multi.push((record_index, nodes.to_vec())),
        }
    }
}

/// Operand-record-keyed body browser nodes on scopes that reference tails by
/// operand record rather than expanding browser-node records (Combine, Split,
/// Extrude, etc.).
fn operand_tail_nodes(
    records: &Records,
    scope: &DesignParameterScope,
    stream: &str,
    tails: &[TailBodyNodes],
) -> OperandTailNodes {
    let mut out = OperandTailNodes {
        single: Vec::new(),
        multi: Vec::new(),
    };
    let mut seen = HashSet::new();
    if let Some(combine) = scope.combine_operation() {
        if let Some(node) = combine.target_body_node {
            if seen.insert(combine.target_record_index) {
                out.single.push((combine.target_record_index, node));
            }
        } else {
            push_tail_for(
                stream,
                tails,
                &mut seen,
                &mut out,
                combine.target_record_index,
            );
        }
        for tool in combine.tools.iter() {
            if let Some(node) = tool.body_node {
                if seen.insert(tool.record_index) {
                    out.single.push((tool.record_index, node));
                }
            } else {
                push_tail_for(stream, tails, &mut seen, &mut out, tool.record_index);
            }
        }
    }
    let members = records
        .design_construction_operand_groups
        .iter()
        .filter(|group| {
            group.scope_record_index == scope.record_index
                && group.role() != DesignOperandRole::PROFILE
                && native_stream(&group.id) == Some(stream)
        })
        .flat_map(DesignConstructionOperandGroup::members);
    for member in members {
        push_tail_for(stream, tails, &mut seen, &mut out, member.value);
    }
    out
}

/// Disambiguate a state pair shared by several histories using scope history
/// bindings and the blob of a solved or history-only body binding.
fn disambiguated_history_state_pair<'a>(
    body_slots: &'a BodySlotIndex,
    scope_histories: &HashMap<String, String>,
    scope: &DesignParameterScope,
    creator_bound: Option<&String>,
    pair: Option<&DesignBodyBinding>,
    state: i64,
    previous: i64,
) -> Option<(&'a IndexedHistoryBodySlots, usize, usize)> {
    if let Some((index, state, previous)) = body_slots.unique_history_state_pair(state, previous) {
        return Some((&body_slots.histories[index], state, previous));
    }
    let consumer_bound = scope_histories.get(&scope.id);
    let pair_blob = pair.and_then(|binding| {
        (binding.body.is_some() || binding.history_only)
            .then(|| binding.blob_name().strip_prefix("BREP."))
            .flatten()
    });
    if consumer_bound.is_none() && creator_bound.is_none() && pair_blob.is_none() {
        return None;
    }
    let mut matches = body_slots.histories.iter().filter_map(|history| {
        if consumer_bound.is_some_and(|held| *held != history.id) {
            return None;
        }
        if creator_bound.is_some_and(|held| *held != history.id) {
            return None;
        }
        if pair_blob.is_some_and(|expected| historical_brep_source(&history.id) != Some(expected)) {
            return None;
        }
        history
            .links
            .pair(state, previous)
            .map(|(state_idx, prev_idx)| (history, state_idx, prev_idx))
    });
    matches.next().filter(|_| matches.next().is_none())
}

/// The slot of `node`, the body that the transition into the state of its
/// creating scope inserts.
///
/// A consuming scope with a history state reads the slot in the history that
/// holds that state and the preceding state of the scope, and the slot is a
/// body of the preceding state. A scope with no history state reads the slot
/// in the history of the creating scope, for a node whose body-map pair
/// either is history-only or names a solved body.
fn node_slot(
    records: &Records,
    body_slots: &BodySlotIndex,
    scope_histories: &HashMap<String, String>,
    prefix: &str,
    head_consumed: &BTreeMap<(String, u64), BodyId>,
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
    let new_component = scope.combine_operation().is_some_and(|operation| {
        matches!(
            operation.destination,
            crate::records::feature::combine::DesignCombineDestination::NewComponent { .. }
        )
    });
    let entering = scope
        .history_state_id()
        .filter(|_| !new_component)
        .and_then(|state| {
            let previous = body_slots.previous_state(scope, scope_histories.get(&scope.id))?;
            let (history, _, prev_idx) = disambiguated_history_state_pair(
                body_slots,
                scope_histories,
                scope,
                bound,
                pair,
                state,
                previous,
            )?;
            bound
                .is_none_or(|held| *held == history.id)
                .then_some((history, prev_idx))
        });
    let fallback = entering.is_none() && scope.history_state_id().is_some();
    let (history, previous_idx, after) = if let Some((history, prev_idx)) = entering {
        (history, Some(prev_idx), None)
    } else {
        if fallback {
            scope.combine_operation()?;
            if !new_component && !scope.tail_flags.is_some_and(|flags| flags.rolled_back) {
                return None;
            }
        }
        if !(fallback && bound.is_some()) {
            let pair = pair?;
            if !pair.history_only && pair.body.is_none() {
                return None;
            }
        }
        let has_pair_body = |pair: &DesignBodyBinding| {
            pair.body.is_some()
                || (pair.history_only
                    && head_consumed
                        .contains_key(&(pair.blob_name().to_owned(), pair.asm_body_key)))
        };
        let mut histories = body_slots.histories.iter().filter(|history| {
            if let Some(bound) = bound {
                return *bound == history.id;
            }
            pair.is_some_and(|pair| {
                historical_brep_source(&history.id)
                    .is_some_and(|source| pair.blob_name().strip_prefix("BREP.") == Some(source))
                    && has_pair_body(pair)
            })
        });
        let (Some(held), None) = (histories.next(), histories.next()) else {
            return None;
        };
        (
            held,
            None,
            Some(crate::record_ids::neutral_feature_id(creator)),
        )
    };
    let state_idx = history.links.state(creator_state)?;
    let inserted = history.states[state_idx].inserted.as_slice();
    let source = historical_brep_source(&history.id);
    let pair_body = pair.and_then(|pair| {
        pair.body.as_ref().or_else(|| {
            (pair.history_only && pair.blob_name().strip_prefix("BREP.") == source)
                .then(|| head_consumed.get(&(pair.blob_name().to_owned(), pair.asm_body_key)))
                .flatten()
        })
    });
    let match_body = |candidates: &[i64]| {
        pair_body
            .map(|body| {
                let mut slots = candidates
                    .iter()
                    .copied()
                    .filter(|slot| entity_matches_slot(body.as_str(), prefix, source, *slot));
                (slots.next(), slots.next())
            })
            .map(|(first, second)| first.filter(|_| second.is_none()))
    };
    let named = match_body(inserted);
    let (slot, assumed) = match (inserted, named) {
        ([slot], None) => (*slot, true),
        ([slot], Some(Some(named))) if named == *slot => (*slot, false),
        (_, Some(Some(named))) if inserted.len() > 1 => (named, false),
        ([], _) | (_, Some(None)) => {
            let candidates = match previous_idx {
                Some(prev_idx) => history.states[prev_idx].bodies.as_deref()?,
                None if named == Some(None) => history.states[state_idx].bodies.as_deref()?,
                None => return None,
            };
            let named = match_body(candidates)??;
            (named, false)
        }
        _ => return None,
    };
    if let Some(prev_idx) = previous_idx {
        let prev_bodies = history.states[prev_idx].bodies.as_deref()?;
        if !prev_bodies.contains(&slot) {
            return None;
        }
    }
    Some(TailSlot {
        slot,
        assumed: assumed || fallback,
        after,
        history: history.id.clone(),
    })
}
