// SPDX-License-Identifier: Apache-2.0
//! The edge that a two-clause recipe tail binds beside the other rules.

use super::{recipe_edge_operand, resolved_edge_operand};
use crate::design::edge_resolve::bind_two_clause_edge;

#[test]
fn an_edge_of_the_tail_alone_reaches_the_design_layer() {
    let mut operand = recipe_edge_operand(10, &[], &[]);
    operand.recipe_program = vec![1];
    assert!(bind_two_clause_edge(&mut operand, 17));
    assert_eq!(operand.resolved_edge_slot, Some(17));
    assert_eq!(resolved_edge_operand(&operand), Some(17));
    let stored = cadmpeg_core::serde_erase::json::to_value(&operand).unwrap();
    let loaded: crate::records::topology::edge_identity::DesignEdgeOperand =
        cadmpeg_core::serde_erase::json::from_value(stored).unwrap();
    assert_eq!(loaded, operand);
    assert_eq!(resolved_edge_operand(&loaded), Some(17));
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
}
