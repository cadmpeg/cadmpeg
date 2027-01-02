// SPDX-License-Identifier: Apache-2.0
//! A recipe of a changed boundary selects the face that its first prefix
//! operand names.

use super::FaceRecipeIndex;
use crate::history::face_recipe::own_name::{
    current_own_face, face_before_change, repeated_names, stored_own_names,
};
use crate::test_support::history::{
    changed_boundary_operand, face_name_tag, face_operand_21, standard_prefix_operand,
    tetrahedron_topology, unlocated_recipe_reference,
};
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::ids::brep_face_id;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use std::collections::{BTreeSet, HashSet};

fn own_name(operand: &DesignFaceOperand, topology: &AsmHistoricalTopology) -> Option<i64> {
    FaceRecipeIndex::new(topology)
        .resolve_own_name(operand, topology, &WorkBudget::new(10_000))
        .unwrap()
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
        let deleted: HashSet<i64> = faces.iter().copied().collect();
        let of_deleted = index.resolve_deleted_own_name(&operand, &topology, &deleted, &work);
        let of_deleted = of_deleted.map(|read| read.map(|(face, _)| face));
        assert_eq!(admitted, of_deleted, "{faces:?}");
        admitted.unwrap()
    };
    assert_eq!(admitted(&[]), None);
    assert_eq!(admitted(&[100]), Some(100));
    assert_eq!(admitted(&[101, 102]), Some(101));
    assert_eq!(admitted(&[100, 101]), None);
}

#[test]
fn a_negative_reference_beside_positive_ones_names_the_face_before_the_change() {
    let mut topology = tetrahedron_topology();
    let named = |operand: &DesignFaceOperand, topology: &AsmHistoricalTopology| {
        face_before_change(operand, topology, &WorkBudget::new(10_000)).unwrap()
    };
    let unchanged = changed_boundary_operand();
    let mut changed = unchanged.clone();
    let mut change = changed.recipe_references[0].clone();
    change.design_reference = -7;
    changed.recipe_references.insert(1, change);
    topology.persistent_subentity_tags = vec![
        face_name_tag(100, "face0", &[0]),
        face_name_tag(101, "face0", &[0, 7]),
    ]
    .into();
    assert_eq!(named(&changed, &topology), Some(100));
    assert_eq!(named(&unchanged, &topology), None);
    let mut negative = changed.clone();
    negative.recipe_references[0].design_reference = -1;
    assert_eq!(named(&negative, &topology), None);
    topology.persistent_subentity_tags = vec![
        face_name_tag(100, "face0", &[0]),
        face_name_tag(101, "face0", &[0]),
    ]
    .into();
    assert_eq!(named(&changed, &topology), None);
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
fn a_deleted_face_that_a_recipe_names_alone_needs_no_further_work() {
    let mut topology = tetrahedron_topology();
    topology.persistent_subentity_tags = vec![face_name_tag(100, "face0", &[0])].into();
    let operand = changed_boundary_operand();
    let index = FaceRecipeIndex::new(&topology);
    let work = (1..10_000)
        .find(|&work| {
            let work = WorkBudget::new(work);
            index.resolve_own_name(&operand, &topology, &work).is_ok()
        })
        .unwrap();
    for (deleted, sole) in [(100, true), (101, false)] {
        let deleted = HashSet::from([deleted]);
        let work = WorkBudget::new(work);
        let read = index.resolve_deleted_own_name(&operand, &topology, &deleted, &work);
        assert!(matches!(read, Ok(Some((100, found))) if found == sole));
    }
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

/// The nodes of the recipe bind each of the other operands, and each name gives
/// one face of the current model.
#[test]
fn a_recipe_that_stands_in_the_current_model_gives_its_own_face() {
    type Change = fn(&mut DesignFaceOperand);

    assert_eq!(current_own_face(&standard_prefix_operand()), Some(100));
    let changes: [(&str, Change); 8] = [
        ("two faces with the own name", |operand| {
            let own = &mut operand.recipe_references[0];
            own.candidate_faces.push(brep_face_id(104));
        }),
        ("no face with the own name", |operand| {
            operand.recipe_references[0].candidate_faces.clear();
        }),
        ("a lost neighbour", |operand| {
            operand.recipe_references[2].candidate_faces.clear();
        }),
        ("the own face as a neighbour", |operand| {
            operand.recipe_references[1].candidate_faces = vec![brep_face_id(100)];
        }),
        ("a face under another selector", |operand| {
            operand.recipe_references[1].alternate_selector_faces = vec![brep_face_id(104)];
        }),
        ("a negative reference", |operand| {
            operand.recipe_references[0].design_reference = -1;
        }),
        ("another prefix", |operand| {
            operand.recipe_prefix_bytes = Vec::<u8>::new().into();
        }),
        ("a node too few", |operand| {
            operand.recipe_nodes.pop();
        }),
    ];
    for (name, change) in changes {
        let mut operand = standard_prefix_operand();
        change(&mut operand);
        assert_eq!(current_own_face(&operand), None, "{name}");
    }
}

#[test]
fn the_own_names_of_a_recipe_are_those_of_its_first_operand() {
    let mut operand = standard_prefix_operand();
    operand.recipe_references[0].design_reference = 71;
    operand.recipe_nodes.clear();
    let names = stored_own_names(&operand).unwrap();
    let [name] = names.as_slice() else {
        panic!("one name: {names:?}")
    };
    assert_eq!((name.token.as_str(), name.design_reference), ("face0", 71));

    operand.recipe_references[0].design_reference = -1;
    assert_eq!(stored_own_names(&operand), None);
    operand.recipe_references[0].design_reference = 71;
    operand.recipe_prefix_bytes = Vec::<u8>::new().into();
    assert_eq!(stored_own_names(&operand), None);
}
