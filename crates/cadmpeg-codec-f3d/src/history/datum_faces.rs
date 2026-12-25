// SPDX-License-Identifier: Apache-2.0
//! The input states of datum features and the faces that their face recipes
//! name there.
//!
//! The face recipe of a work plane or work axis that stores no history state
//! of its own is read in the state that the feature before it leaves.

use super::brep_source::{
    active_brep_face_matches_source, face_in_brep_source, historical_brep_source,
};
use super::face_operand_history::{
    bind_historical_recipe_reference_candidates, historical_recipe_faces,
};
use super::feature_states::FeatureStates;
use super::recipe_index::{RecipeTopologyCache, ReferenceJoin};
use crate::history_records::AsmHistory;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::FaceId;
use std::collections::HashMap;

#[cfg(test)]
mod tests;

/// The candidate and unreferenced candidate faces of one recipe in one state.
type RecipeCandidates = (Vec<FaceId>, Vec<FaceId>);

/// Replace the candidate faces of each simple face recipe of a work plane or
/// work axis with the faces that carry its persistent reference in the input
/// state of the scope.
///
/// A later operation can move the reference to another face slot, so the faces
/// of the final B-rep need not be in the input state. An operand keeps those
/// faces where the input state is not known, is of another B-rep, or does not
/// name exactly one referenced face. A referenced face is one that a reference
/// of the recipe's own record matches.
///
/// `named_blobs` tells whether the entities of the design name their blob. The
/// faces of the input state then name the blob of its history, because several
/// blobs can hold one slot.
pub(crate) fn bind_datum_face_history(
    operands: &mut [DesignFaceOperand],
    scopes: &[DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
    recipes: &[ConstructionRecipe],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
    named_blobs: bool,
) -> Result<(), CodecError> {
    let kinds = [DesignFeatureKind::WorkPlane, DesignFeatureKind::WorkAxis];
    let order = crate::design::features::ordinals(scopes, timelines);
    let features = FeatureStates::new(scopes, &order.positions, histories, scope_histories);
    let datum_scopes = scopes
        .iter()
        .filter(|scope| kinds.contains(&scope.kind()) && scope.history_state_id().is_none())
        .filter_map(|scope| {
            let stream = crate::ids::native_stream(&scope.id)?;
            let state = features.before(scope).last()?.left.known()?;
            Some(((stream, scope.record_index), state))
        })
        .collect::<HashMap<_, _>>();
    if datum_scopes.is_empty() {
        return Ok(());
    }
    let record_indices = recipes
        .iter()
        .filter_map(|recipe| Some((recipe.id.as_str(), recipe.record_index?.value)))
        .collect::<HashMap<_, _>>();
    let jobs = operands
        .iter()
        .enumerate()
        .filter(|(_, operand)| {
            operand.recipe_kind == ConstructionRecipeKind::Face
                && operand.recipe_program == [0, -1]
                && operand.group_record_index().is_none()
                && operand.resolved_face_slots.is_empty()
                && operand.alternate_selector_candidate_faces.is_empty()
        })
        .filter_map(|(position, operand)| {
            let stream = crate::ids::native_stream(&operand.id)?;
            let &(history_index, state_index) =
                datum_scopes.get(&(stream, operand.scope_record_index))?;
            let record_index = i64::from(*record_indices.get(operand.recipe_id.as_str())?);
            // The state must be of the B-rep that holds the current faces.
            let same_brep =
                historical_brep_source(&histories[history_index].id).is_none_or(|source| {
                    operand
                        .candidate_faces
                        .iter()
                        .all(|face| active_brep_face_matches_source(face, source))
                });
            same_brep.then_some((history_index, state_index, (position, record_index)))
        })
        .collect::<Vec<_>>();
    let shared: &[DesignFaceOperand] = operands;
    let batches = super::binding_histories::visit_histories_with_topology(
        super::binding_histories::BindingHistories::Shared(histories),
        jobs,
        true,
        |histories,
         history,
         _s,
         topology,
         group,
         out: &mut Vec<(usize, Result<RecipeCandidates, CodecError>)>| {
            let mut recipe_topologies = RecipeTopologyCache::default();
            let source = histories
                .get(history)
                .filter(|_| named_blobs)
                .and_then(|held| historical_brep_source(&held.id));
            let in_blob = |faces: Vec<FaceId>| -> Result<Vec<FaceId>, CodecError> {
                let Some(source) = source else {
                    return Ok(faces);
                };
                let named = faces.iter().map(|face| face_in_brep_source(face, source));
                named.collect()
            };
            for (position, record_index) in group {
                let candidates = (|| -> Result<RecipeCandidates, CodecError> {
                    let mut references = shared[position].recipe_references.clone();
                    for reference in &mut references {
                        bind_historical_recipe_reference_candidates(
                            reference,
                            topology,
                            &mut recipe_topologies,
                        )?;
                    }
                    let faces = historical_recipe_faces(
                        record_index,
                        topology,
                        &mut recipe_topologies,
                        ReferenceJoin::Named(&references),
                    )?;
                    let referenced = references
                        .iter()
                        .filter(|reference| reference.design_reference == record_index)
                        .flat_map(|reference| &reference.candidate_faces)
                        .collect::<Vec<_>>();
                    let unreferenced = faces
                        .iter()
                        .filter(|face| !referenced.contains(face))
                        .cloned()
                        .collect::<Vec<_>>();
                    Ok((in_blob(faces)?, in_blob(unreferenced)?))
                })();
                out.push((position, candidates));
            }
        },
    );
    for (position, candidates) in batches.into_iter().flatten() {
        let (faces, unreferenced) = candidates?;
        // Two referenced faces select none, so the final faces stay the better claim.
        if faces.len() == unreferenced.len() + 1 {
            operands[position].candidate_faces = faces;
            operands[position].unreferenced_candidate_faces = unreferenced;
            operands[position].past_candidate_faces.clear();
        }
    }
    Ok(())
}
