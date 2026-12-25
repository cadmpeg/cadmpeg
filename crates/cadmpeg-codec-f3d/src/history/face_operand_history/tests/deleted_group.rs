// SPDX-License-Identifier: Apache-2.0
//! The deleted-face count of a `DeleteFace` group beside the recipe readings
//! of its member.

use super::prior_feature::without_face;
use crate::history::binding_histories::BindingHistories;
use crate::history::face_operand_history::bind_face_operand_history_candidates;
use crate::history_records::{
    AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalTopology,
};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::{
    face_name_tag, standard_prefix_operand, two_tetrahedra_topology,
};
use std::collections::HashMap;
/// The faces of the one member of a `DeleteFace` for an operation that turns
/// `previous` into `result`, and the loss codes.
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
fn bind_operation(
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
