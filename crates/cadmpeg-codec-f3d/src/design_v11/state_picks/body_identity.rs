// SPDX-License-Identifier: Apache-2.0
//! Whole-body operands joined by their stored Design identity.

use crate::design::scope_histories::ScopeHistories;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;

use crate::design::decode::body_reference_tails::TailBodyNodes;
use crate::history::brep_source::{historical_brep_source, is_history_of_blob};
use cadmpeg_core::decode::exactly_one;
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureConstruction;
use cadmpeg_f3d_native::records::feature::body_ops::DesignCopyPasteBodiesOperation;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_links::current_persistent_design_links;

use super::super::records::{BodySlotIndex, Records};
use super::{entity_matches_slot, EntityPool, LiveState};

pub(super) type Bodies = BTreeMap<(String, u32), Option<StoredBody>>;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum StoredBody {
    Held(BodyId),
    Unread { blob: String, key: u64 },
}

pub(in crate::design_v11) type HeadConsumed = BTreeMap<(String, u64), BodyId>;

pub(in crate::design_v11) fn pair_body<'a>(
    head_consumed: &'a HeadConsumed,
    pair: &'a cadmpeg_f3d_native::records::bodies::DesignBodyBinding,
) -> Option<&'a BodyId> {
    pair.body.as_ref().or_else(|| {
        pair.history_only
            .then(|| head_consumed.get(&(pair.blob_name().to_owned(), pair.asm_body_key)))
            .flatten()
    })
}

pub(super) fn collect(
    records: &Records,
    tails: &[TailBodyNodes],
    head_consumed: &HeadConsumed,
) -> Bodies {
    let current = StoredBodies::new(records, head_consumed);
    let mut recipes = BTreeMap::new();
    for recipe in &records.construction_recipes {
        cadmpeg_core::decode::insert_unique(&mut recipes, recipe.id.as_str(), recipe);
    }
    let mut bodies = Bodies::new();
    let mut rejected = BTreeSet::new();
    for tail in tails {
        let (Some(stream), Ok(record)) = (
            native_stream(&tail.tail_id),
            u32::try_from(tail.tail_record_index),
        ) else {
            continue;
        };
        let key = (stream.to_owned(), record);
        if tail.nodes.len() > 1 || bodies.contains_key(&key) {
            rejected.insert(key.clone());
        }
        let candidate = if let [node] = tail.nodes.as_slice() {
            let candidates = current
                .by_entity
                .get(&(stream, u64::from(node.body_entity_suffix)));
            if candidates.is_some_and(|bodies| bodies.len() > 1) {
                rejected.insert(key.clone());
            }
            candidates
                .and_then(|bodies| exactly_one(bodies.iter()))
                .cloned()
        } else {
            None
        };
        cadmpeg_core::decode::insert_unique_with(&mut bodies, key, || candidate);
    }
    for operand in &records.design_body_recipe_operands {
        let Some(stream) = native_stream(&operand.id) else {
            continue;
        };
        let key = (stream.to_owned(), operand.record_index());
        if rejected.contains(&key) || bodies.get(&key).is_some_and(Option::is_some) {
            continue;
        }
        let Some(Some(recipe)) = recipes.get(operand.recipe_id.as_str()) else {
            continue;
        };
        let Some(design) = recipe.design.as_ref() else {
            continue;
        };
        let Some(selector) = design.selector else {
            continue;
        };
        if recipe.kind != cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::Body {
            continue;
        }
        let candidates = current.linked(stream, &design.id.value, i64::from(selector.value));
        bodies.insert(
            key,
            exactly_one(candidates.iter())
                .copied()
                .cloned()
                .map(StoredBody::Held),
        );
    }
    let mut by_scope = BTreeMap::<_, Vec<_>>::new();
    for operand in &records.design_body_recipe_operands {
        let Some(stream) = native_stream(&operand.id) else {
            continue;
        };
        let key = (stream.to_owned(), operand.record_index());
        if let Some(Some(body)) = bodies.get(&key) {
            by_scope
                .entry((stream, operand.scope_record_index, body.clone()))
                .or_default()
                .push(key);
        }
    }
    for keys in by_scope.values().filter(|keys| keys.len() > 1) {
        for key in keys {
            bodies.insert(key.clone(), None);
        }
    }
    bodies
}

