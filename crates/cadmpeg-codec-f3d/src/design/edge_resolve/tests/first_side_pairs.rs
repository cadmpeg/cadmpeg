// SPDX-License-Identifier: Apache-2.0
//! Treatment groups whose members' first sides name three face references.

use super::{group, recipe_edge_operand};
use crate::design::edge_resolve::{first_side_pair_edge_group_assignment, EdgeTreatmentInputs};
use crate::records::identity::Located;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::records::topology::edge_recipe::{DesignEdgeRecipeStructure, DesignTopologyRecipeSide};
use cadmpeg_core::serde_erase::json;

const DELETED: [i64; 6] = [10, 11, 12, 13, 20, 21];

fn side(header_value: i32, scalars: &[i32]) -> DesignTopologyRecipeSide {
    DesignTopologyRecipeSide {
        header_value,
        scalars: scalars.to_vec(),
        payload_prefix: vec![0],
        entries: Vec::new(),
    }
}

/// A member whose first side names references 1, 3, and 2, with the shared
/// edge lanes listed in reference order and local topology order 3, 1, 2.
fn three_reference_operand(record_index: u32, lanes: [&[i64]; 3]) -> DesignEdgeOperand {
    let mut operand = recipe_edge_operand(record_index, &[], &[]);
    operand.recipe_structure = Some(DesignEdgeRecipeStructure {
        root: 2,
        sides: vec![side(1, &[0, 3, 2]), side(1, &[0, 4])],
    });
    operand.recipe_reference_contexts = lanes
        .iter()
        .enumerate()
        .map(|(ordinal, edges)| {
            json::from_value(cadmpeg_core::json!({
                "reference_ordinal": ordinal,
                "result_faces": [],
                "result_shared_edge_slots": [],
                "preceding_faces": [format!("f3d:brep:entity#{}", 100 + ordinal)],
                "shared_edge_slots": edges,
                "changed_shared_edge_slots": edges,
                "changed_reference_edge_slots": edges,
            }))
            .unwrap()
        })
        .collect();
    operand.local_topology_references = Some(
        [3, 1, 2]
            .into_iter()
            .map(|ordinal| std::num::NonZeroU32::new(ordinal).expect("nonzero ordinal"))
            .collect(),
    );
    operand.transition_deleted_edge_slots = DELETED.to_vec();
    operand
}

fn proven_operand(record_index: u32, edge: i64) -> DesignEdgeOperand {
    let mut operand = recipe_edge_operand(record_index, &[], &[]);
    operand.resolved_edge_slot = Some(edge);
    operand
}

/// A proven member on edge 10, a member with candidates 11 and 12, and a
/// member whose only candidate is 12.
fn members() -> Vec<DesignEdgeOperand> {
    vec![
        proven_operand(10, 10),
        three_reference_operand(11, [&[10, 11], &[11, 12], &[12, 13]]),
        three_reference_operand(12, [&[12, 20], &[12, 21], &[10, 13]]),
    ]
}

fn assign(operands: &[DesignEdgeOperand]) -> Option<Vec<i64>> {
    let operands = operands.iter().collect::<Vec<_>>();
    crate::test_support::with_decode_context(|ctx| {
        first_side_pair_edge_group_assignment(&operands, ctx)
    })
    .unwrap()
}

#[test]
fn three_reference_members_take_the_one_distinct_pair_assignment() {
    assert_eq!(assign(&members()), Some(vec![10, 11, 12]));
}

#[test]
fn three_reference_members_fall_back_to_changed_reference_edges_when_shared_is_empty() {
    let mut operands = members();
    operands[1].recipe_reference_contexts[2]
        .shared_edge_slots
        .clear();
    assert_eq!(assign(&operands), Some(vec![10, 11, 12]));

    operands[1].recipe_reference_contexts[2]
        .changed_reference_edge_slots
        .clear();
    assert_eq!(assign(&operands), None);
}

#[test]
fn two_assignments_leave_the_group_unassigned() {
    let operands = members();
    assert_eq!(assign(&operands[..2]), None);
}

