// SPDX-License-Identifier: Apache-2.0
//! Scope history binding.

use super::brep_source::{is_history_of_blob, sole_history_for_faces, FaceMatch};
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::states::StateLookup;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureConstruction;
use cadmpeg_f3d_native::records::feature::derived_base::derived_base_results;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::design::stored_results::Producer;

/// The histories of the states of the scopes, while evidence can still add to
/// them.
#[derive(Debug, Default)]
pub(crate) struct HistoryDraft {
    bound: HashMap<String, String>,
    inferred: HashSet<String>,
}

/// The history that each scope reads, once no evidence is left to add.
#[derive(Clone, Debug)]
pub(crate) struct ScopeHistories {
    bound: HashMap<String, String>,
    inferred: HashSet<String>,
}

impl HistoryDraft {
    pub(crate) fn of(&self, scope: &str) -> Option<&str> {
        self.bound.get(scope).map(String::as_str)
    }

    fn bind(&mut self, scope: &str, history: &str) {
        self.bound.insert(scope.to_owned(), history.to_owned());
    }

    /// Binds a scope to a history that its stored data does not name.
    pub(crate) fn infer(&mut self, scope: String, history: String) {
        self.inferred.insert(scope.clone());
        self.bound.insert(scope, history);
    }

    /// Unbinds a scope whose selectors name different histories.
    pub(crate) fn release(&mut self, scope: &str) {
        self.bound.remove(scope);
    }

    /// Takes the bindings of the scopes that `held` accepts from `other` alone.
    pub(crate) fn replace(&mut self, other: Self, held: impl Fn(&str) -> bool) {
        self.bound.retain(|scope, _| !held(scope));
        self.inferred.retain(|scope| !held(scope));
        self.bound
            .extend(other.bound.into_iter().filter(|(scope, _)| held(scope)));
        self.inferred
            .extend(other.inferred.into_iter().filter(|scope| held(scope)));
    }

    /// A derived base group is one feature: an inference in one of its scopes
    /// is an inference of the scope that produces its bodies.
    pub(crate) fn settle(self, producers: &[Producer<'_>]) -> ScopeHistories {
        let Self {
            bound,
            mut inferred,
        } = self;
        for producer in producers {
            let mut group = producer.group.iter().flatten();
            if group.any(|scope| inferred.contains(&scope.id)) {
                inferred.insert(producer.scope.id.clone());
            }
        }
        ScopeHistories { bound, inferred }
    }
}

impl Default for ScopeHistories {
    fn default() -> Self {
        HistoryDraft::default().settle(&[])
    }
}

impl ScopeHistories {
    pub(crate) fn of(&self, scope: &str) -> Option<&str> {
        self.bound.get(scope).map(String::as_str)
    }

    pub(crate) fn is_inferred(&self, scope: &str) -> bool {
        self.inferred.contains(scope)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.bound.is_empty()
    }

    /// The ids that the histories hold.
    pub(crate) fn texts(&self) -> impl Iterator<Item = &str> {
        self.bound
            .iter()
            .flat_map(|(scope, history)| [scope, history])
            .chain(&self.inferred)
            .map(String::as_str)
    }

    /// The histories of an archive member, under the ids of the archive.
    pub(crate) fn mapped(&self, map: impl Fn(&str) -> String) -> Self {
        Self {
            bound: self
                .bound
                .iter()
                .map(|(scope, history)| (map(scope), map(history)))
                .collect(),
            inferred: self.inferred.iter().map(|scope| map(scope)).collect(),
        }
    }

