// SPDX-License-Identifier: Apache-2.0
//! Simple face recipes of features whose transition shows the selected face.

use super::super::{keep_changed_candidates, FaceOperandTransition};
use crate::history::fallback_face::Withdrawals;
use crate::history_records::{
    AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalPlane, AsmHistoricalTopology,
};
use crate::loss::F3dLossCode;
use crate::records::dimensions::DesignRecipeReference;
use crate::records::feature::direct_face::DesignOffsetFacesOperation;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::identity::Located;
use crate::records::recipes::ConstructionRecipeKind;
use crate::test_support::history::{
    delta_state, face_operand_21, history, unlocated_recipe_reference,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossKind;
use cadmpeg_ir::scalar::FiniteReal;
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
