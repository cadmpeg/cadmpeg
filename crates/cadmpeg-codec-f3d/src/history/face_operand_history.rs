// SPDX-License-Identifier: Apache-2.0
//! Face operand history candidates and transitions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::binding_histories::visit_histories_with_topology;
use super::body_closures::stable_ref;
use super::brep_source::historical_brep_source;
use super::cache::SnapshotCache;
use super::edge_operand_history::keep_first_error;
use super::face_boundaries::{
    face_changes_across_state_chain, face_deletions_across_state_chain,
    face_operand_support_candidates,
};
use super::face_motion::binding::GroupFace;
use super::face_resolution::{
    grouped_reference_face_candidate, plane_turns, resolve_bounded_face_recipe_target,
    resolve_direct_face_recipe_clauses, resolve_draft_face_by_surface_transition,
    resolve_pattern_face_by_surface_radius, resolve_split_tool_face,
    resolve_thread_face_by_transition, select_legacy_extrude_face_candidate, LegacyFaceResolution,
};
use super::profile_face_groups::bind_profile_face_group_cardinality;
use super::projection_was_finalized;
use super::recipe_index::{RecipeTopologyCache, ReferenceJoin};
use super::topology_cache::TopologyQueryCache;
use crate::design::decode::own_reference::precedes_closing_table;
use crate::design::face_resolve::effective_faces;
use crate::design::scope_histories::HistoryDraft;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::states::StateLookup;
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use std::collections::HashMap;

fn is_profile_operand(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
) -> bool {
    let Some(group_index) = operand.group_record_index() else {
        return false;
    };
    let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&operand.id) else {
        return false;
    };
    if cadmpeg_f3d_native::ids::native_stream(&scope.id) != Some(stream) {
        return false;
    }
    let mut matching = groups.iter().filter(|group| {
        cadmpeg_f3d_native::ids::native_stream(&group.id) == Some(stream)
            && group.scope_record_index == scope.record_index
            && group.record_index == group_index
    });
    let Some(group) = matching.next() else {
        return false;
    };
    matching.next().is_none()
        && operand.scope_record_index == scope.record_index
        && group.scope_reference_ordinal == operand.scope_reference_ordinal
        && group.role() == DesignOperandRole::PROFILE
        && operand
            .group_member_ordinal()
            .and_then(|ordinal| usize::try_from(ordinal).ok())
            .and_then(|ordinal| group.members().get(ordinal))
            .is_some_and(|member| member.value == operand.record_index())
}

#[derive(Clone, Copy, PartialEq)]
enum RecipeReading {
    Unique,
    PriorFeature,
    /// Its nodes bind one complete boundary of a face that the operation
    /// deletes or moves, where the negative Design references of its prefix operands
    /// name faces too.
    EarlierFeatures,
    EveryName,
    StaleReference,
    FeatureSide,
    /// Its first prefix operand names another face than the one whose complete
    /// boundary its nodes bind.
    OwnName,
}

/// Which names of a recipe select its face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FaceNames {
    /// The names of the first prefix operand.
    FirstOperand,
    /// The names of every prefix operand, with those of negative Design
    /// references, which bind one complete boundary.
    EarlierFeatures,
}

/// A face that an operand selects because its recipe names it.
pub(crate) struct OwnNameFace {
    pub(crate) operand: String,
    pub(crate) face: i64,
    pub(crate) names: FaceNames,
}

impl OwnNameFace {
    pub(crate) fn settle(held: &mut Vec<Self>, operand: &str) {
        held.retain(|own| own.operand != operand);
    }

    pub(crate) fn charge(
        held: &[Self],
        operands: &[cadmpeg_f3d_native::records::topology::face::DesignFaceOperand],
    ) -> Vec<cadmpeg_ir::report::loss::LossNote> {
        if held.is_empty() {
            return Vec::new();
        }
        let selected = operands
            .iter()
            .map(|operand| (operand.id.as_str(), operand.resolved_face_slots.as_slice()))
            .collect::<HashMap<_, _>>();
        held.iter()
            .filter(|own| selected.get(own.operand.as_str()) == Some(&&[own.face][..]))
            .map(|own| match own.names {
                FaceNames::FirstOperand => crate::loss::F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
                    "Face operand {} selects preceding face {}, the one that the first prefix operand of its recipe names: the recipe binds no complete counted boundary, several of them, or that of a face that its names or its operation contradict.",
                    own.operand, own.face
                )).about(&own.operand),
                FaceNames::EarlierFeatures => earlier_features_loss(&own.operand, own.face),
            })
            .collect()
    }
}

/// The face of each operand that its pick tag gives or that the transition
/// deletes, by operand id. The names of its recipe do not select it.
pub(crate) type UnnamedFaces = FastMap<String, i64>;

#[derive(Default)]
pub(crate) struct FaceOperandLosses {
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) own_names: Vec<OwnNameFace>,
    pub(crate) unnamed_faces: UnnamedFaces,
}

/// The loss of an operand that selects `face` by the names of negative Design
/// references.
fn earlier_features_loss(operand: &str, face: i64) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::FeatureFaceRecipePriorFeatureAssumed.note(format!(
        "Face operand {operand} selects preceding face {face} by a complete counted boundary whose negative Design references are taken as names of the faces that earlier features changed."
    )).about(operand)
}

/// Select `face`, the one that the first prefix operand of the recipe names.
pub(super) fn select_own_face(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    face: i64,
    withdrawals: &mut super::fallback_face::Withdrawals,
) {
    select_named_face(operand, (face, FaceNames::FirstOperand), withdrawals);
}

/// Select `face`, the one that `names` of the recipe of `operand` give.
fn select_named_face(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    (face, names): (i64, FaceNames),
    withdrawals: &mut super::fallback_face::Withdrawals,
) {
    operand.resolved_face_slots = vec![face];
    operand.resolved_active_face = None;
    withdrawals.own_names.push(OwnNameFace {
        operand: operand.id.clone(),
        face,
        names,
    });
}

fn select_recipe_face(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    face: i64,
    reading: RecipeReading,
    withdrawals: &mut super::fallback_face::Withdrawals,
) {
    operand.resolved_face_slots = vec![face];
    let loss = match reading {
        RecipeReading::Unique => return,
        RecipeReading::OwnName => {
            select_own_face(operand, face, withdrawals);
            return;
        }
        RecipeReading::StaleReference => crate::loss::F3dLossCode::FeatureFaceRecipeDesignReferenceStaleAssumed.note(format!(
            "Face operand {} selects preceding face {face} by one complete counted boundary from matching persistent tokens, assuming its positive Design references are stale.", operand.id
        )).about(&operand.id),
        RecipeReading::PriorFeature => crate::loss::F3dLossCode::FeatureFaceRecipePriorFeatureAssumed.note(format!(
            "Face operand {} selects preceding face {face} by a complete counted boundary whose references name one earlier feature.",
            operand.id
        )).about(&operand.id),
        RecipeReading::EarlierFeatures => earlier_features_loss(&operand.id, face),
        RecipeReading::EveryName => crate::loss::F3dLossCode::FeatureExtrudeFaceRecipeEveryNameAssumed.note(format!(
            "Face operand {} binds several complete counted boundaries and selects preceding face {face}, the one whose nodes bind faces that carry every persistent name of their prefix operands.",
            operand.id
        )).about(&operand.id),
        RecipeReading::FeatureSide => crate::loss::F3dLossCode::FeatureFaceRecipeFeatureSideAssumed.note(format!(
            "Face operand {} selects preceding face {face} by a complete counted boundary whose untagged prefix operands bind the faces of the feature they name.",
            operand.id
        )).about(&operand.id),
    };
    withdrawals.losses.push(loss);
}

fn select_removed_face(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    deleted: Option<&FastSet<i64>>,
    withdrawals: &mut super::fallback_face::Withdrawals,
) {
    let removed = |slot: &i64| deleted.is_none_or(|deleted| deleted.contains(slot));
    let selected = &operand.resolved_face_slots;
    if selected.is_empty() || !selected.iter().all(removed) {
        let ordinals = cadmpeg_f3d_native::records::topology::face::prefix_operand_ordinals(
            &operand.recipe_references,
        );
        let lanes = operand
            .recipe_references
            .iter()
            .zip(ordinals.into_iter().flatten())
            .filter(|(reference, ordinal)| *ordinal == 0 && reference.design_reference >= 0)
            .map(|(reference, _)| {
                effective_faces(reference)
                    .iter()
                    .filter_map(|face| stable_ref(face.as_str()))
                    .filter(removed)
                    .collect::<std::collections::BTreeSet<_>>()
            })
            .collect::<Vec<_>>();
        let mut named = lanes
            .iter()
            .flatten()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        if named.len() > 1 {
            named.retain(|face| lanes.iter().all(|lane| lane.contains(face)));
        }
        operand.resolved_face_slots = if named.len() == 1 {
            withdrawals.losses.push(
                crate::loss::F3dLossCode::FeatureSurfaceDeleteFaceFirstOperandAssumed.note(format!(
                    "Face operand {} selects the one face that the first prefix operand of its recipe names, because its recipe binds no complete boundary of a deleted face.",
                    operand.id
                )).about(&operand.id),
            );
            named.into_iter().collect()
        } else {
            Vec::new()
        };
    }
    let Some(deleted) = deleted else {
        if !operand.resolved_face_slots.is_empty() {
            withdrawals.losses.push(
                crate::loss::F3dLossCode::FeatureSurfaceDeleteFaceUnconfirmed.note(format!(
                    "Face operand {} selects faces {:?} with no complete transition interval that shows their deletion.",
                    operand.id, operand.resolved_face_slots
                )).about(&operand.id),
            );
        }
        return;
    };
    let removed = |face: &cadmpeg_ir::ids::FaceId| {
        stable_ref(face.as_str()).is_some_and(|slot| deleted.contains(&slot))
    };
    operand.preceding_candidate_faces.retain(removed);
    operand.changed_candidate_faces.retain(removed);
    operand
        .historical_support_contexts
        .retain(|context| deleted.contains(&context.active_face_slot));
}

