// SPDX-License-Identifier: Apache-2.0
//! The stored form of an edge operand.

use cadmpeg_core::serde_erase::json;

#[test]
fn a_stored_edge_operand_keeps_the_edges_that_its_recipe_clauses_bind() {
    let bare = cadmpeg_core::json!({
        "id": "f3d:native:edge-operand#0", "scope_record_index": 1,
        "scope_reference_ordinal": 0, "record_index": 2, "byte_offset": 10,
        "class_tag": "346", "paired_byte_offset": 20, "paired_class_tag": "262",
        "recipe_record_index": 5, "recipe_record_byte_offset": 30,
        "recipe_id": "recipe", "recipe_prefix_offset": 41,
        "recipe_prefix_bytes": "", "recipe_references": [],
        "recipe_program_offset": 50, "recipe_program": [1, 2],
        "resolved_edge_slot": 12,
        "next_record_index": 6, "next_byte_offset": 200
    });
    let mut operand: super::DesignEdgeOperand = json::from_value(bare.clone()).unwrap();
    assert!(operand.clause_edge_slots.is_empty());
    assert_eq!(operand.two_clause_edge_slot.0, None);
    assert_eq!(json::to_value(&operand).unwrap(), bare);

    operand.clause_edge_slots = vec![12, 14];
    operand.two_clause_edge_slot.0 = Some(12);
    let stored = json::to_value(&operand).unwrap();
    let owned = super::DesignEdgeOperandDraft::from(operand.clone());
    assert_eq!(stored, json::to_value(&owned).unwrap());
    let restored: super::DesignEdgeOperand = json::from_value(stored).unwrap();
    assert_eq!(restored, operand);
    assert_eq!(restored.two_clause_edge_slot.0, Some(12));
}
