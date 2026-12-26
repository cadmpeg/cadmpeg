// SPDX-License-Identifier: Apache-2.0
use super::super::{
    bind_historical_face_operand_candidates, FaceOperandCaches, FaceOperandTransition, OwnNameFace,
};
use crate::history::fallback_face::Withdrawals;
use crate::history::full_round_center::bind_full_round_center;
use crate::loss::F3dLossCode;
use crate::test_support::history::four_face_bounded_operand;
use crate::test_support::history::tetrahedron_topology;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalPersistentSubentityTag, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
fn state(state_id: i64) -> AsmDeltaState {
    AsmDeltaState {
        version_flag: 0,
        node_index: 0,
        ..crate::test_support::history::delta_state(
            format!("f3d:test:state#{state_id}"),
            "f3d:test:history#1",
            state_id,
        )
    }
}
pub(super) fn deletion_case(
    kind: DesignFeatureKind,
    deleted: i64,
    complete: bool,
    linked: bool,
    edit: impl FnOnce(&mut DesignFaceOperand),
) -> (DesignFaceOperand, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let group = super::group(0x10_0000_0000, 21, 10);
    transition_case(kind, &group, deleted, (complete, linked), edit)
}
pub(super) fn deletion_topologies(deleted: i64) -> (AsmHistoricalTopology, AsmHistoricalTopology) {
    let mut previous = tetrahedron_topology();
    for face in 0..4 {
        previous
            .persistent_subentity_tags
            .push(AsmHistoricalPersistentSubentityTag {
                entity_kind: AsmHistoricalEntityKind::Face,
                entity_ref: 100 + face,
                selector: 1,
                token: format!("face{face}").into(),
                token_integer: 0,
                discriminator: 0,
                design_references: vec![face].into(),
                ordinal: 0,
            });
    }
    let result = without_face(&previous, deleted);
    (previous, result)
}
pub(super) fn without_face(
    topology: &AsmHistoricalTopology,
    deleted: i64,
) -> AsmHistoricalTopology {
    let mut result = topology.clone();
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
    result
}
pub(super) fn transition_case(
    kind: DesignFeatureKind,
    group: &cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup,
    deleted: i64,
    flags: (bool, bool),
    edit: impl FnOnce(&mut DesignFaceOperand),
) -> (DesignFaceOperand, Vec<cadmpeg_ir::report::loss::LossKind>) {
    transition_between(kind, group, deletion_topologies(deleted), flags, edit)
}

/// [`transition_case`] for an operation that turns `previous` into `result`.
pub(super) fn transition_between(
    kind: DesignFeatureKind,
    group: &cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup,
    states: (AsmHistoricalTopology, AsmHistoricalTopology),
    flags: (bool, bool),
    edit: impl FnOnce(&mut DesignFaceOperand),
) -> (DesignFaceOperand, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let scope = DesignParameterScope::try_empty("f3d:test:scope#10", kind, 10).unwrap();
    scope_transition(&scope, group, states, flags, edit)
}

/// [`transition_between`] for the operation of `scope`, with the center-point
/// rule of a full round after the other rules.
pub(super) fn scope_transition(
    scope: &DesignParameterScope,
    group: &cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup,
    (previous, result): (AsmHistoricalTopology, AsmHistoricalTopology),
    (complete, linked): (bool, bool),
    edit: impl FnOnce(&mut DesignFaceOperand),
) -> (DesignFaceOperand, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let mut operand = four_face_bounded_operand();
    if !complete {
        operand.recipe_nodes.pop();
        operand.recipe_references.truncate(3);
    }
    operand.candidate_faces = vec![cadmpeg_f3d_native::ids::brep_face_id(103)];
    operand.unreferenced_candidate_faces = operand.candidate_faces.clone();
    edit(&mut operand);
    let versions = |record_ref| {
        vec![cadmpeg_f3d_native::history_records::AsmEntityVersion {
            entity_ref: 101,
            record_ref,
        }]
    };
    let [earlier, current] = [1, 2].map(|state_id| {
        let mut row = state(state_id);
        row.node_index = state_id;
        row
    });
    let history = crate::test_support::history::history(
        "f3d:test:history#1".into(),
        0,
        None,
        false,
        vec![
            (current, Some(result), versions(2)),
            (earlier, Some(previous.clone()), versions(1)),
        ],
    );
    let unlinked = state(3);
    let histories = Vec::new();
    let held = cadmpeg_f3d_native::history_records::HeldTopologies::new(&histories);
    let mut withdrawals = Withdrawals::default();
    let transition = FaceOperandTransition {
        scope,
        history: &history,
        state: if linked {
            &history.states()[0]
        } else {
            &unlinked
        },
        previous: &history.states()[1],
        topology: &previous,
        held: &held,
    };
    bind_historical_face_operand_candidates(
        &mut operand,
        &transition,
        std::slice::from_ref(group),
        &cadmpeg_f3d_native::history_records::fast_map::FastMap::default(),
        &mut FaceOperandCaches::default(),
        &mut withdrawals,
    )
    .unwrap();
    withdrawals
        .losses
        .extend(bind_full_round_center(&mut operand, &transition));
    let named = OwnNameFace::charge(&withdrawals.own_names, std::slice::from_ref(&operand));
    let codes = withdrawals
        .losses
        .into_iter()
        .chain(named)
        .map(|loss| loss.code)
        .collect();
    (operand, codes)
}
#[test]
fn a_delete_face_drops_the_face_of_its_complete_boundary_that_the_operation_keeps() {
    let case = |deleted, linked| {
        deletion_case(DesignFeatureKind::DeleteFace, deleted, true, linked, |_| {})
    };
    let (operand, losses) = case(100, true);
    assert_eq!(operand.resolved_face_slots, [100]);
    assert!(losses.is_empty(), "{losses:?}");
    let (operand, losses) = case(101, true);
    assert!(operand.resolved_face_slots.is_empty());
    assert!(losses.is_empty(), "{losses:?}");
    let (operand, losses) = case(100, false);
    assert_eq!(operand.resolved_face_slots, [100]);
    assert_eq!(losses, [F3dLossCode::FeatureDeleteFaceUnconfirmed.kind()]);
}
#[test]
fn stale_positive_references_require_one_complete_token_boundary() {
    let mut topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    for (ordinal, reference) in operand.recipe_references.iter_mut().enumerate() {
        topology
            .persistent_subentity_tags
            .push(AsmHistoricalPersistentSubentityTag {
                entity_kind: AsmHistoricalEntityKind::Face,
                entity_ref: 100 + i64::try_from(ordinal).unwrap(),
                selector: 1,
                token: reference.token.as_str().into(),
                token_integer: reference.token_integer,
                discriminator: 0,
                design_references: vec![1000].into(),
                ordinal: 0,
            });
        reference.candidate_faces.clear();
    }
    let index = crate::history::face_recipe::FaceRecipeIndex::new(&topology);
    assert_eq!(
        super::super::stale_reference_face(&operand, &topology, &index).unwrap(),
        Some(100)
    );
    assert!(operand
        .recipe_references
        .iter()
        .all(|reference| reference.candidate_faces.is_empty()));
    operand.recipe_nodes.pop();
    assert_eq!(
        super::super::stale_reference_face(&operand, &topology, &index).unwrap(),
        None
    );
}
