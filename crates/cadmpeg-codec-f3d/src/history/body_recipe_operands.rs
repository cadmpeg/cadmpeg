// SPDX-License-Identifier: Apache-2.0
//! Bind body-recipe operands to preceding history bodies.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::binding_histories::{
    history_state_indexes, scope_index as build_scope_index, visit_histories_with_topology,
};
use super::body_closures::{bodies_touching_faces, stable_ref};
use super::brep_source::{active_brep_face_matches_source, historical_brep_source};
use super::combine_tools::component_of_context;
use super::face_boundaries::face_changes_across_state_chain;
use super::{finalized_documents, projection_was_finalized, selection};
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::extend_unique;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_f3d_native::history_records::body_index::CompleteBodyIndex;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::states::{
    effective_scope_previous_history_state_id, unique_history_state_pair,
};
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, DesignComponentNamingSpace};
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(crate) fn bind_body_recipe_operand_history_candidates(
    operands: &mut [cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand],
    recipes: &[cadmpeg_f3d_native::records::recipes::ConstructionRecipe],
    scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    naming_spaces: &[DesignComponentNamingSpace],
    histories: &[AsmHistory],
) -> Vec<(usize, LossNote)> {
    let mut losses = Vec::new();
    if projection_was_finalized(histories) {
        return losses;
    }
    let finalized = finalized_documents(histories);
    let is_finalized = |id: &str| finalized.contains(cadmpeg_f3d_native::ids::document_prefix(id));
    let scopes_by_key = build_scope_index(scopes);
    let recipes_by_id = recipes_by_id(recipes);
    for operand in operands.iter_mut() {
        if is_finalized(&operand.id) {
            continue;
        }
        for reference in operand.reference_bindings_mut() {
            reference.preceding_candidate_faces.clear();
            reference.preceding_body_slots.clear();
        }
        operand.resolved_face_slot = None;
        operand.resolved_body_state_id = None;
        operand.resolved_body_slot = None;
        operand.disputed_body_slot = None;
        operand.resolved_body_face_slots.clear();
    }
    let workers = cadmpeg_core::parallelism();
    let jobs: Vec<_> = if workers > 1 && operands.len() >= 32 {
        let hist_slice = histories;
        let chunk_size = operands
            .len()
            .checked_div(workers)
            .map_or(8, |size| size.clamp(8, 64));
        let chunks: Vec<(usize, &[DesignBodyRecipeOperand])> = operands
            .iter()
            .enumerate()
            .step_by(chunk_size)
            .map(|(start, _)| start)
            .zip(operands.chunks(chunk_size))
            .collect();
        Schedule::at_once(workers)
            .map(chunks.len(), |ci| {
                let (base, chunk) = chunks[ci];
                (base..)
                    .zip(chunk)
                    .filter(|(_, operand)| !is_finalized(&operand.id))
                    .filter_map(|(position, operand)| {
                        let (history, state, previous) = body_recipe_operand_state_indexes(
                            operand,
                            &scopes_by_key,
                            naming_spaces,
                            hist_slice,
                        )?;
                        Some((history, previous, (position, state)))
                    })
                    .collect::<Vec<_>>()
            })
            .into_iter()
            .flatten()
            .collect()
    } else {
        operands
            .iter()
            .enumerate()
            .filter(|(_, operand)| !is_finalized(&operand.id))
            .filter_map(|(position, operand)| {
                let (history, state, previous) = body_recipe_operand_state_indexes(
                    operand,
                    &scopes_by_key,
                    naming_spaces,
                    histories,
                )?;
                Some((history, previous, (position, state)))
            })
            .collect()
    };
    let entered = jobs
        .iter()
        .map(|(history, previous, (position, _))| (*position, (*history, *previous)))
        .collect::<FastMap<_, _>>();
    let mut length_assumed = BTreeSet::new();
    let mut refused = BTreeSet::new();
    {
        let snapshot: &[cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand] = operands;
        let batches = visit_histories_with_topology(
            histories,
            jobs,
            true,
            |histories,
             history_index,
             previous_index,
             topology,
             group,
             updates: &mut Vec<(
                usize,
                cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
                bool,
                bool,
            )>| {
                let Some(history) = histories.get(history_index) else {
                    return;
                };
                let Some(previous) = history.states().get(previous_index) else {
                    return;
                };
                let Some(source) = historical_brep_source(&previous.id) else {
                    return;
                };
                let design_links = build_design_link_index(topology);
                let mut bound_operands = Vec::new();
                for (position, state_index) in group {
                    let (Some(operand), Some(state)) =
                        (snapshot.get(position), history.states().get(state_index))
                    else {
                        continue;
                    };
                    if face_changes_across_state_chain(history, state, previous.state_id).is_none()
                    {
                        continue;
                    }
                    let mut updated = operand.clone();
                    bind_body_recipe_operand_preceding_faces(&mut updated, topology, source);
                    bound_operands.push((position, updated));
                }
                let face_slots = bound_operands
                    .iter()
                    .flat_map(|(_, operand)| {
                        cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand::references(
                            operand,
                        )
                    })
                    .map(|reference| {
                        reference
                            .preceding_candidate_faces
                            .iter()
                            .filter_map(|face| stable_ref(face.as_str()))
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>();
                let mut body_slots = if face_slots.is_empty() {
                    None
                } else {
                    bodies_touching_faces(
                        topology,
                        &face_slots.iter().map(Vec::as_slice).collect::<Vec<_>>(),
                    )
                }
                .map(Vec::into_iter);
                let mut complete_bodies = None;
                for (position, mut operand) in bound_operands {
                    for reference in operand.reference_bindings_mut() {
                        if let Some(bodies) = body_slots.as_mut().and_then(Iterator::next) {
                            *reference.preceding_body_slots = bodies.into_iter().collect();
                        }
                    }
                    resolve_body_recipe_operand_preceding_body(&mut operand);
                    let clauses = operand.resolved_body_slot;
                    let link =
                        design_linked_body_slot_indexed(&operand, &recipes_by_id, &design_links);
                    let linked = link.map(|(body, _)| body);
                    if let Some(body) = linked {
                        if clauses.is_none() || names_last_clause(&operand, &recipes_by_id) {
                            operand.resolved_body_slot = Some(body);
                        }
                    }
                    let mut length_assumed = clauses != linked
                        && operand.resolved_body_slot == linked
                        && link.is_some_and(|(_, assumed)| assumed);
                    operand.disputed_body_slot = match (clauses, linked) {
                        (Some(clauses), Some(linked)) if clauses != linked => {
                            Some(if operand.resolved_body_slot == Some(linked) {
                                clauses
                            } else {
                                linked
                            })
                        }
                        _ => None,
                    };
                    let mut other_body = false;
                    if operand.resolved_body_slot.is_none() && topology.bodies.len() == 1 {
                        if let Some(&body) = topology.bodies.first() {
                            let in_source = operand.references().iter().any(|reference| {
                                reference
                                    .candidate_faces
                                    .iter()
                                    .any(|face| active_brep_face_matches_source(face, source))
                            });
                            if in_source {
                                other_body = is_combine(&operand, &scopes_by_key)
                                    && made_by_unnamed_feature(&operand, topology, body);
                                if !other_body {
                                    operand.resolved_body_slot = Some(body);
                                }
                                length_assumed |= other_body
                                    && topology
                                        .body_design_links
                                        .iter()
                                        .any(|link| link.body == body && link.length_assumed);
                            }
                        }
                    }
                    if let Some(body_slot) = operand.resolved_body_slot {
                        if let Some(faces) = complete_bodies
                            .get_or_insert_with(|| CompleteBodyIndex::new(topology))
                            .faces(body_slot)
                        {
                            operand.resolved_body_state_id = Some(previous.state_id);
                            operand.resolved_body_face_slots = faces;
                        }
                    }
                    updates.push((position, operand, other_body, length_assumed));
                }
            },
        );
        for batch in batches {
            for (position, updated, other_body, assumed) in batch {
                if let Some(slot) = operands.get_mut(position) {
                    *slot = updated;
                }
                if other_body {
                    refused.insert(position);
                }
                if assumed {
                    length_assumed.insert(position);
                }
            }
        }
    }
    let mut resolved_by_identity = HashMap::<_, BTreeMap<usize, IdentitySlot>>::new();
    for (position, operand) in operands.iter().enumerate() {
        let (Some(identity), Some(body), Some((history, _))) = (
            recipe_identity(operand, &recipes_by_id),
            operand.resolved_body_slot,
            entered.get(&position),
        ) else {
            continue;
        };
        let bound = IdentitySlot {
            body: Some(body),
            length_assumed: length_assumed.contains(&position),
        };
        resolved_by_identity
            .entry(identity)
            .or_default()
            .entry(*history)
            .and_modify(|slot| *slot = slot.with(bound))
            .or_insert(bound);
    }
    let links = std::cell::OnceCell::new();
    let mut jobs = Vec::new();
    for (position, operand) in operands.iter_mut().enumerate() {
        if operand.resolved_body_slot.is_some()
            || refused.contains(&position)
            || is_finalized(&operand.id)
        {
            continue;
        }
        let Some(identity) = recipe_identity(operand, &recipes_by_id) else {
            continue;
        };
        let Some(by_history) = resolved_by_identity.get(&identity) else {
            continue;
        };
        let state = entered.get(&position).copied();
        let slot = match state {
            Some((history, _)) => by_history.get(&history).copied(),
            None => by_history.values().copied().reduce(IdentitySlot::with),
        };
        let Some((slot, body_slot)) = slot.and_then(|slot| Some((slot, slot.body?))) else {
            continue;
        };
        operand.resolved_body_slot = Some(body_slot);
        if slot.length_assumed {
            length_assumed.insert(position);
        }
        if let Some((history, previous)) = state {
            jobs.push((history, previous, (position, body_slot)));
        } else if let Some(linked) = links
            .get_or_init(|| LastBodyLinks::new(histories))
            .select(operand, &recipes_by_id)
            .filter(|linked| {
                linked.body == body_slot && by_history.keys().eq(std::iter::once(&linked.history))
            })
        {
            if linked.length_assumed {
                length_assumed.insert(position);
            }
        } else {
            let sources = by_history
                .keys()
                .filter_map(|history| histories.get(*history))
                .map(|history| history.id.as_str())
                .collect::<crate::loss::named_records::NamedRecords>();
            let loss = F3dLossCode::HistoricalBodyRecipeHistoryInferred.note(format!(
                "body-recipe operand {} of scope {}: the scope and the operand select no state pair of one history; the operand is assumed to select body slot {body_slot} of {sources}, which the operands with the same recipe select",
                operand.id, operand.scope_record_index
            ));
            losses.push((position, loss));
        }
    }
    let face_batches = visit_histories_with_topology(
        histories,
        jobs,
        true,
        |histories,
         history_index,
         previous_index,
         topology,
         group,
         out: &mut Vec<(usize, i64, Vec<i64>)>| {
            let Some(history) = histories.get(history_index) else {
                return;
            };
            let Some(previous) = history.states().get(previous_index) else {
                return;
            };
            let complete_bodies = CompleteBodyIndex::new(topology);
            for (position, body_slot) in group {
                if let Some(faces) = complete_bodies.faces(body_slot) {
                    out.push((position, previous.state_id, faces));
                }
            }
        },
    );
    for batch in face_batches {
        for (position, state_id, faces) in batch {
            if let Some(operand) = operands.get_mut(position) {
                operand.resolved_body_state_id = Some(state_id);
                operand.resolved_body_face_slots = faces;
            }
        }
    }
    for position in length_assumed {
        if let Some(operand) = operands.get(position) {
            losses.push((position, body_link_length_assumed(&operand.id)));
        }
    }
    losses
}

/// What two operands that select one body by one recipe have in common.
#[derive(Debug, PartialEq, Eq, Hash)]
pub(super) struct RecipeIdentity {
    stream: String,
    asset_id: DesignRelaxedGuidText,
    context_id: DesignRelaxedGuidText,
    references: Vec<(u64, u32)>,
    design_id: String,
    selector: u32,
}

pub(super) fn recipe_identity(
    operand: &DesignBodyRecipeOperand,
    recipes: &FastMap<&str, Option<&ConstructionRecipe>>,
) -> Option<RecipeIdentity> {
    let recipe = (*recipes.get(operand.recipe_id.as_str())?)?;
    let design = recipe.design.as_ref()?;
    Some(RecipeIdentity {
        stream: native_stream(&operand.id)?.to_owned(),
        asset_id: operand.asset_id.clone(),
        context_id: operand.context_id.clone(),
        references: operand
            .references()
            .iter()
            .map(|reference| (reference.design_reference, reference.form))
            .collect(),
        design_id: design.id.value.clone(),
        selector: design.selector?.value,
    })
}

pub(super) fn body_link_length_assumed(operand: &str) -> LossNote {
    F3dLossCode::BodyLinkLengthAssumed.note(format!(
        "body operand {operand}: a body group that states a length other than the length of its Design id is assumed to link that Design entity; this link decides the body of the operand"
    ))
}

#[derive(Clone, Copy)]
struct IdentitySlot {
    body: Option<i64>,
    length_assumed: bool,
}

impl IdentitySlot {
    fn with(self, other: Self) -> Self {
        Self {
            body: self.body.filter(|_| self.body == other.body),
            length_assumed: self.length_assumed || other.length_assumed,
        }
    }
}

type DesignLinkIndex<'a> = FastMap<(&'a str, i64), Option<(i64, bool)>>;

fn build_design_link_index(topology: &AsmHistoricalTopology) -> DesignLinkIndex<'_> {
    let mut index = FastMap::default();
    for link in &topology.body_design_links {
        if topology.bodies.binary_search(&link.body).is_err() {
            continue;
        }
        cadmpeg_core::decode::insert_unique(
            &mut index,
            (link.design_id.as_str(), link.design_reference),
            (link.body, link.length_assumed),
        );
    }
    index
}

