// SPDX-License-Identifier: Apache-2.0
//! The face that a `Fillet` or `Chamfer` member selects, beside the faces that
//! carry the Design reference of its recipe.

use super::deleted_group::{bind_recipe_member, named_by_references, operation_scope};
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    changed_boundary_operand, face_name_tag, standard_prefix_operand, tetrahedron_topology,
    two_tetrahedra_topology,
};
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::identity::RecordedValue;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::report::loss::LossKind;

/// The faces and the loss codes of a member with the recipe of `operand`, whose
/// Design reference is the last one of its last prefix operand. The operation
/// updates the faces `updated`.
fn treated(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    updated: &[i64],
) -> (Vec<i64>, Vec<LossKind>) {
    let last = operand.recipe_references.last().unwrap().design_reference;
    let recipe = ConstructionRecipe {
        id: operand.recipe_id.clone(),
        byte_offset: 0,
        kind: ConstructionRecipeKind::BoundedFace,
        design: None,
        recipe_index: 0,
        record_index: Some(RecordedValue {
            value: i32::try_from(last).unwrap(),
            offset: 0,
        }),
    };
    let [fillet, chamfer] = [DesignFeatureKind::Fillet, DesignFeatureKind::Chamfer].map(|kind| {
        bind_recipe_member(
            &operation_scope(kind),
            &[21],
            (operand.clone(), std::slice::from_ref(&recipe)),
            (topology.clone(), topology.clone()),
            updated,
        )
    });
    assert_eq!(fillet, chamfer);
    fillet
}

/// `topology` with the names of the faces 100 to 103, and the tags `others`.
fn named(
    mut topology: AsmHistoricalTopology,
    others: &[(i64, &str, i64)],
) -> AsmHistoricalTopology {
    let own = (0..4).map(|face| face_name_tag(100 + face, &format!("face{face}"), &[face]));
    let others = others
        .iter()
        .map(|&(face, token, reference)| face_name_tag(face, token, &[reference]));
    topology.persistent_subentity_tags = own.chain(others).collect();
    topology
}

fn own_name() -> Vec<LossKind> {
    vec![F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind()]
}

#[test]
fn a_treated_face_is_its_own_face_and_no_neighbor() {
    let operand = changed_boundary_operand();
    // The last prefix operand names the neighbour face 103.
    let topology = named(tetrahedron_topology(), &[]);
    assert_eq!(
        treated(&operand, &topology, &[100, 103]),
        (vec![100], own_name())
    );
    // The operation leaves the named face as it was.
    assert_eq!(treated(&operand, &topology, &[103]), (vec![103], vec![]));
    // No face carries the names of the own face.
    let mut unnamed = operand;
    unnamed.recipe_references[0].token = "gone".into();
    assert_eq!(
        treated(&unnamed, &topology, &[100, 103]),
        (vec![103], vec![])
    );
}

#[test]
fn a_treated_face_is_no_face_that_its_recipe_does_not_name() {
    let topology = named(two_tetrahedra_topology(), &[(104, "other", 3)]);
    assert_eq!(
        treated(&changed_boundary_operand(), &topology, &[100, 103, 104]),
        (vec![100], own_name())
    );
}

#[test]
fn a_treated_face_with_two_equal_own_faces_stays_open() {
    let (_, topology) = named_by_references(two_tetrahedra_topology(), [0, 1, 2, 3]);
    let operand = changed_boundary_operand();
    assert_eq!(
        treated(&operand, &topology, &[100, 104, 103]),
        (
            vec![],
            vec![F3dLossCode::FeatureFaceOperandFallbackContradicted.kind()]
        )
    );
    assert_eq!(
        treated(&operand, &topology, &[100, 103]),
        (vec![100], own_name())
    );
}

#[test]
fn a_treated_face_named_by_an_earlier_feature_is_the_bound_face() {
    let (mut operand, first_body) = named_by_references(tetrahedron_topology(), [-5; 4]);
    operand.recipe_prefix_bytes = standard_prefix_operand().recipe_prefix_bytes;
    let mut topology = two_tetrahedra_topology();
    topology.persistent_subentity_tags = first_body.persistent_subentity_tags;
    let other = face_name_tag(104, "other", &[-5]);
    topology.persistent_subentity_tags.push(other);
    assert_eq!(
        treated(&operand, &topology, &[100, 101, 104]),
        (
            vec![100],
            vec![F3dLossCode::FeatureFaceRecipePriorFeatureAssumed.kind()]
        )
    );
}

#[test]
fn a_candidate_face_that_carries_a_name_of_the_own_face_stays() {
    let operand = changed_boundary_operand();
    // The nodes agree with face 100 alone.
    let topology = named(
        two_tetrahedra_topology(),
        &[(104, "face0", 0), (104, "other", 3)],
    );
    assert_eq!(
        treated(&operand, &topology, &[100, 104]),
        (vec![104], vec![])
    );
    // The nodes agree with both faces.
    let (_, mut topology) = named_by_references(two_tetrahedra_topology(), [0, 1, 2, 3]);
    let other = face_name_tag(104, "other", &[3]);
    topology.persistent_subentity_tags.push(other);
    assert_eq!(
        treated(&operand, &topology, &[100, 104]),
        (vec![104], vec![])
    );
}
