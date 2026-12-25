// SPDX-License-Identifier: Apache-2.0
//! A recipe of a changed boundary selects the face that its first prefix
//! operand names.

use super::{topology_with_four_face_edge, topology_with_inner_loop, FaceRecipeIndex};
use crate::history::face_recipe::own_name::named_faces;
use crate::history_records::AsmHistoricalTopology;
use crate::ids::brep_face_id;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::{
    changed_boundary_operand, face_name_tag, four_face_bounded_operand, standard_prefix_operand,
    tetrahedron_topology,
};
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use std::collections::BTreeSet;

fn own_name(operand: &DesignFaceOperand, topology: &AsmHistoricalTopology) -> Option<i64> {
    FaceRecipeIndex::new(topology)
        .resolve_own_name(operand, topology, &WorkBudget::new(10_000))
        .unwrap()
}

#[test]
fn the_first_operand_names_the_own_face_of_a_recipe() {
    let mut operand = standard_prefix_operand();
    let topology = topology_with_inner_loop();
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), None);
    assert_eq!(named_faces(&operand, &topology), BTreeSet::from([100]));

    operand.recipe_references[0].design_reference = -1;
    assert!(named_faces(&operand, &topology).is_empty());
}

#[test]
fn the_first_operand_names_the_own_face_of_a_recipe_with_one_node() {
    let mut operand = standard_prefix_operand();
    operand.recipe_nodes.truncate(1);
    operand.recipe_program[2] = 1;
    assert_eq!(
        named_faces(&operand, &tetrahedron_topology()),
        BTreeSet::from([100])
    );
}

#[test]
fn only_a_complete_boundary_binds_the_face_of_the_recipe() {
    let topology = tetrahedron_topology();
    let index = FaceRecipeIndex::new(&topology);
    assert!(index.binds_face(&standard_prefix_operand(), 100));
    assert!(!index.binds_face(&standard_prefix_operand(), 101));
    assert!(!index.binds_face(&changed_boundary_operand(), 100));
}

#[test]
fn the_closest_named_face_meets_the_faces_of_the_most_nodes() {
    let topology = topology_with_four_face_edge();
    let mut operand = standard_prefix_operand();
    operand.recipe_references[0]
        .candidate_faces
        .push(brep_face_id(104));
    let named = named_faces(&operand, &topology);
    assert_eq!(named, BTreeSet::from([100, 104]));
    let closest = FaceRecipeIndex::new(&topology)
        .closest_named_faces(&operand, &named, &WorkBudget::new(10_000))
        .unwrap();
    assert_eq!(closest, [100]);
}

#[test]
fn the_sole_named_face_of_a_changed_boundary_is_selected() {
    let topology = tetrahedron_topology();
    let operand = changed_boundary_operand();
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), None);
    assert_eq!(own_name(&operand, &topology), Some(100));
}

#[test]
fn a_prefix_of_another_form_names_no_own_face() {
    let mut operand = changed_boundary_operand();
    operand.recipe_prefix_bytes = four_face_bounded_operand().recipe_prefix_bytes;
    assert_eq!(own_name(&operand, &tetrahedron_topology()), None);
    assert!(named_faces(&operand, &tetrahedron_topology()).is_empty());
}

#[test]
fn a_node_without_the_first_operand_names_no_own_face() {
    let mut operand = changed_boundary_operand();
    operand.recipe_nodes[0]
        .recipe_structure
        .as_mut()
        .unwrap()
        .root = 3;
    assert_eq!(own_name(&operand, &tetrahedron_topology()), None);
}

#[test]
fn of_two_named_faces_the_one_that_binds_more_nodes_is_selected() {
    let mut operand = changed_boundary_operand();
    operand.recipe_references[0]
        .candidate_faces
        .push(brep_face_id(101));
    assert_eq!(own_name(&operand, &tetrahedron_topology()), Some(100));
}

#[test]
fn two_named_faces_that_bind_the_same_nodes_need_a_complete_name() {
    let mut topology = tetrahedron_topology();
    let mut operand = changed_boundary_operand();
    operand.recipe_references[0]
        .candidate_faces
        .push(brep_face_id(101));
    operand.recipe_references[1]
        .candidate_faces
        .push(brep_face_id(100));
    assert_eq!(own_name(&operand, &topology), None);
    topology.persistent_subentity_tags = vec![
        face_name_tag(100, "face0", &[0, 7]),
        face_name_tag(101, "face0", &[0]),
    ]
    .into();
    assert_eq!(own_name(&operand, &topology), Some(101));
    topology.persistent_subentity_tags = vec![
        face_name_tag(100, "face0", &[0]),
        face_name_tag(101, "face0", &[0]),
    ]
    .into();
    assert_eq!(own_name(&operand, &topology), None);

    // The operation settles which of the two faces the recipe names.
    let index = FaceRecipeIndex::new(&topology);
    let admitted = |faces: &[i64]| {
        let work = WorkBudget::new(10_000);
        let admits = |face| faces.contains(&face);
        let admitted = index.resolve_admitted_own_name(&operand, &topology, admits, &work);
        let deleted = faces.iter().copied().collect();
        let of_deleted = index.resolve_deleted_own_name(&operand, &topology, &deleted, &work);
        assert_eq!(admitted, of_deleted, "{faces:?}");
        admitted.unwrap()
    };
    assert_eq!(admitted(&[]), None);
    assert_eq!(admitted(&[100]), Some(100));
    assert_eq!(admitted(&[101, 102]), Some(101));
    assert_eq!(admitted(&[100, 101]), None);
}

#[test]
fn a_complete_name_does_not_outrank_a_face_that_binds_more_nodes() {
    let mut topology = tetrahedron_topology();
    let mut operand = changed_boundary_operand();
    operand.recipe_references[0]
        .candidate_faces
        .push(brep_face_id(101));
    topology.persistent_subentity_tags = vec![face_name_tag(101, "face0", &[0])].into();
    assert_eq!(own_name(&operand, &topology), None);
}

#[test]
fn a_face_without_a_bound_node_needs_a_complete_name() {
    let mut topology = tetrahedron_topology();
    let mut operand = changed_boundary_operand();
    for reference in &mut operand.recipe_references[1..] {
        reference.candidate_faces.clear();
    }
    assert_eq!(own_name(&operand, &topology), None);
    let mut tag = face_name_tag(100, "face0", &[0]);
    topology.persistent_subentity_tags = vec![tag.clone()].into();
    assert_eq!(own_name(&operand, &topology), Some(100));
    // A group with another discriminator does not repeat the name.
    tag.discriminator = 0x0400_0200;
    topology.persistent_subentity_tags = vec![tag].into();
    assert_eq!(own_name(&operand, &topology), None);
}

#[test]
fn a_named_face_without_a_complete_boundary_vetoes_the_selection() {
    let mut topology = tetrahedron_topology();
    topology.faces.push(104);
    let mut operand = changed_boundary_operand();
    operand.recipe_references[0]
        .candidate_faces
        .push(brep_face_id(104));
    assert_eq!(own_name(&operand, &topology), None);
}

#[test]
fn the_comparison_of_named_faces_stops_at_its_work_limit() {
    let topology = tetrahedron_topology();
    let read = FaceRecipeIndex::new(&topology).resolve_own_name(
        &changed_boundary_operand(),
        &topology,
        &WorkBudget::new(1),
    );
    assert!(matches!(read, Err(BudgetExhausted)));
}