pub(super) fn recipes_by_id(
    recipes: &[cadmpeg_f3d_native::records::recipes::ConstructionRecipe],
) -> FastMap<&str, Option<&cadmpeg_f3d_native::records::recipes::ConstructionRecipe>> {
    let mut out = FastMap::default();
    extend_unique(
        &mut out,
        recipes.iter().map(|recipe| (recipe.id.as_str(), recipe)),
    );
    out
}

#[derive(Clone, Copy)]
pub(super) struct LinkedBody {
    pub(super) history: usize,
    pub(super) body: i64,
    pub(super) length_assumed: bool,
}

pub(super) struct LastBodyLinks<'h> {
    bodies: FastMap<(usize, &'h str, i64), Option<LinkedBody>>,
    documents: FastMap<&'h str, Option<Vec<usize>>>,
}

impl<'h> LastBodyLinks<'h> {
    pub(super) fn new(histories: &'h [AsmHistory]) -> Self {
        let mut out = Self {
            bodies: FastMap::default(),
            documents: FastMap::default(),
        };
        for (history_index, history) in histories.iter().enumerate() {
            let document = out
                .documents
                .entry(cadmpeg_f3d_native::ids::document_prefix(&history.id))
                .or_insert_with(|| Some(Vec::new()));
            if let Some(document) = document {
                document.push(history_index);
            }
            for state in history.states() {
                let Some(transition) = &state.transition else {
                    *document = None;
                    continue;
                };
                for link in &transition.rows.body_design_links.set {
                    let found = LinkedBody {
                        history: history_index,
                        body: link.body,
                        length_assumed: link.length_assumed,
                    };
                    out.bodies
                        .entry((
                            history_index,
                            link.design_id.as_str(),
                            link.design_reference,
                        ))
                        .and_modify(|held| {
                            *held = held.filter(|held| held.body == found.body).map(|held| {
                                LinkedBody {
                                    length_assumed: held.length_assumed || found.length_assumed,
                                    ..held
                                }
                            });
                        })
                        .or_insert(Some(found));
                }
            }
        }
        out
    }

