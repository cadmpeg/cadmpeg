// SPDX-License-Identifier: Apache-2.0
//! Simple face recipes of features whose transition shows the selected face.

use super::super::{
    bind_historical_face_operand_candidates, keep_changed_candidates, FaceOperandCaches,
    FaceOperandTransition,
};
use crate::history::fallback_face::Withdrawals;
use crate::history_records::{
    AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalPersistentSubentityTag,
    AsmHistoricalPlane, AsmHistoricalTopology,
};
use crate::loss::F3dLossCode;
use crate::records::dimensions::DesignRecipeReference;
use crate::records::feature::direct_face::DesignOffsetFacesOperation;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use crate::records::identity::Located;
use crate::records::recipes::ConstructionRecipeKind;
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use crate::test_support::history::{
    delta_state, face_operand_21, history, tetrahedron_topology, unlocated_recipe_reference,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossKind;
use cadmpeg_ir::scalar::FiniteReal;

/// The Design reference that faces 100, 101 and 103 share. It is also the
/// record index of the recipe.
const SHARED: i32 = 7;

/// The faces that a simple face recipe of a feature of kind `feature` selects when the
/// operation deletes `deleted` and changes face 101. The one operand of the
/// recipe carries the shared name, and the own name of `own`.
fn simple_recipe_faces<P>(
    feature: P,
    deleted: &[i64],
    own: Option<i64>,
) -> (Vec<i64>, Vec<LossKind>)
where
    P: TryInto<DesignScopePayload>,
    P::Error: std::fmt::Debug,
{
    let tag = |face: i64, token: String, reference: i64| AsmHistoricalPersistentSubentityTag {
        entity_kind: AsmHistoricalEntityKind::Face,
        entity_ref: face,
        selector: 1,
        token: token.into(),
        token_integer: 0,
        discriminator: 0,
        design_references: vec![reference].into(),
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
    for face in deleted {
        result.faces.retain(|kept| kept != face);
        result.face_loops.retain(|row| row.owner_ref != *face);
        result
            .loop_coedges
            .retain(|row| row.owner_ref != face + 100);
        result
            .coedge_topology
            .retain(|row| row.owner_loop != face + 100);
        result
            .persistent_subentity_tags
            .retain(|tag| tag.entity_ref != *face);
    }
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
        token_offset: u64::try_from(number).unwrap(),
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
    let scope = DesignParameterScope::empty("f3d:test:scope#10", feature, 10);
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
    // A member whose recipe names kept faces only stops the count of its group.
    assert_eq!(
        withdrawals.kept_readings.contains(&operand.id),
        scope.kind() == DesignFeatureKind::DeleteFace && operand.resolved_face_slots.is_empty()
    );
    let losses = withdrawals.losses.into_iter().map(|loss| loss.code);
    (operand.resolved_face_slots, losses.collect())
}

#[test]
fn a_delete_face_selects_the_deleted_faces_before_the_faces_that_carry_every_name() {
    let case =
        |deleted: &[i64], own| simple_recipe_faces(DesignFeatureKind::DeleteFace, deleted, own);
    let dropped = || vec![F3dLossCode::FeatureDeleteFaceKeptCandidateDropped.kind()];
    assert_eq!(case(&[101], Some(101)), (vec![101], vec![]));
    assert_eq!(case(&[100, 101], Some(101)), (vec![101], vec![]));
    assert_eq!(case(&[100, 101, 103], None), (vec![100, 101, 103], vec![]));
    // The names of the recipe do not exclude the kept faces.
    assert_eq!(case(&[100], None), (vec![100], dropped()));
    assert_eq!(case(&[100, 101], None), (vec![100, 101], dropped()));
    // The one face that carries every name is kept.
    assert_eq!(case(&[100], Some(101)), (vec![100], dropped()));
    assert_eq!(case(&[100, 103], Some(101)), (vec![100, 103], dropped()));
    assert_eq!(case(&[102], None), (vec![], vec![]));
}

/// f3d.md: the plane of a Mirror is that of the face that repeats every name of
/// the recipe in full, where one does.
#[test]
fn the_plane_of_a_mirror_selects_the_faces_that_repeat_every_name() {
    let case = |own| {
        let construction = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "count": 2, "count_record_index": 11, "count_offset": 0,
            "seed_group_record_index": 19, "plane_group_record_index": 20,
            "plane_selection_record_index": 21
        }))
        .unwrap();
        simple_recipe_faces(DesignScopePayload::Mirror(Some(construction)), &[], own)
    };
    assert_eq!(case(Some(101)), (vec![101], vec![]));
    assert_eq!(case(None), (vec![100, 101, 103], vec![]));
    // No face that carries the shared name repeats the second one.
    assert_eq!(case(Some(102)), (vec![100, 101, 103], vec![]));
}

#[test]
fn an_offset_selects_the_one_changed_face_that_carries_every_name() {
    let case = |own| simple_recipe_faces(DesignFeatureKind::OffsetFaces, &[100], own);
    // Each case also changes face 101.
    assert_eq!(case(Some(101)), (vec![101], vec![]));
    assert_eq!(case(Some(100)), (vec![100], vec![]));
    assert_eq!(case(Some(103)), (vec![], vec![]));
}

