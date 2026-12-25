// SPDX-License-Identifier: Apache-2.0
use super::super::{
    bind_historical_face_operand_candidates, FaceOperandCaches, FaceOperandTransition, OwnNameFace,
};
use crate::history::fallback_face::Withdrawals;
use crate::history_records::{
    AsmDeltaState, AsmHistoricalPersistentSubentityTag, AsmHistoricalTopology, AsmHistory,
};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::four_face_bounded_operand;
use crate::test_support::history::tetrahedron_topology;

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

#[test]
fn prior_feature_profiles_keep_the_boundary_with_a_missing_transition() {
    check_profile_binding(true, true);
}

#[test]
fn prior_feature_profiles_bind_at_each_group_ordinal() {
    check_profile_binding(false, true);
}

#[test]
fn an_incomplete_boundary_has_no_prior_feature_assumption() {
    check_profile_binding(true, false);
}

fn check_profile_binding(missing_transition: bool, complete_boundary: bool) {
    for ordinal in [0, 1, 2, 3] {
        let mut topology = tetrahedron_topology();
        for face in 0..4 {
            topology
                .persistent_subentity_tags
                .push(AsmHistoricalPersistentSubentityTag {
                    entity_kind: AsmHistoricalEntityKind::Face,
                    entity_ref: 100 + face,
                    selector: 1,
                    token: format!("face{face}").into(),
                    token_integer: 0,
                    discriminator: 0,
                    design_references: vec![-5].into(),
                    ordinal: 0,
                });
        }
        let mut operand = four_face_bounded_operand();
        operand.scope_reference_ordinal = ordinal;
        if !complete_boundary {
            operand.recipe_nodes.pop();
        }
        for reference in &mut operand.recipe_references {
            reference.design_reference = -5;
        }
        let mut group = super::group(0x41_0000_0000, 21, 10);
        group.scope_reference_ordinal = ordinal;
        let scope =
            DesignParameterScope::empty("f3d:test:scope#10", DesignFeatureKind::Extrude, 10);
        let fallback_previous = state(1);
        let fallback_current = state(2);
        let history = if missing_transition {
            AsmHistory::new("f3d:test:history#1".into(), 0, None, false, Vec::new())
        } else {
            crate::test_support::history::history(
                "f3d:test:history#1".into(),
                0,
                None,
                false,
                vec![(state(1), Some(topology.clone()), Vec::new())],
            )
        };
        let (previous, current) = if missing_transition {
            (&fallback_previous, &fallback_current)
        } else {
            (&history.states()[0], &history.states()[0])
        };
        let histories = Vec::new();
        let held = crate::history_records::HeldTopologies::new(&histories);
        let transition = FaceOperandTransition {
            scope: &scope,
            history: &history,
            state: current,
            previous,
            topology: &topology,
            held: &held,
        };
        let mut withdrawals = Withdrawals::default();
        bind_historical_face_operand_candidates(
            &mut operand,
            &transition,
            &[group],
            &crate::history_records::fast_map::FastMap::default(),
            &mut FaceOperandCaches::default(),
            &mut withdrawals,
        )
        .unwrap();
        if !complete_boundary {
            assert!(operand.resolved_face_slots.is_empty());
            assert!(withdrawals.losses.is_empty());
            continue;
        }
        assert_eq!(operand.resolved_face_slots, vec![100]);
        assert_eq!(withdrawals.losses, vec![
            crate::loss::F3dLossCode::FeatureFaceRecipePriorFeatureAssumed.note(format!(
                "Face operand {} selects preceding face 100 by a complete counted boundary whose references name one earlier feature.",
                operand.id
            ))
        ]);
    }
}

/// The faces that an operand of a `SurfaceDeleteFace` selects when the
/// operation deletes `deleted`, with the codes of its losses. The first prefix
/// operand names face 100. Without `complete`, face 103 is the one face that
/// no reference names, and one node is unread. Without `linked`, no state
/// chain joins the state to the one before it.
fn removed_faces(
    deleted: i64,
    complete: bool,
    linked: bool,
) -> (DesignFaceOperand, Vec<cadmpeg_ir::report::loss::LossKind>) {
    deletion_case(
        DesignFeatureKind::SurfaceDeleteFace,
        deleted,
        complete,
        linked,
        |_| {},
    )
}

/// `removed_faces` for a scope of `kind`, with `edit` applied to the operand.
/// The operation also changes face 101 where it keeps it.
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

/// The tetrahedron with one named tag for each face, and the same topology
/// without face `deleted`.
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

/// `topology` without face `deleted`.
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

/// [`deletion_case`] for an operand of `group`.
pub(super) fn transition_case(
    kind: DesignFeatureKind,
    group: &crate::records::topology::construction::DesignConstructionOperandGroup,
    deleted: i64,
    flags: (bool, bool),
    edit: impl FnOnce(&mut DesignFaceOperand),
) -> (DesignFaceOperand, Vec<cadmpeg_ir::report::loss::LossKind>) {
    transition_between(kind, group, deletion_topologies(deleted), flags, edit)
}

