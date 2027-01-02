// SPDX-License-Identifier: Apache-2.0
//! Face and edge operand candidate binding.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::face_sources::{indexed_operand_recipes, referenced_operand_faces};
use crate::design::decode::dimension_frames::RecipeTags;
use crate::design::decode::own_reference::joining_faces;
use crate::design::scope_histories::HistoryDraft;
use crate::layout::{
    indexed_design_record_header as indexed_header, sketch_profile_text_selection as text_selection,
};
use crate::metastream::{indexed_record_header_at, next_indexed_record_offset};
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::recipes::ConstructionRecipe;
use cadmpeg_f3d_native::records::sketch_links::PersistentSubentityTag;
use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::ids::FaceId;
use std::collections::HashSet;

pub(crate) fn bind_face_operand_candidates(
    operands: &mut [DesignFaceOperand],
    recipes: &[ConstructionRecipe],
    tags: &[PersistentSubentityTag],
) {
    if operands.is_empty() {
        return;
    }
    let tags = RecipeTags::new(tags);
    let recipes = indexed_operand_recipes(recipes);
    for operand in operands {
        operand.alternate_selector_candidate_faces.clear();
        let answer = face_operand_answer(
            &tags,
            &operand.id,
            recipes.get(operand.recipe_id.as_str()).copied(),
            &operand.recipe_prefix_bytes,
            &mut operand.recipe_references,
            false,
        );
        if answer.design_reference.is_none() {
            continue;
        }
        operand.candidate_faces = answer.candidate_faces;
        operand.unreferenced_candidate_faces = answer.unreferenced_candidate_faces;
        operand.alternate_selector_candidate_faces = answer.alternate_selector_candidate_faces;
    }
}

/// The design reference of a face operand's recipe, where the recipe states one.
fn face_design_reference(recipe: Option<&ConstructionRecipe>, prefix_bytes: &[u8]) -> Option<i64> {
    recipe
        .and_then(|recipe| joining_faces(recipe, prefix_bytes))
        .map(i64::from)
        .filter(|value| *value >= 0)
}

/// The faces that answer the references of one face operand. All lists are
/// empty without a design reference.
pub(crate) struct FaceAnswer {
    pub(crate) design_reference: Option<i64>,
    /// The faces of the recipe's own reference.
    pub(crate) candidate_faces: Vec<FaceId>,
    /// The candidate faces that no reference of that number lists.
    pub(crate) unreferenced_candidate_faces: Vec<FaceId>,
    pub(crate) alternate_selector_candidate_faces: Vec<FaceId>,
}

/// Bind each of `references` unless `bound` already holds, and answer the
/// operand `owner`.
pub(crate) fn face_operand_answer(
    tags: &RecipeTags<'_>,
    owner: &str,
    recipe: Option<&ConstructionRecipe>,
    prefix_bytes: &[u8],
    references: &mut [DesignRecipeReference],
    bound: bool,
) -> FaceAnswer {
    let design_reference = face_design_reference(recipe, prefix_bytes);
    let candidate_faces = tags.answer_faces(owner, references, design_reference, bound);
    let mut unreferenced_candidate_faces = Vec::new();
    let mut alternate_selector_candidate_faces = Vec::new();
    if let Some(design_reference) = design_reference {
        let referenced = referenced_operand_faces(references, design_reference);
        unreferenced_candidate_faces.extend(
            candidate_faces
                .iter()
                .filter(|face| !referenced.contains(face))
                .cloned(),
        );
        alternate_selector_candidate_faces.extend(
            references
                .iter()
                .filter(|reference| reference.design_reference == design_reference)
                .flat_map(|reference| &reference.alternate_selector_faces)
                .cloned(),
        );
        alternate_selector_candidate_faces
            .sort_by(|left: &FaceId, right| left.as_str().cmp(right.as_str()));
        alternate_selector_candidate_faces.dedup();
    }
    FaceAnswer {
        design_reference,
        candidate_faces,
        unreferenced_candidate_faces,
        alternate_selector_candidate_faces,
    }
}

/// Bind each of `references` unless `bound` already holds, and return the faces
/// that answer the edge operand `owner`.
pub(crate) fn edge_operand_faces(
    tags: &RecipeTags<'_>,
    owner: &str,
    recipe: Option<&ConstructionRecipe>,
    references: &mut [DesignRecipeReference],
    bound: bool,
) -> Vec<FaceId> {
    let design_reference = recipe
        .and_then(|recipe| recipe.record_index)
        .map(|record_index| i64::from(record_index.value));
    tags.answer_faces(owner, references, design_reference, bound)
}

