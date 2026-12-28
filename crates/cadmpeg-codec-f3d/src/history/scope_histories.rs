// SPDX-License-Identifier: Apache-2.0
//! Scope history binding.

use super::brep_source::{is_history_of_blob, sole_history_for_faces, FaceMatch};
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::states::{insert_scope_history_binding, StateLookup};
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistory};
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureConstruction;
use cadmpeg_f3d_native::records::feature::derived_base::{derived_base_results, owner_is_assumed};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use std::collections::{BTreeMap, HashMap, HashSet};

/// The histories of the states of the scopes.
pub(crate) struct ScopeHistories {
    /// The history that each scope reads, by scope id.
    pub(crate) bound: HashMap<String, String>,
    /// The scopes whose history an edge recipe selects, or that take it from
    /// such a scope, and the scopes of derived bases whose saved result bodies
    /// the Design body map does not place in the history, or whose result bodies
    /// select it with an assumed owner.
    pub(crate) inferred: HashSet<String>,
}

pub(crate) fn bind_scope_histories(
    scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    body_bindings: &[cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
    body_recipe_operands: &[cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand],
    edge_recipes: super::edge_recipe_scope::Sources<'_>,
    histories: &[AsmHistory],
    timelines: &[DesignFeatureTimeline],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> HashMap<String, String> {
    read_scope_histories(
        scopes,
        body_bindings,
        body_recipe_operands,
        edge_recipes,
        histories,
        timelines,
        losses,
    )
    .bound
}

pub(crate) fn read_scope_histories(
    scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    body_bindings: &[cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
    body_recipe_operands: &[cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand],
    edge_recipes: super::edge_recipe_scope::Sources<'_>,
    histories: &[AsmHistory],
    timelines: &[DesignFeatureTimeline],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> ScopeHistories {
    let positions = TimelinePositions::new(timelines);
    let lookup = StateLookup::new(histories);
    let bodies = ScopeBodies::new(scopes, body_bindings);
    let mut recipes = FastMap::<_, Vec<_>>::default();
    for operand in body_recipe_operands {
        recipes
            .entry((
                cadmpeg_f3d_native::ids::member_key(&operand.id),
                operand.scope_record_index,
            ))
            .or_default()
            .push(operand);
    }
    let candidates = scope_candidates(scopes, &lookup, histories);
    let past_faces = cadmpeg_f3d_native::records::sketch_links::past_faces(edge_recipes.tags);
    let edge_index = std::cell::OnceCell::new();
    let mut resolved = HashMap::<String, String>::new();
    let mut inferred_scopes = HashSet::<String>::new();
    let mut unconfirmed = Vec::new();
    let mut assumed = Vec::new();
    for (scope, candidates) in &candidates {
        let group = bodies.group(scope);
        let selected = super::scope_identities::history(scope, candidates.iter().copied())
            .filter(|_| candidates.len() > 1);
        if let Some(history) = selected {
            insert_scope_history_binding(&mut resolved, &scope.id, &history.id);
            continue;
        }
        if owner_is_assumed(scope) {
            assumed.push((scope, candidates));
        } else if !confirms_results(scope, group, candidates) {
            unconfirmed.push(scope.id.as_str());
        }
        if candidates.len() == 1 {
            insert_scope_history_binding(&mut resolved, &scope.id, &candidates[0].id);
            continue;
        }
        let occurrence = cadmpeg_f3d_native::ids::member_key(&scope.id);
        if let Some(history_id) = stored_result_history(scope, group, candidates)
            .or_else(|| {
                suffixes_history(derived_base_results(scope).into_iter(), group, candidates)
                    .filter(|_| !owner_is_assumed(scope))
            })
            .or_else(|| combine_body_node_history(scope, group, candidates))
        {
            insert_scope_history_binding(&mut resolved, &scope.id, history_id);
            continue;
        }
        if let Some(history_id) = bodies.suffix_history(scope, candidates) {
            insert_scope_history_binding(&mut resolved, &scope.id, history_id);
            continue;
        }
        let candidate_faces = recipes
            .get(&(occurrence, scope.record_index))
            .into_iter()
            .flatten()
            .copied()
            .flat_map(cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand::references)
            .flat_map(|reference| &reference.candidate_faces);
        let has_current = candidate_faces
            .clone()
            .any(|face| !past_faces.contains(face.as_str()));
        let candidate_faces: Vec<_> = candidate_faces
            .filter(|face| !has_current || !past_faces.contains(face.as_str()))
            .collect();
        if !candidate_faces.is_empty() {
            if let Some(history) = sole_history_for_faces(
                candidates.iter().copied(),
                &candidate_faces,
                FaceMatch::Any,
                edge_recipes.primary_brep,
            ) {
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
    let mut states = HashMap::new();
    for (scope, candidates) in assumed {
        let group = bodies.group(scope);
        let named = suffixes_history(derived_base_results(scope).into_iter(), group, candidates);
        let confirmed = match resolved.get(&scope.id) {
            Some(history) if candidates.len() > 1 => named == Some(history.as_str()),
            _ => confirms_results(scope, group, candidates),
        };
        if !confirmed {
            unconfirmed.push(scope.id.as_str());
        }
        if resolved.contains_key(&scope.id) {
            continue;
        }
        if let Some(history) = named.filter(|named| {
            candidates
                .iter()
                .any(|history| history.id == *named && commits_faces(scope, history, &mut states))
        }) {
            insert_scope_history_binding(&mut resolved, &scope.id, history);
            inferred_scopes.insert(scope.id.clone());
        }
    }
    for scope in unconfirmed {
        if let Some(history) = resolved.get(scope) {
            inferred_scopes.insert(scope.to_owned());
            losses.push(crate::loss::F3dLossCode::DerivedBaseHistoryAssumed.note(format!(
                "scope {scope}: it is taken to commit its states to {history}, and the Design body map does not name the BREP blob of that history for each of its saved result bodies."
            )));
        }
    }
    ScopeHistories {
        bound: resolved,
        inferred: inferred_scopes,
    }
}

type ScopeCandidates<'a> = (&'a DesignParameterScope, Vec<&'a AsmHistory>);

fn scope_candidates<'a>(
    scopes: &'a [DesignParameterScope],
    lookup: &StateLookup<'_>,
    histories: &'a [AsmHistory],
) -> Vec<ScopeCandidates<'a>> {
    scopes
        .iter()
        .filter_map(|scope| {
            let candidates = lookup
                .candidates(scope.history_state_id()?, scope.previous_history_state_id())
                .into_iter()
                .map(|index| &histories[index])
                .collect::<Vec<_>>();
            (!candidates.is_empty()).then_some((scope, candidates))
        })
        .collect()
}

/// The body-map pairs and the scopes of each document occurrence.
struct ScopeBodies<'a> {
    scopes: FastMap<Option<&'a str>, Vec<u32>>,
    bindings: FastMap<Option<&'a str>, Vec<&'a DesignBodyBinding>>,
    /// The scope whose stored result bodies have an entity suffix.
    stored_results: FastMap<(Option<&'a str>, u64), &'a str>,
}

impl<'a> ScopeBodies<'a> {
    fn new(scopes: &'a [DesignParameterScope], body_bindings: &'a [DesignBodyBinding]) -> Self {
        let mut by_occurrence = FastMap::<_, Vec<_>>::default();
        let mut stored_results = FastMap::default();
        for scope in scopes {
            let occurrence = cadmpeg_f3d_native::ids::member_key(&scope.id);
            by_occurrence
                .entry(occurrence)
                .or_default()
                .push(scope.record_index);
            for suffix in scope
                .base_feature_construction()
                .into_iter()
                .flat_map(DesignBaseFeatureConstruction::body_entity_suffixes)
            {
                stored_results
                    .entry((occurrence, suffix))
                    .or_insert(scope.id.as_str());
            }
        }
        for indices in by_occurrence.values_mut() {
            indices.sort_unstable();
        }
        let mut bindings = FastMap::<_, Vec<_>>::default();
        for binding in body_bindings {
            bindings
                .entry(cadmpeg_f3d_native::ids::member_key(binding.id()))
                .or_default()
                .push(binding);
        }
        for group in bindings.values_mut() {
            group.sort_unstable_by_key(|binding| (binding.entity_suffix, binding.brep_body()));
            group.dedup_by_key(|binding| (binding.entity_suffix, binding.brep_body()));
        }
        Self {
            scopes: by_occurrence,
            bindings,
            stored_results,
        }
    }

    fn group(&self, scope: &'a DesignParameterScope) -> &[&'a DesignBodyBinding] {
        self.bindings
            .get(&cadmpeg_f3d_native::ids::member_key(&scope.id))
            .map_or(&[][..], Vec::as_slice)
    }

    /// The candidate history whose BREP blob holds the one body with an entity
    /// suffix between `scope` and the next scope.
    fn suffix_history<'h>(
        &self,
        scope: &'a DesignParameterScope,
        candidates: &[&'h AsmHistory],
    ) -> Option<&'h str> {
        let occurrence = cadmpeg_f3d_native::ids::member_key(&scope.id);
        let indices = self.scopes.get(&occurrence)?;
        let next = indices.get(indices.partition_point(|&id| id <= scope.record_index));
        let group = self.group(scope);
        let start =
            group.partition_point(|binding| binding.entity_suffix <= u64::from(scope.record_index));
        let body = sole(
            group[start..]
                .iter()
                .take_while(|binding| {
                    next.is_none_or(|&next| binding.entity_suffix < u64::from(next))
                })
                .filter(|binding| {
                    self.stored_results
                        .get(&(occurrence, binding.entity_suffix))
                        .is_none_or(|&owner| owner == scope.id)
                }),
        )?;
        let history = sole(
            candidates
                .iter()
                .filter(|history| is_history_of_blob(&history.id, body.blob_name())),
        )?;
        Some(history.id.as_str())
    }
}

/// The history that the stored data of a scope names, by scope id: the only
/// history with its state, or the one that its persistent identities, its
/// stored result bodies, or its body-map entity suffix select.
pub(crate) fn named_by_stored_data(
    scopes: &[DesignParameterScope],
    body_bindings: &[DesignBodyBinding],
    histories: &[AsmHistory],
) -> BTreeMap<String, String> {
    let lookup = StateLookup::new(histories);
    let bodies = ScopeBodies::new(scopes, body_bindings);
    scope_candidates(scopes, &lookup, histories)
        .iter()
        .filter_map(|(scope, candidates)| {
            let alone = sole(candidates.iter()).filter(|_| {
                scope
                    .history_state_id()
                    .is_some_and(|state| lookup.is_in_one_history(state))
            });
            let named = alone
                .copied()
                .or_else(|| super::scope_identities::history(scope, candidates.iter().copied()))
                .map(|history| history.id.as_str())
                .or_else(|| stored_result_history(scope, bodies.group(scope), candidates))
                .or_else(|| bodies.suffix_history(scope, candidates))?;
            Some((scope.id.clone(), named.to_owned()))
        })
        .collect()
}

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
            cadmpeg_f3d_native::ids::native_stream(&scope.id),
            scope.history_state_id(),
        ) else {
            continue;
        };
        let key = (stream, state_id, scope.previous_history_state_id());
        groups.entry(key).or_default().push(index);
    }
    for members in groups.values() {
        let mut candidate_histories = FastSet::default();
        for index in members {
            for history in &candidates[*index].1 {
                candidate_histories.insert(history.id.as_str());
            }
        }
        if candidate_histories.len() != members.len() {
            continue;
        }
        loop {
            let mut assigned = FastSet::default();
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
struct TimelinePositions(FastMap<(String, u32), (u64, usize)>);

impl TimelinePositions {
    fn new(timelines: &[DesignFeatureTimeline]) -> Self {
        let mut positions = FastMap::default();
        for timeline in timelines {
            let Some(stream) = cadmpeg_f3d_native::ids::native_stream(timeline.id()) else {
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

    fn precedes(&self, earlier: &DesignParameterScope, later: &DesignParameterScope) -> bool {
        let position = |scope: &DesignParameterScope| {
            let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)?;
            self.0.get(&(stream.to_owned(), scope.record_index))
        };
        cadmpeg_f3d_native::ids::native_stream(&earlier.id)
            == cadmpeg_f3d_native::ids::native_stream(&later.id)
            && matches!(
                (position(earlier), position(later)),
                (Some((timeline, index)), Some((later_timeline, later_index)))
                    if timeline == later_timeline && index < later_index
            )
    }
}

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
            cadmpeg_f3d_native::ids::native_stream(&consumer.id),
        ) else {
            continue;
        };
        let producers = candidates
            .iter()
            .filter(|(producer, histories)| {
                cadmpeg_f3d_native::ids::native_stream(&producer.id) == Some(stream)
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

/// Whether the state that `scope` commits to `history` holds a face.
fn commits_faces<'a>(
    scope: &DesignParameterScope,
    history: &'a AsmHistory,
    states: &mut HashMap<&'a str, HashMap<i64, Vec<&'a AsmDeltaState>>>,
) -> bool {
    let states = states.entry(history.id.as_str()).or_insert_with(|| {
        let mut states = HashMap::<_, Vec<_>>::new();
        for state in history.states() {
            states.entry(state.state_id).or_default().push(state);
        }
        states
    });
    scope
        .history_state_id()
        .and_then(|state| states.get(&state))
        .into_iter()
        .flatten()
        .any(|state| {
            history
                .topology(state)
                .is_some_and(|topology| !topology.faces.is_empty())
        })
}

fn confirms_results(
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    body_bindings: &[&cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
    candidates: &[&AsmHistory],
) -> bool {
    let results = derived_base_results(scope);
    if results.is_empty() {
        return true;
    }
    let [sole] = candidates else {
        return suffixes_history(results.into_iter(), body_bindings, candidates).is_some();
    };
    results.into_iter().all(|suffix| {
        bindings_of(body_bindings, suffix)
            .all(|binding| is_history_of_blob(&sole.id, binding.blob_name()))
    })
}

/// The bindings of the body `suffix` in `body_bindings`, which are in suffix order.
fn bindings_of<'a>(
    body_bindings: &'a [&'a DesignBodyBinding],
    suffix: u64,
) -> impl Iterator<Item = &'a DesignBodyBinding> {
    let start = body_bindings.partition_point(|binding| binding.entity_suffix < suffix);
    body_bindings[start..]
        .iter()
        .copied()
        .take_while(move |binding| binding.entity_suffix == suffix)
}

fn stored_result_history<'h>(
    scope: &DesignParameterScope,
    body_bindings: &[&DesignBodyBinding],
    candidates: &[&'h AsmHistory],
) -> Option<&'h str> {
    let construction = scope.base_feature_construction()?;
    suffixes_history(
        construction.body_entity_suffixes(),
        body_bindings,
        candidates,
    )
}

fn unique_suffix_history<'h>(
    body_bindings: &[&cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
    suffix: u64,
    candidates: &[&'h AsmHistory],
) -> Option<&'h str> {
    let mut bindings = bindings_of(body_bindings, suffix);
    let binding = bindings.next()?;
    if bindings.next().is_some() {
        return None;
    }
    sole(
        candidates
            .iter()
            .filter(|history| is_history_of_blob(&history.id, binding.blob_name())),
    )
    .map(|history| history.id.as_str())
}

fn suffixes_history<'h>(
    suffixes: impl Iterator<Item = u64>,
    body_bindings: &[&cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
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

fn combine_body_node_history<'h>(
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    body_bindings: &[&cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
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
