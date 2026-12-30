// SPDX-License-Identifier: Apache-2.0
use super::{group, group_with_members, recipe_edge_operand, treatment_edges, GroupEdges};

#[test]
fn standard_recipe_group_keeps_proven_members_and_unresolved_recipe_identity() {
    let selection_group = group_with_members(2, &[10, 11]);
    let mut first = recipe_edge_operand(10, &[], &[]);
    first.recipe_state_id = Some(7);
    first.recipe_structure = Some(
        cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure {
            root: 1,
            sides: vec![
                cadmpeg_f3d_native::records::topology::edge_recipe::DesignTopologyRecipeSide {
                    header_value: 1,
                    scalars: Vec::new(),
                    payload_prefix: vec![0],
                    entries: Vec::new(),
                },
            ],
        },
    );
    first.resolved_edge_slot = Some(17);
    let mut second = recipe_edge_operand(11, &[], &[]);
    second.recipe_state_id = Some(7);
    second.recipe_structure = first.recipe_structure.clone();
    second.terminal_reference_edge_slots = vec![vec![18], vec![19]];
    let selected = treatment_edges(
        &selection_group,
        std::slice::from_ref(&selection_group),
        &[first, second.clone()],
        &[],
        Some(7),
        None,
    );
    let GroupEdges::State {
        state_id: 7,
        slots,
        unresolved,
        ..
    } = selected
    else {
        panic!("partial historical selection");
    };
    assert_eq!(slots.as_slice(), &[17]);
    assert_eq!(unresolved, [second.id.as_str()]);
}