fn keep_deleted_face(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    deleted: Option<&FastSet<i64>>,
    withdrawals: &mut super::fallback_face::Withdrawals,
) {
    if operand.resolved_face_slots.is_empty() {
        return;
    }
    let Some(deleted) = deleted else {
        withdrawals.losses.push(
            crate::loss::F3dLossCode::FeatureDeleteFaceUnconfirmed.note(format!(
                "Face operand {} selects faces {:?} with no complete transition interval that shows their deletion.",
                operand.id, operand.resolved_face_slots
            )).about(&operand.id),
        );
        return;
    };
    let (removed, kept): (Vec<_>, Vec<_>) = operand
        .resolved_face_slots
        .iter()
        .copied()
        .partition(|slot| deleted.contains(slot));
    if kept.is_empty() {
        return;
    }
    operand.resolved_face_slots = if let [face] = removed[..] {
        withdrawals.losses.push(
            crate::loss::F3dLossCode::FeatureDeleteFaceKeptCandidateDropped.note(format!(
                "Face operand {} selects face {face}, the one of its candidate faces that the operation deletes; it drops the kept faces {kept:?}.",
                operand.id
            )).about(&operand.id),
        );
        removed
    } else {
        if !removed.is_empty() {
            withdrawals
                .deleted_candidates
                .insert(operand.id.clone(), removed.into_iter().collect());
        }
        Vec::new()
    };
}

fn record_unselected_member(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    named: Option<i64>,
    topology: &AsmHistoricalTopology,
    changed_faces: &FastSet<i64>,
    deleted: &FastSet<i64>,
    withdrawals: &mut super::fallback_face::Withdrawals,
) {
    let grouped = grouped_reference_face_candidate(operand, topology, changed_faces)
        .or_else(|| {
            let faces: FastSet<i64> = topology.faces.iter().copied().collect();
            grouped_reference_face_candidate(operand, topology, &faces)
        })
        .and_then(|face| stable_ref(face.as_str()));
    let (removed, kept): (Vec<_>, Vec<_>) = named
        .into_iter()
        .chain(grouped)
        .partition(|face| deleted.contains(face));
    let own_faces = super::face_recipe::own_name::named_faces(operand, topology);
    let own_faces_kept =
        !own_faces.is_empty() && own_faces.iter().all(|face| !deleted.contains(face));
    if own_faces_kept || !kept.is_empty() {
        withdrawals.kept_readings.insert(operand.id.clone());
        return;
    }
    if withdrawals.deleted_candidates.contains_key(&operand.id) {
        return;
    }
    let candidates = if removed.is_empty() {
        own_faces
            .into_iter()
            .filter(|face| deleted.contains(face))
            .collect()
    } else {
        removed
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
    };
    if !candidates.is_empty() {
        withdrawals
            .deleted_candidates
            .insert(operand.id.clone(), candidates);
    }
}

fn stale_reference_face(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    index: &super::face_recipe::FaceRecipeIndex,
) -> Result<Option<i64>, cadmpeg_core::CodecError> {
    if operand.recipe_references.is_empty()
        || operand.recipe_references.iter().any(|reference| {
            reference.design_reference < 0 || !reference.candidate_faces.is_empty()
        })
    {
        return Ok(None);
    }
    let mut candidate = operand.clone();
    for reference in &mut candidate.recipe_references {
        for tag in &topology.persistent_subentity_tags {
            if tag.entity_kind == AsmHistoricalEntityKind::Face
                && tag.token.as_str() == reference.token.as_str()
                && tag.token_integer == reference.token_integer
                && tag.discriminator == reference.discriminator
            {
                reference
                    .candidate_faces
                    .push(historical_face_id(tag.entity_ref)?);
            }
        }
        reference
            .candidate_faces
            .sort_by(|left, right| left.as_str().cmp(right.as_str()));
        reference.candidate_faces.dedup();
        if reference.candidate_faces.is_empty() {
            return Ok(None);
        }
    }
    Ok(index.resolve(&candidate))
}

pub(crate) fn fully_named_faces(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
) -> Option<Vec<i64>> {
    let ordinals = cadmpeg_f3d_native::records::topology::face::prefix_operand_ordinals(
        &operand.recipe_references,
    )?;
    let named = operand
        .recipe_references
        .iter()
        .zip(ordinals)
        .filter(|(_, ordinal)| *ordinal == 0)
        .map(|(reference, _)| reference)
        .collect::<Vec<_>>();
    let carries = |slot: &i64| {
        named.iter().all(|reference| {
            reference
                .candidate_faces
                .iter()
                .any(|face| stable_ref(face.as_str()) == Some(*slot))
        })
    };
    Some(
        operand
            .resolved_face_slots
            .iter()
            .copied()
            .filter(carries)
            .collect(),
    )
}

pub(crate) fn is_partly_named(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
) -> bool {
    !operand.resolved_face_slots.is_empty()
        && fully_named_faces(operand).is_some_and(|named| named.is_empty())
}

fn keep_deleted_candidates(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    deleted: Option<&FastSet<i64>>,
    withdrawals: &mut super::fallback_face::Withdrawals,
) {
    let named = fully_named_faces(operand).unwrap_or_default();
    let Some(deleted) = deleted else {
        if !named.is_empty() {
            operand.resolved_face_slots = named;
        }
        keep_deleted_face(operand, None, withdrawals);
        return;
    };
    let (removed, kept): (Vec<i64>, Vec<i64>) = operand
        .resolved_face_slots
        .iter()
        .copied()
        .partition(|slot| deleted.contains(slot));
    let removed_named = removed
        .iter()
        .copied()
        .filter(|slot| named.contains(slot))
        .collect::<Vec<_>>();
    let selected = if removed_named.is_empty() {
        removed
    } else {
        removed_named
    };
    if !kept.is_empty() && !selected.is_empty() && selected != named {
        withdrawals.losses.push(
            crate::loss::F3dLossCode::FeatureDeleteFaceKeptCandidateDropped.note(format!(
                "Face operand {} selects faces {selected:?}, which the operation deletes; it drops the kept faces {kept:?} of its simple recipe.",
                operand.id
            )).about(&operand.id),
        );
    }
    operand.resolved_face_slots = selected;
}

fn keep_changed_candidates(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
    operand_groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
    changed_faces: &FastSet<i64>,
    withdrawals: &mut super::fallback_face::Withdrawals,
) {
    let named = fully_named_faces(operand).filter(|named| !named.is_empty());
    let fully_named = named.is_some();
    if let Some(named) = named {
        operand.resolved_face_slots = named;
    }
    operand
        .resolved_face_slots
        .retain(|slot| changed_faces.contains(slot));
    let selected = operand.resolved_face_slots.len();
    if selected == 0 || (fully_named && selected == 1) {
        return;
    }
    if let Some(faces) = offset_group_motion(operand, transition, operand_groups) {
        if is_sole_member(operand, transition.scope, operand_groups) {
            operand.resolved_face_slots = faces;
            return;
        }
        let mut moved = operand.resolved_face_slots.clone();
        moved.retain(|slot| faces.contains(slot));
        if !moved.is_empty() {
            operand.resolved_face_slots = moved;
        }
        if matches!(operand.resolved_face_slots[..], [face] if faces.contains(&face)) {
            return;
        }
    }
    let names = if fully_named {
        "each of them carries"
    } else {
        "none of them carries"
    };
    withdrawals.losses.push(
        crate::loss::F3dLossCode::FeatureOffsetFacesCandidatesAssumed.note(format!(
            "Face operand {} selects faces {:?}, the candidate faces of its simple recipe that the operation changes; {names} every name of the recipe.",
            operand.id, operand.resolved_face_slots
        )).about(&operand.id),
    );
}

fn thread_face_above_major_note(operand: &str, face: i64) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::ThreadFaceRadiusAboveMajorAssumed.note(format!(
        "Face operand {operand} selects face {face}, the only changed cylinder at or above the minor radius of its external thread, whose radius exceeds half the major diameter."
    )).about(operand)
}

fn changed_support_note(operand: &str, face: i64) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::FeatureExtrudeTerminationChangedSupportAssumed.note(format!(
        "Face operand {operand} assumes that the single-node header counts its two side clauses and that face {face}, the sole transition-changed predecessor in the first reference's complete support lane, is the termination face."
    )).about(operand)
}

/// Whether `operand` selects the plane of the Mirror `scope`.
fn is_mirror_plane(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
) -> bool {
    cadmpeg_f3d_native::ids::native_stream(&scope.id)
        == cadmpeg_f3d_native::ids::native_stream(&operand.id)
        && scope.mirror_construction().is_some_and(|construction| {
            construction.plane_selection_record_index == Some(operand.record_index())
        })
}

enum RepeatedNames {
    Dropped(Vec<i64>),
    NoFace,
    Exhausted,
}

/// Keep the selected faces of a simple recipe that repeat every stored name of
/// it in full, where one of them does. Returns the faces that it drops.
fn keep_repeated_names(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    withdrawals: &mut super::fallback_face::Withdrawals,
) -> RepeatedNames {
    let work =
        cadmpeg_core::decode::WorkBudget::new(super::face_recipe::MAX_FACE_RECIPE_MATCH_WORK);
    match super::face_recipe::own_name::repeated_names(operand, topology, &work) {
        Ok(faces) if faces.is_empty() => RepeatedNames::NoFace,
        Ok(faces) => {
            let (kept, dropped) = operand
                .resolved_face_slots
                .iter()
                .copied()
                .partition(|slot| faces.contains(slot));
            operand.resolved_face_slots = kept;
            RepeatedNames::Dropped(dropped)
        }
        Err(cadmpeg_core::decode::BudgetExhausted) => {
            withdrawals.losses.push(
                crate::loss::F3dLossCode::FaceRecipeMatchWorkExceeded.note(format!(
                    "Operand {} exhausted MAX_FACE_RECIPE_MATCH_WORK while comparing the names of the faces that it selects; it keeps every face.",
                    operand.id
                )).about(&operand.id),
            );
            RepeatedNames::Exhausted
        }
    }
}

/// The loss of a `Split` tool whose faces the names of its recipe decide, or
/// leave open. An exhausted comparison has its own loss.
fn split_tool_names_note(
    operand: &str,
    kept: &[i64],
    names: &RepeatedNames,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let named = |faces: &[i64]| {
        let slots = faces.iter().map(i64::to_string).collect::<Vec<_>>();
        slots
            .iter()
            .map(String::as_str)
            .collect::<crate::loss::named_records::NamedRecords>()
    };
    let selection = match names {
        RepeatedNames::Dropped(dropped) if !dropped.is_empty() => format!(
            "the preceding faces that repeat every name of the first prefix operand of its recipe: {}. It drops the other faces with the own Design reference of the recipe: {}",
            named(kept),
            named(dropped)
        ),
        RepeatedNames::NoFace if kept.len() > 1 => format!(
            "every preceding face with the own Design reference of its recipe, because none of them repeats every name of the first prefix operand: {}",
            named(kept)
        ),
        _ => return None,
    };
    Some(
        crate::loss::F3dLossCode::FeatureFaceRecipeOwnNameAssumed
            .note(format!(
                "Face operand {operand} selects as the tool of its Split {selection}."
            ))
            .about(operand),
    )
}

