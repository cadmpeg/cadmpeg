// SPDX-License-Identifier: Apache-2.0
//! Treatment groups whose members' endpoint clauses bind several edges.

use super::recipe_edge_operand;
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
