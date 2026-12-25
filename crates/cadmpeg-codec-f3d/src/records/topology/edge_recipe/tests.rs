// SPDX-License-Identifier: Apache-2.0
//! Edge-recipe selector contexts, recipe structures and their sidecar counts.

use cadmpeg_core::serde_erase::json;

fn selector_context() -> super::DesignEdgeRecipeSelectorContext {
    json::from_value(cadmpeg_core::json!({
        "selector": 3,
        "clause_entries": [null],
        "clause_triplet_edge_slots": [null],
        "incidence_matching_edge_slots": [7],
        "unique_incidence_edge_slot": 7,
        "boundary_count_matching_edge_slots": [7, 8]
    }))
    .unwrap()
}

fn surface_patch_clause() -> super::DesignSurfacePatchRecipeClause {
    serde_json::from_str(r#"{"fields":[[0],[0],[2,0],[0,0],[0],[0,0]],"face_reference_ordinals":[0,0],"edge_reference_ordinals":[0,0],"payload_entry_count":0,"entries":[]}"#).unwrap()
}

fn topology_recipe_side() -> super::DesignTopologyRecipeSide {
    serde_json::from_str(r#"{"field_count":2,"header_value":1,"scalars":[0],"payload_prefix":[0],"payload_entry_count":0,"entries":[]}"#).unwrap()
}

#[test]
fn edge_recipe_selector_context_borrowed_wire_matches_owned_wire_bytes() {
    let context = selector_context();
    let owned = super::DesignEdgeRecipeSelectorContextWire::from(context.clone());
    assert_eq!(
        json::to_vec(&context).unwrap(),
        json::to_vec(&owned).unwrap()
    );
}

#[test]
fn edge_recipe_selector_context_native_retained_limit_refuses_before_clone() {
    let context = selector_context();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:selector-context#0",
        &context,
        "design_parameter_scopes",
        &super::EDGE_RECIPE_SELECTOR_CONTEXT_CLONE_COUNT,
    );
}

#[test]
fn surface_patch_structure_borrowed_wire_matches_owned_wire_bytes() {
    let structure = super::DesignSurfacePatchRecipeStructure {
        clauses: [surface_patch_clause(), surface_patch_clause()],
    };
    let owned = super::DesignSurfacePatchRecipeStructureWire::from(structure.clone());
    assert_eq!(
        json::to_vec(&structure).unwrap(),
        json::to_vec(&owned).unwrap()
    );
}

#[test]
fn surface_patch_structure_native_retained_limit_refuses_before_clone() {
    let structure = super::DesignSurfacePatchRecipeStructure {
        clauses: [surface_patch_clause(), surface_patch_clause()],
    };
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:surface-patch-structure#0",
        &structure,
        "design_parameter_scopes",
        &super::SURFACE_PATCH_STRUCTURE_CLONE_COUNT,
    );
}

#[test]
fn surface_patch_clause_borrowed_wire_matches_owned_wire_bytes() {
    let clause = surface_patch_clause();
    let owned = super::DesignSurfacePatchRecipeClauseWire::from(clause.clone());
    assert_eq!(
        json::to_vec(&clause).unwrap(),
        json::to_vec(&owned).unwrap()
    );
}

#[test]
fn surface_patch_clause_native_retained_limit_refuses_before_clone() {
    let clause = surface_patch_clause();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:surface-patch-clause#0",
        &clause,
        "design_parameter_scopes",
        &super::SURFACE_PATCH_CLAUSE_CLONE_COUNT,
    );
}

#[test]
fn topology_recipe_side_borrowed_wire_matches_owned_wire_bytes() {
    let side = topology_recipe_side();
    let owned = super::DesignTopologyRecipeSideWire::from(side.clone());
    assert_eq!(json::to_vec(&side).unwrap(), json::to_vec(&owned).unwrap());
}

#[test]
fn topology_recipe_side_native_retained_limit_refuses_before_clone() {
    let side = topology_recipe_side();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:topology-recipe-side#0",
        &side,
        "design_parameter_scopes",
        &super::TOPOLOGY_RECIPE_SIDE_CLONE_COUNT,
    );
}
