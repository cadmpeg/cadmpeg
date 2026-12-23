// SPDX-License-Identifier: Apache-2.0
use super::bind_delete_face_groups;
use crate::history::fallback_face::Withdrawals;
use crate::history_records::{AsmHistoricalCarrierBinding, AsmHistoricalTopology};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_core::serde_erase::json;
use std::collections::HashMap;

const ROLE_0X10: u64 = 0x10_0000_0000;

fn operand(record_index: u32, ordinal: usize, faces: &[i64]) -> DesignFaceOperand {
    json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:test:face-operand#{record_index}"), "scope_record_index": 10,
        "scope_reference_ordinal": ordinal + 1, "group_record_index": 20,
        "group_member_ordinal": ordinal, "record_index": record_index, "byte_offset": 0,
        "class_tag": "282", "paired_byte_offset": 12, "paired_class_tag": "259",
        "recipe_record_index": record_index + 3, "recipe_record_byte_offset": 24,
        "recipe_id": format!("f3d:test:recipe#{record_index}"), "recipe_prefix_offset": 35,
        "recipe_prefix_bytes": "", "recipe_references": [],
        "recipe_kind": "bounded_face", "recipe_program_offset": 0,
        "recipe_program": [0], "recipe_node_offsets": [], "recipe_nodes": [],
        "resolved_face_slots": faces,
        "next_record_index": record_index + 2, "next_byte_offset": 36
    }))
    .unwrap()
}

fn group(role: u64, members: &[u32]) -> DesignConstructionOperandGroup {
    let offsets = (0..members.len()).map(|at| at * 11).collect::<Vec<_>>();
    json::from_value(cadmpeg_core::json!({
        "id": "f3d:test:group#20", "scope_record_index": 10,
        "scope_reference_ordinal": 0, "record_index": 20,
        "byte_offset": 0, "class_tag": "338", "role": role,
        "members": members, "member_offsets": offsets, "frame": {
            "member_count_offset": 0, "opaque_index": 1,
            "opaque_index_offset": 18, "opaque_scalar": 0.0,
            "opaque_scalar_offset": 22, "variant": false
        }, "role_offset": 0, "paired_class_tag": "261", "paired_byte_offset": 0
    }))
    .unwrap()
}

/// The faces that the operands select and the loss codes, for a scope of
/// `kind` that makes the last of `states` from the first. A state is a list of
/// (face, surface).
fn bind(
    kind: DesignFeatureKind,
    group: &DesignConstructionOperandGroup,
    operands: Vec<DesignFaceOperand>,
    states: &[&[(i64, i64)]],
) -> (Vec<Vec<i64>>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    bind_after(kind, group, operands, states, Withdrawals::default())
}

/// [`bind`] after operand rules that left `withdrawals`.
fn bind_after(
    kind: DesignFeatureKind,
    group: &DesignConstructionOperandGroup,
    mut operands: Vec<DesignFaceOperand>,
    states: &[&[(i64, i64)]],
    mut withdrawals: Withdrawals,
) -> (Vec<Vec<i64>>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let mut rows = Vec::new();
    for (faces, state_id) in states.iter().zip(1i64..) {
        let previous = (state_id > 1).then(|| state_id - 1);
        let mut state = crate::test_support::history::linked_state(state_id, previous);
        state.1 = Some(AsmHistoricalTopology {
            faces: faces.iter().map(|(face, _)| *face).collect(),
            face_surfaces: faces
                .iter()
                .map(|&(entity, carrier)| AsmHistoricalCarrierBinding { entity, carrier })
                .collect::<Vec<_>>()
                .into(),
            ..AsmHistoricalTopology::default()
        });
        rows.push(state);
    }
    rows.reverse();
    let history = crate::test_support::history::history("history".into(), 0, None, false, rows);
    let scope = crate::test_support::history::history_scope(
        "f3d:test:scope#10",
        kind,
        10,
        i64::try_from(states.len()).ok(),
        Some(1),
    );
    bind_delete_face_groups(
        &mut operands,
        std::slice::from_ref(&scope),
        std::slice::from_ref(group),
        std::slice::from_ref(&history),
        &HashMap::from([(scope.id.clone(), history.id.clone())]),
        &mut withdrawals,
    );
    let codes = withdrawals.losses.into_iter().map(|loss| loss.code);
    (
        operands
            .into_iter()
            .map(|operand| operand.resolved_face_slots)
            .collect(),
        codes.collect(),
    )
}

/// [`bind`] for a `DeleteFace` whose members 21, 22 and so on hold the listed
/// faces.
fn delete(
    held: &[&[i64]],
    states: &[&[(i64, i64)]],
) -> (Vec<Vec<i64>>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let operands = held
        .iter()
        .zip(21..)
        .enumerate()
        .map(|(ordinal, (faces, record))| operand(record, ordinal, faces))
        .collect::<Vec<_>>();
    let members = operands
        .iter()
        .map(DesignFaceOperand::record_index)
        .collect::<Vec<_>>();
    bind(
        DesignFeatureKind::DeleteFace,
        &group(ROLE_0X10, &members),
        operands,
        states,
    )
}

/// A `DeleteFace` that deletes faces 100, 101 and 102, whose members 21, 22
/// and 23 hold `held` and have the deleted candidates `candidates`.
fn delete_three(
    held: [&[i64]; 3],
    candidates: [&[i64]; 3],
) -> (Vec<Vec<i64>>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let mut withdrawals = Withdrawals::default();
    let mut operands = Vec::new();
    for (ordinal, (held, candidates)) in held.into_iter().zip(candidates).enumerate() {
        let operand = operand(21 + u32::try_from(ordinal).unwrap(), ordinal, held);
        if !candidates.is_empty() {
            withdrawals
                .deleted_candidates
                .insert(operand.id.clone(), candidates.iter().copied().collect());
        }
        operands.push(operand);
    }
    bind_after(
        DesignFeatureKind::DeleteFace,
        &group(ROLE_0X10, &[21, 22, 23]),
        operands,
        &[BEFORE, &BEFORE[3..]],
        withdrawals,
    )
}