fn resolve_face_recipe_with_budget<T>(
    operand_id: &str,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    while_doing: &str,
    run: impl FnOnce(
        &cadmpeg_core::decode::WorkBudget,
    ) -> Result<Option<T>, cadmpeg_core::decode::BudgetExhausted>,
) -> Option<T> {
    let work =
        cadmpeg_core::decode::WorkBudget::new(super::face_recipe::MAX_FACE_RECIPE_MATCH_WORK);
    match run(&work) {
        Ok(value) => value,
        Err(cadmpeg_core::decode::BudgetExhausted) => {
            losses.push(super::deleted_named_face::search_exhausted(
                operand_id,
                while_doing,
            ));
            None
        }
    }
}

fn own_name_face(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    index: &super::face_recipe::FaceRecipeIndex,
    withdrawals: &mut super::fallback_face::Withdrawals,
) -> Option<i64> {
    resolve_face_recipe_with_budget(
        &operand.id,
        &mut withdrawals.losses,
        "comparing the faces that its first prefix operand names",
        |work| index.resolve_own_name(operand, topology, work),
    )
}

/// The face that the names of the first prefix operand of `operand` give: its
/// own face, or where its nodes give none, the one that repeats every name.
fn face_of_own_names(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    index: &super::face_recipe::FaceRecipeIndex,
    withdrawals: &mut super::fallback_face::Withdrawals,
) -> Option<i64> {
    own_name_face(operand, topology, index, withdrawals).or_else(|| {
        resolve_face_recipe_with_budget(
            &operand.id,
            &mut withdrawals.losses,
            "comparing the faces that its first prefix operand names",
            |work| {
                super::face_recipe::own_name::faces_with_every_name(operand, topology, work).map(
                    |faces| {
                        let mut faces = faces.into_iter();
                        faces.next().filter(|_| faces.next().is_none())
                    },
                )
            },
        )
    })
}

/// Whether the names of a recipe replace the faces that the candidate rules
/// select for an operation of this kind. The other operations have a rule of
/// their own for the names or for the faces that they change.
fn names_replace_candidates(
    kind: &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
    is_extrude_profile: bool,
) -> bool {
    use crate::design::DesignFeatureFamily as Family;
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind as Kind;
    match crate::design::design_feature_family(kind) {
        Some(Family::Extrude) => is_extrude_profile,
        Some(
            Family::Fillet
            | Family::Chamfer
            | Family::Split
            | Family::SilhouetteSplit
            | Family::Hole
            | Family::Thread,
        ) => false,
        _ => {
            !super::face_recipe::operation_binds(kind)
                && !matches!(
                    kind,
                    Kind::DeleteFace | Kind::SurfaceDeleteFace | Kind::SplitFace
                )
        }
    }
}

/// The face that the names of the recipe of a drafted-face member give, where
/// the `Draft` turns the plane of that face.
fn drafted_name_face(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
    index: &super::face_recipe::FaceRecipeIndex,
    withdrawals: &mut super::fallback_face::Withdrawals,
) -> Option<(i64, FaceNames)> {
    let result = transition.history.topology(transition.state)?;
    let drafted = |face: i64| plane_turns(transition.topology, &result, face);
    admitted_name_face(operand, transition.topology, drafted, index, withdrawals)
}

/// The face that the names of the recipe of a `Fillet` or `Chamfer` member
/// give, where the operation deletes or updates that face.
fn treated_name_face(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
    index: &super::face_recipe::FaceRecipeIndex,
    withdrawals: &mut super::fallback_face::Withdrawals,
) -> Option<(i64, FaceNames)> {
    let changed = face_changes_across_state_chain(
        transition.history,
        transition.state,
        transition.previous.state_id,
    )?;
    let treated = |face: i64| changed.contains(&face);
    admitted_name_face(operand, transition.topology, treated, index, withdrawals)
}

/// The face that `admits` accepts and that the first prefix operand of the
/// recipe of `operand` names, else the one that its negative Design references
/// give.
fn admitted_name_face(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    admits: impl Fn(i64) -> bool,
    index: &super::face_recipe::FaceRecipeIndex,
    withdrawals: &mut super::fallback_face::Withdrawals,
) -> Option<(i64, FaceNames)> {
    resolve_face_recipe_with_budget(
        &operand.id,
        &mut withdrawals.losses,
        "comparing the faces that its first prefix operand names",
        |work| index.resolve_admitted_own_name(operand, topology, &admits, work),
    )
    .map(|face| (face, FaceNames::FirstOperand))
    .or_else(|| {
        earlier_feature_face(operand, index, &mut withdrawals.losses)
            .filter(|face| admits(*face))
            .map(|face| (face, FaceNames::EarlierFeatures))
    })
}

/// The own face of an `Extrude` profile recipe, where its nodes bind the
/// complete boundary of another face, `bound`, and the operation changes the
/// own face alone. Charges `bound` where the operation does not change it alone.
fn profile_own_face(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    bound: i64,
    transition: &FaceOperandTransition<'_>,
    index: &super::face_recipe::FaceRecipeIndex,
    withdrawals: &mut super::fallback_face::Withdrawals,
) -> Option<i64> {
    if super::face_recipe::own_name::named_faces(operand, transition.topology).len() < 2 {
        return None;
    }
    let own = own_name_face(operand, transition.topology, index, withdrawals)
        .filter(|own| *own != bound)?;
    let changed = face_changes_across_state_chain(
        transition.history,
        transition.state,
        transition.previous.state_id,
    );
    let changes_alone = |face, other| {
        changed
            .as_ref()
            .is_some_and(|changed| changed.contains(&face) && !changed.contains(&other))
    };
    if changes_alone(own, bound) {
        return Some(own);
    }
    if !changes_alone(bound, own) {
        withdrawals
            .losses
            .push(super::limit_face::bound_face_loss(&operand.id, bound, own));
    }
    None
}

/// The face that the own name of the recipe of a `DeleteFace` member gives,
/// where the operation deletes that face: `named`, else the one face that
/// repeats a name of earlier features in full.
fn deleted_name_face(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
    named: Option<i64>,
    withdrawals: &mut super::fallback_face::Withdrawals,
) -> Option<i64> {
    let deleted = face_deletions_across_state_chain(
        transition.history,
        transition.state,
        transition.previous.state_id,
    )?;
    let work =
        cadmpeg_core::decode::WorkBudget::new(super::face_recipe::MAX_FACE_RECIPE_MATCH_WORK);
    let face = match named {
        Some(face) => Some(face),
        None => match super::face_recipe::own_name::earlier_feature_name_face(
            operand,
            transition.topology,
            &work,
        ) {
            Ok(face) => face,
            Err(cadmpeg_core::decode::BudgetExhausted) => {
                withdrawals
                    .losses
                    .push(super::deleted_named_face::search_exhausted(
                        &operand.id,
                        "comparing the names that earlier features gave its face",
                    ));
                None
            }
        },
    };
    face.filter(|face| deleted.contains(face))
}

/// The face whose complete boundary the recipe of `operand` binds with the
/// names of negative Design references.
pub(super) fn earlier_feature_face(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    index: &super::face_recipe::FaceRecipeIndex,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<i64> {
    resolve_face_recipe_with_budget(
        &operand.id,
        losses,
        "assigning counted face nodes to the faces that its negative Design references name",
        |work| index.resolve_earlier_features(operand, work),
    )
}

fn feature_side_face<'a>(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    topology: &'a AsmHistoricalTopology,
    recipe_topologies: &mut RecipeTopologyCache<'a>,
    recipe_index: &super::face_recipe::FaceRecipeIndex,
) -> Result<Result<Option<i64>, cadmpeg_core::decode::BudgetExhausted>, cadmpeg_core::CodecError> {
    let mut lanes = |join| -> Result<FastMap<i64, Vec<i64>>, cadmpeg_core::CodecError> {
        let mut tagged = FastMap::default();
        for reference in &operand.recipe_references {
            if reference.design_reference < 0 || tagged.contains_key(&reference.design_reference) {
                continue;
            }
            let faces = historical_recipe_faces(
                reference.design_reference,
                topology,
                recipe_topologies,
                join,
            )?;
            tagged.insert(
                reference.design_reference,
                faces
                    .iter()
                    .filter_map(|face| stable_ref(face.as_str()))
                    .collect(),
            );
        }
        Ok(tagged)
    };
    let resolve = |tagged: &FastMap<i64, Vec<i64>>| {
        recipe_index.resolve_feature_side_lanes(operand, &|reference| {
            tagged.get(&reference).cloned().unwrap_or_default()
        })
    };
    let every = lanes(ReferenceJoin::Every)?;
    let resolved = resolve(&every);
    if matches!(resolved, Ok(Some(_)))
        || cadmpeg_f3d_native::records::dimensions::stores_discriminator(&operand.recipe_references)
    {
        return Ok(resolved);
    }
    let plain = lanes(ReferenceJoin::Plain)?;
    if plain == every {
        return Ok(resolved);
    }
    Ok(resolve(&plain))
}

fn record_recipe_face_bindings<'a>(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    topology: &'a AsmHistoricalTopology,
    face_recipes: &mut SnapshotCache<
        'a,
        AsmHistoricalTopology,
        super::face_recipe::FaceRecipeIndex,
    >,
) {
    if operand.resolved_face_slots.is_empty() && operand.resolved_active_face.is_none() {
        operand.recipe_face_bindings = face_recipes
            .get(topology, super::face_recipe::FaceRecipeIndex::new)
            .complete_boundaries(operand);
    }
}

pub(super) fn exact_face_selection_group<'a>(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    operand_groups: &'a [cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
) -> Option<&'a cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup>
{
    let stream = cadmpeg_f3d_native::ids::native_stream(&operand.id)?;
    if cadmpeg_f3d_native::ids::native_stream(&scope.id) != Some(stream) {
        return None;
    }
    let group_record_index = operand.group_record_index()?;
    let group_member_ordinal = usize::try_from(operand.group_member_ordinal()?).ok()?;
    let mut groups = operand_groups.iter().filter(|group| {
        cadmpeg_f3d_native::ids::native_stream(&group.id) == Some(stream)
            && group.scope_record_index == scope.record_index
            && group.record_index == group_record_index
            && group.role() == DesignOperandRole::ROLE_0X10
            && group
                .members()
                .get(group_member_ordinal)
                .map(|member| &member.value)
                == Some(&operand.record_index())
    });
    let group = groups.next()?;
    groups.next().is_none().then_some(group)
}

