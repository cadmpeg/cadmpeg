// SPDX-License-Identifier: Apache-2.0
//! Edge-group candidate derivations over complete operand groups.

use super::treatment_edges;
use super::{group, identity, recipe_edge_operand};
use crate::design::edge_resolve::group_edges::GroupEdges;
use crate::design::scope_members::Operands;
use cadmpeg_core::serde_erase::json;

fn fallback(
    selection: &mut GroupEdges,
    group: &cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup,
    operands: &[cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand],
    identities: &[cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeIdentityOperand],
    boundaries: &std::collections::HashMap<
        &str,
        &cadmpeg_f3d_native::records::topology::historical_context::AsmFaceBoundary,
    >,
    notes: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    crate::history::fragment_fallback::apply_group(
        selection,
        group,
        &Operands::of(operands),
        &Operands::of(identities),
        boundaries,
        notes,
    );
}

fn partial(slots: &[i64], unresolved: &[&str]) -> GroupEdges {
    GroupEdges::State {
        state_id: 7,
        slots: slots.to_vec(),
        unresolved: unresolved.iter().map(|id| (*id).to_owned()).collect(),
        inferred: false,
    }
}

fn transition_complete_group() -> (
    [cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand; 3],
    [cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeIdentityOperand; 3],
) {
    let operands = [
        recipe_edge_operand(10, &[], &[101, 102]),
        recipe_edge_operand(11, &[], &[102, 103, 104]),
        recipe_edge_operand(12, &[], &[104, 105]),
    ];
    let identities = [10, 11, 12].map(|index| {
        identity(
            index,
            &[
                (101, 0.35),
                (102, 0.35),
                (103, 0.35),
                (104, 0.35),
                (105, 0.35),
            ],
        )
    });
    (operands, identities)
}

fn hem_operand() -> cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand {
    let mut operand = recipe_edge_operand(10, &[63, 106, 110, 167], &[]);
    operand.recipe_reference_contexts = [None, Some(167), Some(106), Some(110)]
        .into_iter()
        .enumerate()
        .map(|(ordinal, edge)| {
            json::from_value(cadmpeg_core::json!({
                "reference_ordinal": ordinal,
                "result_faces": if edge.is_some() { vec!["f3d:model:face#1"] } else { Vec::new() },
                "result_shared_edge_slots": [],
                "preceding_faces": [],
                "preceding_support_face_slots": if edge.is_some() { vec![2] } else { Vec::new() },
                "shared_edge_slots": [],
                "changed_shared_edge_slots": [],
                "changed_reference_edge_slots": edge.into_iter().collect::<Vec<_>>(),
            }))
            .unwrap()
        })
        .collect();
    operand
}

#[test]
fn hem_group_selects_the_changed_edge_outside_the_support_boundaries() {
    let selection_group = group(2, 10);
    let operand = hem_operand();
    let resolve = |previous_state_id| {
        crate::design::edge_resolve::hem_edges(
            &selection_group,
            std::slice::from_ref(&selection_group),
            &Operands::of(std::slice::from_ref(&operand)),
            &Operands::of(&[]),
            previous_state_id,
        )
    };
    assert_eq!(resolve(Some(7)).complete(), Some((7, &[63][..])));
    assert!(matches!(resolve(None), GroupEdges::Unread));
}