    /// The histories of the documents of one archive.
    pub(crate) fn joined(mut self, member: Self) -> Self {
        self.bound.extend(member.bound);
        self.inferred.extend(member.inferred);
        self
    }
}

pub(crate) fn read(
    scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    body_bindings: &[cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
    body_recipe_operands: &[cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand],
    edge_recipes: super::edge_recipe_scope::Sources<'_>,
    histories: &[AsmHistory],
    timelines: &[DesignFeatureTimeline],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> HistoryDraft {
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
    let mut draft = HistoryDraft::default();
    let mut unconfirmed = Vec::new();
    for (scope, candidates) in &candidates {
        let group = bodies.group(scope);
        let selected = super::scope_identities::history(scope, candidates.iter().copied())
            .filter(|_| candidates.len() > 1);
        if let Some(history) = selected {
            draft.bind(&scope.id, &history.id);
            continue;
        }
        if !confirms_results(scope, group, candidates) {
            unconfirmed.push(scope.id.as_str());
        }
        if candidates.len() == 1 {
            draft.bind(&scope.id, &candidates[0].id);
            continue;
        }
        let occurrence = cadmpeg_f3d_native::ids::member_key(&scope.id);
        if let Some(history_id) = stored_result_history(scope, group, candidates)
            .or_else(|| {
                suffixes_history(derived_base_results(scope).into_iter(), group, candidates)
            })
            .or_else(|| combine_body_node_history(scope, group, candidates))
        {
            draft.bind(&scope.id, history_id);
            continue;
        }
        if let Some(history_id) = bodies.suffix_history(scope, candidates) {
            draft.bind(&scope.id, history_id);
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
                draft.bind(&scope.id, &history.id);
                continue;
            }
        }
        if let Some(history) = edge_index
            .get_or_init(|| super::edge_recipe_scope::Index::new(edge_recipes))
            .select(scope, candidates)
        {
            draft.infer(scope.id.clone(), history.id.clone());
            losses.push(crate::loss::F3dLossCode::HistoricalEdgeRecipeHistoryInferred.note(format!(
                "scope {}: its state pair occurs in several histories; it reads {}, whose BREP blob agrees with every qualified edge-recipe face candidate.",
                scope.id, history.id
            )));
        }
    }
    loop {
        let grouped = bind_by_state_pair_groups(&candidates, &mut draft, losses);
        let consumed =
            bind_producers_of_consumed_states(&candidates, &positions, &mut draft, losses);
        if !grouped && !consumed {
            break;
        }
    }
    for scope in unconfirmed {
        if let Some(history) = draft.bound.get(scope) {
            draft.inferred.insert(scope.to_owned());
            losses.push(crate::loss::F3dLossCode::DerivedBaseHistoryAssumed.note(format!(
                "scope {scope}: it is taken to commit its states to {history}, and the Design body map does not name the BREP blob of that history for each of its saved result bodies."
            )));
        }
    }
    draft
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
    draft: &mut HistoryDraft,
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
        let mut assigned_unique = FastSet::default();
        let mut duplicate_assigned = false;
        for index in members {
            let (scope, _) = &candidates[*index];
            if let Some(history_id) = draft.of(&scope.id) {
                if !assigned_unique.insert(history_id) {
                    duplicate_assigned = true;
                    break;
                }
            }
        }
        if duplicate_assigned {
            continue;
        }
        let mut open = Vec::with_capacity(members.len());
        for index in members {
            let (scope, scope_candidates) = &candidates[*index];
            if let Some(history_id) = draft.of(&scope.id) {
                open.push(vec![history_id]);
            } else {
                open.push(
                    scope_candidates
                        .iter()
                        .map(|history| history.id.as_str())
                        .filter(|history_id| !assigned_unique.contains(history_id))
                        .collect(),
                );
            }
        }
        super::scope_identities::settle(&mut open);
        let winners: Vec<_> = members
            .iter()
            .zip(open)
            .filter_map(|(&index, selected)| match selected.as_slice() {
                [history_id] if draft.of(&candidates[index].0.id).is_none() => {
                    Some((index, (*history_id).to_owned()))
                }
                _ => None,
            })
            .collect();
        let rests_on_inference = members
            .iter()
            .any(|other| draft.inferred.contains(&candidates[*other].0.id));
        for (index, history_id) in winners {
            let scope = candidates[index].0;
            draft.bind(&scope.id, &history_id);
            if rests_on_inference {
                draft.inferred.insert(scope.id.clone());
                losses.push(crate::loss::F3dLossCode::HistoricalEdgeRecipeHistoryInferred.note(format!(
                    "scope {}: it reads {}, the only candidate history that no other scope with its state pair holds, and one of those scopes reads its history through edge-recipe face candidates.",
                    scope.id, history_id
                )));
            }
            bound = true;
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
    draft: &mut HistoryDraft,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> bool {
    let mut bound = false;
    for (consumer, _) in candidates {
        let (Some(history_id), Some(previous_state_id), Some(stream)) = (
            draft.bound.get(&consumer.id).cloned(),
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
                    && draft.of(&producer.id).is_none_or(|held| held == history_id)
            })
            .collect::<Vec<_>>();
        let [(producer, _)] = producers.as_slice() else {
            continue;
        };
        if draft.of(&producer.id).is_some() {
            continue;
        }
        draft.bind(&producer.id, &history_id);
        if draft.inferred.contains(&consumer.id) {
            draft.inferred.insert(producer.id.clone());
            losses.push(crate::loss::F3dLossCode::HistoricalEdgeRecipeHistoryInferred.note(format!(
                "scope {}: it reads {}, the history in which scope {} continues from its state, and that scope reads its history through edge-recipe face candidates.",
                producer.id, history_id, consumer.id
            )));
        }
        bound = true;
    }
    bound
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
    let results = results.into_iter().collect::<FastSet<_>>();
    body_bindings
        .iter()
        .filter(|binding| results.contains(&binding.entity_suffix))
        .all(|binding| is_history_of_blob(&sole.id, binding.blob_name()))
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
    let start = body_bindings.partition_point(|binding| binding.entity_suffix < suffix);
    let mut bindings = body_bindings[start..]
        .iter()
        .take_while(|binding| binding.entity_suffix == suffix);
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

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;

    #[test]
    fn state_pair_group_does_not_bind_unresolved_singleton_to_taken_history() {
        let history = |id: &str| AsmHistory::new(id.to_owned(), 0, None, false, Vec::new());
        let h1 = history("f3d:Design/BulkStream.dat:history#1");
        let h2 = history("f3d:Design/BulkStream.dat:history#2");
        let h3 = history("f3d:Design/BulkStream.dat:history#3");
        let scope = |record: u32| {
            let mut scope = DesignParameterScope::try_empty(
                &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{record}"),
                DesignFeatureKind::Extrude,
                record,
            )
            .unwrap();
            scope
                .try_edit(|draft| {
                    draft.history_state_id = Some(10);
                    draft.previous_history_state_id = Some(9);
                    draft.layout_fixture_tail();
                })
                .unwrap();
            scope
        };
        let scope_a = scope(1);
        let scope_b = scope(2);
        let scope_c = scope(3);
        let candidates = vec![
            (&scope_a, vec![&h1]),
            (&scope_b, vec![&h1]),
            (&scope_c, vec![&h2, &h3]),
        ];
        let mut draft = HistoryDraft::default();
        draft.bind(&scope_b.id, &h1.id);
        let mut losses = Vec::new();
        bind_by_state_pair_groups(&candidates, &mut draft, &mut losses);
        assert_eq!(draft.of(&scope_b.id), Some(h1.id.as_str()));
        assert_eq!(draft.of(&scope_a.id), None);
    }
}
