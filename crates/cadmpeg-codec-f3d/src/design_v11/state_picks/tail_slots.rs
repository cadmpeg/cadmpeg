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
use crate::history::brep_source::{historical_brep_source, is_history_of_blob};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::feature::combine::DesignCombineBodyNode;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

pub(super) struct TailSlot {
    pub(super) slot: i64,
    pub(super) assumed: bool,
    pub(super) after: Option<FeatureId>,
    /// The feature of the creating scope.
    pub(super) creator: FeatureId,
    pub(super) history: String,
}

#[derive(Default)]
pub(super) struct TailBodies<'a> {
    pub(super) nodes: HashSet<OperandKey<'a>>,
    pub(super) slots: HashMap<OperandKey<'a>, TailSlot>,
    pub(super) multi_slots: HashMap<OperandKey<'a>, Vec<TailSlot>>,
    /// Every operand that names several nodes, also where they do not bind.
    pub(super) several: HashSet<OperandKey<'a>>,
}

impl<'a> TailBodies<'a> {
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
        let body_rows = BodyRows::new(&records.design_body_bindings);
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
                            (&body_rows, body_slots),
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
                    (&body_rows, body_slots),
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
                bound.several.insert((stream, scope.record_index, record));
                let mut resolved = Vec::with_capacity(nodes.len());
                let mut seen_slots = HashSet::with_capacity(nodes.len());
                let mut complete = true;
                for node in &nodes {
                    let Some(slot) = node_slot(
                        records,
                        (&body_rows, body_slots),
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

fn disambiguated_history_state_pair<'a>(
    body_slots: &'a BodySlotIndex,
    scope_histories: &HashMap<String, String>,
    scope: &DesignParameterScope,
    creator_bound: Option<&String>,
    pair: Option<&DesignBodyBinding>,
    state: i64,
    previous: i64,
) -> Option<(&'a IndexedHistoryBodySlots, usize, usize)> {
    if let Some((index, state, previous)) =
        body_slots.unique_history_state_pair(&scope.id, state, previous)
    {
        return Some((&body_slots.histories[index], state, previous));
    }
    let consumer_bound = scope_histories.get(&scope.id);
    let pair_blob = pair.and_then(|binding| {
        (binding.body.is_some() || binding.history_only).then(|| binding.blob_name())
    });
    if consumer_bound.is_none() && creator_bound.is_none() && pair_blob.is_none() {
        return None;
    }
    let mut matches = body_slots
        .of_document(&scope.id)
        .filter_map(|(_, history)| {
            if consumer_bound.is_some_and(|held| *held != history.id) {
                return None;
            }
            if creator_bound.is_some_and(|held| *held != history.id) {
                return None;
            }
            if pair_blob.is_some_and(|blob| !is_history_of_blob(&history.id, blob)) {
                return None;
            }
            history
                .links
                .pair(state, previous)
                .map(|(state_idx, prev_idx)| (history, state_idx, prev_idx))
        });
    matches.next().filter(|_| matches.next().is_none())
}

fn node_slot(
    records: &Records,
    (body_rows, body_slots): (&BodyRows<'_>, &BodySlotIndex),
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
    let suffix = u64::from(node.body_entity_suffix);
    if body_rows.is_ambiguous(stream, suffix) {
        return None;
    }
    let pair = body_rows.row(stream, suffix);
    let new_component = scope.combine_operation().is_some_and(|operation| {
        matches!(
            operation.destination,
            cadmpeg_f3d_native::records::feature::combine::DesignCombineDestination::NewComponent { .. }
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
    let creator_feature = crate::record_ids::neutral_feature_id(creator);
    let (history, previous_idx, after) = if let Some((history, prev_idx)) = entering {
        (history, Some(prev_idx), None)
    } else {
        if fallback {
            scope.combine_operation()?;
            if !new_component && scope.tail_flags.is_none_or(|flags| !flags.rolled_back) {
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
        let mut histories = body_slots.of_document(&scope.id).filter(|(_, history)| {
            if let Some(bound) = bound {
                return *bound == history.id;
            }
            pair.is_some_and(|pair| {
                is_history_of_blob(&history.id, pair.blob_name()) && has_pair_body(pair)
            })
        });
        let (Some((_, held)), None) = (histories.next(), histories.next()) else {
            return None;
        };
        (held, None, Some(creator_feature.clone()))
    };
    let state_idx = history.links.state(creator_state)?;
    let inserted = history.states[state_idx].inserted.as_slice();
    let source = historical_brep_source(&history.id);
    let pair_body = pair.and_then(|pair| {
        pair.body.as_ref().or_else(|| {
            (pair.history_only && is_history_of_blob(&history.id, pair.blob_name()))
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
        (_, Some(None)) => {
            let candidates = history.states[previous_idx.unwrap_or(state_idx)]
                .bodies
                .as_deref()?;
            let named = match_body(candidates)??;
            (named, false)
        }
        ([], None) => {
            let candidates = history.states[previous_idx?].bodies.as_deref()?;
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
        creator: creator_feature,
        history: history.id.clone(),
    })
}