    pub(super) fn select(
        &self,
        operand: &cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
        recipes_by_id: &FastMap<
            &str,
            Option<&cadmpeg_f3d_native::records::recipes::ConstructionRecipe>,
        >,
    ) -> Option<LinkedBody> {
        let histories = self
            .documents
            .get(cadmpeg_f3d_native::ids::document_prefix(&operand.id))?
            .as_ref()?;
        let (design_id, selector) = design_link(operand, recipes_by_id)?;
        sole(
            histories
                .iter()
                .filter_map(|history| self.bodies.get(&(*history, design_id, selector))),
        )
        .copied()
        .flatten()
    }

    pub(super) fn select_in(
        &self,
        history: usize,
        operand: &cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
        recipes_by_id: &FastMap<
            &str,
            Option<&cadmpeg_f3d_native::records::recipes::ConstructionRecipe>,
        >,
    ) -> Option<LinkedBody> {
        let (design_id, selector) = design_link(operand, recipes_by_id)?;
        self.bodies
            .get(&(history, design_id, selector))
            .copied()
            .flatten()
    }
}

pub(super) fn design_link<'r>(
    operand: &cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
    recipes_by_id: &FastMap<
        &str,
        Option<&'r cadmpeg_f3d_native::records::recipes::ConstructionRecipe>,
    >,
) -> Option<(&'r str, i64)> {
    let recipe = recipes_by_id
        .get(operand.recipe_id.as_str())
        .copied()
        .flatten()?;
    if recipe.kind != cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::Body {
        return None;
    }
    let design = recipe.design.as_ref()?;
    Some((design.id.value.as_str(), i64::from(design.selector?.value)))
}

