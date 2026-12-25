// SPDX-License-Identifier: Apache-2.0
//! The deleted-face count of a `DeleteFace` group beside the recipe readings
//! of its member.

use super::own_name::change_boundary;
use super::prior_feature::{deletion_topologies, grouped_prefix, without_face};
use crate::history::binding_histories::BindingHistories;
use crate::history::face_operand_history::bind_face_operand_history_candidates;
use crate::history_records::{
    AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalPersistentSubentityTag,
    AsmHistoricalTopology,
};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::{
    face_name_tag, face_operand_21, four_face_bounded_operand, standard_prefix_operand,
    tetrahedron_topology, two_tetrahedra_topology,
};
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
    bind_between(operand, previous, result)
}

/// [`bind`] for an operation that turns `previous` into `result`.
fn bind_between(
    operand: DesignFaceOperand,
    previous: AsmHistoricalTopology,
    result: AsmHistoricalTopology,
) -> (Vec<i64>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    bind_operation(
        DesignFeatureKind::DeleteFace,
        operand,
        (previous, result),
        &[],
    )
}

/// [`bind_between`] for an operation of `kind` that also gives each entity of
/// `updated` another record.
pub(super) fn bind_operation(
    kind: DesignFeatureKind,
    operand: DesignFaceOperand,
    (previous, result): (AsmHistoricalTopology, AsmHistoricalTopology),
    updated: &[i64],
) -> (Vec<i64>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let state = |state_id, link, topology| {
        let mut state = crate::test_support::history::linked_state(state_id, link);
        state.1 = Some(topology);
        state.2 = updated
            .iter()
            .map(|&entity_ref| AsmEntityVersion {
                entity_ref,
                record_ref: state_id,
            })
            .collect();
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
        kind,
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
pub(super) fn named_in_part(
    faces: &[i64],
) -> (DesignFaceOperand, Vec<AsmHistoricalPersistentSubentityTag>) {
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

/// Two equal bodies of faces 100 to 103 and 104 to 107. A face of the first
/// body carries the names of Design references `n` and 9, and its copy in the
/// second body carries the name of `n`. The recipe names face 100 in full, and
/// its nodes bind a unique complete boundary on the copy, face 104, alone.
fn copied_body() -> (DesignFaceOperand, AsmHistoricalTopology) {
    let mut topology = two_tetrahedra_topology();
    let names = (0..4).map(|face| face_name_tag(100 + face, "copied", &[face, 9]));
    let copies = (0..4).map(|face| face_name_tag(104 + face, "copied", &[face]));
    topology.persistent_subentity_tags = names.chain(copies).collect();
    let mut operand = standard_prefix_operand();
    operand.recipe_references = operand
        .recipe_references
        .into_iter()
        .flat_map(|mut reference| {
            reference.token = "copied".into();
            let mut second = reference.clone();
            second.design_reference = 9;
            [reference, second]
        })
        .collect();
    (operand, topology)
}

#[test]
fn a_member_whose_boundary_binds_a_kept_copy_takes_its_deleted_own_face() {
    let own_name = F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind();
    let (operand, previous) = copied_body();
    let result = without_face(&previous, 100);
    assert_eq!(
        bind_between(operand.clone(), previous.clone(), result.clone()),
        (vec![100], vec![own_name.clone()])
    );
    // Healing deletes the neighbour face 101 too.
    let healed = without_face(&result, 101);
    assert_eq!(
        bind_between(operand, previous, healed),
        (vec![100], vec![own_name])
    );
}

#[test]
fn a_member_whose_copy_and_own_face_are_kept_takes_no_deleted_face() {
    let (operand, previous) = copied_body();
    let result = without_face(&previous, 101);
    assert_eq!(bind_between(operand, previous, result), (vec![], vec![]));
}

#[test]
fn a_member_whose_boundary_binds_a_deleted_copy_keeps_that_face() {
    let (operand, previous) = copied_body();
    let result = without_face(&previous, 104);
    assert_eq!(bind_between(operand, previous, result), (vec![104], vec![]));
}

#[test]
fn a_move_selects_no_bound_face_that_it_leaves_unchanged() {
    let (operand, mut topology) = copied_body();
    topology.surfaces.push(50);
    topology.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: 104,
        carrier: 50,
    });
    for kind in [DesignFeatureKind::MoveFace, DesignFeatureKind::OffsetFaces] {
        let bind = |updated: &[i64]| {
            bind_operation(
                kind.clone(),
                operand.clone(),
                (topology.clone(), topology.clone()),
                updated,
            )
        };
        assert_eq!(bind(&[100]), (vec![], vec![]), "{kind:?}");
        // The operation changes the bound face, its edge 20 or its surface.
        for updated in [&[104][..], &[20, 100], &[50, 100]] {
            assert_eq!(bind(updated), (vec![104], vec![]), "{kind:?} {updated:?}");
        }
        // No face changes, so the state change states nothing.
        assert_eq!(bind(&[]), (vec![104], vec![]), "{kind:?}");
    }
}

/// The recipe of face 100 with the Design references `references`, and
/// `topology` with a tag under the same name on each face. The faces 104 to 107
/// of a second body carry the names of the faces 100 to 103.
pub(super) fn named_by_references(
    mut topology: AsmHistoricalTopology,
    references: [i64; 4],
) -> (DesignFaceOperand, AsmHistoricalTopology) {
    let mut operand = four_face_bounded_operand();
    for (reference, value) in operand.recipe_references.iter_mut().zip(references) {
        reference.design_reference = value;
    }
    topology.persistent_subentity_tags = topology
        .faces
        .iter()
        .map(|&face| {
            let ordinal = usize::try_from((face - 100) % 4).unwrap();
            face_name_tag(face, &format!("face{ordinal}"), &[references[ordinal]])
        })
        .collect();
    (operand, topology)
}

#[test]
fn a_member_named_by_earlier_features_takes_its_deleted_face() {
    let prior_feature = F3dLossCode::FeatureFaceRecipePriorFeatureAssumed.kind();
    for references in [[-5; 4], [-5, -6, -5, -7], [-5, 1, 2, 3], [0, -6, 2, 3]] {
        let (operand, previous) = named_by_references(tetrahedron_topology(), references);
        // Healing deletes the neighbour face 101 too.
        let result = without_face(&without_face(&previous, 100), 101);
        assert_eq!(
            bind_between(operand.clone(), previous.clone(), result),
            (vec![100], vec![prior_feature.clone()]),
            "{references:?}"
        );
        // The operation keeps face 100.
        let result = without_face(&without_face(&previous, 102), 101);
        assert_eq!(
            bind_between(operand, previous, result).0,
            Vec::<i64>::new(),
            "{references:?}"
        );
    }
}

#[test]
fn a_member_whose_earlier_feature_names_bind_two_faces_takes_none() {
    let (operand, previous) = named_by_references(two_tetrahedra_topology(), [-5; 4]);
    let result = without_face(&without_face(&previous, 100), 101);
    assert_eq!(bind_between(operand, previous, result), (vec![], vec![]));
}

#[test]
fn a_member_of_a_changed_boundary_takes_the_deleted_face_with_its_earlier_feature_name() {
    let case = |topology, deleted: [i64; 2]| {
        let (mut operand, previous) = named_by_references(topology, [-5; 4]);
        operand.recipe_prefix_bytes = standard_prefix_operand().recipe_prefix_bytes;
        operand.recipe_references[2].token = "gone".into();
        let result = without_face(&without_face(&previous, deleted[0]), deleted[1]);
        bind_between(operand, previous, result)
    };
    let own_name = F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind();
    assert_eq!(
        case(tetrahedron_topology(), [100, 101]),
        (vec![100], vec![own_name])
    );
    assert_eq!(case(tetrahedron_topology(), [101, 102]), (vec![], vec![]));
    // Face 104 carries the name too.
    assert_eq!(
        case(two_tetrahedra_topology(), [100, 101]),
        (vec![], vec![])
    );
}

#[test]
fn a_member_takes_its_named_face_instead_of_another_deleted_candidate() {
    let mut operand = face_operand_21(1, &[0, -1, 3]);
    change_boundary(&mut operand, 103);
    let (previous, result) = deletion_topologies(100);
    let result = without_face(&result, 103);
    assert_eq!(
        bind_between(operand, previous, result),
        (
            vec![100],
            vec![F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind()]
        )
    );
}

#[test]
fn a_recipe_with_the_ordinal_tag_one_binds_its_face() {
    let mut operand = four_face_bounded_operand();
    for node in &mut operand.recipe_nodes {
        // The tags after the root and the first prelude word.
        node.program[4] = 1;
        node.program[6] = 1;
        node.recipe_structure = crate::test_support::with_decode_context(|ctx| {
            crate::design::decode::operands::recipe_structure::face_recipe_structure(
                ctx,
                &node.program[3..],
            )
            .unwrap()
        });
    }
    assert_eq!(bind(operand, 100), (vec![100], vec![]));
}
