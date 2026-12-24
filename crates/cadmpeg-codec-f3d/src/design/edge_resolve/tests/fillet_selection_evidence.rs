// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::default_trait_access)]

use super::super::group_edges;
use super::{fixed_scope, group, identity, recipe_edge_operand, recipe_reference};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use crate::records::topology::construction::{
    DesignMemberEvidence, DesignUnresolvedMember, DesignUnresolvedMemberReason,
};
use crate::records::topology::fillet::HistoricalBinding;
use cadmpeg_core::serde_erase::json;
use std::collections::HashMap;

#[test]
fn historical_fillet_selection_evidence_covers_alias_partial_conflict_ambiguity_and_other_evaluation(
) {
    let scopes = [fixed_scope()];
    let two_member_group = || {
        let mut g = group(2, 10);
        let mut wire = json::to_value(&g).unwrap();
        wire["members"] = cadmpeg_core::json!([10, 11]);
        wire["member_offsets"] = cadmpeg_core::json!([0, 11]);
        wire["role"] = cadmpeg_core::json!(
            crate::records::topology::extrude_selection::DesignOperandRole::BODIES_B.raw()
        );
        g = json::from_value(wire).unwrap();
        g
    };
    let history = crate::test_support::history::history(
        "f3d:test:history".into(),
        0,
        None,
        false,
        vec![(
            crate::history_records::AsmDeltaState {
                id: "f3d:test:state-7".into(),
                parent: "f3d:test:history".into(),
                byte_offset: 0,
                state_id: 7,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: None,
                node_index: 7,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(Default::default()),
            Vec::new(),
        )],
    );
    let histories = [history];
    let scope_histories =
        std::collections::HashMap::from([(scopes[0].id.clone(), histories[0].id.clone())]);

    // 1. Alias case: two identity operands resolving to the same slot 17 -> complete selection [17] with Alias on member 1.
    let mut id0 = identity(10, &[]);
    id0.group_member_ordinal = 0;
    id0.resolved_edge_slot = Some(17);
    let mut id1 = identity(11, &[]);
    id1.group_member_ordinal = 1;
    id1.resolved_edge_slot = Some(17);
    let mut bound = [two_member_group()];
    let ids_alias = [id0.clone(), id1];
    let resolved = crate::test_support::with_decode_context(|ctx| {
        group_edges::resolve(
            ctx,
            group_edges::Sources {
                scopes: &scopes,
                groups: &bound,
                radius_groups: &[],
                operands: &[],
                identities: &ids_alias,
                vertices: &[],
                owners: &[],
                parameters: &[],
                boundaries: &[],
            },
            (&histories, &HashMap::new()),
            &mut Vec::new(),
        )
        .map(group_edges::Resolved::into_groups)
    })
    .unwrap();
    group_edges::bind(
        &mut bound,
        &group_edges::BindInputs {
            scopes: &scopes,
            histories: &histories,
            scope_histories: &scope_histories,
            selected: &resolved,
            operands: &[],
            identities: &ids_alias,
            equal_radius_blend_groups: &std::collections::HashSet::default(),
        },
        &mut Vec::new(),
    );
    let alias_sel = bound[0].selected.as_ref().expect("alias selection");
    assert_eq!(alias_sel.slots, [17]);
    assert_eq!(alias_sel.member_slots, [Some(17), Some(17)]);
    assert_eq!(
        alias_sel.member_evidence,
        [None, Some(DesignMemberEvidence::Alias)]
    );

    // 2. Partial identity selection: member 0 resolves to 17, member 1 belongs to another evaluation (state 3 != 7).
    let mut diff_eval_id = identity(11, &[]);
    diff_eval_id.group_member_ordinal = 1;
    diff_eval_id.historical = Some(HistoricalBinding {
        kind: AsmHistoricalEntityKind::Edge,
        entity_ref: 99,
        state_ids: vec![3],
    });
    let mut bound = [two_member_group()];
    let ids_diff = [id0.clone(), diff_eval_id];
    let resolved = crate::test_support::with_decode_context(|ctx| {
        group_edges::resolve(
            ctx,
            group_edges::Sources {
                scopes: &scopes,
                groups: &bound,
                radius_groups: &[],
                operands: &[],
                identities: &ids_diff,
                vertices: &[],
                owners: &[],
                parameters: &[],
                boundaries: &[],
            },
            (&histories, &HashMap::new()),
            &mut Vec::new(),
        )
        .map(group_edges::Resolved::into_groups)
    })
    .unwrap();
    group_edges::bind(
        &mut bound,
        &group_edges::BindInputs {
            scopes: &scopes,
            histories: &histories,
            scope_histories: &scope_histories,
            selected: &resolved,
            operands: &[],
            identities: &ids_diff,
            equal_radius_blend_groups: &std::collections::HashSet::default(),
        },
        &mut Vec::new(),
    );
    let partial_diff = bound[0].selected.as_ref().expect("partial selection");
    assert!(partial_diff.slots.is_empty());
    assert_eq!(partial_diff.member_slots, [Some(17), None]);
    assert_eq!(
        partial_diff.member_evidence,
        [
            None,
            Some(DesignMemberEvidence::Unresolved(DesignUnresolvedMember {
                reason: DesignUnresolvedMemberReason::DifferentEvaluation,
                candidate_slots: Vec::new(),
            }))
        ]
    );

    // 3. Conflicting (recipe, identity) on member 1 preserves member 0 (17) and marks ConflictingIdentities.
    let mut op0 = recipe_edge_operand(10, &[], &[]);
    op0.resolved_edge_slot = Some(17);
    let mut op1 = recipe_edge_operand(11, &[], &[]);
    op1.resolved_edge_slot = Some(18);
    let mut id1_conflict = identity(11, &[]);
    id1_conflict.group_member_ordinal = 1;
    id1_conflict.resolved_edge_slot = Some(19);
    let mut bound = [two_member_group()];
    let ops_conflict = [op0, op1];
    let ids_conflict = [id0, id1_conflict];
    let resolved = crate::test_support::with_decode_context(|ctx| {
        group_edges::resolve(
            ctx,
            group_edges::Sources {
                scopes: &scopes,
                groups: &bound,
                radius_groups: &[],
                operands: &ops_conflict,
                identities: &ids_conflict,
                vertices: &[],
                owners: &[],
                parameters: &[],
                boundaries: &[],
            },
            (&histories, &HashMap::new()),
            &mut Vec::new(),
        )
        .map(group_edges::Resolved::into_groups)
    })
    .unwrap();
    group_edges::bind(
        &mut bound,
        &group_edges::BindInputs {
            scopes: &scopes,
            histories: &histories,
            scope_histories: &scope_histories,
            selected: &resolved,
            operands: &ops_conflict,
            identities: &ids_conflict,
            equal_radius_blend_groups: &std::collections::HashSet::default(),
        },
        &mut Vec::new(),
    );
    let conflict_sel = bound[0].selected.as_ref().expect("conflict selection");
    assert!(conflict_sel.slots.is_empty());
    assert_eq!(conflict_sel.member_slots, [Some(17), None]);
    assert_eq!(
        conflict_sel.member_evidence,
        [
            None,
            Some(DesignMemberEvidence::Unresolved(DesignUnresolvedMember {
                reason: DesignUnresolvedMemberReason::ConflictingIdentities,
                candidate_slots: vec![18, 19],
            }))
        ]
    );

    // 4. Multiple candidates on member 1 alongside NotFound on member 0 when 0 members resolve.
    let op0_missing = recipe_edge_operand(10, &[], &[]);
    let mut op1_ambig = recipe_edge_operand(11, &[], &[]);
    op1_ambig.recipe_selectors = vec![
        crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext {
            selector: 0,
            clauses: Vec::new(),
            incidence_matching_edge_slots: vec![21, 22],
            boundary_count_matching_edge_slots: Vec::new(),
        },
    ];
    op1_ambig.recipe_references = vec![recipe_reference(&[21, 22, 23])];
    let mut bound = [two_member_group()];
    let ops_ambig = [op0_missing, op1_ambig];
    let resolved = crate::test_support::with_decode_context(|ctx| {
        group_edges::resolve(
            ctx,
            group_edges::Sources {
                scopes: &scopes,
                groups: &bound,
                radius_groups: &[],
                operands: &ops_ambig,
                identities: &[],
                vertices: &[],
                owners: &[],
                parameters: &[],
                boundaries: &[],
            },
            (&histories, &HashMap::new()),
            &mut Vec::new(),
        )
        .map(group_edges::Resolved::into_groups)
    })
    .unwrap();
    group_edges::bind(
        &mut bound,
        &group_edges::BindInputs {
            scopes: &scopes,
            histories: &histories,
            scope_histories: &scope_histories,
            selected: &resolved,
            operands: &ops_ambig,
            identities: &[],
            equal_radius_blend_groups: &std::collections::HashSet::default(),
        },
        &mut Vec::new(),
    );
    let zero_resolved = bound[0].selected.as_ref().expect("zero resolved selection");
    assert!(zero_resolved.slots.is_empty());
    assert_eq!(zero_resolved.member_slots, [None, None]);
    assert_eq!(
        zero_resolved.member_evidence,
        [
            Some(DesignMemberEvidence::Unresolved(DesignUnresolvedMember {
                reason: DesignUnresolvedMemberReason::NotFound,
                candidate_slots: Vec::new(),
            })),
            Some(DesignMemberEvidence::Unresolved(DesignUnresolvedMember {
                reason: DesignUnresolvedMemberReason::MultipleCandidates,
                candidate_slots: vec![21, 22],
            })),
        ]
    );
}

#[test]
fn a_partial_fillet_group_leaves_a_free_edge_without_a_member() {
    let mut members = group(2, 10);
    members
        .try_set_members(
            [10, 11, 12]
                .map(|value| crate::records::identity::Located {
                    value,
                    offset: u64::from(value) * 11,
                })
                .to_vec(),
        )
        .unwrap();
    // The identity of the member 11 names the edge 21. No member states 25.
    let mut identified = identity(11, &[]);
    identified.resolved_edge_slot = Some(21);
    let operands = [10, 11, 12].map(|record_index| recipe_edge_operand(record_index, &[], &[]));
    let selected = std::collections::HashMap::from([(
        members.id.clone(),
        group_edges::GroupEdges::State {
            state_id: 7,
            slots: vec![21, 25],
            unresolved: vec![operands[2].id.clone()],
            inferred: false,
        },
    )]);
    group_edges::bind(
        std::slice::from_mut(&mut members),
        &group_edges::BindInputs {
            scopes: &[fixed_scope()],
            histories: &[],
            scope_histories: &std::collections::HashMap::new(),
            selected: &selected,
            operands: &operands,
            identities: &[identified],
            equal_radius_blend_groups: &std::collections::HashSet::new(),
        },
        &mut Vec::new(),
    );
    let selected = members.selected.expect("partial selection");
    assert_eq!(selected.member_slots, [None, Some(21), None]);
}