pub(crate) fn bind_past_datum_faces(
    operands: &mut [DesignFaceOperand],
    scopes: &[DesignParameterScope],
    scope_histories: &HistoryDraft,
    recipes: &[ConstructionRecipe],
    (tags, replaced): (&[PersistentSubentityTag], &[PersistentSubentityTag]),
) {
    let datums = scopes
        .iter()
        .filter(|scope| {
            matches!(
                scope.kind(),
                DesignFeatureKind::WorkPlane | DesignFeatureKind::WorkAxis
            ) && scope_histories.of(&scope.id).is_none()
        })
        .map(|scope| (native_stream(&scope.id), scope.record_index))
        .collect::<HashSet<_>>();
    if datums.is_empty() {
        return;
    }
    let past = RecipeTags::of_past_bodies(tags, replaced);
    let recipes = indexed_operand_recipes(recipes);
    for operand in operands {
        operand.past_candidate_faces.clear();
        if operand.recipe_program != [0, -1]
            || !datums.contains(&(native_stream(&operand.id), operand.scope_record_index))
        {
            continue;
        }
        let Some(design_reference) = face_design_reference(
            recipes.get(operand.recipe_id.as_str()).copied(),
            &operand.recipe_prefix_bytes,
        ) else {
            continue;
        };
        let mut faces = Vec::new();
        let mut alternate = false;
        for name in operand
            .recipe_references
            .iter()
            .filter(|name| name.design_reference == design_reference)
        {
            let mut name = name.clone();
            past.bind_answer(&mut name, &operand.id);
            alternate |= !name.alternate_selector_faces.is_empty();
            faces.append(&mut name.candidate_faces);
        }
        if alternate {
            continue;
        }
        faces.retain(|face| !operand.candidate_faces.contains(face));
        faces.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        faces.dedup();
        operand.past_candidate_faces = faces;
    }
}

pub(crate) fn bind_edge_operand_candidates(
    operands: &mut [DesignEdgeOperand],
    recipes: &[ConstructionRecipe],
    tags: &[PersistentSubentityTag],
) {
    if operands.is_empty() {
        return;
    }
    let tags = RecipeTags::new(tags);
    let recipes = indexed_operand_recipes(recipes);
    for operand in operands {
        operand.candidate_faces = edge_operand_faces(
            &tags,
            &operand.id,
            recipes.get(operand.recipe_id.as_str()).copied(),
            &mut operand.recipe_references,
            false,
        );
    }
}

/// The offset of the record `selection_delta` records behind the profile record,
/// when each indexed header behind `paired_at` numbers the next of them.
pub(super) fn sketch_profile_selection_at(
    bytes: &[u8],
    profile_record_index: u32,
    paired_at: usize,
    selection_delta: u32,
) -> Option<usize> {
    let next_header = |position: usize, expected: u32| {
        let at = next_indexed_record_offset(bytes, position)?;
        (indexed_record_header_at(bytes, at)?.record_index == expected).then_some(at)
    };
    let mut selection_at = paired_at;
    for delta in 1..=selection_delta {
        selection_at = next_header(
            selection_at.checked_add(indexed_header::LEN)?,
            profile_record_index.checked_add(delta)?,
        )?;
    }
    Some(selection_at)
}

pub(super) fn sketch_profile_other_selection(
    bytes: &[u8],
    profile_record_index: u32,
    paired_at: usize,
    selection_delta: u32,
) -> (Option<u32>, bool) {
    let Some(selection_at) =
        sketch_profile_selection_at(bytes, profile_record_index, paired_at, selection_delta)
    else {
        return (None, false);
    };
    let text = sketch_profile_text_target(bytes, selection_at);
    (text, text.is_none())
}

fn sketch_profile_text_target(bytes: &[u8], selection_at: usize) -> Option<u32> {
    let zeros_at = selection_at.checked_add(text_selection::ZERO_RUN_10)?;
    let text_at = selection_at.checked_add(text_selection::TEXT_RECORD_INDEX)?;
    let end = selection_at.checked_add(text_selection::LEN)?;
    if !zeros_in(bytes, zeros_at..text_at) {
        return None;
    }
    let text_record = View::u64_le_at(bytes, text_at)?;
    match next_indexed_record_offset(bytes, zeros_at) {
        Some(next) if next == end => {}
        None if bytes.len() == end => {}
        _ => return None,
    }
    u32::try_from(text_record).ok()
}

pub(super) fn sketch_profile_text_picks(
    profiles: &[DesignSketchProfileOperand],
) -> Option<Vec<crate::design::sketch_text_extrude::SketchTextPick>> {
    let picks = profiles
        .iter()
        .map(|profile| {
            Some(crate::design::sketch_text_extrude::SketchTextPick {
                sketch_entity: profile.entity_id.suffix(),
                text_record: profile.text_record_index?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    (!picks.is_empty()).then_some(picks)
}