fn is_combine(
    operand: &cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
    scopes_by_key: &FastMap<(Option<&str>, u32), Option<&DesignParameterScope>>,
) -> bool {
    let stream = cadmpeg_f3d_native::ids::native_stream(&operand.id);
    scopes_by_key
        .get(&(stream, operand.scope_record_index))
        .copied()
        .flatten()
        .is_some_and(|scope| {
            scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Combine
        })
}

fn made_by_unnamed_feature(
    operand: &cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
    topology: &AsmHistoricalTopology,
    body: i64,
) -> bool {
    topology
        .body_design_links
        .iter()
        .filter(|link| link.body == body)
        .any(|link| {
            !operand
                .references()
                .iter()
                .any(|reference| reference.design_reference.to_string() == link.design_id)
        })
}

fn names_last_clause(
    operand: &cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
    recipes_by_id: &FastMap<
        &str,
        Option<&cadmpeg_f3d_native::records::recipes::ConstructionRecipe>,
    >,
) -> bool {
    let design = recipes_by_id
        .get(operand.recipe_id.as_str())
        .copied()
        .flatten()
        .and_then(|recipe| recipe.design.as_ref());
    design
        .zip(operand.references().last())
        .is_some_and(|(design, clause)| design.id.value == clause.design_reference.to_string())
}

