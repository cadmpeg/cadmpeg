// SPDX-License-Identifier: Apache-2.0
//! Bind body-recipe operands to preceding history bodies.

use super::binding_histories::{
    history_state_indexes, scope_index as build_scope_index, visit_histories_with_topology,
    BindingHistories,
};
use super::body_closures::{bodies_touching, stable_ref};
use super::body_index::CompleteBodyIndex;
use super::brep_source::{active_brep_face_matches_source, historical_brep_source};
use super::face_boundaries::face_changes_across_state_chain;
use super::{finalized_documents, projection_was_finalized, selection};
use crate::history_records::fast_map::FastMap;
use crate::history_records::states::{
    effective_scope_previous_history_state_id, unique_history_state_pair,
};
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::scope_layout::sole;
use cadmpeg_core::decode::extend_unique;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Bind each body operand to a body of the state before its feature. Each
/// loss comes with the position of its operand.
pub(crate) fn bind_body_recipe_operand_history_candidates(
    operands: &mut [crate::records::topology::body_recipe::DesignBodyRecipeOperand],
    recipes: &[crate::records::recipes::ConstructionRecipe],
    scopes: &[crate::records::feature::scope::DesignParameterScope],
    mut histories: BindingHistories<'_>,
) -> Result<Vec<(usize, LossNote)>, cadmpeg_core::CodecError> {
    let mut losses = Vec::new();
    if projection_was_finalized(histories.get()) {
        return Ok(losses);
    }
    let finalized = finalized_documents(histories.get());
    let is_finalized = |id: &str| finalized.contains(crate::ids::document_prefix(id));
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
        let hist_slice = histories.get();
        let chunk_size = (operands.len() / workers).clamp(8, 64);
        let chunks = operands.chunks(chunk_size).collect::<Vec<_>>();
        Schedule::at_once(workers)
            .map(chunks.len(), |ci| {
                let base = ci * chunk_size;
                chunks[ci]
                    .iter()
                    .enumerate()
                    .filter(|(_, operand)| !is_finalized(&operand.id))
                    .filter_map(|(offset, operand)| {
                        let (history, state, previous) =
                            body_recipe_operand_state_indexes(operand, &scopes_by_key, hist_slice)?;
                        Some((history, previous, (base + offset, state)))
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
                let (history, state, previous) =
                    body_recipe_operand_state_indexes(operand, &scopes_by_key, histories.get())?;
                Some((history, previous, (position, state)))
            })
            .collect()
    };
    // The history of each operand and the state before its feature.
    let entered = jobs
        .iter()
        .map(|(history, previous, (position, _))| (*position, (*history, *previous)))
        .collect::<FastMap<_, _>>();
    let mut length_assumed = BTreeSet::new();
    // Combine operands that name another body than the only one of their state.
    // They take none from an operand with the same recipe identity.
    let mut refused = BTreeSet::new();
    {
        let snapshot: &[crate::records::topology::body_recipe::DesignBodyRecipeOperand] = operands;
        let batches = visit_histories_with_topology(
            histories.reborrow(),
            jobs,
            true,
            |histories,
             history_index,
             previous_index,
             topology,
             group,
             updates: &mut Vec<(
                usize,
                crate::records::topology::body_recipe::DesignBodyRecipeOperand,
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
                        crate::records::topology::body_recipe::DesignBodyRecipeOperand::references(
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
                    bodies_touching(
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
                    // The candidate faces are faces of the final model. A join
                    // gives a face of its target the tags of its tool, so the
                    // face clauses of a tool can all reach the target.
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
                    // A body operand of this B-rep selects the only body of a state
                    // that holds one body. A Combine tool of another history can
                    // have candidate faces here, because a join tags them with it.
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
    let identity = |operand: &crate::records::topology::body_recipe::DesignBodyRecipeOperand| -> Result<Option<_>, cadmpeg_core::CodecError> {
        let Some(stream) = crate::ids::native_stream(&operand.id) else { return Ok(None) };
        let Some(recipe) = recipes_by_id
            .get(operand.recipe_id.as_str())
            .and_then(|recipe| *recipe) else { return Ok(None) };
        let Some(design) = recipe.design.as_ref() else { return Ok(None) };
        let Some(selector) = design.selector else { return Ok(None) };
        Ok(Some((
            stream.to_owned(),
            operand.asset_id.clone(),
            operand.context_id.clone(),
            operand
                .references()
                .iter()
                .map(|reference| (reference.design_reference, reference.form)).collect::<Vec<_>>(),
            design.id.value.clone(),
            selector.value,
        )))
    };
    // A body slot is local to one history, so the slots of an identity are kept
    // by history.
    let mut resolved_by_identity = HashMap::<_, BTreeMap<usize, IdentitySlot>>::new();
    for (position, operand) in operands.iter().enumerate() {
        let (Some(identity), Some(body), Some((history, _))) = (
            identity(operand)?,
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
        let Some(identity) = identity(operand)? else {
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
            .get_or_init(|| LastBodyLinks::new(histories.get()))
            .select(operand, &recipes_by_id)
            .filter(|linked| {
                linked.body == body_slot && by_history.keys().eq(std::iter::once(&linked.history))
            })
        {
            // The recipe names the last link of this body in every state of
            // the one history that stores the link.
            if linked.length_assumed {
                length_assumed.insert(position);
            }
        } else {
            let sources = by_history
                .keys()
                .filter_map(|history| histories.get().get(*history))
                .map(|history| history.id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let loss = F3dLossCode::HistoricalBodyRecipeHistoryInferred.note(format!(
                "body-recipe operand {} of scope {}: the scope and the operand select no state pair of one history; the operand is assumed to select body slot {body_slot} of {sources}, which the operands with the same recipe select",
                operand.id, operand.scope_record_index
            ));
            losses.push((position, loss));
        }
    }
    let face_batches = visit_histories_with_topology(
        histories.reborrow(),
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
    Ok(losses)
}

/// The loss of a body operand whose body a link decides whose group states
/// another length than that of its Design id.
pub(super) fn body_link_length_assumed(operand: &str) -> LossNote {
    F3dLossCode::BodyLinkLengthAssumed.note(format!(
        "body operand {operand}: a body group that states a length other than the length of its Design id is assumed to link that Design entity; this link decides the body of the operand"
    ))
}

/// The body slot of the operands with one recipe identity.
#[derive(Clone, Copy)]
struct IdentitySlot {
    /// `None` when the operands select different slots.
    body: Option<i64>,
    /// Whether a link of another stated length decides the slot of an operand.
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

/// The one body slot that a (Design id, Design reference) pair links, and
/// whether its group states another length than that of the Design id.
type DesignLinkIndex<'a> = FastMap<(&'a str, i64), Option<(i64, bool)>>;

fn build_design_link_index(topology: &AsmHistoricalTopology) -> DesignLinkIndex<'_> {
    let mut index = FastMap::default();
    for link in &topology.body_design_links {
        if topology.bodies.binary_search(&link.body).is_err() {
            continue;
        }
        index
            .entry((link.design_id.as_str(), link.design_reference))
            .and_modify(|body| *body = None)
            .or_insert(Some((link.body, link.length_assumed)));
    }
    index
}

/// Each of `recipes` by its id. `None` where two of them have one id.
pub(super) fn recipes_by_id(
    recipes: &[crate::records::recipes::ConstructionRecipe],
) -> FastMap<&str, Option<&crate::records::recipes::ConstructionRecipe>> {
    let mut out = FastMap::default();
    extend_unique(
        &mut out,
        recipes.iter().map(|recipe| (recipe.id.as_str(), recipe)),
    );
    out
}

/// A body slot that a persistent design link selects in one history.
#[derive(Clone, Copy)]
pub(super) struct LinkedBody {
    pub(super) history: usize,
    pub(super) body: i64,
    pub(super) length_assumed: bool,
}

/// The bodies that the last persistent design links select over all states of
/// each history.
pub(super) struct LastBodyLinks<'h> {
    /// By history, Design id and Design reference. `None` where the link is the
    /// last one of two bodies.
    bodies: FastMap<(usize, &'h str, i64), Option<LinkedBody>>,
    /// By document prefix, the histories of the document, or `None` where one of
    /// them has a state that is not read.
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
                .entry(crate::ids::document_prefix(&history.id))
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

    /// The one body over all histories of the document of `operand` that the
    /// Design id and the selector of its recipe link.
    pub(super) fn select(
        &self,
        operand: &crate::records::topology::body_recipe::DesignBodyRecipeOperand,
        recipes_by_id: &FastMap<&str, Option<&crate::records::recipes::ConstructionRecipe>>,
    ) -> Option<LinkedBody> {
        let histories = self
            .documents
            .get(crate::ids::document_prefix(&operand.id))?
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

    /// The one body of the history at `history` that the Design id and the
    /// selector of the recipe of `operand` link.
    pub(super) fn select_in(
        &self,
        history: usize,
        operand: &crate::records::topology::body_recipe::DesignBodyRecipeOperand,
        recipes_by_id: &FastMap<&str, Option<&crate::records::recipes::ConstructionRecipe>>,
    ) -> Option<LinkedBody> {
        let (design_id, selector) = design_link(operand, recipes_by_id)?;
        self.bodies
            .get(&(history, design_id, selector))
            .copied()
            .flatten()
    }
}

/// The Design id and the selector of the body recipe of `operand`.
fn design_link<'r>(
    operand: &crate::records::topology::body_recipe::DesignBodyRecipeOperand,
    recipes_by_id: &FastMap<&str, Option<&'r crate::records::recipes::ConstructionRecipe>>,
) -> Option<(&'r str, i64)> {
    let recipe = recipes_by_id
        .get(operand.recipe_id.as_str())
        .copied()
        .flatten()?;
    if recipe.kind != crate::records::recipes::ConstructionRecipeKind::Body {
        return None;
    }
    let design = recipe.design.as_ref()?;
    Some((design.id.value.as_str(), i64::from(design.selector?.value)))
}

/// Whether a `Combine` scope selects `operand`.
fn is_combine(
    operand: &crate::records::topology::body_recipe::DesignBodyRecipeOperand,
    scopes_by_key: &FastMap<(Option<&str>, u32), Option<&DesignParameterScope>>,
) -> bool {
    let stream = crate::ids::native_stream(&operand.id);
    scopes_by_key
        .get(&(stream, operand.scope_record_index))
        .copied()
        .flatten()
        .is_some_and(|scope| {
            scope.kind() == crate::records::feature::scope::DesignFeatureKind::Combine
        })
}

/// Whether the last persistent design link of `body` stores a Design id that
/// no face clause of `operand` names.
fn made_by_unnamed_feature(
    operand: &crate::records::topology::body_recipe::DesignBodyRecipeOperand,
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

/// Whether the recipe of `operand` stores the Design id of its last face
/// clause, the last feature that made the body.
fn names_last_clause(
    operand: &crate::records::topology::body_recipe::DesignBodyRecipeOperand,
    recipes_by_id: &FastMap<&str, Option<&crate::records::recipes::ConstructionRecipe>>,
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
    operand: &crate::records::topology::body_recipe::DesignBodyRecipeOperand,
    recipes_by_id: &FastMap<&str, Option<&crate::records::recipes::ConstructionRecipe>>,
    design_links: &DesignLinkIndex<'_>,
) -> Option<(i64, bool)> {
    design_links
        .get(&design_link(operand, recipes_by_id)?)
        .copied()
        .flatten()
}

/// Bind each reference's candidate faces present in the previous-state
/// topology.
fn bind_body_recipe_operand_preceding_faces(
    operand: &mut crate::records::topology::body_recipe::DesignBodyRecipeOperand,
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

/// Resolve the operand's unique face and body from the intersection of its
/// references' non-empty preceding body sets when no reference carries an
/// unmapped face in the preceding state.
fn resolve_body_recipe_operand_preceding_body(
    operand: &mut crate::records::topology::body_recipe::DesignBodyRecipeOperand,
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

/// The state pair of a body recipe operand, and whether the BREP of its
/// candidate faces selects the history among several that hold the pair.
pub(super) fn body_recipe_operand_history_pair<'a>(
    operand: &crate::records::topology::body_recipe::DesignBodyRecipeOperand,
    scopes: &[DesignParameterScope],
    histories: &'a [AsmHistory],
) -> Option<((&'a AsmHistory, &'a AsmDeltaState, &'a AsmDeltaState), bool)> {
    let stream = crate::ids::native_stream(&operand.id)?;
    let mut matching_scopes = scopes.iter().filter(|scope| {
        scope.record_index == operand.scope_record_index
            && crate::ids::native_stream(&scope.id) == Some(stream)
    });
    let scope = matching_scopes.next()?;
    if matching_scopes.next().is_some() {
        return None;
    }
    body_recipe_operand_history_pair_for_scope(operand, scope, histories)
}

fn body_recipe_operand_history_pair_for_scope<'a>(
    operand: &crate::records::topology::body_recipe::DesignBodyRecipeOperand,
    scope: &DesignParameterScope,
    histories: &'a [AsmHistory],
) -> Option<((&'a AsmHistory, &'a AsmDeltaState, &'a AsmDeltaState), bool)> {
    let state_id = scope.history_state_id()?;
    let histories =
        super::scope_identities::history(scope, histories).map_or(histories, std::slice::from_ref);
    let previous_state_id = effective_scope_previous_history_state_id(scope, histories)?;
    if let Some(pair) = unique_history_state_pair(histories, state_id, previous_state_id) {
        return Some((pair, false));
    }
    super::linked_states::operand_brep_history_state_pair(
        operand,
        histories,
        state_id,
        previous_state_id,
    )
    .map(|pair| (pair, true))
}

/// History, state and previous-state indexes of a body recipe operand.
fn body_recipe_operand_state_indexes(
    operand: &crate::records::topology::body_recipe::DesignBodyRecipeOperand,
    scopes_by_key: &FastMap<(Option<&str>, u32), Option<&DesignParameterScope>>,
    histories: &[AsmHistory],
) -> Option<(usize, usize, usize)> {
    let stream = crate::ids::native_stream(&operand.id)?;
    let scope = scopes_by_key
        .get(&(Some(stream), operand.scope_record_index))
        .copied()
        .flatten()?;
    let ((history, state, previous), _) =
        body_recipe_operand_history_pair_for_scope(operand, scope, histories)?;
    let (history_index, state_index) = history_state_indexes(histories, history, state)?;
    let (_, previous_index) = history_state_indexes(histories, history, previous)?;
    Some((history_index, state_index, previous_index))
}
