// SPDX-License-Identifier: Apache-2.0
//! Simple face recipes of features whose transition shows the selected face.

use super::super::{
    bind_historical_face_operand_candidates, FaceOperandCaches, FaceOperandTransition,
};
use crate::history::fallback_face::Withdrawals;
use crate::history_records::{AsmEntityVersion, AsmHistoricalPersistentSubentityTag};
use crate::loss::F3dLossCode;
use crate::records::dimensions::DesignRecipeReference;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::recipes::ConstructionRecipeKind;
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use crate::test_support::history::{
    delta_state, face_operand_21, history, tetrahedron_topology, unlocated_recipe_reference,
};
use cadmpeg_ir::report::loss::LossKind;

/// The Design reference that faces 100, 101 and 103 share. It is also the
/// record index of the recipe.
const SHARED: i32 = 7;

/// The faces that a simple face recipe of a feature of `kind` selects when the
/// operation deletes `deleted` and changes face 101. The one operand of the
/// recipe carries the shared name, and the own name of `own`.
fn simple_recipe_faces(
    kind: DesignFeatureKind,
    deleted: i64,
    own: Option<i64>,
) -> (Vec<i64>, Vec<LossKind>) {
    let tag = |face: i64, token: String, reference: i64| AsmHistoricalPersistentSubentityTag {
        entity_kind: AsmHistoricalEntityKind::Face,
        entity_ref: face,
        selector: 1,
        token,
        token_integer: 0,
        design_references: vec![reference],
        ordinal: 0,
    };
    let mut previous = tetrahedron_topology();
    for face in 100..104 {
        previous
            .persistent_subentity_tags
            .push(tag(face, format!("own{face}"), 3));
        if face != 102 {
            previous.persistent_subentity_tags.push(tag(
                face,
                "shared".to_owned(),
                i64::from(SHARED),
            ));
        }
    }
    let mut result = previous.clone();
    result.faces.retain(|face| *face != deleted);
    result.face_loops.retain(|row| row.owner_ref != deleted);
    result
        .loop_coedges
        .retain(|row| row.owner_ref != deleted + 100);
    result
        .coedge_topology
        .retain(|row| row.owner_loop != deleted + 100);
    result
        .persistent_subentity_tags
        .retain(|tag| tag.entity_ref != deleted);
    let state = |state_id: i64| {
        delta_state(
            format!("f3d:test:state#{state_id}"),
            "f3d:test:history#1",
            state_id,
        )
    };
    let versions = |record_ref| {
        vec![AsmEntityVersion {
            entity_ref: 101,
            record_ref,
        }]
    };
    let history = history(
        "f3d:test:history#1".into(),
        0,
        None,
        false,
        vec![
            (state(2), Some(result), versions(2)),
            (state(1), Some(previous.clone()), versions(1)),
        ],
    );

    let reference = |token: &str, number: i64| DesignRecipeReference {
        operand_offset: Some(1),
        ..unlocated_recipe_reference(1, token, number, &[])
    };
    let mut operand = face_operand_21(1, &[0, -1]);
    operand.recipe_kind = ConstructionRecipeKind::Face;
    operand
        .recipe_references
        .push(reference("shared", i64::from(SHARED)));
    if let Some(face) = own {
        operand
            .recipe_references
            .push(reference(&format!("own{face}"), 3));
    }
    let recipe_id = operand.recipe_id.clone();
    let scope = DesignParameterScope::empty("f3d:test:scope#10", kind, 10);
    let histories = Vec::new();
    let held = crate::history_records::HeldTopologies::new(&histories);
    let mut withdrawals = Withdrawals::default();
    bind_historical_face_operand_candidates(
        &mut operand,
        &FaceOperandTransition {
            scope: &scope,
            history: &history,
            state: &history.states()[0],
            previous: &history.states()[1],
            topology: &previous,
            held: &held,
        },
        &[super::group(0x10_0000_0000, 21, 10)],
        &std::iter::once((recipe_id.as_str(), SHARED)).collect(),
        &mut FaceOperandCaches::default(),
        &mut withdrawals,
    )
    .unwrap();
    let losses = withdrawals.losses.into_iter().map(|loss| loss.code);
    (operand.resolved_face_slots, losses.collect())
}

#[test]
fn a_delete_face_selects_the_deleted_face_that_carries_every_name() {
    let case = |deleted, own| simple_recipe_faces(DesignFeatureKind::DeleteFace, deleted, own);
    assert_eq!(case(101, Some(101)), (vec![101], vec![]));
    assert_eq!(case(100, Some(101)), (vec![], vec![]));
    assert_eq!(
        case(100, None),
        (
            vec![100],
            vec![F3dLossCode::FeatureDeleteFaceKeptCandidateDropped.kind()]
        )
    );
    assert_eq!(case(102, None), (vec![], vec![]));
}

#[test]
fn an_offset_selects_the_one_changed_face_that_carries_every_name() {
    let case = |deleted, own| simple_recipe_faces(DesignFeatureKind::OffsetFaces, deleted, own).0;
    // The deletion of face 100 also changes face 101.
    assert_eq!(case(100, Some(101)), [101]);
    assert_eq!(case(100, Some(100)), [100]);
    assert_eq!(case(102, None), [101]);
    assert!(case(100, None).is_empty());
    assert!(case(100, Some(103)).is_empty());
}

#[test]
fn another_feature_keeps_the_complete_face_set_of_the_recipe() {
    let (faces, losses) = simple_recipe_faces(DesignFeatureKind::Shell, 100, Some(101));
    assert_eq!(faces, [100, 101, 103]);
    assert!(losses.is_empty(), "{losses:?}");
}
