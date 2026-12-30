// SPDX-License-Identifier: Apache-2.0
//! Face recipes whose prefix ends with a closing table.

use super::deleted_group::{bind_operation, bind_recipe_member, operation_scope};
use crate::design::decode::dimension_frames::decode_recipe_references;
use crate::design::decode::own_reference::precedes_closing_table;
use crate::test_support::history::{
    face_name_tag, face_operand_21, four_face_bounded_operand, tetrahedron_topology,
    unlocated_recipe_reference,
};
use crate::test_support::recipe_prefix::{grouped_recipe_prefix, recipe_prefix, Name};
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::identity::RecordedValue;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};

/// The faces that a recipe of kind `kind` selects when the operation changes
/// the faces `updated`. Its first operand names the faces 100 and 101. Its
/// last operand names the face 102 by the own reference 8.
fn selected(kind: ConstructionRecipeKind, closing_table: bool, updated: &[i64]) -> Vec<i64> {
    let mut topology = tetrahedron_topology();
    for (face, token, reference) in [(100, "31", 7), (101, "31", 7), (102, "32", 8)] {
        topology
            .persistent_subentity_tags
            .push(face_name_tag(face, token, &[reference]));
    }
    let table: &[&[Name<'_>]] = if closing_table { &[&[("", &[9])]] } else { &[] };
    let mut operand = face_operand_21(1, &[0, -1]);
    operand.recipe_kind = kind;
    operand.recipe_prefix_bytes = recipe_prefix(&[&[("31", &[7])], &[("32", &[8])]], table).into();
    assert_eq!(
        precedes_closing_table(&operand.recipe_prefix_bytes),
        closing_table
    );
    operand.recipe_references = [("31", 7), ("32", 8)]
        .map(|(token, reference)| unlocated_recipe_reference(1, token, reference, &[]))
        .to_vec();
    let recipe = ConstructionRecipe {
        id: operand.recipe_id.clone(),
        byte_offset: 0,
        kind,
        design: None,
        recipe_index: 0,
        record_index: Some(RecordedValue {
            value: 8,
            offset: 0,
        }),
    };
    let (faces, _) = bind_recipe_member(
        &operation_scope(DesignFeatureKind::Mirror),
        &[21],
        (operand, &[recipe]),
        (topology.clone(), topology),
        updated,
    );
    faces
}

#[test]
fn the_face_of_the_last_operand_is_no_pick_of_a_recipe_with_a_closing_table() {
    for kind in [
        ConstructionRecipeKind::Face,
        ConstructionRecipeKind::BoundedFace,
    ] {
        assert_eq!(selected(kind, false, &[100, 101, 102]), [102], "{kind:?}");
        assert!(
            selected(kind, true, &[100, 101, 102]).is_empty(),
            "{kind:?}"
        );
    }
}

#[test]
fn the_names_of_a_recipe_with_a_closing_table_select_the_changed_face() {
    assert_eq!(selected(ConstructionRecipeKind::Face, true, &[101]), [101]);
}

/// Operand one has two names, so its ordinal differs from that of its second
/// name.
#[test]
fn an_extrude_profile_with_a_grouped_prefix_takes_the_face_that_its_nodes_bind() {
    let mut topology = tetrahedron_topology();
    let names: [(i64, &str, &[i64]); 4] = [
        (100, "9", &[7]),
        (101, "26", &[9, 11]),
        (102, "3", &[8]),
        (103, "4", &[8]),
    ];
    for (face, token, references) in names {
        topology
            .persistent_subentity_tags
            .push(face_name_tag(face, token, references));
    }
    let operands: &[&[Name<'_>]] = &[
        &[("9", &[7])],
        &[("2", &[8]), ("26", &[9, 11])],
        &[("3", &[8])],
        &[("4", &[8])],
    ];
    let tables: [&[&[Name<'_>]]; 2] = [&[], &[&[("", &[12])]]];
    for table in tables {
        let prefix = grouped_recipe_prefix(operands, table);
        let mut operand = four_face_bounded_operand();
        operand.recipe_references = decode_recipe_references(&prefix, 0);
        operand.recipe_prefix_bytes = prefix.into();
        let (faces, _) = bind_operation(
            DesignFeatureKind::Extrude,
            operand,
            (topology.clone(), topology.clone()),
            &[100, 101],
        );
        assert_eq!(faces, [100], "{table:?}");
    }
}

/// The first operand stores the slot of face 102 as its Design reference.
#[test]
fn the_design_references_of_a_grouped_prefix_with_a_closing_table_are_no_face_slots() {
    let operands: &[&[Name<'_>]] = &[
        &[("9", &[102])],
        &[("2", &[8])],
        &[("3", &[8])],
        &[("4", &[8])],
    ];
    let cases: [(&[&[Name<'_>]], &[i64]); 2] = [(&[], &[102]), (&[&[("", &[12])]], &[])];
    for (table, expected) in cases {
        let prefix = grouped_recipe_prefix(operands, table);
        let mut operand = face_operand_21(1, &[0, -1]);
        operand.recipe_references = decode_recipe_references(&prefix, 0);
        operand.recipe_prefix_bytes = prefix.into();
        let topology = tetrahedron_topology();
        let (faces, _) = bind_operation(
            DesignFeatureKind::Mirror,
            operand,
            (topology.clone(), topology),
            &[102],
        );
        assert_eq!(faces, expected, "{table:?}");
    }
}
