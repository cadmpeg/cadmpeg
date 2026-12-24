// SPDX-License-Identifier: Apache-2.0
//! Face and edge operand candidate binding.

use super::face_sources::{indexed_operand_recipes, referenced_operand_faces};
use crate::design::decode::dimension_frames::RecipeTags;
use crate::ids::native_stream;
use crate::layout::{
    indexed_design_record_header as indexed_header, sketch_profile_text_selection as text_selection,
};
use crate::metastream::{indexed_record_header_at, next_indexed_record_offset};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::recipes::ConstructionRecipe;
use crate::records::sketch_links::PersistentSubentityTag;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::records::topology::face::DesignFaceOperand;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_core::decode::View;
use std::collections::{HashMap, HashSet};

/// Join each face recipe's persistent Design reference to active solved faces.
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
        let design_reference = recipes
            .get(operand.recipe_id.as_str())
            .and_then(|recipe| recipe.record_index)
            .map(|record_index| i64::from(record_index.value))
            .filter(|value| *value >= 0);
        let tags = tags.answering(&operand.id, &operand.recipe_references, design_reference);
        for reference in &mut operand.recipe_references {
            tags.bind_answer(reference, &operand.id);
        }
        let Some(design_reference) = design_reference else {
            continue;
        };
        operand.candidate_faces =
            tags.recipe_faces(design_reference, &operand.recipe_references, &operand.id);
        let referenced = referenced_operand_faces(&operand.recipe_references, design_reference);
        operand.unreferenced_candidate_faces.clear();
        for face in operand
            .candidate_faces
            .iter()
            .filter(|face| !referenced.contains(face))
        {
            operand.unreferenced_candidate_faces.push(face.clone());
        }
        operand.alternate_selector_candidate_faces.extend(
            operand
                .recipe_references
                .iter()
                .filter(|reference| reference.design_reference == design_reference)
                .flat_map(|reference| &reference.alternate_selector_faces)
                .cloned(),
        );
        operand
            .alternate_selector_candidate_faces
            .sort_by(|left, right| left.as_str().cmp(right.as_str()));
        operand.alternate_selector_candidate_faces.dedup();
    }
}

/// Give each simple face recipe of a Work Plane or Work Axis without a bound
/// history the faces of the bodies outside the current model that it names, so
/// that its input state decides between them and the current candidates.
/// `replaced` holds the tag groups that carry a name of a current face.
pub(crate) fn bind_past_datum_faces(
    operands: &mut [DesignFaceOperand],
    scopes: &[DesignParameterScope],
    scope_histories: &HashMap<String, String>,
    recipes: &[ConstructionRecipe],
    (tags, replaced): (&[PersistentSubentityTag], &[PersistentSubentityTag]),
) {
    let datums = scopes
        .iter()
        .filter(|scope| {
            matches!(
                scope.kind(),
                DesignFeatureKind::WorkPlane | DesignFeatureKind::WorkAxis
            ) && !scope_histories.contains_key(&scope.id)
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
        let Some(design_reference) = recipes
            .get(operand.recipe_id.as_str())
            .and_then(|recipe| recipe.record_index)
            .map(|record_index| i64::from(record_index.value))
            .filter(|value| *value >= 0)
        else {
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

/// Join each edge recipe's persistent Design reference to active solved faces.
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
        operand.candidate_faces.clear();
        let design_reference = recipes
            .get(operand.recipe_id.as_str())
            .and_then(|recipe| recipe.record_index)
            .map(|record_index| i64::from(record_index.value))
            .filter(|value| *value >= 0);
        let tags = tags.answering(&operand.id, &operand.recipe_references, design_reference);
        for reference in &mut operand.recipe_references {
            tags.bind_answer(reference, &operand.id);
        }
        let Some(design_reference) = design_reference else {
            continue;
        };
        operand.candidate_faces =
            tags.recipe_faces(design_reference, &operand.recipe_references, &operand.id);
    }
}

/// The offset of the selection record of the sketch-profile operand with record
/// index `N`, whose paired header is at `paired_at`: record `N+3`, or `N+2` when
/// the tail marker is a separate record.
fn sketch_profile_selection_at(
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

/// What the selection record of the sketch-profile operand with record index `N`
/// holds, where it is no region selection: the Sketch text record index that a
/// text selection names, and whether the record is unread.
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

/// The Sketch text record index that the text selection at `selection_at`
/// names.
fn sketch_profile_text_target(bytes: &[u8], selection_at: usize) -> Option<u32> {
    let zeros_at = selection_at.checked_add(text_selection::ZERO_RUN_10)?;
    let text_at = selection_at.checked_add(text_selection::TEXT_RECORD_INDEX)?;
    let end = selection_at.checked_add(text_selection::LEN)?;
    if bytes.get(zeros_at..text_at)?.iter().any(|&byte| byte != 0) {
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

/// The text picks of an Extrude whose every sketch-profile operand carries a
/// text selection, in operand order.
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
