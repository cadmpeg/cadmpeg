// SPDX-License-Identifier: Apache-2.0
//! The occurrence membership of states (§5.4, §6.7): an occurrence that a
//! feature creates exists in a state where its creating feature is at or
//! before the state's position, and in every state of its definition where
//! that feature is a member of an unordered container. An occurrence no
//! feature creates exists in every state.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::assembly::creating_features;
use cadmpeg_ir::design::refs::Evaluated;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::check::Finding;

use super::index::{DesignIndex, StateAt};
use super::states::States;
use cadmpeg_ir::queries::design::MemberKey;

pub(super) fn check(index: &DesignIndex<'_>, states: &States<'_>, findings: &mut Vec<Finding>) {
    let ir = index.records.ir;
    let creators: BTreeMap<&str, Vec<&str>> = creating_features(&ir.design.features)
        .into_iter()
        .map(|(occurrence, (_, creating))| {
            let features = creating.into_iter().map(FeatureId::as_str);
            (occurrence.as_str(), features.collect())
        })
        .collect();
    let exists = |scope: &str, features: &HashSet<&str>, occurrence: &str| {
        creators.get(occurrence).is_none_or(|creating| {
            creating.iter().any(|&feature| {
                let key = MemberKey::Feature(feature);
                features.contains(feature)
                    || !index.in_ordered(key)
                    || index.scope_of(key).map(ProductDefinitionId::as_str) != Some(scope)
            })
        })
    };
    for scope in &ir.design.scopes {
        let id = scope.definition.as_str();
        for current in scope
            .current
            .iter()
            .filter(|current| !current.poses.is_empty())
        {
            let Some(features) = index.state_features(StateAt::Position(&current.at)) else {
                continue;
            };
            for path in current.poses.keys() {
                check_pose(path, |o| exists(id, &features, o), id, findings);
            }
        }
    }
    let moved = index.records.moved_occurrences();
    let mut by_eval: Vec<Vec<Finding>> = Vec::new();
    drop(by_eval.try_reserve_exact(ir.design.evaluations.len()));
    for _ in 0..ir.design.evaluations.len() {
        by_eval.push(Vec::new());
    }
    states.visit_membership(|eval_idx, evaluation, members, poses, instances| {
        let Evaluated::State(position) = &ir.design.evaluations[eval_idx].of else {
            return;
        };
        let mut queried: Vec<&str> = Vec::new();
        for &occurrence in members.keys() {
            if let Some(creating) = creators.get(occurrence) {
                for &feature in creating {
                    let key = MemberKey::Feature(feature);
                    if index.in_ordered(key)
                        && index.scope_of(key).map(ProductDefinitionId::as_str)
                            == Some(evaluation.scope.as_str())
                    {
                        queried.push(feature);
                    }
                }
            }
        }
        for path in poses {
            if let Some(occurrence) = first_occurrence(path) {
                if let Some(creating) = creators.get(occurrence) {
                    for &feature in creating {
                        let key = MemberKey::Feature(feature);
                        if index.in_ordered(key)
                            && index.scope_of(key).map(ProductDefinitionId::as_str)
                                == Some(evaluation.scope.as_str())
                        {
                            queried.push(feature);
                        }
                    }
                }
            }
        }
        let needs_check = !queried.is_empty()
            || poses
                .iter()
                .chain(instances.iter())
                .filter_map(|p| first_occurrence(p))
                .any(|o| moved.contains(o));
        if !needs_check {
            return;
        }
        let Some(present) =
            index.state_contains_batch(StateAt::Position(position), queried.iter().copied())
        else {
            return;
        };
        let mut present_map: std::collections::HashMap<&str, bool> =
            std::collections::HashMap::with_capacity(queried.len());
        for (feature, holds) in queried.into_iter().zip(present) {
            present_map.insert(feature, holds);
        }
        let exists_here = |scope: &str, occurrence: &str| {
            creators.get(occurrence).is_none_or(|creating| {
                creating.iter().any(|&feature| {
                    let key = MemberKey::Feature(feature);
                    present_map.get(feature).copied().unwrap_or(false)
                        || !index.in_ordered(key)
                        || index.scope_of(key).map(ProductDefinitionId::as_str) != Some(scope)
                })
            })
        };
        let at = evaluation.id.as_str();
        let scope = evaluation.scope.as_str();
        let out = &mut by_eval[eval_idx];
        for &occurrence in members.keys() {
            if !exists_here(scope, occurrence) {
                super::error(
                    out,
                    at,
                    cadmpeg_ir::rule!(
                        "design.member-entry-occurrence-not-exist-state",
                        "member entry names {occurrence}, which does not exist in the state"
                    ),
                );
            }
        }
        for &path in poses {
            check_pose(path, |o| exists_here(scope, o), at, out);
        }
        let paths: BTreeSet<&OccurrencePath> =
            poses.iter().copied().chain(instances.iter().copied()).collect();
        for occurrence in paths.into_iter().filter_map(first_occurrence) {
            if !moved.contains(occurrence) {
                continue;
            }
            let owner = members
                .get(occurrence)
                .map(|owner| owner.as_str())
                .or_else(|| index.records.occurrence_owner(occurrence));
            if let Some(owner) = owner.filter(|&owner| owner != scope) {
                super::error(
                    out,
                    at,
                    cadmpeg_ir::rule!(
                        "design.state-path-step-not-occurrence-membership",
                        "a path of the state begins at {occurrence}, which the state's membership places in {owner}"
                    ),
                );
            }
        }
    });
    findings.extend(by_eval.into_iter().flatten());
}

fn check_pose(
    path: &OccurrencePath,
    exists: impl Fn(&str) -> bool,
    at: &str,
    findings: &mut Vec<Finding>,
) {
    if let Some(occurrence) = first_occurrence(path).filter(|&o| !exists(o)) {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.pose-names-instance-not-exist-state",
                "a pose names an instance of {occurrence}, which does not exist in the state"
            ),
        );
    }
}

fn first_occurrence(path: &OccurrencePath) -> Option<&str> {
    path.first_occurrence_id().map(OccurrenceId::as_str)
}

#[cfg(test)]
mod tests;
