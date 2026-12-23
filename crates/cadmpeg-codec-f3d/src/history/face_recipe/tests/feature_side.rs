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

#[test]
fn feature_side_lanes_require_one_bound_lane() {
    let topology = tetrahedron_topology();
    let mut operand = feature_side_operand();
    operand.recipe_references[0].candidate_faces.clear();
    operand.recipe_references[0].design_reference = 8;
    assert_eq!(
        FaceRecipeIndex::new(&topology).resolve_feature_side_lanes(&operand, &feature_faces),
        Ok(None)
    );
}

#[test]
fn feature_side_lanes_refuse_negative_references_and_missing_nodes() {
    let topology = tetrahedron_topology();
    let index = FaceRecipeIndex::new(&topology);
    let mut operand = feature_side_operand();
    operand.recipe_references[1].design_reference = -7;
    assert_eq!(
        index.resolve_feature_side_lanes(&operand, &feature_faces),
        Ok(None)
    );
    let mut operand = feature_side_operand();
    operand.recipe_nodes.pop();
    assert_eq!(
        index.resolve_feature_side_lanes(&operand, &feature_faces),
        Ok(None)
    );
}

#[test]
fn feature_side_lanes_leave_a_tagged_lane_as_it_is() {
    let topology = tetrahedron_topology();
    let mut operand = feature_side_operand();
    // The second prefix operand keeps its tagged face 101, so only the third
    // and fourth take the faces of feature 7.
    operand.recipe_references[1].candidate_faces = vec![crate::ids::brep_face_id(101)];
    assert_eq!(
        FaceRecipeIndex::new(&topology).resolve_feature_side_lanes(&operand, &feature_faces),
        Ok(Some(100))
    );
}