fn fragment_transition_group() -> (
    Vec<cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand>,
    Vec<cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeIdentityOperand>,
    Vec<cadmpeg_f3d_native::records::topology::historical_context::AsmFaceBoundary>,
) {
    let (mut operands, identities) = transition_complete_group();
    let program = [
        -1, -1, 2, 0, -1, 1, -1, 2, -1, 3, 1, -1, 0, -1, 2, -1, 0, 0, -1, 3, 0, -1, 0, -1, 0, -1,
        0, 0, -1,
    ];
    let structure = crate::design::decode::operands::recipe_structure::edge_recipe_structure(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &program,
    )
    .unwrap()
    .unwrap();
    let mut boundaries = Vec::new();
    for (operand, edge) in operands.iter_mut().zip([101, 103, 105]) {
        operand.recipe_structure = Some(structure.clone());
        operand.recipe_state_id = Some(7);
        let base = i64::from(operand.record_index()) * 10;
        for (face, edges) in [
            (base, vec![edge, 201]),
            (base + 1, vec![202, 203]),
            (base + 2, vec![edge, 204]),
        ] {
            boundaries.push(json::from_value(cadmpeg_core::json!({
                "id": format!("face-{face}"), "parent": "state-7", "face_slot": face,
                "loops": [{"loop_slot": face, "coedge_slots": [face*2, face*2+1], "edge_slots": edges}],
            })).unwrap());
        }
        operand.recipe_reference_contexts = [vec![base,base+1],vec![base+2]].into_iter()
            .enumerate().map(|(ordinal,faces)| json::from_value(cadmpeg_core::json!({
                "reference_ordinal": ordinal, "result_faces": [], "result_shared_edge_slots": [],
                "preceding_faces": faces.iter().map(|f| format!("f3d:brep:entity#{f}")).collect::<Vec<_>>(),
                "preceding_face_boundary_ids": faces.iter().map(|f| format!("face-{f}")).collect::<Vec<_>>(),
                "shared_edge_slots": [], "changed_shared_edge_slots": [],
            })).unwrap()).collect();
    }
    (operands.to_vec(), identities.to_vec(), boundaries)
}

#[test]
fn complete_transition_selection_precedes_fragment_lane_singletons() {
    let (operands, identities, boundaries) = fragment_transition_group();
    let mut selection_group = group(2, 10);
    selection_group
        .try_set_members(
            [10, 11, 12]
                .into_iter()
                .map(|value| cadmpeg_f3d_native::records::identity::Located {
                    value,
                    offset: u64::from(value) * 11,
                })
                .collect(),
        )
        .unwrap();
    let boundaries = boundaries.iter().map(|b| (b.id.as_str(), b)).collect();
    for (operand, edge) in operands.iter().zip([101, 103, 105]) {
        assert_eq!(
            crate::history::fragment_edge::context_edge(operand, &boundaries).map(|e| e.slot),
            Some(edge)
        );
    }
    let mut selection = treatment_edges(
        &selection_group,
        std::slice::from_ref(&selection_group),
        &operands,
        &identities,
        Some(7),
        Some(0.35),
    );
    let expected = [101, 102, 103, 104, 105];
    assert_eq!(selection.complete(), Some((7, &expected[..])));
    let mut notes = Vec::new();
    fallback(
        &mut selection,
        &selection_group,
        &operands,
        &identities,
        &boundaries,
        &mut notes,
    );
    assert_eq!(selection.complete(), Some((7, &expected[..])));
    assert!(notes.is_empty());
    assert!(operands.iter().all(|o| o.resolved_edge_slot.is_none()));
}

#[test]
fn fragment_fallback_keeps_partial_edges_and_resolves_only_unresolved_members() {
    let (operands, _, boundaries) = fragment_transition_group();
    let mut selection_group = group(2, 10);
    selection_group
        .try_set_members(
            [10, 11, 12]
                .into_iter()
                .map(|value| cadmpeg_f3d_native::records::identity::Located {
                    value,
                    offset: u64::from(value) * 11,
                })
                .collect(),
        )
        .unwrap();
    let mut selection = partial(&[104, 102], &[operands[2].id.as_str()]);
    let boundaries = boundaries.iter().map(|b| (b.id.as_str(), b)).collect();
    let mut notes = Vec::new();
    let original = selection.clone();
    let mut selected_identity = identity(12, &[]);
    selected_identity.resolved_edge_slot = Some(106);
    fallback(
        &mut selection,
        &selection_group,
        &operands,
        &[selected_identity],
        &boundaries,
        &mut notes,
    );
    assert_eq!(selection, original);
    assert!(notes.is_empty());
    fallback(
        &mut selection,
        &selection_group,
        &operands,
        &[],
        &boundaries,
        &mut notes,
    );
    assert_eq!(selection.complete(), Some((7, &[104, 102, 105][..])));
    assert_eq!(notes.len(), 1);
    assert!(notes[0].message.contains(&operands[2].id));
    assert!(operands.iter().all(|o| o.resolved_edge_slot.is_none()));
}