pub(super) type Creators = BTreeMap<(String, u32), Creator>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Creator {
    pub(super) feature: FeatureId,
    pub(super) confirmed: bool,
}

pub(super) fn creators(
    records: &Records,
    tails: &[TailBodyNodes],
    bodies: &Bodies,
    scope_histories: &ScopeHistories,
    head_consumed: &HeadConsumed,
) -> Creators {
    let fallback;
    let slots = if records.body_slots.is_populated() {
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
    let current = StoredBodies::new(records, head_consumed);
    let mut scopes = BTreeMap::new();
    for scope in &records.design_parameter_scopes {
        if let Some(stream) = native_stream(&scope.id) {
            cadmpeg_core::decode::insert_unique(&mut scopes, (stream, scope.record_index), scope);
        }
    }
    let mut result = Creators::new();
    for tail in tails {
        let (Some(stream), Ok(record), [node]) = (
            native_stream(&tail.tail_id),
            u32::try_from(tail.tail_record_index),
            tail.nodes.as_slice(),
        ) else {
            continue;
        };
        let key = (stream.to_owned(), record);
        let Some(Some(body)) = bodies.get(&key) else {
            continue;
        };
        let Some(&Some(creator)) = scopes.get(&(stream, node.creating_scope_record_index)) else {
            continue;
        };
        let Some(state) = creator.history_state_id() else {
            continue;
        };
        if !current
            .by_entity
            .get(&(stream, u64::from(node.body_entity_suffix)))
            .is_some_and(|bodies| bodies.contains(body))
        {
            continue;
        }
        let held = if let Some(bound) = scope_histories.of(&creator.id) {
            let mut histories = slots.histories.iter().filter(|history| history.id == bound);
            match (histories.next(), histories.next()) {
                (Some(history), None) => history.links.state(state).map(|index| (history, index)),
                _ => None,
            }
        } else {
            slots.previous_state(creator, None).and_then(|previous| {
                slots
                    .unique_history_state_pair(&creator.id, state, previous)
                    .map(|(history, index, _)| (&slots.histories[history], index))
            })
        };
        let Some((history, index)) = held else {
            continue;
        };
        if cadmpeg_f3d_native::ids::document_prefix(&history.id)
            != cadmpeg_f3d_native::ids::document_prefix(&tail.tail_id)
        {
            continue;
        }
        if matches!(body, StoredBody::Unread { blob, .. }
            if !is_history_of_blob(&history.id, blob))
        {
            continue;
        }
        let [inserted] = history.states[index].inserted.as_slice() else {
            continue;
        };
        let source = historical_brep_source(&history.id);
        let confirmed = matches!(body, StoredBody::Held(body)
        if entity_matches_slot(
            body.as_str(),
            cadmpeg_f3d_native::ids::document_prefix(&history.id),
            source,
            *inserted,
        )) && records.design_body_bindings.iter().any(|pair| {
            pair.entity_suffix == u64::from(node.body_entity_suffix)
                && native_stream(pair.id()) == Some(stream)
                && is_history_of_blob(&history.id, pair.blob_name())
        });
        result.insert(
            key,
            Creator {
                feature: crate::record_ids::neutral_feature_id(creator),
                confirmed,
            },
        );
    }
    result
}

pub(super) type CopySources<'a> = BTreeMap<&'a str, BTreeMap<u64, BodyId>>;

pub(super) fn copy_sources<'a>(
    records: &'a Records,
    head_consumed: &HeadConsumed,
) -> CopySources<'a> {
    let mut pastes = Vec::new();
    for scope in &records.design_parameter_scopes {
        let suffixes = source_suffixes(scope);
        if let (false, Some(stream)) = (suffixes.is_empty(), native_stream(&scope.id)) {
            pastes.push((scope.id.as_str(), stream, suffixes));
        }
    }
    if pastes.is_empty() {
        return CopySources::new();
    }
    let held = StoredBodies::new(records, head_consumed);
    let mut open = BTreeSet::new();
    let mut claims = BTreeMap::<_, BTreeSet<_>>::new();
    for pair in &records.design_body_bindings {
        let Some(stream) = native_stream(pair.id()) else {
            continue;
        };
        if pair.body.is_none() && !pair.history_only {
            open.insert((stream, pair.entity_suffix));
        }
        claims
            .entry((stream, pair.blob_name(), pair.asm_body_key))
            .or_default()
            .insert(pair.entity_suffix);
    }
    let mut named = BTreeMap::<_, BTreeSet<_>>::new();
    for ((stream, suffix), bodies) in &held.by_entity {
        for body in bodies {
            named.entry((*stream, body)).or_default().insert(*suffix);
        }
    }
    let claims = claims
        .iter()
        .map(|((stream, ..), suffixes)| (*stream, suffixes));
    let named = named
        .iter()
        .map(|((stream, _), suffixes)| (*stream, suffixes));
    for (stream, suffixes) in claims.chain(named).filter(|(_, held)| held.len() > 1) {
        open.extend(suffixes.iter().map(|suffix| (stream, *suffix)));
    }
    let mut sources = CopySources::new();
    for (scope, stream, suffixes) in pastes {
        let named = suffixes
            .into_iter()
            .filter(|suffix| !open.contains(&(stream, *suffix)))
            .filter_map(|suffix| {
                let StoredBody::Held(body) = held
                    .by_entity
                    .get(&(stream, suffix))
                    .and_then(|bodies| exactly_one(bodies.iter()))?
                else {
                    return None;
                };
                (document_prefix(body.as_str()) == document_prefix(stream))
                    .then(|| (suffix, body.clone()))
            })
            .collect();
        sources.insert(scope, named);
    }
    sources
}