const BEFORE: &[(i64, i64)] = &[(100, 200), (101, 201), (102, 202), (103, 203)];

fn assumed() -> Vec<cadmpeg_ir::report::loss::LossKind> {
    vec![F3dLossCode::FeatureDeleteFaceTransitionFacesAssumed.kind()]
}

#[test]
fn members_without_a_face_select_the_deleted_faces_that_no_member_holds() {
    let after = &BEFORE[3..];
    assert_eq!(
        delete(&[&[], &[], &[]], &[BEFORE, after]),
        (vec![vec![100], vec![101], vec![102]], assumed())
    );
    assert_eq!(
        delete(&[&[], &[100], &[]], &[BEFORE, after]),
        (vec![vec![101], vec![100], vec![102]], assumed())
    );
    assert_eq!(
        delete(&[&[102], &[100], &[101]], &[BEFORE, after]),
        (vec![vec![102], vec![100], vec![101]], vec![])
    );
}

#[test]
fn an_interval_of_several_transitions_gives_its_deleted_faces() {
    assert_eq!(
        delete(&[&[], &[]], &[BEFORE, &BEFORE[1..], &BEFORE[2..]]),
        (vec![vec![100], vec![101]], assumed())
    );
}

#[test]
fn a_count_of_deleted_faces_other_than_the_member_count_selects_no_face() {
    let none = (vec![vec![], vec![]], vec![]);
    assert_eq!(delete(&[&[], &[]], &[BEFORE, &BEFORE[3..]]), none);
    assert_eq!(delete(&[&[], &[]], &[BEFORE, &BEFORE[1..]]), none);
    assert_eq!(delete(&[&[], &[]], &[BEFORE, BEFORE]), none);
}

#[test]
fn a_member_that_holds_a_kept_shared_or_second_face_stops_the_reading() {
    let states: &[&[(i64, i64)]] = &[BEFORE, &BEFORE[3..]];
    let cases: [[&[i64]; 3]; 3] = [
        [&[103], &[], &[]],
        [&[100], &[100], &[]],
        [&[100, 101], &[], &[]],
    ];
    for held in cases {
        let (faces, losses) = delete(&held, states);
        assert_eq!(faces, held);
        assert!(losses.is_empty(), "{losses:?}");
    }
}

#[test]
fn a_rebuilt_neighbour_is_no_deleted_face() {
    let none = (vec![vec![]], vec![]);
    // Face 100 comes back under a new slot on its surface, and under its own.
    let rebuilt = [(101, 201), (102, 202), (103, 203), (104, 200)];
    assert_eq!(delete(&[&[]], &[BEFORE, &rebuilt]), none);
    assert_eq!(delete(&[&[]], &[BEFORE, &BEFORE[1..], BEFORE]), none);
    // A new face on another surface replaces no face.
    let capped = [(101, 201), (102, 202), (103, 203), (104, 204)];
    assert_eq!(
        delete(&[&[]], &[BEFORE, &capped]),
        (vec![vec![100]], assumed())
    );
}

#[test]
fn a_face_that_the_interval_makes_and_deletes_is_no_input_face() {
    let made = [(100, 200), (101, 201), (102, 202), (103, 203), (104, 204)];
    assert_eq!(
        delete(&[&[]], &[BEFORE, &made, BEFORE]),
        (vec![vec![]], vec![])
    );
}

#[test]
fn a_repeated_member_counts_once() {
    let selected = bind(
        DesignFeatureKind::DeleteFace,
        &group(ROLE_0X10, &[21, 21]),
        vec![operand(21, 0, &[])],
        &[BEFORE, &BEFORE[1..]],
    );
    assert_eq!(selected, (vec![vec![100]], assumed()));
}

#[test]
fn only_a_complete_face_group_of_a_healed_delete_face_takes_the_deleted_faces() {
    let states: &[&[(i64, i64)]] = &[BEFORE, &BEFORE[1..]];
    let none = (vec![vec![]], vec![]);
    let open = || vec![operand(21, 0, &[])];
    for (kind, role) in [
        (DesignFeatureKind::SurfaceDeleteFace, ROLE_0X10),
        (DesignFeatureKind::DeleteFace, 0x9_0000_0000),
    ] {
        assert_eq!(bind(kind, &group(role, &[21]), open(), states), none);
    }
    assert_eq!(
        bind(
            DesignFeatureKind::DeleteFace,
            &group(ROLE_0X10, &[21, 22]),
            open(),
            &[BEFORE, &BEFORE[2..]],
        ),
        none
    );
}

#[test]
fn a_member_takes_one_of_its_deleted_candidates() {
    assert_eq!(
        delete_three([&[], &[], &[]], [&[102], &[], &[]]),
        (vec![vec![102], vec![100], vec![101]], assumed())
    );
    // Member 22 leaves face 100 to member 23.
    assert_eq!(
        delete_three([&[], &[], &[]], [&[], &[100, 101], &[100]]),
        (vec![vec![102], vec![101], vec![100]], assumed())
    );
}

#[test]
fn candidates_that_no_assignment_respects_select_no_face() {
    assert_eq!(
        delete_three([&[], &[], &[]], [&[], &[100], &[100]]),
        (vec![vec![], vec![], vec![]], vec![])
    );
    assert_eq!(
        delete_three([&[100], &[], &[]], [&[], &[100], &[]]),
        (vec![vec![100], vec![], vec![]], vec![])
    );
}
