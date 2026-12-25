// SPDX-License-Identifier: Apache-2.0
//! Extrude profile lanes that bind no tagged face take the faces of the
//! feature their first Design reference names.

use crate::history::face_recipe::FaceRecipeIndex;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::{four_face_bounded_operand, tetrahedron_topology};
/// The test operand whose last three prefix operands name feature 7 and bind
/// no tagged face, as the side lanes of a profile drawn on that feature do.
fn feature_side_operand() -> DesignFaceOperand {
    let mut operand = four_face_bounded_operand();
    for reference in &mut operand.recipe_references[1..] {
        reference.design_reference = 7;
        reference.candidate_faces.clear();
    }
    operand
}
fn feature_faces(reference: i64) -> Vec<i64> {
    if reference == 7 {
        vec![100, 101, 102, 103]
    } else {
        Vec::new()
    }
}
#[test]
fn unbound_lanes_take_the_faces_their_feature_tags() {
    let topology = tetrahedron_topology();
    let operand = feature_side_operand();
    let index = FaceRecipeIndex::new(&topology);
    assert_eq!(index.resolve(&operand), None);
    assert_eq!(
        index.resolve_feature_side_lanes(&operand, &feature_faces),
        Ok(Some(100))
    );
}