/// [`transition_case`] for an operation that turns `previous` into `result`.
pub(super) fn transition_between(
    kind: DesignFeatureKind,
    group: &crate::records::topology::construction::DesignConstructionOperandGroup,
    (previous, result): (AsmHistoricalTopology, AsmHistoricalTopology),
    (complete, linked): (bool, bool),
    edit: impl FnOnce(&mut DesignFaceOperand),
) -> (DesignFaceOperand, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let mut operand = four_face_bounded_operand();
    if !complete {
        operand.recipe_nodes.pop();
        operand.recipe_references.truncate(3);
    }
    operand.candidate_faces = vec![crate::ids::brep_face_id(103)];
    operand.unreferenced_candidate_faces = operand.candidate_faces.clone();
    edit(&mut operand);
    let scope = DesignParameterScope::empty("f3d:test:scope#10", kind, 10);
    let versions = |record_ref| {
        vec![crate::history_records::AsmEntityVersion {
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
    let held = crate::history_records::HeldTopologies::new(&histories);
    let mut withdrawals = Withdrawals::default();
    bind_historical_face_operand_candidates(
        &mut operand,
        &FaceOperandTransition {
            scope: &scope,
            history: &history,
            state: if linked {
                &history.states()[0]
            } else {
                &unlinked
            },
            previous: &history.states()[1],
            topology: &previous,
            held: &held,
        },
        std::slice::from_ref(group),
        &crate::history_records::fast_map::FastMap::default(),
        &mut FaceOperandCaches::default(),
        &mut withdrawals,
    )
    .unwrap();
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
fn a_surface_delete_face_selects_the_deleted_face_that_its_recipe_names_first() {
    let (operand, losses) = removed_faces(100, false, true);
    assert_eq!(operand.resolved_face_slots, [100]);
    assert!(operand.preceding_candidate_faces.is_empty());
    assert_eq!(
        losses,
        [F3dLossCode::FeatureSurfaceDeleteFaceFirstOperandAssumed.kind()]
    );
}

#[test]
fn a_surface_delete_face_keeps_the_deleted_face_of_its_complete_boundary() {
    let (operand, losses) = removed_faces(100, true, true);
    assert_eq!(operand.resolved_face_slots, [100]);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_surface_delete_face_selects_no_face_that_the_operation_keeps() {
    for complete in [false, true] {
        let (operand, losses) = removed_faces(101, complete, true);
        assert!(operand.resolved_face_slots.is_empty());
        assert!(operand.preceding_candidate_faces.is_empty());
        assert!(losses.is_empty(), "{losses:?}");
    }
}

#[test]
fn a_surface_delete_face_without_a_transition_reports_its_unconfirmed_face() {
    let unconfirmed = F3dLossCode::FeatureSurfaceDeleteFaceUnconfirmed.kind();
    let (operand, losses) = removed_faces(100, true, false);
    assert_eq!(operand.resolved_face_slots, [100]);
    assert_eq!(losses, [unconfirmed.clone()]);
    let (operand, losses) = removed_faces(100, false, false);
    assert_eq!(operand.resolved_face_slots, [100]);
    assert_eq!(
        losses,
        [
            F3dLossCode::FeatureSurfaceDeleteFaceFirstOperandAssumed.kind(),
            unconfirmed
        ]
    );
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

/// The prefix bytes of a grouped reference frame of four groups, each with one
/// operand that names `reference`.
pub(super) fn grouped_prefix(reference: u32) -> Vec<u8> {
    let mut prefix = vec![0; 10];
    for value in [1u32, 4] {
        prefix.extend_from_slice(&value.to_le_bytes());
    }
    for selector in 1u32..=4 {
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&selector.to_le_bytes());
        prefix.extend_from_slice(b"7");
        prefix.extend_from_slice(&[0; 4]);
        for value in [1, reference] {
            prefix.extend_from_slice(&value.to_le_bytes());
        }
    }
    prefix.extend_from_slice(&0u32.to_le_bytes());
    prefix
}

#[test]
fn a_delete_face_drops_a_kept_face_that_its_grouped_references_name() {
    // The grouped references name face 101 as a topology face.
    let case = |deleted| {
        let prefix = grouped_prefix(101);
        assert!(
            crate::design::decode::dimension_frames::is_grouped_recipe_reference_frame(&prefix)
        );
        deletion_case(
            DesignFeatureKind::DeleteFace,
            deleted,
            false,
            true,
            |operand| {
                operand.recipe_prefix_bytes = prefix.into();
                for reference in &mut operand.recipe_references {
                    reference.design_reference = 101;
                }
            },
        )
    };
    assert_eq!(case(101).0.resolved_face_slots, [101]);
    assert!(case(100).0.resolved_face_slots.is_empty());
}

#[test]
fn a_delete_face_keeps_the_one_deleted_face_of_a_mixed_set_under_a_loss() {
    let case = |selected: &[i64], deleted: &[i64]| {
        let mut operand = four_face_bounded_operand();
        operand.resolved_face_slots = selected.to_vec();
        let mut withdrawals = Withdrawals::default();
        super::super::keep_deleted_face(
            &mut operand,
            Some(&deleted.iter().copied().collect()),
            &mut withdrawals,
        );
        let codes = withdrawals
            .losses
            .into_iter()
            .map(|loss| loss.code)
            .collect::<Vec<_>>();
        (operand.resolved_face_slots, codes)
    };
    let dropped = F3dLossCode::FeatureDeleteFaceKeptCandidateDropped.kind();
    assert_eq!(case(&[100, 101], &[100, 102]), (vec![100], vec![dropped]));
    assert_eq!(case(&[100, 102], &[100, 102]), (vec![100, 102], vec![]));
    assert_eq!(case(&[100, 101, 102], &[100, 102]), (vec![], vec![]));
    assert_eq!(case(&[101], &[100]), (vec![], vec![]));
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

#[test]
fn stale_reference_reading_keeps_an_exact_or_negative_lane() {
    let topology = tetrahedron_topology();
    let index = crate::history::face_recipe::FaceRecipeIndex::new(&topology);
    let mut operand = four_face_bounded_operand();
    assert_eq!(
        super::super::stale_reference_face(&operand, &topology, &index).unwrap(),
        None
    );
    for reference in &mut operand.recipe_references {
        reference.candidate_faces.clear();
    }
    operand.recipe_references[0].design_reference = -1;
    assert_eq!(
        super::super::stale_reference_face(&operand, &topology, &index).unwrap(),
        None
    );
}
