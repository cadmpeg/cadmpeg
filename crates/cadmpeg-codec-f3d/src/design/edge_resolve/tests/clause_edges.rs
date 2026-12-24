// SPDX-License-Identifier: Apache-2.0
//! Treatment groups whose members' endpoint clauses bind several edges.

use super::{group, recipe_edge_operand, treatment_edges, GroupEdges};
use crate::design::edge_resolve::clause_edge_group_assignment;
use crate::records::topology::edge_identity::DesignEdgeOperand;

fn member(record_index: u32, clause_edges: &[i64]) -> DesignEdgeOperand {
    let mut operand = recipe_edge_operand(record_index, &[], &[]);
    operand.clause_edge_slots = clause_edges.to_vec();
    if let [edge] = clause_edges {
        operand.resolved_edge_slot = Some(*edge);
    }
    operand
}

/// The edges that a group selects whose members' clauses bind `candidates`.
fn select(candidates: &[&[i64]]) -> Option<Vec<i64>> {
    let operands = (10..)
        .zip(candidates)
        .map(|(record_index, edges)| member(record_index, edges))
        .collect::<Vec<_>>();
    let operands = operands.iter().collect::<Vec<_>>();
    crate::test_support::with_decode_context(|ctx| clause_edge_group_assignment(&operands, ctx))
        .unwrap()
}

/// The edges of a one-member treatment group whose recipe has no standard
/// structure and binds `clause_edges`.
fn select_without_structure(clause_edges: &[i64]) -> GroupEdges {
    let selection_group = group(2, 10);
    let mut operand = member(10, clause_edges);
    operand.recipe_program = vec![-1, -1, 2, 0, -1, 1, -1, 0, -1];
    operand.recipe_state_id = Some(7);
    treatment_edges(
        &selection_group,
        std::slice::from_ref(&selection_group),
        &[operand],
        &[],
        Some(7),
        None,
    )
    .unwrap()
}

#[test]
fn a_group_takes_the_edge_that_a_recipe_without_structure_binds() {
    let GroupEdges::State {
        state_id: 7,
        slots,
        unresolved,
        ..
    } = select_without_structure(&[12])
    else {
        panic!("the group selects the bound edge");
    };
    assert_eq!(slots.as_slice(), &[12]);
    assert!(unresolved.is_empty());
    assert!(matches!(select_without_structure(&[]), GroupEdges::Unread));
}

#[test]
fn a_member_with_several_edges_stays_open_beside_a_member_with_one() {
    let mut selection_group = group(2, 10);
    selection_group
        .try_set_members(
            [10, 11]
                .into_iter()
                .map(|value| crate::records::identity::Located {
                    value,
                    offset: u64::from(value) * 11,
                })
                .collect(),
        )
        .unwrap();
    let operands = [member(10, &[12]), member(11, &[11, 13])];
    let selection = treatment_edges(
        &selection_group,
        std::slice::from_ref(&selection_group),
        &operands,
        &[],
        Some(7),
        None,
    )
    .unwrap();
    let GroupEdges::State {
        slots, unresolved, ..
    } = selection
    else {
        panic!("the group keeps the edge of its first member");
    };
    assert_eq!(slots, [12]);
    assert_eq!(unresolved, [operands[1].id.as_str()]);
}

#[test]
fn members_take_distinct_edges_in_member_order() {
    assert_eq!(select(&[&[12], &[11, 12]]), Some(vec![12, 11]));
}

#[test]
fn members_with_as_many_edges_as_members_select_all_of_them() {
    assert_eq!(
        select(&[&[13], &[11, 12], &[11, 12]]),
        Some(vec![11, 12, 13])
    );
}

#[test]
fn members_with_more_edges_than_members_select_no_set() {
    assert_eq!(select(&[&[11, 12, 13], &[11, 12, 13]]), None);
}

#[test]
fn members_that_cannot_take_distinct_edges_select_no_set() {
    assert_eq!(select(&[&[11], &[11], &[12, 13]]), None);
}

#[test]
fn a_member_whose_clauses_bind_no_edge_leaves_the_group_to_other_proofs() {
    assert_eq!(select(&[&[11, 12], &[]]), None);
}