pub(super) fn bind_historical_recipe_reference_candidates<'a>(
    reference: &mut cadmpeg_f3d_native::records::dimensions::DesignRecipeReference,
    topology: &'a AsmHistoricalTopology,
    recipe_topologies: &mut RecipeTopologyCache<'a>,
) -> Result<(), cadmpeg_core::CodecError> {
    reference.candidate_faces.clear();
    reference.candidate_edges.clear();
    reference.alternate_selector_faces.clear();
    reference.alternate_selector_edges.clear();
    let index = recipe_topologies.get(topology);
    for tag_index in index.matching_tags(
        &reference.token,
        (reference.token_integer, reference.discriminator),
        reference.design_reference,
    ) {
        let tag = &index.topology.persistent_subentity_tags[tag_index];
        match tag.entity_kind {
            AsmHistoricalEntityKind::Face => {
                reference
                    .candidate_faces
                    .push(historical_face_id(tag.entity_ref)?);
            }
            AsmHistoricalEntityKind::Edge => {
                reference
                    .candidate_edges
                    .push(historical_edge_id(tag.entity_ref)?);
            }
            _ => {}
        }
    }
    reference
        .candidate_faces
        .sort_by(|left, right| left.as_str().cmp(right.as_str()));
    reference.candidate_faces.dedup();
    reference
        .candidate_edges
        .sort_by(|left, right| left.as_str().cmp(right.as_str()));
    reference.candidate_edges.dedup();
    Ok(())
}

pub(super) fn historical_recipe_faces<'a>(
    design_reference: i64,
    topology: &'a AsmHistoricalTopology,
    recipe_topologies: &mut RecipeTopologyCache<'a>,
    join: ReferenceJoin<'_>,
) -> Result<Vec<cadmpeg_ir::ids::FaceId>, cadmpeg_core::CodecError> {
    let index = recipe_topologies.get(topology);
    let topology = index.topology;
    let mut faces = Vec::new();
    for tag_index in index.face_tags(design_reference) {
        let tag = &topology.persistent_subentity_tags[tag_index];
        let face = historical_face_id(tag.entity_ref)?;
        let joined = match join {
            ReferenceJoin::Every => true,
            ReferenceJoin::Plain => !index.is_discriminated(tag_index),
            ReferenceJoin::Named(names) => {
                !index.is_discriminated(tag_index)
                    || names
                        .iter()
                        .any(|name| name.candidate_faces.contains(&face))
            }
        };
        if joined {
            faces.push(face);
        }
    }
    faces.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    faces.dedup();
    Ok(faces)
}

pub(super) fn direct_face_recipe_candidates(
    recipe_kind: cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind,
    references: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
    recipe_record_index: i32,
) -> Option<Vec<cadmpeg_ir::ids::FaceId>> {
    if recipe_kind != cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::Face {
        return None;
    }
    let mut faces = Vec::new();
    for face in references
        .iter()
        .filter(|reference| reference.design_reference == i64::from(recipe_record_index))
        .flat_map(|reference| &reference.candidate_faces)
    {
        faces.push(face.clone());
    }
    faces.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    faces.dedup();
    (!faces.is_empty()).then_some(faces)
}

fn historical_entity_id<T, E: std::fmt::Display>(
    slot: i64,
    mint: fn(String) -> Result<T, E>,
) -> Result<T, cadmpeg_core::CodecError> {
    let text = format!("f3d:brep:entity#{slot}");
    mint(text).map_err(cadmpeg_core::CodecError::malformed)
}

pub(super) fn historical_face_id(
    slot: i64,
) -> Result<cadmpeg_ir::ids::FaceId, cadmpeg_core::CodecError> {
    historical_entity_id(slot, cadmpeg_ir::ids::FaceId::mint)
}

pub(super) fn historical_edge_id(
    slot: i64,
) -> Result<cadmpeg_ir::ids::EdgeId, cadmpeg_core::CodecError> {
    historical_entity_id(slot, cadmpeg_ir::ids::EdgeId::mint)
}

pub(super) struct FaceOperandJob<'a> {
    position: usize,
    scope: &'a cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    state_index: usize,
    operand: &'a mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
}

#[derive(Default)]
pub(super) struct FaceOperandBatch {
    first_error: Option<(usize, cadmpeg_core::CodecError)>,
    withdrawals: super::fallback_face::Withdrawals,
}

pub(super) struct FaceOperandPlan<'a> {
    operand_groups:
        &'a [cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
    recipe_record_indices: cadmpeg_f3d_native::history_records::fast_map::FastMap<&'a str, i32>,
    pub(super) independent: bool,
}

pub(super) type PreparedFaceOperandHistory<'s, 'o> =
    (FaceOperandPlan<'s>, Vec<(usize, usize, FaceOperandJob<'o>)>);

pub(super) fn prepare_face_operand_history<'s, 'o>(
    operands: &'o mut [cadmpeg_f3d_native::records::topology::face::DesignFaceOperand],
    scopes: &'s [cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    operand_groups: &'s [cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
    recipes: &'s [cadmpeg_f3d_native::records::recipes::ConstructionRecipe],
    histories: &[AsmHistory],
    scope_histories: &HistoryDraft,
) -> Option<PreparedFaceOperandHistory<'s, 'o>>
where
    's: 'o,
{
    if projection_was_finalized(histories) {
        return None;
    }
    let mut recipe_record_indices = recipes
        .iter()
        .filter_map(|recipe| Some((recipe.id.as_str(), recipe.record_index?.value)))
        .collect::<cadmpeg_f3d_native::history_records::fast_map::FastMap<_, _>>();
    let lookup = StateLookup::new(histories);
    let scope_index = super::binding_histories::scope_index(scopes);
    let mut ids = cadmpeg_f3d_native::history_records::fast_map::FastSet::default();
    let independent = operands
        .iter()
        .all(|operand| ids.insert(operand.id.as_str()));
    drop(ids);
    for operand in operands.iter_mut() {
        operand.preceding_candidate_faces.clear();
        operand.changed_candidate_faces.clear();
        operand.historical_support_contexts.clear();
        operand.first_reference_support_contexts.clear();
        operand.tangent_boundary_edge_slots.clear();
        operand.undetermined_continuity_edge_slots.clear();
        operand.resolved_face_slots.clear();
        operand.resolved_active_face = None;
        operand.recipe_face_bindings = None;
        if precedes_closing_table(&operand.recipe_prefix_bytes) {
            recipe_record_indices.remove(operand.recipe_id.as_str());
            operand.candidate_faces.clear();
            operand.unreferenced_candidate_faces.clear();
            operand.alternate_selector_candidate_faces.clear();
        }
    }
    let resolve_job = |operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand| {
        let stream = cadmpeg_f3d_native::ids::native_stream(&operand.id);
        let scope = *scope_index.get(&(stream, operand.scope_record_index))?;
        let scope = scope?;
        let states =
            super::binding_histories::scope_states(scope, scope_histories.of(&scope.id), &lookup)?;
        Some((states.history, states.previous, scope, states.state))
    };
    let workers = cadmpeg_core::parallelism();
    let chunk = operands
        .len()
        .checked_div(workers)
        .map_or(16, |size| size.clamp(16, 128));
    let resolved_jobs = Schedule::at_once(workers)
        .when(operands.len() >= 64)
        .map_chunks(operands, chunk, resolve_job);
    let mut jobs = Vec::new();
    for (position, (operand, resolved)) in operands.iter_mut().zip(resolved_jobs).enumerate() {
        if let Some((history_index, previous_index, scope, state_index)) = resolved {
            jobs.push((
                history_index,
                previous_index,
                FaceOperandJob {
                    position,
                    scope,
                    state_index,
                    operand,
                },
            ));
        }
    }
    Some((
        FaceOperandPlan {
            operand_groups,
            recipe_record_indices,
            independent,
        },
        jobs,
    ))
}

impl FaceOperandPlan<'_> {
    pub(super) fn visit(
        &self,
        histories: &[AsmHistory],
        history_index: usize,
        previous_index: usize,
        topology: &AsmHistoricalTopology,
        group: Vec<FaceOperandJob<'_>>,
        batch: &mut FaceOperandBatch,
    ) {
        let Some(history) = histories.get(history_index) else {
            return;
        };
        let Some(previous) = history.states().get(previous_index) else {
            return;
        };
        let held = cadmpeg_f3d_native::history_records::HeldTopologies::new(histories);
        let mut caches = FaceOperandCaches::default();
        for FaceOperandJob {
            position,
            scope,
            state_index,
            operand,
        } in group
        {
            let Some(state) = history.states().get(state_index) else {
                continue;
            };
            let transition = FaceOperandTransition {
                scope,
                history,
                state,
                previous,
                topology,
                held: &held,
            };
            let reported = batch.withdrawals.losses.len();
            if let Err(error) = bind_historical_face_operand_candidates(
                operand,
                &transition,
                self.operand_groups,
                &self.recipe_record_indices,
                &mut caches,
                &mut batch.withdrawals,
            ) {
                keep_first_error(&mut batch.first_error, position, error);
            } else {
                let exhausted = super::face_recipe::bind_operation_operand(
                    operand,
                    &scope.kind(),
                    topology,
                    &mut caches.face_recipes,
                );
                let read = exhausted.is_none();
                batch.withdrawals.losses.extend(exhausted);
                drop_unmoved_face(operand, &transition, &mut caches.topology_queries);
                bind_offset_face_motion(operand, &transition, self.operand_groups);
                if read {
                    bind_every_name_face(
                        operand,
                        &transition,
                        self.operand_groups,
                        &mut caches,
                        &mut batch.withdrawals,
                    );
                }
                batch.withdrawals.losses.extend(bind_consumed_offset_face(
                    operand,
                    &transition,
                    self.operand_groups,
                ));
                if let Some(loss) =
                    super::full_round_center::bind_full_round_center(operand, &transition)
                {
                    batch.withdrawals.losses.push(loss);
                }
                batch
                    .withdrawals
                    .losses
                    .extend(super::deleted_named_face::bind_loft_section(
                        operand,
                        &transition,
                    ));
                select_tagged_face(
                    operand,
                    topology,
                    &mut caches.pick_tags,
                    reported,
                    &mut batch.withdrawals,
                );
            }
        }
    }

    pub(super) fn finish(
        self,
        decode: &cadmpeg_core::decode::DecodeContext<'_>,
        results: Vec<FaceOperandBatch>,
        operands: &mut [cadmpeg_f3d_native::records::topology::face::DesignFaceOperand],
        scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
        histories: &[AsmHistory],
        scope_histories: &HistoryDraft,
    ) -> Result<FaceOperandLosses, cadmpeg_core::CodecError> {
        let mut first_error = None;
        let mut withdrawals = super::fallback_face::Withdrawals::default();
        for batch in results {
            withdrawals.losses.extend(batch.withdrawals.losses);
            withdrawals.faces.extend(batch.withdrawals.faces);
            withdrawals.own_names.extend(batch.withdrawals.own_names);
            withdrawals
                .unnamed_faces
                .extend(batch.withdrawals.unnamed_faces);
            withdrawals
                .kept_readings
                .extend(batch.withdrawals.kept_readings);
            withdrawals
                .deleted_candidates
                .extend(batch.withdrawals.deleted_candidates);
            if let Some((position, error)) = batch.first_error {
                keep_first_error(&mut first_error, position, error);
            }
        }
        if let Some((_, error)) = first_error {
            return Err(error);
        }
        bind_profile_face_group_cardinality(
            decode,
            operands,
            scopes,
            self.operand_groups,
            histories,
            scope_histories,
            &mut withdrawals,
        )?;
        super::delete_face::bind_delete_face_groups(
            operands,
            scopes,
            self.operand_groups,
            histories,
            scope_histories,
            &mut withdrawals,
        );
        Ok(FaceOperandLosses {
            losses: withdrawals.losses,
            own_names: withdrawals.own_names,
            unnamed_faces: withdrawals.unnamed_faces,
        })
    }
}

