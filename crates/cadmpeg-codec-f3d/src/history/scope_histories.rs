// SPDX-License-Identifier: Apache-2.0
//! Scope history binding.

use super::face_resolution::{active_brep_face_matches_source, historical_brep_source};
use crate::history_records::fast_map::FastMap;
use crate::history_records::states::{insert_scope_history_binding, StateLookup};
use crate::history_records::AsmHistory;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::base_feature::DesignBaseFeatureConstruction;
use crate::records::feature::derived_base::derived_base_results;
use crate::records::feature::scope::DesignParameterScope;
use std::collections::{BTreeMap, HashMap, HashSet};

pub(crate) fn bind_scope_histories(
    scopes: &[crate::records::feature::scope::DesignParameterScope],
    body_bindings: &[crate::records::bodies::DesignBodyBinding],
    body_recipe_operands: &[crate::records::topology::body_recipe::DesignBodyRecipeOperand],
    edge_recipes: super::edge_recipe_scope::Sources<'_>,
    histories: &[AsmHistory],
    timelines: &[DesignFeatureTimeline],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> HashMap<String, String> {
    let positions = TimelinePositions::new(timelines);
    let lookup = StateLookup::new(histories);
    let mut by_occurrence = FastMap::<_, Vec<_>>::default();
    for scope in scopes {
        by_occurrence
            .entry(crate::ids::member_key(&scope.id))
            .or_default()
            .push(scope.record_index);
    }
    for indices in by_occurrence.values_mut() {
        indices.sort_unstable();
    }
    let mut bindings = FastMap::<_, Vec<_>>::default();
    for binding in body_bindings {
        bindings
            .entry(crate::ids::member_key(binding.id()))
            .or_default()
            .push(binding);
    }
    for group in bindings.values_mut() {
        group.sort_unstable_by_key(|binding| binding.entity_suffix);
    }
    let mut recipes = FastMap::<_, Vec<_>>::default();
    for operand in body_recipe_operands {
        recipes
            .entry((
                crate::ids::member_key(&operand.id),
                operand.scope_record_index,
            ))
            .or_default()
            .push(operand);
    }
    let mut candidates = Vec::new();
    for scope in scopes {
        let Some(state_id) = scope.history_state_id() else {
            continue;
        };
        let scope_candidates = lookup
            .candidates(state_id, scope.previous_history_state_id())
            .into_iter()
            .map(|index| &histories[index])
            .collect::<Vec<_>>();
        if !scope_candidates.is_empty() {
            candidates.push((scope, scope_candidates));
        }
    }
    let mut stored_results = HashMap::new();
    for scope in scopes {
        for suffix in scope
            .base_feature_construction()
            .into_iter()
            .flat_map(DesignBaseFeatureConstruction::body_entity_suffixes)
        {
            stored_results
                .entry((crate::ids::member_key(&scope.id), suffix))
                .or_insert(scope.id.as_str());
        }
    }
    let past_faces = crate::records::sketch_links::past_faces(edge_recipes.tags);
    let edge_index = std::cell::OnceCell::new();
    let mut resolved = HashMap::<String, String>::new();
    let mut inferred_scopes = HashSet::<String>::new();
    let mut unconfirmed = Vec::new();
    for (scope, candidates) in &candidates {
        let group = bindings
            .get(&crate::ids::member_key(&scope.id))
            .map_or(&[][..], Vec::as_slice);
        let selected = super::scope_identities::history(scope, candidates.iter().copied())
            .filter(|_| candidates.len() > 1);
        if let Some(history) = selected {
            insert_scope_history_binding(&mut resolved, &scope.id, &history.id);
            continue;
        }
        if !confirms_results(scope, group, candidates) {
            unconfirmed.push(scope.id.as_str());
        }
        if candidates.len() == 1 {
            insert_scope_history_binding(&mut resolved, &scope.id, &candidates[0].id);
            continue;
        }
        let occurrence = crate::ids::member_key(&scope.id);
        if let Some(history_id) = stored_result_history(scope, group, candidates)
            .or_else(|| derived_result_history(scope, group, candidates))
            .or_else(|| combine_body_node_history(scope, group, candidates))
        {
            insert_scope_history_binding(&mut resolved, &scope.id, history_id);
            continue;
        }
        let indices = &by_occurrence[&occurrence];
        let next = indices.get(indices.partition_point(|&id| id <= scope.record_index));
        let start =
            group.partition_point(|binding| binding.entity_suffix <= u64::from(scope.record_index));
        let mut output_bindings = group[start..]
            .iter()
            .take_while(|binding| next.is_none_or(|&next| binding.entity_suffix < u64::from(next)))
            .filter(|binding| {
                stored_results
                    .get(&(crate::ids::member_key(binding.id()), binding.entity_suffix))
                    .is_none_or(|&owner| owner == scope.id)
            });
        if let Some(binding) = output_bindings.next() {
            if output_bindings.next().is_none() {
                let mut matching = candidates.iter().filter(|history| {
                    historical_brep_source(&history.id).is_some_and(|source| {
                        binding.blob_name().strip_prefix("BREP.") == Some(source)
                    })
                });
                if let Some(history) = matching.next().filter(|_| matching.next().is_none()) {
                    insert_scope_history_binding(&mut resolved, &scope.id, &history.id);
                    continue;
                }
            }
        }
        let candidate_faces = recipes
            .get(&(occurrence, scope.record_index))
            .into_iter()
            .flatten()
            .copied()
            .flat_map(crate::records::topology::body_recipe::DesignBodyRecipeOperand::references)
            .flat_map(|reference| &reference.candidate_faces);
        let has_current = candidate_faces
            .clone()
            .any(|face| !past_faces.contains(face.as_str()));
        let candidate_faces =
            candidate_faces.filter(|face| !has_current || !past_faces.contains(face.as_str()));
        if candidate_faces.clone().next().is_some() {
            let mut matching = candidates.iter().filter(|history| {
                historical_brep_source(&history.id).is_some_and(|source| {
                    candidate_faces
                        .clone()
                        .any(|face| active_brep_face_matches_source(face, source))
                })
            });
            if let Some(history) = matching.next().filter(|_| matching.next().is_none()) {
                insert_scope_history_binding(&mut resolved, &scope.id, &history.id);
                continue;
            }
        }
        if let Some(history) = edge_index
            .get_or_init(|| super::edge_recipe_scope::Index::new(edge_recipes))
            .select(scope, candidates)
        {
            insert_scope_history_binding(&mut resolved, &scope.id, &history.id);
            inferred_scopes.insert(scope.id.clone());
            losses.push(crate::loss::F3dLossCode::HistoricalEdgeRecipeHistoryInferred.note(format!(
                "scope {}: its state pair occurs in several histories; it reads {}, whose BREP blob agrees with every qualified edge-recipe face candidate.",
                scope.id, history.id
            )));
        }
    }
    loop {
        let grouped =
            bind_by_state_pair_groups(&candidates, &mut resolved, &mut inferred_scopes, losses);
        let consumed = bind_producers_of_consumed_states(
            &candidates,
            &positions,
            &mut resolved,
            &mut inferred_scopes,
            losses,
        );
        if !grouped && !consumed {
            break;
        }
    }
    for scope in unconfirmed {
        if let Some(history) = resolved.get(scope) {
            losses.push(crate::loss::F3dLossCode::DerivedBaseHistoryAssumed.note(format!(
                "scope {scope}: it is taken to commit its states to {history}, and the Design body map does not name the BREP blob of that history for each of its saved result bodies."
            )));
        }
    }
    resolved
}

type ScopeCandidates<'a> = (&'a DesignParameterScope, Vec<&'a AsmHistory>);

/// Scopes with one state pair that fits as many histories as there are such
/// scopes each read a different history: a scope takes the one candidate
/// that no other scope of the pair holds. Returns whether it bound a scope.
fn bind_by_state_pair_groups(
    candidates: &[ScopeCandidates<'_>],
    resolved: &mut HashMap<String, String>,
    inferred_scopes: &mut HashSet<String>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> bool {
    let mut bound = false;
    let mut groups = BTreeMap::<(&str, i64, Option<i64>), Vec<usize>>::new();
    for (index, (scope, _)) in candidates.iter().enumerate() {
        let (Some(stream), Some(state_id)) = (
            crate::ids::native_stream(&scope.id),
            scope.history_state_id(),
        ) else {
            continue;
        };
        let key = (stream, state_id, scope.previous_history_state_id());
        groups.entry(key).or_default().push(index);
    }
    for members in groups.values() {
        let mut candidate_histories = HashSet::new();
        for index in members {
            for history in &candidates[*index].1 {
                candidate_histories.insert(history.id.as_str());
            }
        }
        if candidate_histories.len() != members.len() {
            continue;
        }
        loop {
            let mut assigned = HashSet::new();
            for index in members {
                if let Some(history_id) = resolved.get(&candidates[*index].0.id) {
                    let copy = history_id.to_owned();
                    assigned.insert(copy);
                }
            }
            if assigned.len()
                != members
                    .iter()
                    .filter(|index| resolved.contains_key(&candidates[**index].0.id))
                    .count()
            {
                break;
            }
            let mut progress = false;
            for index in members {
                let (scope, scope_candidates) = &candidates[*index];
                if resolved.contains_key(&scope.id) {
                    continue;
                }
                let mut remaining = scope_candidates
                    .iter()
                    .filter(|history| !assigned.contains(history.id.as_str()));
                if let Some(history) = remaining.next().filter(|_| remaining.next().is_none()) {
                    insert_scope_history_binding(resolved, &scope.id, &history.id);
                    let rests_on_inference = members.iter().any(|other| {
                        let other = &candidates[*other].0.id;
                        other != &scope.id && inferred_scopes.contains(other)
                    });
                    if rests_on_inference {
                        inferred_scopes.insert(scope.id.clone());
                        losses.push(crate::loss::F3dLossCode::HistoricalEdgeRecipeHistoryInferred.note(format!(
                            "scope {}: it reads {}, the only candidate history that no other scope with its state pair holds, and one of those scopes reads its history through edge-recipe face candidates.",
                            scope.id, history.id
                        )));
                    }
                    progress = true;
                    bound = true;
                }
            }
            if !progress {
                break;
            }
        }
    }
    bound
}

/// Where top-level feature scopes stand in the feature timelines. The item
/// run of a timeline gives authored construction order (f3d.md, feature
/// timeline); record order is creation order, and a feature inserted after a
/// rollback is recorded after the features it precedes.
struct TimelinePositions(HashMap<(String, u32), (u64, usize)>);

impl TimelinePositions {
    fn new(timelines: &[DesignFeatureTimeline]) -> Self {
        let mut positions = HashMap::new();
        for timeline in timelines {
            let Some(stream) = crate::ids::native_stream(timeline.id()) else {
                continue;
            };
            for (index, item) in timeline.frame().items().iter().enumerate() {
                let Ok(record_index) = u32::try_from(item.value) else {
                    continue;
                };
                positions
                    .entry((stream.to_owned(), record_index))
                    .or_insert((timeline.record_index.get(), index));
            }
        }
        Self(positions)
    }

    /// Whether `earlier` comes before `later` in the item run of one
    /// timeline. A scope that no timeline lists precedes nothing and follows
    /// nothing.
    fn precedes(&self, earlier: &DesignParameterScope, later: &DesignParameterScope) -> bool {
        let position = |scope: &DesignParameterScope| {
            let stream = crate::ids::native_stream(&scope.id)?;
            self.0.get(&(stream.to_owned(), scope.record_index))
        };
        crate::ids::native_stream(&earlier.id) == crate::ids::native_stream(&later.id)
            && matches!(
                (position(earlier), position(later)),
                (Some((timeline, index)), Some((later_timeline, later_index)))
                    if timeline == later_timeline && index < later_index
            )
    }
}

/// A history's states form one chain, so the scope that leaves a state in a
/// history comes before the scope that continues from it there, in the
/// feature timeline. When a scope bound to a history continues from a state
/// that several scopes leave, none of them yet bound to that history, and
/// exactly one of those scopes precedes it in the timeline and has that
/// history among its candidates, that scope takes the history. Returns
/// whether it bound a scope.
fn bind_producers_of_consumed_states(
    candidates: &[ScopeCandidates<'_>],
    positions: &TimelinePositions,
    resolved: &mut HashMap<String, String>,
    inferred_scopes: &mut HashSet<String>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> bool {
    let mut bound = false;
    for (consumer, _) in candidates {
        let (Some(history_id), Some(previous_state_id), Some(stream)) = (
            resolved.get(&consumer.id).cloned(),
            consumer.previous_history_state_id(),
            crate::ids::native_stream(&consumer.id),
        ) else {
            continue;
        };
        let producers = candidates
            .iter()
            .filter(|(producer, histories)| {
                crate::ids::native_stream(&producer.id) == Some(stream)
                    && producer.history_state_id() == Some(previous_state_id)
                    && positions.precedes(producer, consumer)
                    && histories.iter().any(|history| history.id == history_id)
                    && resolved
                        .get(&producer.id)
                        .is_none_or(|held| held == &history_id)
            })
            .collect::<Vec<_>>();
        let [(producer, _)] = producers.as_slice() else {
            continue;
        };
        if resolved.contains_key(&producer.id) {
            continue;
        }
        insert_scope_history_binding(resolved, &producer.id, &history_id);
        if inferred_scopes.contains(&consumer.id) {
            inferred_scopes.insert(producer.id.clone());
            losses.push(crate::loss::F3dLossCode::HistoricalEdgeRecipeHistoryInferred.note(format!(
                "scope {}: it reads {}, the history in which scope {} continues from its state, and that scope reads its history through edge-recipe face candidates.",
                producer.id, history_id, consumer.id
            )));
        }
        bound = true;
    }
    bound
}

/// Whether the body map does not contradict that one of `candidates` is the
/// history of the saved result bodies of `scope`: of several candidates it
/// names one for them all, and it names no other blob than that of a sole
/// candidate for any of them.
fn confirms_results(
    scope: &crate::records::feature::scope::DesignParameterScope,
    body_bindings: &[&crate::records::bodies::DesignBodyBinding],
    candidates: &[&AsmHistory],
) -> bool {
    let results = derived_base_results(scope);
    if results.is_empty() {
        return true;
    }
    let [sole] = candidates else {
        return derived_result_history(scope, body_bindings, candidates).is_some();
    };
    let results = results.into_iter().collect::<HashSet<_>>();
    let source = historical_brep_source(&sole.id);
    body_bindings
        .iter()
        .filter(|binding| results.contains(&binding.entity_suffix))
        .all(|binding| binding.blob_name().strip_prefix("BREP.") == source)
}

/// The one candidate history whose BREP blob holds a body suffix binding.
fn unique_suffix_history<'h>(
    body_bindings: &[&crate::records::bodies::DesignBodyBinding],
    suffix: u64,
    candidates: &[&'h AsmHistory],
) -> Option<&'h str> {
    let start = body_bindings.partition_point(|binding| binding.entity_suffix < suffix);
    let mut bindings = body_bindings[start..]
        .iter()
        .take_while(|binding| binding.entity_suffix == suffix);
    let binding = bindings.next()?;
    if bindings.next().is_some() {
        return None;
    }
    let mut matching = candidates.iter().filter(|history| {
        historical_brep_source(&history.id)
            .is_some_and(|source| binding.blob_name().strip_prefix("BREP.") == Some(source))
    });
    let history = matching.next()?;
    matching.next().is_none().then_some(history.id.as_str())
}

/// The one candidate history whose BREP blob holds each of the body suffixes
/// `suffixes`.
fn suffixes_history<'h>(
    suffixes: impl Iterator<Item = u64>,
    body_bindings: &[&crate::records::bodies::DesignBodyBinding],
    candidates: &[&'h AsmHistory],
) -> Option<&'h str> {
    let referenced_histories = suffixes
        .map(|suffix| unique_suffix_history(body_bindings, suffix, candidates))
        .collect::<Option<Vec<&str>>>()?;
    let &history_id = referenced_histories.first()?;
    referenced_histories
        .iter()
        .all(|&candidate| candidate == history_id)
        .then_some(history_id)
}

/// The one candidate history whose BREP blob holds every stored result body
/// of a Base Feature scope.
fn stored_result_history<'h>(
    scope: &crate::records::feature::scope::DesignParameterScope,
    body_bindings: &[&crate::records::bodies::DesignBodyBinding],
    candidates: &[&'h AsmHistory],
) -> Option<&'h str> {
    let construction = scope.base_feature_construction()?;
    suffixes_history(
        construction.body_entity_suffixes(),
        body_bindings,
        candidates,
    )
}

/// The one candidate history whose BREP blob holds every saved result body of
/// a derived base scope.
fn derived_result_history<'h>(
    scope: &crate::records::feature::scope::DesignParameterScope,
    body_bindings: &[&crate::records::bodies::DesignBodyBinding],
    candidates: &[&'h AsmHistory],
) -> Option<&'h str> {
    suffixes_history(
        derived_base_results(scope).into_iter(),
        body_bindings,
        candidates,
    )
}

/// The one candidate history whose BREP blob holds every body node referenced
/// by a Combine scope.
fn combine_body_node_history<'h>(
    scope: &crate::records::feature::scope::DesignParameterScope,
    body_bindings: &[&crate::records::bodies::DesignBodyBinding],
    candidates: &[&'h AsmHistory],
) -> Option<&'h str> {
    let operation = scope.combine_operation()?;
    let suffixes = operation
        .target_body_node
        .iter()
        .chain(
            operation
                .tools
                .iter()
                .filter_map(|tool| tool.body_node.as_ref()),
        )
        .map(|node| u64::from(node.body_entity_suffix));
    suffixes_history(suffixes, body_bindings, candidates)
}
