// SPDX-License-Identifier: Apache-2.0
//! The edge that a two-clause recipe tail binds beside the other rules.

use super::{recipe_edge_operand, resolved_edge_operand};
use crate::design::edge_resolve::bind_two_clause_edge;
use crate::design::edge_resolve::group_edges::{bind, BindInputs};
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupSelection, DesignMemberEvidence,
};
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::test_support::two_clause_edge_recipe::decoded_with_the_tail_alone;

#[test]
fn an_edge_of_the_tail_alone_is_stored_and_marked() {
    let mut operand = recipe_edge_operand(10, &[], &[]);
    operand.recipe_program = vec![1];
    assert!(bind_two_clause_edge(&mut operand, 17));
    assert_eq!(operand.resolved_edge_slot, Some(17));
    assert_eq!(operand.two_clause_edge_slot.0, Some(17));
    assert_eq!(resolved_edge_operand(&operand), None);
    let stored = cadmpeg_core::serde_erase::json::to_value(&operand).unwrap();
    let loaded: DesignEdgeOperand = cadmpeg_core::serde_erase::json::from_value(stored).unwrap();
    assert_eq!(loaded, operand);
}

/// The operands with the record indices 100, 101 and so on, and their group.
/// Each entry gives the edge of the tail and the edge of another rule, with
/// the state.
fn group_of(
    members: &[(Option<i64>, Option<i64>, i64)],
) -> (DesignConstructionOperandGroup, Vec<DesignEdgeOperand>) {
    let records = decoded_with_the_tail_alone(DesignFeatureKind::SurfaceExtend);
    let mut group = records.group;
    let mut listed = Vec::new();
    let mut operands = Vec::new();
    for (record, (tail, other, state)) in (100_u32..).zip(members) {
        let mut stored = cadmpeg_core::serde_erase::json::to_value(&records.operand).unwrap();
        stored["record_index"] = record.into();
        stored["recipe_record_index"] = (record + 3).into();
        stored["next_record_index"] = (record + 4).into();
        let mut operand: DesignEdgeOperand =
            cadmpeg_core::serde_erase::json::from_value(stored).unwrap();
        operand.recipe_state_id = Some(*state);
        if let Some(edge) = other {
            operand.recipe_program.clear();
            operand.resolved_edge_slot = Some(*edge);
        }
        if let Some(edge) = tail {
            if other.is_some() {
                operand.two_clause_edge_slot.0 = Some(*edge);
            } else {
                assert!(bind_two_clause_edge(&mut operand, *edge));
            }
        }
        operands.push(operand);
        listed.push(crate::records::identity::Located {
            value: record,
            offset: 1026 + 11 * u64::from(record - 100),
        });
    }
    group.try_set_members(listed).unwrap();
    (group, operands)
}

fn selection_of(members: &[(Option<i64>, Option<i64>, i64)]) -> Option<DesignGroupSelection> {
    let (group, operands) = group_of(members);
    let mut groups = [group];
    bind(
        &mut groups,
        &BindInputs {
            scopes: &[],
            histories: &[],
            scope_histories: &std::collections::HashMap::new(),
            selected: &std::collections::HashMap::new(),
            operands: &operands,
            identities: &[],
            equal_radius_blend_groups: &std::collections::HashSet::new(),
        },
        &mut Vec::new(),
    );
    let [group] = groups;
    group.selected
}

#[test]
fn a_group_stores_the_edges_that_only_the_tail_selects() {
    let whole = selection_of(&[(Some(17), None, 4), (Some(20), None, 4)]).unwrap();
    assert_eq!(whole.state_id, 4);
    assert_eq!(whole.member_slots, [Some(17), Some(20)]);
    assert_eq!(whole.slots, [17, 20]);
    assert!(whole.inferred);
    assert!(whole.member_evidence.is_empty());

    let repeated = selection_of(&[(Some(17), None, 4), (Some(17), None, 4)]).unwrap();
    assert_eq!(repeated.member_slots, [Some(17), Some(17)]);
    assert_eq!(repeated.slots, [17]);
    assert_eq!(
        repeated.member_evidence,
        [None, Some(DesignMemberEvidence::Alias)]
    );

    let apart = selection_of(&[(Some(17), None, 4), (None, None, 4), (Some(17), None, 4)]).unwrap();
    assert_eq!(apart.member_slots, [Some(17), None, Some(17)]);
    assert!(apart.slots.is_empty());
    assert_eq!(
        apart.member_evidence,
        [None, None, Some(DesignMemberEvidence::Alias)]
    );
}

/// A member with an edge of another rule, in this or another state, and a
/// member without an edge are not part of the selection.
#[test]
fn a_group_selection_of_the_tail_leaves_the_other_members_out() {
    for other in [(None, Some(20), 4), (None, Some(20), 5), (None, None, 4)] {
        let partial = selection_of(&[(Some(17), None, 4), other]).unwrap();
        assert_eq!(partial.state_id, 4);
        assert_eq!(partial.member_slots, [Some(17), None], "{other:?}");
        assert!(partial.slots.is_empty());
        assert!(partial.inferred);
        assert!(partial.member_evidence.is_empty());
    }
}

#[test]
fn a_group_without_an_edge_of_the_tail_alone_or_with_two_states_stores_none() {
    assert_eq!(selection_of(&[(None, Some(17), 4), (None, None, 4)]), None);
    assert_eq!(
        selection_of(&[(Some(17), None, 4), (Some(20), None, 5)]),
        None
    );
}

/// A member whose words match both grammars has the edge as its own edge.
#[test]
fn a_group_selection_marks_a_member_of_both_grammars() {
    let both = (Some(20), Some(20), 5);
    let own = selection_of(&[both]).unwrap();
    assert_eq!((own.state_id, own.inferred), (5, true));
    assert_eq!(own.member_slots, [Some(20)]);
    let same_state = selection_of(&[(Some(17), None, 5), both]).unwrap();
    assert_eq!(same_state.member_slots, [Some(17), Some(20)]);
    for members in [[both, (Some(17), None, 4)], [(Some(17), None, 4), both]] {
        let selected = selection_of(&members).unwrap();
        assert_eq!((selected.state_id, selected.inferred), (4, true));
        let expected = members.map(|(edge, other, _)| edge.filter(|_| other.is_none()));
        assert_eq!(selected.member_slots, expected);
    }
}

#[test]
fn an_edge_that_another_rule_selects_stays() {
    let mut operand = recipe_edge_operand(10, &[], &[]);
    operand.recipe_program = vec![1];
    operand.resolved_edge_slot = Some(20);
    let kept = operand.clone();
    assert!(!bind_two_clause_edge(&mut operand, 17));
    assert_eq!(operand, kept);
    assert_eq!(resolved_edge_operand(&operand), None);
    operand.recipe_program.clear();
    for edge in [17, 20] {
        assert!(!bind_two_clause_edge(&mut operand, edge));
        assert_eq!(operand.resolved_edge_slot, Some(20));
        assert_eq!(operand.two_clause_edge_slot.0, None);
    }
}