#[test]
fn three_faces_that_share_an_edge_are_another_form() {
    let mut operands = members();
    operands[2] = three_reference_operand(12, [&[12, 20], &[12, 21], &[12, 13]]);
    assert_eq!(assign(&operands), None);
}

#[test]
fn pair_candidates_are_transition_deleted_edges() {
    let mut operands = members();
    operands[1].transition_deleted_edge_slots = vec![10, 12, 13];
    assert_eq!(assign(&operands), None);
}

#[test]
fn groups_without_a_three_reference_member_use_other_proofs() {
    assert_eq!(
        assign(&[proven_operand(10, 10), proven_operand(11, 11)]),
        None
    );
}

#[test]
fn treatment_group_charges_the_first_side_pair_assumption() {
    let operands = members();
    let mut selection_group = group(2, 10);
    selection_group
        .try_set_members(
            [10, 11, 12]
                .into_iter()
                .map(|value| Located {
                    value,
                    offset: u64::from(value) * 11,
                })
                .collect(),
        )
        .unwrap();
    let mut losses = Vec::new();
    let selection = crate::test_support::with_decode_context(|ctx| {
        crate::design::edge_resolve::treatment_group(
            &selection_group,
            EdgeTreatmentInputs {
                groups: std::slice::from_ref(&selection_group),
                operands: &operands,
                identity_operands: &[],
                vertex_operands: &[],
                histories: &[],
                previous_state_id: Some(7),
                treatment_radius: None,
            },
            None,
            ctx,
            &mut losses,
        )
    })
    .unwrap();
    assert_eq!(selection.complete(), Some((7, &[10, 11, 12][..])));
    assert_eq!(
        losses,
        vec![crate::loss::F3dLossCode::HistoricalEdgeSelectionFirstSidePairAssumed.note(
            "Group f3d:test:group-2 is read with the assumption that each member whose first side names two or three faces selects an edge that two of those faces share, and that the members select distinct edges."
        )]
    );
}