pub(crate) fn bind_face_operand_history_candidates(
    decode: &cadmpeg_core::decode::DecodeContext<'_>,
    operands: &mut [cadmpeg_f3d_native::records::topology::face::DesignFaceOperand],
    scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    operand_groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
    recipes: &[cadmpeg_f3d_native::records::recipes::ConstructionRecipe],
    histories: &[AsmHistory],
    scope_histories: &HistoryDraft,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, cadmpeg_core::CodecError> {
    let Some((plan, jobs)) = prepare_face_operand_history(
        operands,
        scopes,
        operand_groups,
        recipes,
        histories,
        scope_histories,
    ) else {
        return Ok(Vec::new());
    };
    let independent = plan.independent;
    let results = visit_histories_with_topology(
        histories,
        jobs,
        independent,
        |histories, history_index, previous_index, topology, group, batch| {
            plan.visit(
                histories,
                history_index,
                previous_index,
                topology,
                group,
                batch,
            );
        },
    );
    let FaceOperandLosses {
        mut losses,
        own_names,
        ..
    } = plan.finish(
        decode,
        results,
        operands,
        scopes,
        histories,
        scope_histories,
    )?;
    losses.extend(OwnNameFace::charge(&own_names, operands));
    Ok(losses)
}

fn drop_unmoved_face<'a>(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    transition: &FaceOperandTransition<'a>,
    topology_queries: &mut TopologyQueryCache<'a>,
) {
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
    if !matches!(
        transition.scope.kind(),
        DesignFeatureKind::MoveFace | DesignFeatureKind::OffsetFaces
    ) {
        return;
    }
    operand.resolved_face_slots.retain(|&face| {
        !super::face_boundaries::leaves_face_unchanged(
            (
                transition.history,
                transition.state,
                transition.previous.state_id,
            ),
            transition.topology,
            topology_queries,
            face,
        )
    });
}

fn bind_offset_face_motion(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
    operand_groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
) {
    if operand.resolved_face_slots.is_empty()
        && is_sole_member(operand, transition.scope, operand_groups)
    {
        operand.resolved_face_slots =
            offset_group_motion(operand, transition, operand_groups).unwrap_or_default();
    }
}

/// Select the face that an `OffsetFaces` deletes for its sole member, where no
/// other reading gives the member a face and the operation moves no face.
fn bind_consumed_offset_face(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
    operand_groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    if !operand.resolved_face_slots.is_empty()
        || operand.resolved_active_face.is_some()
        || !is_sole_member(operand, transition.scope, operand_groups)
    {
        return None;
    }
    let face = super::face_motion::binding::consumed_face(
        &scope_face_motion(transition.scope)?,
        transition.history,
        (transition.state, transition.previous),
        (
            transition.topology,
            transition
                .held
                .topology(transition.history, transition.state)?,
        ),
    )?;
    operand.resolved_face_slots = vec![face];
    Some(
        crate::loss::F3dLossCode::FeatureOffsetFacesConsumedFaceAssumed
            .note(format!(
                "Face operand {} is assumed to select face {face}: the offset deletes this face alone, inserts no face, and leaves the surface of each other face that it updates, so the face is taken to vanish between its neighbours.",
                operand.id
            ))
            .about(&operand.id),
    )
}

/// Select the one face of the preceding state that is tagged with the record
/// index of `operand`. The tag takes the place of every rule that reads the
/// names or the candidates of the recipe, whose losses follow the first
/// `reported` ones.
fn select_tagged_face<'a>(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    topology: &'a AsmHistoricalTopology,
    pick_tags: &mut SnapshotCache<'a, AsmHistoricalTopology, super::pick_tags::PickTagIndex>,
    reported: usize,
    withdrawals: &mut super::fallback_face::Withdrawals,
) {
    let Some(face) = pick_tags
        .get(topology, super::pick_tags::PickTagIndex::new)
        .sole(AsmHistoricalEntityKind::Face, operand.record_index())
    else {
        return;
    };
    operand.resolved_face_slots = vec![face];
    operand.resolved_active_face = None;
    operand.recipe_face_bindings = None;
    withdrawals.losses.truncate(reported);
    withdrawals.kept_readings.remove(&operand.id);
    withdrawals.deleted_candidates.remove(&operand.id);
    withdrawals.faces.remove(&operand.id);
    OwnNameFace::settle(&mut withdrawals.own_names, &operand.id);
    withdrawals.unnamed_faces.insert(operand.id.clone(), face);
}

fn is_sole_member(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    operand_groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
) -> bool {
    exact_face_selection_group(operand, scope, operand_groups)
        .is_some_and(|group| group.members().len() == 1)
}

fn offset_group_motion(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
    operand_groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
) -> Option<Vec<i64>> {
    let cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::OffsetFaces(Some(_)) =
        transition.scope.payload()
    else {
        return None;
    };
    transition_group_faces(operand, transition, operand_groups)
}

/// The faces that the transitions state for the whole group of `operand`: the
/// faces that a `MoveFace` or `OffsetFaces` moves, or the faces that a `Shell`
/// leaves without a wall.
fn transition_group_faces(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
    operand_groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
) -> Option<Vec<i64>> {
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayload;
    let FaceOperandTransition {
        scope,
        history,
        state,
        previous,
        topology,
        held,
    } = *transition;
    let members = transition_group_members(operand, scope, operand_groups)?;
    if let DesignScopePayload::Shell(Some(stored)) = scope.payload() {
        return super::shell_walls::removed_faces(
            stored,
            &members,
            state.transition.as_ref()?,
            topology,
            held.topology(history, state)?,
        );
    }
    super::face_motion::binding::selected_in_topologies(
        &members,
        &scope_face_motion(scope)?,
        history,
        (state, previous),
        (topology, held.topology(history, state)?),
        &[operand],
    )
}

fn transition_group_members(
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    operand_groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
) -> Option<Vec<u32>> {
    let group = exact_face_selection_group(operand, scope, operand_groups)?;
    Some(group.members().iter().map(|member| member.value).collect())
}

fn scope_face_motion(
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
) -> Option<super::face_motion::FaceMotion> {
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayload;
    match scope.payload() {
        DesignScopePayload::OffsetFaces(Some(stored)) => {
            Some(super::face_motion::FaceMotion::Offset {
                distance: cadmpeg_ir::scalar::Length::new(
                    stored.distance.get() * crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE,
                )?,
            })
        }
        DesignScopePayload::MoveFace(Some(stored)) if stored.preserves_orientation() => {
            super::face_motion::move_face_motion(stored.transform.as_ref())
        }
        _ => None,
    }
}

/// What the motion of the group of `operand` shows about `face`.
fn group_face(
    face: i64,
    operand: &cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
    operand_groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
) -> GroupFace {
    let (Some(members), Some(motion), Some(output)) = (
        transition_group_members(operand, transition.scope, operand_groups),
        scope_face_motion(transition.scope),
        transition
            .held
            .topology(transition.history, transition.state),
    ) else {
        return GroupFace::Undecided;
    };
    super::face_motion::binding::group_face(
        face,
        &members,
        &motion,
        transition.history,
        (transition.state, transition.previous),
        (transition.topology, output),
    )
}

/// Select the face with every name for a member of a `MoveFace`, `OffsetFaces`
/// or `Shell` group that no other reading resolves, else the face that the names
/// of its negative Design references bind. The member stays open where the
/// transitions state the faces of the group, leave its face unchanged, or show
/// that its face is in no selection of the group. A face of negative references
/// also needs the motion of the group to show it.
fn bind_every_name_face<'a>(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    transition: &FaceOperandTransition<'a>,
    operand_groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
    caches: &mut FaceOperandCaches<'a>,
    withdrawals: &mut super::fallback_face::Withdrawals,
) {
    if !operand.resolved_face_slots.is_empty()
        || !super::face_recipe::operation_binds(&transition.scope.kind())
    {
        return;
    }
    let recipe_index = caches.face_recipes.get(
        transition.topology,
        super::face_recipe::FaceRecipeIndex::new,
    );
    let named = recipe_index
        .resolve_every_name(operand)
        .map(|face| (face, RecipeReading::EveryName))
        .or_else(|| {
            if scope_face_motion(transition.scope).is_none()
                || operand
                    .recipe_references
                    .iter()
                    .all(|reference| reference.design_reference >= 0)
                || transition_group_faces(operand, transition, operand_groups).is_some()
            {
                return None;
            }
            earlier_feature_face(operand, recipe_index, &mut withdrawals.losses)
                .map(|face| (face, RecipeReading::EarlierFeatures))
        });
    let Some((face, reading)) = named else {
        return;
    };
    let unchanged = super::face_boundaries::leaves_face_unchanged(
        (
            transition.history,
            transition.state,
            transition.previous.state_id,
        ),
        transition.topology,
        &mut caches.topology_queries,
        face,
    );
    let admitted = || match group_face(face, operand, transition, operand_groups) {
        GroupFace::Shown => true,
        GroupFace::Undecided => reading == RecipeReading::EveryName,
        GroupFace::Excluded => false,
    };
    if !unchanged
        && transition_group_faces(operand, transition, operand_groups).is_none()
        && admitted()
    {
        select_recipe_face(operand, face, reading, withdrawals);
    }
}

