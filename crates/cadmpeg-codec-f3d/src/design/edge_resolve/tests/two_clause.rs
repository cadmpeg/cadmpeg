// SPDX-License-Identifier: Apache-2.0
//! Edges that a two-clause recipe tail selects.

use super::{
    alternate_patch_operand, resolved_edge_operand, surface_patch_grouped_recipe_edges,
    SurfacePatchRecipeEdges,
};
use cadmpeg_core::serde_erase::json;

#[test]
fn a_two_clause_operand_prefers_the_edge_of_its_own_tail() {
    let (mut operand, _) = alternate_patch_operand();
    operand.recipe_program = vec![1];
    operand.recipe_structure = None;
    operand.resolved_edge_slot = Some(17);
    assert_eq!(resolved_edge_operand(&operand), Some(17));

    let side = |header_value, scalars: [i32; 2]| {
        json::from_value(cadmpeg_core::json!({
            "field_count": 3,
            "header_value": header_value,
            "scalars": scalars,
            "payload_prefix": [0],
            "payload_entry_count": 0,
            "entries": []
        }))
        .expect("terminal edge recipe side")
    };
    operand.resolved_edge_slot = None;
    operand.recipe_reference_contexts.clear();
    operand.recipe_structure = Some(
        crate::records::topology::edge_recipe::DesignEdgeRecipeStructure {
            root: 2,
            sides: vec![side(0, [2, 1]), side(0, [1, 3])],
        },
    );
    operand.terminal_reference_edge_slots = vec![vec![25, 38], vec![25, 35], vec![35, 39]];
    operand.terminal_boundary_edge_slots = vec![25, 35, 38, 39];
    assert_eq!(resolved_edge_operand(&operand), Some(25));
}

#[test]
fn a_patch_member_counts_an_edge_that_two_design_references_list_once() {
    let (mut operand, boundary) = alternate_patch_operand();
    let expected = surface_patch_grouped_recipe_edges(&[&operand], std::slice::from_ref(&boundary));
    assert!(matches!(expected, SurfacePatchRecipeEdges::Resolved(_)));
    operand.recipe_references[0].operand_offset = Some(1);
    let repeated = operand.recipe_references[0].clone();
    operand.recipe_references.insert(1, repeated);
    assert_eq!(
        surface_patch_grouped_recipe_edges(&[&operand], &[boundary]),
        expected
    );
}