fn two_reference_operand(
    record_index: u32,
    lanes: [&[i64]; 2],
    deleted: &[i64],
) -> DesignEdgeOperand {
    let mut operand = recipe_edge_operand(record_index, &[], &[]);
    operand.recipe_structure = Some(DesignEdgeRecipeStructure {
        root: 2,
        sides: vec![side(1, &[0, 2]), side(1, &[0, 3])],
    });
    operand.recipe_reference_contexts = lanes
        .iter()
        .enumerate()
        .map(|(ordinal, edges)| {
            json::from_value(cadmpeg_core::json!({
                "reference_ordinal": ordinal,
                "result_faces": [],
                "result_shared_edge_slots": [],
                "preceding_faces": [format!("f3d:brep:entity#{}", 200 + ordinal)],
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

#[test]
fn primary_side_changed_group_resolves_unique_two_ref_pairs() {
    let operands = [
        proven_operand(10, 10),
        two_reference_operand(11, [&[10, 11, 12], &[11, 12]], &[10, 11, 12]),
        two_reference_operand(12, [&[10, 12], &[10, 12, 99]], &[10, 11, 12]),
    ];
    let refs = operands.iter().collect::<Vec<_>>();
    let assigned = crate::test_support::with_decode_context(|ctx| {
        crate::design::edge_resolve::primary_side_changed_group_assignment(&refs, ctx)
    })
    .unwrap();
    assert_eq!(assigned, Some(vec![10, 11, 12]));
}

#[test]
fn primary_side_changed_group_rejects_symmetric_two_ref_pairs() {
    let operands = [
        two_reference_operand(11, [&[11, 12], &[11, 12]], &[11, 12]),
        two_reference_operand(12, [&[11, 12], &[11, 12]], &[11, 12]),
    ];
    let refs = operands.iter().collect::<Vec<_>>();
    let assigned = crate::test_support::with_decode_context(|ctx| {
        crate::design::edge_resolve::primary_side_changed_group_assignment(&refs, ctx)
    })
    .unwrap();
    assert_eq!(assigned, None);
}

#[test]
fn primary_side_peeled_edges_settles_forced_member_and_leaves_symmetric_pair() {
    let operands = [
        proven_operand(10, 10),
        two_reference_operand(11, [&[10, 11], &[10, 11]], &[10, 11, 12, 13]),
        two_reference_operand(12, [&[12, 13], &[12, 13]], &[10, 11, 12, 13]),
        two_reference_operand(13, [&[12, 13], &[12, 13]], &[10, 11, 12, 13]),
    ];
    let refs = operands.iter().collect::<Vec<_>>();
    assert_eq!(
        crate::design::edge_resolve::primary_side_peeled_edges(&refs),
        Some(vec![Some(10), Some(11), None, None])
    );
}

#[test]
fn primary_side_peeled_edges_aborts_on_contradiction_or_incomplete_member() {
    let contradiction = [
        proven_operand(10, 10),
        two_reference_operand(11, [&[10], &[10]], &[10]),
    ];
    let refs = contradiction.iter().collect::<Vec<_>>();
    assert_eq!(
        crate::design::edge_resolve::primary_side_peeled_edges(&refs),
        None
    );

    let incomplete = [
        proven_operand(10, 10),
        two_reference_operand(11, [&[10, 11], &[10, 11]], &[10, 11]),
        recipe_edge_operand(12, &[], &[]),
    ];
    let refs = incomplete.iter().collect::<Vec<_>>();
    assert_eq!(
        crate::design::edge_resolve::primary_side_peeled_edges(&refs),
        None
    );
}

#[test]
fn first_side_pair_changed_fallback_resolves_empty_lane_with_unique_deleted_overlap() {
    let mut op = three_reference_operand(20, [&[], &[50, 51], &[60, 61]]);
    op.recipe_reference_contexts[0]
        .changed_reference_edge_slots
        .clear();
    op.recipe_reference_contexts[1].changed_reference_edge_slots = vec![50, 77];
    op.recipe_reference_contexts[2].changed_reference_edge_slots = vec![60, 77];
    op.transition_deleted_edge_slots = vec![77, 88];
    assert_eq!(
        crate::design::edge_resolve::first_side_pair_edge_candidates(&op),
        Some(vec![77])
    );
}

#[test]
fn first_side_pair_changed_fallback_rejects_undeleted_extra_pairwise_overlap() {
    let mut op = three_reference_operand(21, [&[], &[50], &[60]]);
    op.recipe_reference_contexts[0].changed_reference_edge_slots = vec![77, 91];
    op.recipe_reference_contexts[1].changed_reference_edge_slots = vec![77, 88];
    op.recipe_reference_contexts[2].changed_reference_edge_slots = vec![88, 92];
    op.transition_deleted_edge_slots = vec![77];
    assert_eq!(
        crate::design::edge_resolve::first_side_pair_edge_candidates(&op),
        None
    );
}

#[test]
fn group_edges_bind_preserves_peeled_primary_side_member_order() {
    let operands = [
        proven_operand(10, 20),
        two_reference_operand(11, [&[11, 20], &[11, 20]], &[11, 20]),
    ];
    let mut selection_group = group(4, 1);
    selection_group
        .try_set_members(
            [10, 11]
                .into_iter()
                .map(|value| Located {
                    value,
                    offset: u64::from(value) * 11,
                })
                .collect(),
        )
        .unwrap();
    let mut selected = std::collections::HashMap::new();
    selected.insert(
        selection_group.id.clone(),
        crate::design::edge_resolve::group_edges::GroupEdges::State {
            state_id: 7,
            slots: vec![11, 20],
            unresolved: Vec::new(),
            inferred: true,
        },
    );
    let mut groups = [selection_group];
    let mut losses = Vec::new();
    crate::design::edge_resolve::group_edges::bind(
        &mut groups,
        &crate::design::edge_resolve::group_edges::BindInputs {
            scopes: &[],
            histories: &[],
            scope_histories: &std::collections::HashMap::new(),
            selected: &selected,
            operands: &operands,
            identities: &[],
            equal_radius_blend_groups: &std::collections::HashSet::new(),
        },
        &mut losses,
    );
    assert_eq!(
        groups[0]
            .selected
            .as_ref()
            .map(|sel| sel.member_slots.clone()),
        Some(vec![Some(20), Some(11)])
    );
}

#[test]
fn partial_side_payload_marks_complete_and_partial_neighbor_selections_assumed() {
    for payload_side in [0, 1] {
        let mut operand = three_reference_operand(10, [&[10, 11, 20], &[10, 11], &[20]]);
        let mut structure = cadmpeg_core::json!({
            "root": 2,
            "sides": [
                {"field_count": 3, "header_value": 1, "scalars": [2, 0], "payload_prefix": [0], "payload_entry_count": 0, "entries": []},
                {"field_count": 3, "header_value": 1, "scalars": [0, 3], "payload_prefix": [0], "payload_entry_count": 0, "entries": []}
            ]
        });
        structure["sides"][payload_side]["payload_entry_count"] = cadmpeg_core::json!(1);
        structure["sides"][payload_side]["entries"] = cadmpeg_core::json!([{
            "selector": 1, "boundary_edge_count": 4,
            "topology_triplets": [
                {"outer": 1, "middle": 0, "vertex_ordinal": 0},
                {"outer": 1, "middle": 0, "vertex_ordinal": 0}
            ]
        }]);
        operand.recipe_structure = Some(json::from_value(structure).unwrap());
        operand.changed_boundary_edge_contexts = json::from_value(cadmpeg_core::json!([
            {"edge_slot": 10, "incident_loops": [{
                "face_slot": 100, "loop_slot": 200, "coedge_slot": 300,
                "coedge_ordinal": 0, "boundary_edge_count": 4,
                "next_edge_slot": 20, "previous_edge_slot": 30
            }]},
            {"edge_slot": 11, "incident_loops": [{
                "face_slot": 100, "loop_slot": 200, "coedge_slot": 301,
                "coedge_ordinal": 2, "boundary_edge_count": 4,
                "next_edge_slot": 40, "previous_edge_slot": 30
            }]}
        ]))
        .unwrap();
        assert_eq!(super::super::resolved_edge_operand(&operand), Some(10));
        let mut tail = operand.clone();
        assert!(!super::super::bind_two_clause_edge(&mut tail, 11));
        assert_eq!(tail, operand);
        assert!(super::super::bind_two_clause_edge(&mut tail, 10));
        assert!(!super::super::side_neighbor_assumed(&tail));
        let selection_group = group(2, 10);
        let mut losses = Vec::new();
        let selection = crate::test_support::with_decode_context(|ctx| {
            super::super::treatment_group(
                &selection_group,
                EdgeTreatmentInputs {
                    groups: std::slice::from_ref(&selection_group),
                    operands: std::slice::from_ref(&operand),
                    identity_operands: &[],
                    vertex_operands: &[],
                    histories: &[],
                    previous_state_id: Some(7),
                    treatment_radius: None,
                },
                None,
                ctx,
                &mut losses,
            )
        })
        .unwrap();
        assert_eq!(selection.complete(), Some((7, &[10][..])));
        assert_eq!(losses.len(), 1);
        assert!(super::super::side_neighbor_assumed(&operand));
        super::super::note_side_neighbor_assumption(&operand, &mut losses);
        assert_eq!(losses.len(), 1);

        losses.clear();
        let mut partial_group = selection_group.clone();
        let mut members = partial_group.members().to_vec();
        members.push(members[0]);
        members[1].value = 11;
        members[1].offset += 11;
        partial_group.try_set_members(members).unwrap();
        let missing = three_reference_operand(11, [&[30], &[31], &[]]);
        let partial = crate::test_support::with_decode_context(|ctx| {
            super::super::treatment_group(
                &partial_group,
                EdgeTreatmentInputs {
                    groups: std::slice::from_ref(&partial_group),
                    operands: &[operand.clone(), missing.clone()],
                    identity_operands: &[],
                    vertex_operands: &[],
                    histories: &[],
                    previous_state_id: Some(7),
                    treatment_radius: None,
                },
                None,
                ctx,
                &mut losses,
            )
        })
        .unwrap();
        assert_eq!(
            partial,
            super::super::GroupEdges::State {
                state_id: 7,
                slots: vec![10],
                unresolved: vec![missing.id],
                inferred: true,
            }
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0], crate::loss::F3dLossCode::HistoricalEdgeSelectionSideNeighborAssumed.note(
            format!("Operand {} selects the primary-side edge adjacent to the sole secondary-side shared edge on their common support face.", operand.id)));

        operand.changed_boundary_edge_contexts[1].incident_loops[0].next_edge_slot = 20;
        assert_eq!(super::super::resolved_edge_operand(&operand), None);
        operand.changed_boundary_edge_contexts.clear();
        assert_eq!(super::super::resolved_edge_operand(&operand), None);
    }
}

fn absent_context(
    ordinal: usize,
) -> crate::records::topology::historical_context::DesignEdgeRecipeReferenceContext {
    json::from_value(cadmpeg_core::json!({
        "reference_ordinal": ordinal,
        "result_faces": [],
        "result_shared_edge_slots": [],
        "preceding_faces": [],
        "shared_edge_slots": [],
        "changed_shared_edge_slots": [],
        "changed_reference_edge_slots": [],
    }))
    .unwrap()
}

#[test]
fn first_side_pair_skips_absent_context_and_resolves_two_live_shared_lanes() {
    let mut op = three_reference_operand(30, [&[], &[77, 81], &[77, 82]]);
    op.recipe_reference_contexts[0] = absent_context(0);
    op.transition_deleted_edge_slots = vec![77, 88];
    assert_eq!(
        crate::design::edge_resolve::first_side_pair_edge_candidates(&op),
        Some(vec![77])
    );

    // Non-deleted shared overlap without changed-lane agreement stays unresolved.
    op.recipe_reference_contexts[1].shared_edge_slots = vec![91, 92];
    op.recipe_reference_contexts[2].shared_edge_slots = vec![92, 93];
    assert_eq!(
        crate::design::edge_resolve::first_side_pair_edge_candidates(&op),
        None
    );

    // A non-absent context with empty lanes keeps the conservative rejection.
    let mut with_face = three_reference_operand(31, [&[], &[77, 81], &[77, 82]]);
    with_face.transition_deleted_edge_slots = vec![77, 88];
    assert_eq!(
        crate::design::edge_resolve::first_side_pair_edge_candidates(&with_face),
        None
    );

    // A four-reference primary side with one absent context reduces to three live lanes.
    let mut four = three_reference_operand(32, [&[], &[10, 11], &[11, 12]]);
    four.recipe_structure = Some(DesignEdgeRecipeStructure {
        root: 2,
        sides: vec![side(1, &[0, 4, 3, 2]), side(1, &[0, 5])],
    });
    four.recipe_reference_contexts[0] = absent_context(0);
    four.recipe_reference_contexts.push(
        json::from_value(cadmpeg_core::json!({
            "reference_ordinal": 3,
            "result_faces": [],
            "result_shared_edge_slots": [],
            "preceding_faces": ["f3d:brep:entity#103"],
            "shared_edge_slots": [12, 13],
            "changed_shared_edge_slots": [12, 13],
            "changed_reference_edge_slots": [12, 13],
        }))
        .unwrap(),
    );
    four.transition_deleted_edge_slots = vec![11];
    assert_eq!(
        crate::design::edge_resolve::first_side_pair_edge_candidates(&four),
        Some(vec![11])
    );

    // A four-reference primary side with all four contexts live stays unresolved.
    four.recipe_reference_contexts[0] = json::from_value(cadmpeg_core::json!({
        "reference_ordinal": 0,
        "result_faces": [],
        "result_shared_edge_slots": [],
        "preceding_faces": ["f3d:brep:entity#100"],
        "shared_edge_slots": [10, 11],
        "changed_shared_edge_slots": [10, 11],
        "changed_reference_edge_slots": [10, 11],
    }))
    .unwrap();
    assert_eq!(
        crate::design::edge_resolve::first_side_pair_edge_candidates(&four),
        None
    );
}

#[test]
fn group_edges_bind_preserves_peeled_members_for_partial_group() {
    let operands = [
        proven_operand(10, 20),
        two_reference_operand(11, [&[20, 21], &[20, 21]], &[20, 21, 22, 23]),
        two_reference_operand(12, [&[22, 23], &[22, 23]], &[20, 21, 22, 23]),
        two_reference_operand(13, [&[22, 23], &[22, 23]], &[20, 21, 22, 23]),
    ];
    let mut selection_group = group(5, 1);
    selection_group
        .try_set_members(
            [10, 11, 12, 13]
                .into_iter()
                .map(|value| Located {
                    value,
                    offset: u64::from(value) * 11,
                })
                .collect(),
        )
        .unwrap();
    let mut selected = std::collections::HashMap::new();
    selected.insert(
        selection_group.id.clone(),
        crate::design::edge_resolve::group_edges::GroupEdges::State {
            state_id: 7,
            slots: vec![20, 21],
            unresolved: vec![operands[2].id.clone(), operands[3].id.clone()],
            inferred: false,
        },
    );
    let mut groups = [selection_group];
    let mut losses = Vec::new();
    crate::design::edge_resolve::group_edges::bind(
        &mut groups,
        &crate::design::edge_resolve::group_edges::BindInputs {
            scopes: &[],
            histories: &[],
            scope_histories: &std::collections::HashMap::new(),
            selected: &selected,
            operands: &operands,
            identities: &[],
            equal_radius_blend_groups: &std::collections::HashSet::new(),
        },
        &mut losses,
    );
    let bound = groups[0].selected.as_ref().unwrap();
    assert_eq!(bound.member_slots, vec![Some(20), Some(21), None, None]);
    assert!(bound.slots.is_empty());
    assert!(bound.member_evidence[0].is_none());
    assert!(bound.member_evidence[1].is_none());
    assert!(bound.member_evidence[2].is_some());
    assert!(bound.member_evidence[3].is_some());
}

#[test]
fn group_edges_bind_skips_peeling_when_recipe_and_identity_conflict() {
    let operands = [
        proven_operand(10, 20),
        two_reference_operand(11, [&[20, 21], &[20, 21]], &[20, 21, 22, 23]),
        two_reference_operand(12, [&[22, 23], &[22, 23]], &[20, 21, 22, 23]),
        two_reference_operand(13, [&[22, 23], &[22, 23]], &[20, 21, 22, 23]),
    ];
    let mut selection_group = group(6, 1);
    selection_group
        .try_set_members(
            [10, 11, 12, 13]
                .into_iter()
                .map(|value| Located {
                    value,
                    offset: u64::from(value) * 11,
                })
                .collect(),
        )
        .unwrap();
    let conflicting: crate::records::topology::edge_identity::DesignEdgeIdentityOperand =
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:test:edge-id-10",
            "scope_record_index": 1,
            "group_record_index": 6,
            "group_member_ordinal": 0,
            "record_index": 10,
            "byte_offset": 0,
            "class_tag": "277",
            "compact_layout": true,
            "local_id": 10,
            "local_id_offset": 23,
            "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
            "asset_id_offset": 41,
            "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e",
            "context_id_offset": 117,
            "resolved_edge_slot": 99,
        }))
        .unwrap();
    let mut selected = std::collections::HashMap::new();
    selected.insert(
        selection_group.id.clone(),
        crate::design::edge_resolve::group_edges::GroupEdges::State {
            state_id: 7,
            slots: vec![20, 21],
            unresolved: vec![operands[2].id.clone(), operands[3].id.clone()],
            inferred: false,
        },
    );
    let mut groups = [selection_group];
    let mut losses = Vec::new();
    crate::design::edge_resolve::group_edges::bind(
        &mut groups,
        &crate::design::edge_resolve::group_edges::BindInputs {
            scopes: &[],
            histories: &[],
            scope_histories: &std::collections::HashMap::new(),
            selected: &selected,
            operands: &operands,
            identities: &[conflicting],
            equal_radius_blend_groups: &std::collections::HashSet::new(),
        },
        &mut losses,
    );
    let bound = groups[0].selected.as_ref().unwrap();
    assert_eq!(bound.member_slots, vec![None, None, None, None]);
    assert!(bound.slots.is_empty());
}