#[test]
fn an_offset_charges_changed_faces_that_the_names_do_not_single_out() {
    let case =
        |deleted: &[i64], own| simple_recipe_faces(DesignFeatureKind::OffsetFaces, deleted, own);
    let assumed = || vec![F3dLossCode::FeatureOffsetFacesCandidatesAssumed.kind()];
    // Two changed faces carry every name.
    assert_eq!(case(&[100], None), (vec![100, 101], assumed()));
    // No live face carries the second name.
    assert_eq!(case(&[102], Some(104)), (vec![101], assumed()));
    assert_eq!(case(&[100], Some(104)), (vec![100, 101], assumed()));
}

/// The faces that a member with the partly named `candidates` selects in an
/// `OffsetFaces` group of two members, and the losses of the member. The
/// operation changes three plane faces and moves faces 10 and 20 by its
/// distance.
fn member_of_a_moved_pair(candidates: &[i64]) -> (Vec<i64>, Vec<LossKind>) {
    let topology = |carrier: i64, heights: [f64; 3]| {
        let faces = [10, 20, 30];
        AsmHistoricalTopology {
            faces: faces.to_vec().into(),
            face_surfaces: faces
                .map(|face| AsmHistoricalCarrierBinding {
                    entity: face,
                    carrier: face + carrier,
                })
                .to_vec()
                .into(),
            surface_planes: faces
                .into_iter()
                .zip(heights)
                .map(|(face, z)| AsmHistoricalPlane {
                    surface: face + carrier,
                    origin: Point3::new(0.0, 0.0, z),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                })
                .collect::<Vec<_>>()
                .into(),
            ..AsmHistoricalTopology::default()
        }
    };
    let state = |state_id: i64| {
        delta_state(
            format!("f3d:test:state#{state_id}"),
            "f3d:test:history#1",
            state_id,
        )
    };
    let versions = |record_ref| {
        [10, 20, 30]
            .map(|entity_ref| AsmEntityVersion {
                entity_ref,
                record_ref: entity_ref + record_ref,
            })
            .to_vec()
    };
    let previous = topology(100, [0.0, 5.0, 9.0]);
    let histories = [history(
        "f3d:test:history#1".into(),
        0,
        None,
        false,
        vec![
            (
                state(2),
                Some(topology(200, [2.0, 7.0, 9.0])),
                versions(200),
            ),
            (state(1), Some(previous.clone()), versions(100)),
        ],
    )];
    let [history] = &histories;
    let mut scope =
        DesignParameterScope::empty("f3d:test:scope#10", DesignFeatureKind::OffsetFaces, 10);
    let DesignScopePayloadMut::OffsetFaces(stored) = scope.payload_mut() else {
        panic!("offset faces scope")
    };
    *stored = Some(DesignOffsetFacesOperation {
        distance: FiniteReal::new(0.2).unwrap(),
        distance_record_index: 300,
        distance_offset: 0,
    });
    let mut group = super::group(0x10_0000_0000, 21, 10);
    let mut members = group.members().to_vec();
    members.push(Located {
        value: 22,
        offset: members[0].offset + 11,
    });
    group.try_set_members(members).unwrap();
    let mut operand = face_operand_21(1, &[0, -1]);
    operand.recipe_kind = ConstructionRecipeKind::Face;
    operand.recipe_references = vec![DesignRecipeReference {
        operand_offset: Some(1),
        ..unlocated_recipe_reference(1, "lost", 3, &[])
    }];
    operand.resolved_face_slots = candidates.to_vec();
    let mut withdrawals = Withdrawals::default();
    keep_changed_candidates(
        &mut operand,
        &FaceOperandTransition {
            scope: &scope,
            history,
            state: &history.states()[0],
            previous: &history.states()[1],
            topology: &previous,
            held: &crate::history_records::HeldTopologies::new(&histories),
        },
        &[group],
        &[10, 20, 30].into_iter().collect(),
        &mut withdrawals,
    );
    let losses = withdrawals.losses.into_iter().map(|loss| loss.code);
    (operand.resolved_face_slots, losses.collect())
}

#[test]
fn a_member_of_a_larger_offset_group_selects_one_moved_face_or_is_charged() {
    let assumed = || vec![F3dLossCode::FeatureOffsetFacesCandidatesAssumed.kind()];
    assert_eq!(member_of_a_moved_pair(&[10, 30]), (vec![10], vec![]));
    assert_eq!(
        member_of_a_moved_pair(&[10, 20, 30]),
        (vec![10, 20], assumed())
    );
    assert_eq!(member_of_a_moved_pair(&[30]), (vec![30], assumed()));
}

#[test]
fn another_feature_keeps_the_complete_face_set_of_the_recipe() {
    let (faces, losses) = simple_recipe_faces(DesignFeatureKind::Shell, &[100], Some(101));
    assert_eq!(faces, [100, 101, 103]);
    assert!(losses.is_empty(), "{losses:?}");
}