fn source_suffixes(scope: &DesignParameterScope) -> BTreeSet<u64> {
    let relation = scope
        .copy_paste_bodies_operation()
        .into_iter()
        .flat_map(DesignCopyPasteBodiesOperation::bodies)
        .map(|body| u64::from(body.source.value));
    let owned = scope
        .base_feature_construction()
        .into_iter()
        .flat_map(DesignBaseFeatureConstruction::copy_source_suffixes);
    let moved = scope
        .base_feature_construction()
        .into_iter()
        .flat_map(DesignBaseFeatureConstruction::moved_bodies)
        .map(|body| body.source.value);
    relation.chain(owned).chain(moved).collect()
}

struct StoredBodies<'a> {
    by_entity: BTreeMap<(&'a str, u64), BTreeSet<StoredBody>>,
    by_link: BTreeMap<(&'a str, i64), Vec<&'a BodyId>>,
    in_stream: BTreeSet<(&'a str, &'a BodyId)>,
}

impl<'a> StoredBodies<'a> {
    fn new(records: &'a Records, head_consumed: &'a HeadConsumed) -> Self {
        let mut by_entity = BTreeMap::<_, BTreeSet<_>>::new();
        let mut in_stream = BTreeSet::new();
        for pair in &records.design_body_bindings {
            let Some(stream) = native_stream(pair.id()) else {
                continue;
            };
            let held = pair_body(head_consumed, pair);
            let body = match held {
                Some(body) => {
                    in_stream.insert((stream, body));
                    StoredBody::Held(body.clone())
                }
                None if pair.history_only => StoredBody::Unread {
                    blob: pair.blob_name().to_owned(),
                    key: pair.asm_body_key,
                },
                None => continue,
            };
            by_entity
                .entry((stream, pair.entity_suffix))
                .or_default()
                .insert(body);
        }
        let mut by_link = BTreeMap::<_, Vec<_>>::new();
        for (target, link) in current_persistent_design_links(&records.persistent_design_links) {
            if let AttributeTarget::Body(body) = target {
                by_link
                    .entry((link.design_id.as_str(), link.design_reference))
                    .or_default()
                    .push(body);
            }
        }
        Self {
            by_entity,
            by_link,
            in_stream,
        }
    }

    fn linked(&self, stream: &str, design_id: &str, selector: i64) -> BTreeSet<&'a BodyId> {
        self.by_link
            .get(&(design_id, selector))
            .into_iter()
            .flatten()
            .copied()
            .filter(|body| self.in_stream.contains(&(stream, *body)))
            .collect()
    }
}

pub(super) fn bound(body: &BodyId, pool: &EntityPool, stored: &[&LiveState]) -> Option<BodyId> {
    if stored.is_empty() {
        return None;
    }
    let index = *pool.body_index.get(body)?;
    stored
        .iter()
        .all(|state| state.bodies.contains(index))
        .then(|| body.clone())
}

#[cfg(test)]
mod tests;
