// SPDX-License-Identifier: Apache-2.0
//! Face recipes whose prefix ends with a closing table.

use super::deleted_group::{bind_member_of, operation_scope};
use crate::test_support::history::{
    face_name_tag, face_operand_21, tetrahedron_topology, unlocated_recipe_reference,
};
use crate::test_support::recipe_prefix::recipe_prefix;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::identity::RecordedValue;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};

/// The faces that a face recipe with the name `cut`, the references 7 and 8
/// and a closing table selects when the operation of kind `kind` changes the
/// faces `updated`. The faces 100 and 101 have this name; the face 102 has a
/// `cut` name with the reference 8 alone.
fn selected(kind: DesignFeatureKind, updated: &[i64]) -> Vec<i64> {
    let mut topology = tetrahedron_topology();
    for (face, references) in [(100, &[7, 8][..]), (101, &[7, 8][..]), (102, &[8][..])] {
        topology
            .persistent_subentity_tags
            .push(face_name_tag(face, "cut", references));
    }
    let mut operand = face_operand_21(1, &[0, -1]);
    operand.recipe_kind = ConstructionRecipeKind::Face;
    operand.recipe_prefix_bytes = recipe_prefix(&[&[("cut", &[7, 8])]], &[&[("", &[9])]]).into();
    operand.recipe_references = [7, 8]
        .map(|reference| unlocated_recipe_reference(1, "cut", reference, &[]))
        .to_vec();
    let recipe = ConstructionRecipe {
        id: operand.recipe_id.clone(),
        byte_offset: 0,
        kind: ConstructionRecipeKind::Face,
        design: None,
        recipe_index: 0,
        record_index: Some(RecordedValue {
            value: 8,
            offset: 0,
        }),
    };
    let (faces, _) = bind_member_of(
        &operation_scope(kind),
        &[21],
        operand,
        (topology.clone(), topology),
        updated,
        &[recipe],
    );
    faces
}

#[test]
fn the_own_reference_selects_the_faces_that_repeat_every_reference() {
    assert_eq!(
        selected(DesignFeatureKind::Mirror, &[100, 101, 102]),
        [100, 101]
    );
}

#[test]
fn a_face_that_the_names_settle_stays_selected() {
    assert_eq!(selected(DesignFeatureKind::Mirror, &[101]), [101]);
}

#[test]
fn the_own_reference_selects_no_tool_of_a_split() {
    assert!(selected(DesignFeatureKind::Split, &[100, 101, 102]).is_empty());
}