fn two_side_operand(
    record_index: u32,
    sides: [(&str, &[i64]); 2],
    deleted: &[i64],
) -> cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand {
    let mut operand = recipe_edge_operand(record_index, &[], &[]);
    let side = || cadmpeg_f3d_native::records::topology::edge_recipe::DesignTopologyRecipeSide {
        header_value: 0,
        scalars: Vec::new(),
        payload_prefix: Vec::new(),
        entries: Vec::new(),
    };
    operand.recipe_structure = Some(
        cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure {
            root: 2,
            sides: vec![side(), side()],
        },
    );
    operand.recipe_reference_contexts = sides
        .iter()
        .enumerate()
        .map(|(ordinal, (face, edges))| {
            json::from_value(cadmpeg_core::json!({
                "reference_ordinal": ordinal,
                "result_faces": [],
                "result_shared_edge_slots": [],
                "preceding_faces": [face],
                "shared_edge_slots": [],
                "changed_shared_edge_slots": [],
                "changed_reference_edge_slots": edges,
            }))
            .unwrap()
        })
        .collect();
    operand.transition_deleted_edge_slots = deleted.to_vec();
    operand
}

fn two_face_treatment_group(
) -> cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup {
    let mut selection_group = group(2, 10);
    selection_group
        .try_set_members(
            [10, 11]
                .into_iter()
                .map(|value| cadmpeg_f3d_native::records::identity::Located {
                    value,
                    offset: u64::from(value) * 11,
                })
                .collect(),
        )
        .unwrap();
    selection_group
}

fn resolve_two_face_treatment(
    operands: &[cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand],
) -> (GroupEdges, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let group = two_face_treatment_group();
    let mut losses = Vec::new();
    let selection = crate::design::edge_resolve::treatment_group(
        &group,
        crate::design::edge_resolve::EdgeTreatmentInputs {
            groups: std::slice::from_ref(&group),
            operands: &Operands::of(operands),
            identity_operands: &Operands::of(&[]),
            vertex_operands: &Operands::of(&[]),
            histories: &[],
            previous_state_id: Some(7),
            treatment_radius: None,
        },
        None,
        &mut losses,
    );
    (selection, losses)
}

fn two_face_treatment_operands(
) -> [cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand; 2] {
    [10, 11].map(|index| {
        two_side_operand(
            index,
            [
                ("f3d:brep:entity#1", &[10, 11]),
                ("f3d:brep:entity#2", &[10, 11]),
            ],
            &[10, 11],
        )
    })
}

#[test]
fn two_face_deleted_set_preserves_a_resolved_surviving_edge() {
    let mut operands = two_face_treatment_operands();
    operands[0].resolved_edge_slot = Some(99);
    let (selection, losses) = resolve_two_face_treatment(&operands);
    assert!(matches!(
        selection,
        GroupEdges::State { state_id: 7, slots, unresolved, .. }
            if slots == [99] && unresolved == [operands[1].id.as_str()]
    ));
    assert!(losses.is_empty());
}

#[test]
fn two_face_deleted_set_charges_one_assumption_note_per_group() {
    let operands = two_face_treatment_operands();
    let (selection, losses) = resolve_two_face_treatment(&operands);
    assert_eq!(selection.complete(), Some((7, &[10, 11][..])));
    assert_eq!(losses.len(), 1);
    let expected = crate::loss::F3dLossCode::HistoricalEdgeSelectionDeletedSetAssumed.note(
        "Group f3d:test:group-2 is read with the assumption that the treated edge set equals the transition-deleted set."
    );
    assert_eq!(losses[0], expected);
}