fn design_linked_body_slot_indexed(
    operand: &cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
    recipes_by_id: &FastMap<
        &str,
        Option<&cadmpeg_f3d_native::records::recipes::ConstructionRecipe>,
    >,
    design_links: &DesignLinkIndex<'_>,
) -> Option<(i64, bool)> {
    design_links
        .get(&design_link(operand, recipes_by_id)?)
        .copied()
        .flatten()
}

fn bind_body_recipe_operand_preceding_faces(
    operand: &mut cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
    topology: &AsmHistoricalTopology,
    source: &str,
) {
    for reference in operand.reference_bindings_mut() {
        *reference.preceding_candidate_faces = selection::faces_in_topology(
            reference
                .candidate_faces
                .iter()
                .filter(|face| active_brep_face_matches_source(face, source)),
            topology,
        );
    }
}

fn resolve_body_recipe_operand_preceding_body(
    operand: &mut cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
) {
    if let [reference] = operand.references().as_slice() {
        if let [face] = reference.preceding_candidate_faces.as_slice() {
            operand.resolved_face_slot = stable_ref(face.as_str());
        }
    }
    if operand.references().iter().any(|reference| {
        !reference.preceding_candidate_faces.is_empty() && reference.preceding_body_slots.is_empty()
    }) {
        return;
    }
    let mut populated = operand
        .references()
        .iter()
        .filter(|reference| !reference.preceding_body_slots.is_empty());
    let Some(first) = populated.next() else {
        return;
    };
    let mut intersection = BTreeSet::new();
    for body in &first.preceding_body_slots {
        intersection.insert(*body);
    }
    for reference in populated {
        intersection.retain(|body| reference.preceding_body_slots.contains(body));
    }
    if intersection.len() == 1 {
        operand.resolved_body_slot = intersection.into_iter().next();
    }
}