pub(super) struct FaceOperandTransition<'a> {
    pub(super) scope: &'a cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    pub(super) history: &'a AsmHistory,
    pub(super) state: &'a AsmDeltaState,
    pub(super) previous: &'a AsmDeltaState,
    pub(super) topology: &'a AsmHistoricalTopology,
    pub(super) held: &'a cadmpeg_f3d_native::history_records::HeldTopologies<'a>,
}

#[derive(Default)]
pub(super) struct FaceOperandCaches<'a> {
    pub(super) topology_queries: TopologyQueryCache<'a>,
    pub(super) recipe_topologies: RecipeTopologyCache<'a>,
    pub(super) face_recipes:
        SnapshotCache<'a, AsmHistoricalTopology, super::face_recipe::FaceRecipeIndex>,
    pick_tags: SnapshotCache<'a, AsmHistoricalTopology, super::pick_tags::PickTagIndex>,
}

pub(super) fn bind_historical_face_operand_candidates<'a>(
    operand: &mut cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    transition: &FaceOperandTransition<'a>,
    operand_groups: &[cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup],
    recipe_record_indices: &cadmpeg_f3d_native::history_records::fast_map::FastMap<&str, i32>,
    caches: &mut FaceOperandCaches<'a>,
    withdrawals: &mut super::fallback_face::Withdrawals,
) -> Result<(), cadmpeg_core::CodecError> {
    let &FaceOperandTransition {
        scope,
        history,
        state,
        previous,
        topology,
        held,
    } = transition;
    let previous_state_id = previous.state_id;
    let deleted_cell = std::cell::OnceCell::new();
    let deletions = || {
        deleted_cell
            .get_or_init(|| face_deletions_across_state_chain(history, state, previous_state_id))
            .as_ref()
    };
    let FaceOperandCaches {
        topology_queries,
        recipe_topologies,
        face_recipes,
        ..
    } = caches;
    let stream = cadmpeg_f3d_native::ids::native_stream(&operand.id);
    let group_record = operand.group_record_index();
    let matching = std::cell::OnceCell::new();
    let matching_groups = || {
        matching
            .get_or_init(|| {
                operand_groups
                    .iter()
                    .filter(|group| {
                        cadmpeg_f3d_native::ids::native_stream(&group.id) == stream
                            && group.scope_record_index == scope.record_index
                            && Some(group.record_index) == group_record
                    })
                    .collect::<Vec<_>>()
            })
            .iter()
            .copied()
    };
    let feature_family = crate::design::design_feature_family(&scope.kind());
    let (extrude_face_role, selected_start_group) =
        if feature_family == Some(crate::design::DesignFeatureFamily::Extrude) {
            let mut extrude_face_groups = matching_groups().filter(|group| {
                group.extrude_face_role().is_some()
                    && operand
                        .group_member_ordinal()
                        .and_then(|ordinal| usize::try_from(ordinal).ok())
                        .and_then(|ordinal| group.members().get(ordinal))
                        .is_some_and(|member| member.value == operand.record_index())
            });
            extrude_face_groups
                .next()
                .filter(|_| extrude_face_groups.next().is_none())
                .map_or((None, false), |group| {
                    (
                        group.extrude_face_role(),
                        group.role() == DesignOperandRole::ROLE_0X5,
                    )
                })
        } else {
            (None, false)
        };
    let has_extrude_face_group = extrude_face_role.is_some();
    let alternate_start_face = if selected_start_group
        && extrude_face_role
            == Some(cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole::Start)
        && operand.recipe_kind == cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
    {
        recipe_record_indices
            .get(operand.recipe_id.as_str())
            .and_then(|record_index| {
                recipe_topologies.get(topology).unique_alternate_face(
                    &operand.recipe_references,
                    *record_index,
                    &operand.alternate_selector_candidate_faces,
                    historical_brep_source(&history.id),
                )
            })
    } else {
        None
    };
    for reference in &mut operand.recipe_references {
        bind_historical_recipe_reference_candidates(reference, topology, recipe_topologies)?;
    }
    let reads_index = super::face_recipe::FaceRecipeIndex::reads(operand);
    let mut recipe_face = None;
    let mut reading = RecipeReading::Unique;
    if reads_index {
        let recipe_index = face_recipes.get(topology, super::face_recipe::FaceRecipeIndex::new);
        match recipe_index.resolve_complete(
            operand,
            &cadmpeg_core::decode::WorkBudget::new(super::face_recipe::MAX_FACE_RECIPE_MATCH_WORK),
        ) {
            Ok(face) => recipe_face = face,
            Err(cadmpeg_core::decode::BudgetExhausted) => {
                withdrawals
                    .losses
                    .push(super::face_recipe::boundary_search_exhausted(&operand.id));
            }
        }
        if let Some(bound) = recipe_face.filter(|_| {
            feature_family == Some(crate::design::DesignFeatureFamily::Extrude)
                && is_profile_operand(operand, scope, operand_groups)
        }) {
            if let Some(own) =
                profile_own_face(operand, bound, transition, recipe_index, withdrawals)
            {
                recipe_face = Some(own);
                reading = RecipeReading::OwnName;
            }
        }
        if recipe_face.is_none()
            && feature_family == Some(crate::design::DesignFeatureFamily::Extrude)
            && is_profile_operand(operand, scope, operand_groups)
        {
            recipe_face = recipe_index.resolve_prior_feature(operand);
            reading = RecipeReading::PriorFeature;
        }
        if recipe_face.is_none() && has_extrude_face_group {
            recipe_face = stale_reference_face(operand, topology, recipe_index)?;
            reading = RecipeReading::StaleReference;
        }
        if recipe_face.is_none() && !super::face_recipe::operation_binds(&scope.kind()) {
            recipe_face = recipe_index.resolve_every_name(operand).filter(|face| {
                scope.kind()
                    != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::SurfaceDeleteFace
                    || deletions().is_none_or(|deleted| deleted.contains(face))
            });
            reading = RecipeReading::EveryName;
        }
        if recipe_face.is_none()
            && scope.kind()
                == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::DeleteFace
        {
            // The operation deletes the face, where a complete transition
            // interval shows its deletions.
            recipe_face = earlier_feature_face(operand, recipe_index, &mut withdrawals.losses)
                .filter(|face| deletions().is_none_or(|deleted| deleted.contains(face)));
            reading = RecipeReading::EarlierFeatures;
        }
        if recipe_face.is_none()
            && feature_family == Some(crate::design::DesignFeatureFamily::Extrude)
            && is_profile_operand(operand, scope, operand_groups)
        {
            let recipe_index = face_recipes.get(topology, super::face_recipe::FaceRecipeIndex::new);
            match feature_side_face(operand, topology, recipe_topologies, recipe_index)? {
                Ok(face) => {
                    recipe_face = face;
                    reading = RecipeReading::FeatureSide;
                }
                Err(cadmpeg_core::decode::BudgetExhausted) => {
                    withdrawals.losses.push(super::deleted_named_face::search_exhausted(
                        &operand.id,
                        "assigning counted face nodes to the faces of the feature its prefix operands name",
                    ));
                }
            }
        }
    }
    let deletes_faces =
        scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::DeleteFace;
    let member_name = if reads_index && recipe_face.is_none() && deletes_faces {
        let recipe_index = face_recipes.get(topology, super::face_recipe::FaceRecipeIndex::new);
        own_name_face(operand, topology, recipe_index, withdrawals)
    } else {
        None
    };
    let is_drafted_face = scope.kind()
        == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Draft
        && exact_face_selection_group(operand, scope, operand_groups).is_some();
    // The members of a full-round Fillet are center faces.
    let is_treated_face = matches!(
        feature_family,
        Some(
            crate::design::DesignFeatureFamily::Fillet
                | crate::design::DesignFeatureFamily::Chamfer
        )
    ) && scope.full_rounds().is_none();
    let own_face = if reads_index && recipe_face.is_none() && deletes_faces {
        deleted_name_face(operand, transition, member_name, withdrawals)
            .map(|face| (face, FaceNames::FirstOperand))
    } else if reads_index && recipe_face.is_none() && has_extrude_face_group {
        let recipe_index = face_recipes.get(topology, super::face_recipe::FaceRecipeIndex::new);
        if recipe_index.resolve_loop(operand).is_some() {
            None
        } else {
            own_name_face(operand, topology, recipe_index, withdrawals)
                .map(|face| (face, FaceNames::FirstOperand))
                .or_else(|| {
                    earlier_feature_face(operand, recipe_index, &mut withdrawals.losses)
                        .map(|face| (face, FaceNames::EarlierFeatures))
                })
        }
    } else if reads_index && recipe_face.is_none() && is_drafted_face {
        let recipe_index = face_recipes.get(topology, super::face_recipe::FaceRecipeIndex::new);
        drafted_name_face(operand, transition, recipe_index, withdrawals)
    } else if reads_index && recipe_face.is_none() && is_treated_face {
        let recipe_index = face_recipes.get(topology, super::face_recipe::FaceRecipeIndex::new);
        treated_name_face(operand, transition, recipe_index, withdrawals)
    } else {
        None
    };
    if scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::DeleteFace {
        if let Some(face) = recipe_face {
            let deleted = deletions();
            if deleted.is_none_or(|deleted| deleted.contains(&face)) {
                select_recipe_face(operand, face, reading, withdrawals);
            } else {
                let recipe_index =
                    face_recipes.get(topology, super::face_recipe::FaceRecipeIndex::new);
                let named = own_name_face(operand, topology, recipe_index, withdrawals)
                    .filter(|own| deleted.is_some_and(|faces| faces.contains(own)));
                if let Some(named) = named {
                    select_own_face(operand, named, withdrawals);
                } else {
                    withdrawals.kept_readings.insert(operand.id.clone());
                }
            }
            keep_deleted_face(operand, deleted, withdrawals);
            return Ok(());
        }
    }
    let mut plain_faces = Vec::new();
    if let Some(recipe_record_index) = recipe_record_indices.get(operand.recipe_id.as_str()) {
        let design_reference = i64::from(*recipe_record_index);
        plain_faces = historical_recipe_faces(
            design_reference,
            topology,
            recipe_topologies,
            ReferenceJoin::Plain,
        )?;
        operand.candidate_faces = historical_recipe_faces(
            design_reference,
            topology,
            recipe_topologies,
            ReferenceJoin::Named(&operand.recipe_references),
        )?;
        operand.unreferenced_candidate_faces = (operand.candidate_faces.iter().filter(|face| {
            !operand
                .recipe_references
                .iter()
                .flat_map(|reference| &reference.candidate_faces)
                .any(|candidate| candidate == *face)
        }))
        .cloned()
        .collect::<Vec<_>>();
        operand.alternate_selector_candidate_faces.clear();
    }
    let records_shell_bindings = feature_family == Some(crate::design::DesignFeatureFamily::Shell);
    let Some(changed_faces) = face_changes_across_state_chain(history, state, previous_state_id)
    else {
        if let Some(face) = recipe_face {
            select_recipe_face(operand, face, reading, withdrawals);
        } else if let Some(own) = own_face {
            select_named_face(operand, own, withdrawals);
        }
        if scope.kind()
            == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::SurfaceDeleteFace
        {
            select_removed_face(operand, None, withdrawals);
        }
        if (has_extrude_face_group || records_shell_bindings) && reads_index {
            record_recipe_face_bindings(operand, topology, face_recipes);
        }
        return Ok(());
    };
    let direct_face_candidates =
        if let Some(record_index) = recipe_record_indices.get(operand.recipe_id.as_str()) {
            direct_face_recipe_candidates(
                operand.recipe_kind,
                &operand.recipe_references,
                *record_index,
            )
        } else {
            None
        };
    let thread_face_candidates = if feature_family
        == Some(crate::design::DesignFeatureFamily::Thread)
        && exact_face_selection_group(operand, scope, operand_groups).is_some()
    {
        operand
            .recipe_references
            .first()
            .and_then(|reference| {
                let candidates = effective_faces(reference);
                (!candidates.is_empty()).then_some(candidates)
            })
            .map(<[cadmpeg_ir::ids::FaceId]>::to_vec)
    } else {
        None
    };
    let nested_split_face_candidates = if scope.kind()
        == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::SplitFace
        && exact_face_selection_group(operand, scope, operand_groups).is_some()
    {
        crate::design::face_resolve::nested_bounded_face_history_candidates(operand)
    } else {
        None
    };
    let grouped_reference_face_candidates = (!matches!(
        feature_family,
        Some(
            crate::design::DesignFeatureFamily::Thread | crate::design::DesignFeatureFamily::Split
        )
    ))
    .then(|| grouped_reference_face_candidate(operand, topology, &changed_faces))
    .flatten()
    .map(|face| vec![face]);
    let legacy_face_candidates = (|| {
        if feature_family != Some(crate::design::DesignFeatureFamily::Extrude) {
            return None;
        }
        let mut groups = matching_groups().filter(|group| {
            group.extrude_role().is_some_and(|role| {
                matches!(
                    role,
                    cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeOperandRole::Faces(_)
                )
            }) && group.extrude_face_role().is_some()
        });
        groups.next()?;
        if groups.next().is_some() {
            return None;
        }
        let recipe_record_index = recipe_record_indices.get(operand.recipe_id.as_str())?;
        crate::design::face_resolve::legacy_face_recipe_reference_candidates(
            operand,
            *recipe_record_index,
        )
    })();
    let fallback_candidates;
    let history_candidates = if let Some(candidates) = direct_face_candidates
        .as_deref()
        .or(thread_face_candidates.as_deref())
        .or(nested_split_face_candidates.as_deref())
        .or(grouped_reference_face_candidates.as_deref())
    {
        candidates
    } else {
        let mut candidates =
            crate::design::face_resolve::historical_face_operand_candidates(operand);
        if recipe_face.is_none()
            && operand.recipe_kind
                != cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::Face
            && candidates.iter().any(|face| plain_faces.contains(face))
        {
            candidates.retain(|face| plain_faces.contains(face));
        }
        fallback_candidates = candidates;
        &fallback_candidates
    };
    operand.preceding_candidate_faces =
        super::selection::faces_in_topology(history_candidates, topology);
    operand.changed_candidate_faces = (operand.preceding_candidate_faces.iter().filter(|face| {
        stable_ref(face.as_str()).is_some_and(|slot| changed_faces.contains(&slot))
    }))
    .cloned()
    .collect::<Vec<_>>();
    let support_candidates = if feature_family == Some(crate::design::DesignFeatureFamily::Extrude)
        && operand.recipe_kind
            == cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
    {
        face_operand_support_candidates(
            history_candidates,
            operand.recipe_references.first(),
            recipe_record_indices
                .get(operand.recipe_id.as_str())
                .copied(),
        )
    } else {
        std::borrow::Cow::Borrowed(history_candidates)
    };
    operand.historical_support_contexts = super::face_support::historical_face_support_contexts(
        &support_candidates,
        history,
        topology,
        &changed_faces,
        topology_queries,
    );
    if matches!(
        feature_family,
        Some(
            crate::design::DesignFeatureFamily::Fillet
                | crate::design::DesignFeatureFamily::Chamfer
        )
    ) && operand.recipe_kind
        == cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
    {
        if let Some(reference) = operand.recipe_references.first() {
            operand.first_reference_support_contexts =
                super::face_support::historical_face_support_contexts(
                    &reference.candidate_faces,
                    history,
                    topology,
                    &changed_faces,
                    topology_queries,
                );
        }
    }
    if feature_family == Some(crate::design::DesignFeatureFamily::Chamfer)
        && operand.recipe_kind
            == cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
    {
        let continuities = super::edge_continuity::support_boundary_edge_continuities(
            operand
                .first_reference_support_contexts
                .iter()
                .chain(&operand.historical_support_contexts),
            topology,
            topology_queries,
        )?;
        operand.tangent_boundary_edge_slots = continuities.tangent;
        operand.undetermined_continuity_edge_slots = continuities.undetermined;
    }
    if direct_face_candidates.is_some() {
        operand.resolved_face_slots = operand
            .preceding_candidate_faces
            .iter()
            .filter_map(|face| stable_ref(face.as_str()))
            .collect::<Vec<_>>();
        if scope.kind()
            == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::DeleteFace
        {
            let deleted = deletions();
            let names_faces = !operand.resolved_face_slots.is_empty();
            keep_deleted_candidates(operand, deleted, withdrawals);
            if names_faces && operand.resolved_face_slots.is_empty() {
                withdrawals.kept_readings.insert(operand.id.clone());
            }
        } else if scope.kind()
            == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::OffsetFaces
        {
            keep_changed_candidates(
                operand,
                transition,
                operand_groups,
                &changed_faces,
                withdrawals,
            );
        } else if is_mirror_plane(operand, scope) {
            keep_repeated_names(operand, topology, withdrawals);
        } else if feature_family == Some(crate::design::DesignFeatureFamily::Split) {
            let names = keep_repeated_names(operand, topology, withdrawals);
            withdrawals.losses.extend(split_tool_names_note(
                &operand.id,
                &operand.resolved_face_slots,
                &names,
            ));
        }
        return Ok(());
    }
    let preserves_stable_face_set = feature_family
            == Some(crate::design::DesignFeatureFamily::Shell)
            || operand
                .group_record_index()
                .is_some_and(|_| {
let mut groups=matching_groups();
                    let Some(group) = groups.next() else {
                        return false;
                    };
                    groups.next().is_none()
                        && group.extrude_face_role()
                            == Some(cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole::Termination)
                });
    operand.resolved_face_slots = match &scope.payload() {
        cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::OffsetFaces(Some(_)) => {
            let direct = resolve_direct_face_recipe_clauses(
                &operand.recipe_references,
                topology,
                &changed_faces,
            );
            if direct.is_empty() {
                crate::design::face_resolve::resolve_face_operand_history_candidates(operand)
                    .into_iter()
                    .collect()
            } else {
                direct
            }
        }
        cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::DeleteFace => {
            crate::design::face_resolve::resolve_surface_delete_face_history_set(operand)
                .or_else(|| {
                    crate::design::face_resolve::resolve_bounded_face_history_candidates(operand)
                        .filter(|slots| {
                            !slots.is_empty()
                                && slots.iter().all(|slot| changed_faces.contains(slot))
                        })
                })
                .unwrap_or_default()
        }
        _ => {
            let direct =
                crate::design::face_resolve::resolve_face_operand_history_candidates(operand);
            if let Some(direct) = direct {
                vec![direct]
            } else if scope.kind()
                == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::SurfaceDeleteFace
            {
                crate::design::face_resolve::resolve_surface_delete_face_history_set(operand)
                    .unwrap_or_default()
            } else if preserves_stable_face_set {
                if let Some(stable) =
                    crate::design::face_resolve::resolve_stable_bounded_face_history_set(operand)
                {
                    stable
                } else {
                    crate::design::face_resolve::resolve_bounded_face_history_candidates(operand)
                        .unwrap_or_default()
                }
            } else if let Some(bounded) =
                crate::design::face_resolve::resolve_bounded_face_history_candidates(operand)
            {
                bounded
            } else {
                let pattern = if feature_family
                    == Some(crate::design::DesignFeatureFamily::CircularPattern)
                    && operand.group_record_index().is_some()
                {
                    if let Some(result) = history.topology(state) {
                        resolve_pattern_face_by_surface_radius(
                            crate::design::face_resolve::face_operand_candidates(operand),
                            topology,
                            &result,
                            &changed_faces,
                        )
                    } else {
                        None
                    }
                } else {
                    None
                };
                pattern.into_iter().collect()
            }
        }
    };
    let fallback_slots = operand.resolved_face_slots.clone();
    if let Some(candidates) = &thread_face_candidates {
        let mut resized = None;
        operand.resolved_face_slots =
            crate::design::face_resolve::resolve_face_operand_history_candidate_from(
                operand, candidates,
            )
            .or_else(|| {
                let (face, above_major) = resolve_thread_face_by_transition(
                    scope,
                    candidates,
                    history,
                    topology,
                    &changed_faces,
                )?;
                resized = above_major.then_some(face);
                Some(face)
            })
            .into_iter()
            .collect();
        if let Some(face) = resized {
            withdrawals
                .losses
                .push(thread_face_above_major_note(&operand.id, face));
        }
    }
    if let Some(candidates) = &grouped_reference_face_candidates {
        operand.resolved_face_slots =
            crate::design::face_resolve::resolve_face_operand_history_candidate_from(
                operand, candidates,
            )
            .into_iter()
            .collect();
    }
    if feature_family == Some(crate::design::DesignFeatureFamily::Split) {
        operand.resolved_face_slots = resolve_split_tool_face(operand, topology)
            .into_iter()
            .collect();
        if operand.resolved_face_slots.is_empty() {
            super::split_tool::bind_tool_faces(operand, transition, withdrawals);
        }
    }
    if feature_family == Some(crate::design::DesignFeatureFamily::Loft)
        && operand.recipe_kind
            == cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
        && state
            .transition
            .as_ref()
            .is_some_and(|transition| transition.previous_state_id == Some(previous_state_id))
    {
        if let Some((result, transition)) =
            held.topology(history, state).zip(state.transition.as_ref())
        {
            if let Some(face) = resolve_bounded_face_recipe_target(
                operand,
                topology,
                result,
                &transition.topology.bodies.inserted,
                topology_queries,
            )? {
                operand.resolved_face_slots = vec![face];
            }
        }
    }
    if recipe_face.is_none()
        && feature_family == Some(crate::design::DesignFeatureFamily::Extrude)
        && operand.recipe_kind
            == cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
        && grouped_reference_face_candidates.is_none()
        && operand.alternate_selector_candidate_faces.is_empty()
        && operand.resolved_face_slots == fallback_slots
    {
        super::fallback_face::check_fallback_faces(
            operand,
            topology,
            topology_queries,
            withdrawals,
        );
    }
    if recipe_face.is_none()
        && own_face.is_none()
        && (feature_family == Some(crate::design::DesignFeatureFamily::Extrude) || is_drafted_face)
        && grouped_reference_face_candidates.is_none()
        && operand.alternate_selector_candidate_faces.is_empty()
        && operand.resolved_face_slots == fallback_slots
    {
        super::fallback_face::withdraw_unnamed_face(operand, topology, withdrawals);
    }
    if is_treated_face && recipe_face.is_none() && own_face.is_none() {
        super::fallback_face::withdraw_neighbor_faces(operand, &changed_faces, withdrawals);
    }
    if recipe_face.is_none()
        && own_face.is_none()
        && operand.recipe_kind
            == cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
        && grouped_reference_face_candidates.is_none()
        && operand.alternate_selector_candidate_faces.is_empty()
        && operand.resolved_face_slots == fallback_slots
        && names_replace_candidates(
            &scope.kind(),
            is_profile_operand(operand, scope, operand_groups),
        )
        && super::face_recipe::own_name::contradicts_resolved_faces(operand, topology)
    {
        // The plane of a drafted face turns, and no named face does.
        let named = if feature_family == Some(crate::design::DesignFeatureFamily::Draft) {
            None
        } else {
            let recipe_index = face_recipes.get(topology, super::face_recipe::FaceRecipeIndex::new);
            face_of_own_names(operand, topology, recipe_index, withdrawals)
        };
        super::fallback_face::replace_contradicted_faces(operand, named, withdrawals);
    }
    if recipe_face.is_none()
        && operand.resolved_face_slots.is_empty()
        && !withdrawals.withdrew(operand)
        && operand.recipe_kind
            == cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
        && matches!(
            feature_family,
            Some(
                crate::design::DesignFeatureFamily::SurfaceOffset
                    | crate::design::DesignFeatureFamily::Thicken
            )
        )
    {
        let recipe_index = face_recipes.get(topology, super::face_recipe::FaceRecipeIndex::new);
        if let Some(face) = face_of_own_names(operand, topology, recipe_index, withdrawals) {
            select_own_face(operand, face, withdrawals);
        }
    }
    if operand.resolved_face_slots.is_empty()
        && scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Draft
    {
        if let Some(result) = history.topology(state) {
            let withdrawn = withdrawals.faces.get(&operand.id);
            if let Some(face) = resolve_draft_face_by_surface_transition(
                operand,
                topology,
                &result,
                withdrawn.map_or(&[], Vec::as_slice),
            ) {
                operand.resolved_face_slots = vec![face];
            }
        }
        withdrawals.losses.extend(super::draft_neutral::bind(
            operand,
            transition,
            operand_groups,
        ));
    }
    if operand.resolved_face_slots.is_empty() {
        if let Some(candidates) = legacy_face_candidates {
            match select_legacy_extrude_face_candidate(
                candidates,
                topology,
                &changed_faces,
                historical_brep_source(&history.id),
            ) {
                Some(LegacyFaceResolution::Historical(slot))
                    if withdrawals.admits(operand, &[slot], topology, topology_queries) =>
                {
                    operand.resolved_face_slots = vec![slot];
                }
                Some(LegacyFaceResolution::Active(face)) if !withdrawals.withdrew(operand) => {
                    operand.resolved_active_face = Some(face);
                }
                Some(LegacyFaceResolution::Historical(slot)) => withdrawals.refuse(
                    ("Extrude face operand", &operand.id),
                    &format!("face {slot}"),
                    "legacy start and termination rule",
                ),
                Some(LegacyFaceResolution::Active(face)) => withdrawals.refuse(
                    ("Extrude face operand", &operand.id),
                    &format!("active face {}", face.as_str()),
                    "legacy start and termination rule",
                ),
                None => {}
            }
        }
    }
    if let Some(face) = recipe_face {
        select_recipe_face(operand, face, reading, withdrawals);
    } else if let Some(own) = own_face.filter(|(face, _)| {
        operand.resolved_face_slots != [*face]
            && !(is_treated_face
                && super::face_recipe::own_name::own_operand_names(operand, |slot| {
                    operand.resolved_face_slots.contains(&slot)
                }))
    }) {
        select_named_face(operand, own, withdrawals);
    }
    if scope.kind()
        == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::SurfaceDeleteFace
    {
        select_removed_face(operand, deletions(), withdrawals);
    }
    if scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::DeleteFace {
        let deleted = deletions();
        keep_deleted_face(operand, deleted, withdrawals);
        if let Some(deleted) = deleted.filter(|_| operand.resolved_face_slots.is_empty()) {
            record_unselected_member(
                operand,
                member_name,
                topology,
                &changed_faces,
                deleted,
                withdrawals,
            );
        }
    }
    if feature_family == Some(crate::design::DesignFeatureFamily::Extrude)
        && operand.resolved_face_slots.is_empty()
        && operand.resolved_active_face.is_none()
        && has_extrude_face_group
        && reads_index
    {
        if let Some(face) = face_recipes
            .get(topology, super::face_recipe::FaceRecipeIndex::new)
            .resolve_loop(operand)
        {
            operand.resolved_face_slots = vec![face];
        }
    }
    let alternate_start_face = alternate_start_face.filter(|face| {
        operand.resolved_face_slots.is_empty()
            && operand.resolved_active_face.is_none()
            && withdrawals.admits(
                operand,
                std::slice::from_ref(face),
                topology,
                topology_queries,
            )
    });
    let alternate_start_face = alternate_start_face.or_else(|| {
        let mut fallback_slots = operand
            .preceding_candidate_faces
            .iter()
            .filter_map(|face| stable_ref(face.as_str()))
            .collect::<Vec<_>>();
        let standing = fallback_slots.clone();
        fallback_slots.extend(withdrawals.faces.get(&operand.id).into_iter().flatten());
        if extrude_face_role
            != Some(cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole::Start)
            || operand.resolved_active_face.is_some()
            || !(operand.resolved_face_slots.is_empty() || operand.resolved_face_slots == standing)
        {
            return None;
        }
        let face = super::edge_bounded_face::unique_edge_bounded_face(
            operand,
            &fallback_slots,
            topology,
            topology_queries,
        )?;
        if !withdrawals.admits(
            operand,
            std::slice::from_ref(&face),
            topology,
            topology_queries,
        ) {
            return None;
        }
        if !operand.resolved_face_slots.is_empty() && operand.resolved_face_slots != [face] {
            withdrawals.losses.push(
                crate::loss::F3dLossCode::FeatureFaceOperandFallbackReplacedByRecipeEdge.note(format!(
                    "Extrude face operand {} drops standing fallback face slots {:?} and selects recipe-edge face slot {face}, assuming the named edges bound the selected face.",
                    operand.id, operand.resolved_face_slots
                )).about(&operand.id),
            );
        }
        Some(face)
    });
    if let Some(face) = alternate_start_face {
        let selected = vec![historical_face_id(face)?];
        operand.preceding_candidate_faces.clone_from(&selected);
        operand.changed_candidate_faces = if changed_faces.contains(&face) {
            selected.clone()
        } else {
            Vec::new()
        };
        operand.historical_support_contexts = super::face_support::historical_face_support_contexts(
            &selected,
            history,
            topology,
            &changed_faces,
            topology_queries,
        );
        operand.alternate_selector_candidate_faces = selected;
        operand.resolved_face_slots = vec![face];
    }

    if extrude_face_role
        == Some(
            cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole::Start,
        )
    {
        if let Some(face) = crate::design::face_resolve::extrude_start_prefix_face(operand)
            .filter(|face| withdrawals.admits(operand, &[*face], topology, topology_queries))
        {
            operand.resolved_face_slots = vec![face];
            operand.resolved_active_face = None;
            OwnNameFace::settle(&mut withdrawals.own_names, &operand.id);
        }
    }

    if extrude_face_role
        == Some(cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole::Termination)
        && operand.resolved_face_slots.is_empty()
        && operand.resolved_active_face.is_none()
    {
        if let Some(face) =
            crate::design::face_resolve::extrude_termination_changed_support(operand)
                .filter(|face| withdrawals.admits(operand, &[*face], topology, topology_queries))
        {
            operand.resolved_face_slots = vec![face];
            withdrawals
                .losses
                .push(changed_support_note(&operand.id, face));
        }
    }

    if (has_extrude_face_group || records_shell_bindings) && reads_index {
        record_recipe_face_bindings(operand, topology, face_recipes);
    }

    Ok(())
}

#[cfg(test)]
mod tests;
