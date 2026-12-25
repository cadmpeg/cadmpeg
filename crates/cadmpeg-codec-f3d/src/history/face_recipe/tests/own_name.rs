// SPDX-License-Identifier: Apache-2.0
//! A recipe of a changed boundary selects the face that its first prefix
//! operand names.

use super::FaceRecipeIndex;
use crate::test_support::history::{changed_boundary_operand, face_name_tag, tetrahedron_topology};
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::ids::brep_face_id;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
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
fn the_comparison_of_named_faces_stops_at_its_work_limit() {
    let topology = tetrahedron_topology();
    let read = FaceRecipeIndex::new(&topology).resolve_own_name(
        &changed_boundary_operand(),
        &topology,
        &WorkBudget::new(1),
    );
    assert!(matches!(read, Err(BudgetExhausted)));
}
