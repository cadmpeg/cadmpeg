// SPDX-License-Identifier: Apache-2.0
//! A recipe of a changed boundary selects the face that its first prefix
//! operand names.

use super::{topology_with_four_face_edge, topology_with_inner_loop, FaceRecipeIndex};
use crate::history::face_recipe::own_name::{named_faces, repeated_names};
use crate::history_records::AsmHistoricalTopology;
use crate::ids::brep_face_id;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::{
    changed_boundary_operand, face_name_tag, face_operand_21, four_face_bounded_operand,
    standard_prefix_operand, tetrahedron_topology, unlocated_recipe_reference,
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

#[test]
fn a_simple_recipe_keeps_the_faces_that_repeat_its_whole_reference_lists() {
    let repeated = |names: &[(&str, &[i64])]| {
        let mut operand = face_operand_21(1, &[0, -1]);
        operand.resolved_face_slots = vec![100, 101, 102, 103];
        for (ordinal, (token, numbers)) in (0_u64..).zip(names) {
            for number in *numbers {
                let mut reference = unlocated_recipe_reference(1, token, *number, &[]);
                reference.operand_offset = Some(1);
                reference.token_offset = 10 + ordinal;
                operand.recipe_references.push(reference);
            }
        }
        let topology = AsmHistoricalTopology {
            persistent_subentity_tags: vec![
                face_name_tag(100, "side", &[3, 7, 8]),
                face_name_tag(101, "side", &[3, 7]),
                face_name_tag(101, "cap", &[7]),
                face_name_tag(102, "cap", &[7]),
                face_name_tag(103, "side", &[7]),
            ]
            .into(),
            ..AsmHistoricalTopology::default()
        };
        repeated_names(&operand, &topology, &WorkBudget::new(1_000)).unwrap()
    };
    assert_eq!(repeated(&[("side", &[3, 7])]), BTreeSet::from([101]));
    assert_eq!(repeated(&[("cap", &[7])]), BTreeSet::from([101, 102]));
    assert_eq!(
        repeated(&[("side", &[3, 7]), ("cap", &[7])]),
        BTreeSet::from([101])
    );
    assert!(repeated(&[("side", &[7]), ("cap", &[7])]).is_empty());
}