pub(super) fn body_recipe_operand_history_pair<'a>(
    operand: &cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
    scopes: &[DesignParameterScope],
    naming_spaces: &[DesignComponentNamingSpace],
    histories: &'a [AsmHistory],
) -> Option<((&'a AsmHistory, &'a AsmDeltaState, &'a AsmDeltaState), bool)> {
    let stream = cadmpeg_f3d_native::ids::native_stream(&operand.id)?;
    let mut matching_scopes = scopes.iter().filter(|scope| {
        scope.record_index == operand.scope_record_index
            && cadmpeg_f3d_native::ids::native_stream(&scope.id) == Some(stream)
    });
    let scope = matching_scopes.next()?;
    if matching_scopes.next().is_some() {
        return None;
    }
    body_recipe_operand_history_pair_for_scope(operand, scope, naming_spaces, histories)
}

/// The state pair in the history of the component that the context GUID of
/// `operand` names.
fn component_state_pair<'a>(
    operand: &DesignBodyRecipeOperand,
    (state_id, previous_state_id): (i64, i64),
    naming_spaces: &[DesignComponentNamingSpace],
    histories: &'a [AsmHistory],
) -> Option<(&'a AsmHistory, &'a AsmDeltaState, &'a AsmDeltaState)> {
    let component = component_of_context(
        native_stream(&operand.id),
        operand.context_id.as_str(),
        naming_spaces,
    )?;
    let history = component.history(document_prefix(&operand.id), histories)?;
    unique_history_state_pair(
        std::slice::from_ref(histories.get(history)?),
        state_id,
        previous_state_id,
    )
}

fn body_recipe_operand_history_pair_for_scope<'a>(
    operand: &cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
    scope: &DesignParameterScope,
    naming_spaces: &[DesignComponentNamingSpace],
    all: &'a [AsmHistory],
) -> Option<((&'a AsmHistory, &'a AsmDeltaState, &'a AsmDeltaState), bool)> {
    let state_id = scope.history_state_id()?;
    let histories = super::scope_identities::history(scope, all).map_or(all, std::slice::from_ref);
    let previous_state_id = effective_scope_previous_history_state_id(scope, histories)?;
    let states = (state_id, previous_state_id);
    if let Some(pair) = component_state_pair(operand, states, naming_spaces, all) {
        return Some((pair, false));
    }
    if let Some(pair) = unique_history_state_pair(histories, state_id, previous_state_id) {
        return Some((pair, false));
    }
    super::linked_states::operand_brep_history_state_pair(
        operand,
        histories,
        state_id,
        previous_state_id,
        None,
    )
    .map(|pair| (pair, true))
}

pub(super) fn body_recipe_operand_state_indexes(
    operand: &cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand,
    scopes_by_key: &FastMap<(Option<&str>, u32), Option<&DesignParameterScope>>,
    naming_spaces: &[DesignComponentNamingSpace],
    histories: &[AsmHistory],
) -> Option<(usize, usize, usize)> {
    let stream = cadmpeg_f3d_native::ids::native_stream(&operand.id)?;
    let scope = scopes_by_key
        .get(&(Some(stream), operand.scope_record_index))
        .copied()
        .flatten()?;
    let ((history, state, previous), _) =
        body_recipe_operand_history_pair_for_scope(operand, scope, naming_spaces, histories)?;
    let (history_index, state_index) = history_state_indexes(histories, history, state)?;
    let (_, previous_index) = history_state_indexes(histories, history, previous)?;
    Some((history_index, state_index, previous_index))
}
