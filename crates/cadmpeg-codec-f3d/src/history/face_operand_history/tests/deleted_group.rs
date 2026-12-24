// SPDX-License-Identifier: Apache-2.0
//! The deleted-face count of a `DeleteFace` group beside the recipe readings
//! of its member.

use super::own_name::change_boundary;
use super::prior_feature::{deletion_topologies, grouped_prefix};
use crate::history::binding_histories::BindingHistories;
use crate::history::face_operand_history::bind_face_operand_history_candidates;
use crate::history_records::AsmHistoricalPersistentSubentityTag;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::{face_name_tag, face_operand_21, four_face_bounded_operand};
use std::collections::HashMap;

/// The faces of the one member of a `DeleteFace` that deletes face `deleted`,
/// and the loss codes.
fn bind(
    operand: DesignFaceOperand,
    deleted: i64,
) -> (Vec<i64>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    bind_tagged(operand, deleted, &[])
}

/// [`bind`] where the preceding state also holds `tags`.
fn bind_tagged(
    operand: DesignFaceOperand,
    deleted: i64,
    tags: &[AsmHistoricalPersistentSubentityTag],
) -> (Vec<i64>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let (mut previous, result) = deletion_topologies(deleted);
    for tag in tags {
        previous.persistent_subentity_tags.push(tag.clone());
    }
    previous
        .persistent_subentity_tags
        .sort_by_key(|tag| tag.entity_ref);
    let state = |state_id, link, topology| {
        let mut state = crate::test_support::history::linked_state(state_id, link);
        state.1 = Some(topology);
        state
    };
    let history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![state(2, Some(1), result), state(1, None, previous)],
    );
    let scope = crate::test_support::history::history_scope(
        "f3d:test:scope#10",
        DesignFeatureKind::DeleteFace,
        10,
        Some(2),
        Some(1),
    );
    let mut group = super::group(0x10_0000_0000, 21, 10);
    group.scope_reference_ordinal = 0;
    let mut operands = [operand];
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_face_operand_history_candidates(
            ctx,
            &mut operands,
            std::slice::from_ref(&scope),
            std::slice::from_ref(&group),
            &[],
            BindingHistories::Shared(std::slice::from_ref(&history)),
            &HashMap::from([(scope.id.clone(), history.id.clone())]),
        )
    })
    .unwrap();
    let [operand] = operands;
    (
        operand.resolved_face_slots,
        losses.into_iter().map(|loss| loss.code).collect(),
    )
}

#[test]
fn a_member_without_a_reading_takes_the_deleted_face() {
    let operand = face_operand_21(1, &[0, -1, 3]);
    assert_eq!(
        bind(operand, 101),
        (
            vec![101],
            vec![F3dLossCode::FeatureDeleteFaceTransitionFacesAssumed.kind()]
        )
    );
}

#[test]
fn a_member_whose_complete_boundary_is_kept_takes_no_deleted_face() {
    assert_eq!(bind(four_face_bounded_operand(), 100), (vec![100], vec![]));
    assert_eq!(bind(four_face_bounded_operand(), 101), (vec![], vec![]));
}

#[test]
fn a_member_whose_own_name_is_kept_takes_no_deleted_face() {
    let operand = || {
        let mut operand = face_operand_21(1, &[0, -1, 3]);
        change_boundary(&mut operand, 103);
        operand
    };
    assert_eq!(
        bind(operand(), 100),
        (
            vec![100],
            vec![F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind()]
        )
    );
    assert_eq!(bind(operand(), 101), (vec![], vec![]));
}

/// A recipe that no node binds to a face, and whose own-face name each face of
/// `faces` carries in part.
fn named_in_part(faces: &[i64]) -> (DesignFaceOperand, Vec<AsmHistoricalPersistentSubentityTag>) {
    let mut operand = face_operand_21(1, &[0, -1, 3]);
    change_boundary(&mut operand, 103);
    for reference in &mut operand.recipe_references {
        reference.token = "gone".into();
    }
    operand.recipe_references[0].token = "own".into();
    let tags = faces
        .iter()
        .map(|face| face_name_tag(*face, "own", &[0, 7]))
        .collect();
    (operand, tags)
}

#[test]
fn a_member_whose_own_name_only_kept_faces_carry_takes_no_deleted_face() {
    for faces in [&[100][..], &[100, 102]] {
        let (operand, tags) = named_in_part(faces);
        assert_eq!(
            bind_tagged(operand, 101, &tags),
            (vec![], vec![]),
            "{faces:?}"
        );
    }
}

#[test]
fn a_member_whose_own_name_a_deleted_face_carries_too_takes_that_face() {
    let (operand, tags) = named_in_part(&[100, 101]);
    assert_eq!(
        bind_tagged(operand, 101, &tags),
        (
            vec![101],
            vec![F3dLossCode::FeatureDeleteFaceTransitionFacesAssumed.kind()]
        )
    );
}

#[test]
fn a_member_whose_grouped_references_name_a_kept_face_takes_no_deleted_face() {
    // The operation leaves face 102 unchanged.
    let mut operand = four_face_bounded_operand();
    operand.recipe_nodes.pop();
    operand.recipe_prefix_bytes = grouped_prefix(102).into();
    for reference in &mut operand.recipe_references {
        reference.design_reference = 102;
    }
    assert_eq!(bind(operand, 100), (vec![], vec![]));
}
