// SPDX-License-Identifier: Apache-2.0
//! Independent lineage selectors for compact edge-treatment scopes.
use super::brep_source::{faces_match_source, historical_brep_source, FaceMatch};
use crate::design::scope_histories::HistoryDraft;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::states::history_state_pair;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::ids::member_key;
use cadmpeg_f3d_native::records::{
    feature::scope::DesignParameterScope,
    topology::{
        body_recipe::DesignBodyRecipeOperand,
        construction::{DesignConstructionOperandGroup, DesignConstructionOperandIdentity},
        edge_identity::DesignEdgeIdentityOperand,
    },
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub(crate) struct Inputs<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) identities: &'a [DesignConstructionOperandIdentity],
    pub(crate) operands: &'a [DesignEdgeIdentityOperand],
    pub(crate) recipes: &'a [DesignBodyRecipeOperand],
    pub(crate) owners: &'a HashMap<String, Vec<String>>,
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) primary_brep: Option<&'a str>,
}

fn exact_candidates<'a>(
    scope: &DesignParameterScope,
    histories: &'a [AsmHistory],
) -> Vec<&'a AsmHistory> {
    let (Some(current), Some(previous)) =
        (scope.history_state_id(), scope.previous_history_state_id())
    else {
        return Vec::new();
    };
    histories
        .iter()
        .filter(|history| history_state_pair(history, current, previous, true).is_some())
        .collect()
}

fn consensus<'a>(selectors: impl IntoIterator<Item = HashSet<&'a str>>) -> Option<&'a str> {
    let mut agreed = None;
    for candidates in selectors {
        if candidates.len() != 1 {
            continue;
        }
        let selected = candidates.into_iter().next()?;
        if agreed.is_some_and(|prior| prior != selected) {
            return None;
        }
        agreed = Some(selected);
    }
    agreed
}

fn index<'a, T, K: std::hash::Hash + Eq>(
    items: impl IntoIterator<Item = &'a T>,
    key: impl Fn(&'a T) -> Option<K>,
) -> FastMap<K, Vec<&'a T>> {
    let mut index = FastMap::<_, Vec<_>>::default();
    for item in items {
        if let Some(key) = key(item) {
            index.entry(key).or_default().push(item);
        }
    }
    index
}

/// Binds the scopes whose selectors agree on one history, and releases the
/// others that have a selector. Returns the bound ones.
pub(crate) fn bind(inputs: Inputs<'_>, draft: &mut HistoryDraft) -> HashSet<String> {
    let mut lineage_scopes = HashSet::new();
    let scopes = index(inputs.scopes, |scope| {
        Some((member_key(&scope.id), scope.record_index))
    });
    let scope_groups = index(inputs.groups, |group| {
        Some((member_key(&group.id), group.scope_record_index))
    });
    let groups = index(inputs.groups, |group| {
        Some((member_key(&group.id), group.record_index))
    });
    let group_operands = index(inputs.operands, |operand| {
        Some((
            member_key(&operand.id),
            operand.scope_record_index,
            operand.group_record_index,
        ))
    });
    let recipes = index(inputs.recipes, |recipe| {
        Some((
            member_key(&recipe.id),
            (
                recipe.asset_id.identity_key(),
                recipe.context_id.identity_key(),
            ),
        ))
    });
    let identities = index(inputs.identities, |identity| {
        let persistent = identity.persistent_identity()?;
        Some((
            member_key(&identity.id),
            (
                persistent.asset_id.identity_key(),
                persistent.context_id.identity_key(),
            ),
        ))
    });
    for scope in inputs.scopes.iter().filter(|scope| {
        matches!(
            crate::design::design_feature_family(&scope.kind()),
            Some(
                crate::design::DesignFeatureFamily::Fillet
                    | crate::design::DesignFeatureFamily::Chamfer
            )
        )
    }) {
        let occurrence = member_key(&scope.id);
        let Some(&[group]) = scope_groups
            .get(&(occurrence, scope.record_index))
            .map(Vec::as_slice)
        else {
            continue;
        };
        let [member] = group.members() else {
            continue;
        };
        let mut operands = group_operands
            .get(&(occurrence, scope.record_index, group.record_index))
            .into_iter()
            .flatten()
            .filter(|operand| {
                operand.record_index() == member.value && operand.layout().is_compact()
            });
        let Some(operand) = operands.next().filter(|_| operands.next().is_none()) else {
            continue;
        };
        let candidates = exact_candidates(scope, inputs.histories);
        if candidates.len() < 2 {
            continue;
        }
        let recipe_faces: Vec<_> = recipes
            .get(&(occurrence, operand.lineage_key()))
            .into_iter()
            .flatten()
            .flat_map(|recipe| recipe.references())
            .flat_map(|reference| &reference.candidate_faces)
            .collect();
        let recipe = candidates
            .iter()
            .filter(|history| {
                historical_brep_source(&history.id).is_some_and(|source| {
                    faces_match_source(&recipe_faces, source, FaceMatch::Any, inputs.primary_brep)
                })
            })
            .map(|history| history.id.as_str())
            .collect();
        let owner = candidates
            .iter()
            .filter(|history| {
                historical_brep_source(&history.id).is_some_and(|source| {
                    inputs
                        .owners
                        .get(&group.id)
                        .is_some_and(|sources| sources.iter().any(|candidate| candidate == source))
                })
            })
            .map(|history| history.id.as_str())
            .collect();
        let mut prior = HashSet::new();
        let linked_groups = identities
            .get(&(occurrence, operand.lineage_key()))
            .into_iter()
            .flatten()
            .filter_map(|identity| groups.get(&(occurrence, identity.group_record_index)))
            .flatten();
        for linked_group in linked_groups {
            let Some(&[linked_scope]) = scopes
                .get(&(occurrence, linked_group.scope_record_index))
                .map(Vec::as_slice)
            else {
                continue;
            };
            if let [history] = exact_candidates(linked_scope, inputs.histories).as_slice() {
                if candidates
                    .iter()
                    .any(|candidate| candidate.id == history.id)
                {
                    prior.insert(history.id.as_str());
                }
            }
        }
        let has_selector = [&owner, &recipe, &prior]
            .iter()
            .any(|candidates| candidates.len() == 1);
        if has_selector {
            draft.release(&scope.id);
            if let Some(history) = consensus([owner, recipe, prior]) {
                draft.infer(scope.id.clone(), history.to_owned());
                lineage_scopes.insert(scope.id.clone());
            }
        }
    }
    lineage_scopes
}
