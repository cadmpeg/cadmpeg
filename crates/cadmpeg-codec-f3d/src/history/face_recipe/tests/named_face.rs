// SPDX-License-Identifier: Apache-2.0
//! The face that every node of a counted recipe names.

use super::{topology_with_four_face_edge, topology_with_inner_loop};
use crate::history::face_recipe::{named_faces, FaceRecipeIndex};
use crate::test_support::history::{four_face_bounded_operand, tetrahedron_topology};
use std::collections::BTreeSet;

#[test]
fn the_operand_that_every_node_shares_names_the_face_of_the_recipe() {
    let mut operand = four_face_bounded_operand();
    assert_eq!(
        named_faces(&operand, &tetrahedron_topology()),
        BTreeSet::from([100])
    );
    let topology = topology_with_inner_loop();
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), None);
    assert_eq!(named_faces(&operand, &topology), BTreeSet::from([100]));

    operand.recipe_references[0].design_reference = -1;
    assert!(named_faces(&operand, &topology).is_empty());
}

#[test]
fn only_a_complete_boundary_binds_the_face_of_the_recipe() {
    let operand = four_face_bounded_operand();
    let complete = FaceRecipeIndex::new(&tetrahedron_topology());
    assert!(complete.binds_face(&operand, 100));
    assert!(!complete.binds_face(&operand, 101));
    let changed = FaceRecipeIndex::new(&topology_with_inner_loop());
    assert!(!changed.binds_face(&operand, 100));
}

#[test]
fn nodes_that_share_both_operands_name_no_face() {
    let mut operand = four_face_bounded_operand();
    operand.recipe_nodes.truncate(1);
    operand.recipe_program[2] = 1;
    assert!(named_faces(&operand, &tetrahedron_topology()).is_empty());
}

#[test]
fn the_closest_named_face_meets_the_faces_of_the_most_nodes() {
    let topology = topology_with_four_face_edge();
    let mut operand = four_face_bounded_operand();
    operand.recipe_references[0]
        .candidate_faces
        .push(crate::ids::brep_face_id(104));
    let named = named_faces(&operand, &topology);
    assert_eq!(named, BTreeSet::from([100, 104]));
    let index = FaceRecipeIndex::new(&topology);
    assert_eq!(index.closest_faces(&operand, &named), [100]);
}
