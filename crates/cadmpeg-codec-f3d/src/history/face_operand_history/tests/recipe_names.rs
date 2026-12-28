// SPDX-License-Identifier: Apache-2.0
//! A candidate face beside another face that the own names of the recipe give.

use super::deleted_group::{bind_recipe_member, named_by_references, operation_scope};
use super::edge_treatment_face::{named, recipe_of};
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    changed_boundary_operand, tetrahedron_topology, two_tetrahedra_topology,
};
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::report::loss::LossKind;

/// The recipe of face 100. Its Design reference is that of face 103, and the
/// name of prefix operand two is on no face.
fn operand() -> DesignFaceOperand {
    let mut operand = changed_boundary_operand();
    operand.scope_reference_ordinal = 0;
    operand.recipe_references[2].design_reference = 9;
    operand
}

/// The faces and the loss codes of the member `operand` of an operation of the
/// kind `kind`, which updates the faces `updated`.
fn selected(
    kind: DesignFeatureKind,
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    updated: &[i64],
) -> (Vec<i64>, Vec<LossKind>) {
    bind_recipe_member(
        &operation_scope(kind),
        &[21],
        (operand.clone(), &[recipe_of(operand)]),
        (topology.clone(), topology.clone()),
        updated,
    )
}

fn own_name() -> Vec<LossKind> {
    vec![F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind()]
}

fn contradicted() -> Vec<LossKind> {
    vec![F3dLossCode::FeatureFaceOperandFallbackContradicted.kind()]
}

const NAMED_OPERATIONS: [DesignFeatureKind; 3] = [
    DesignFeatureKind::Extrude,
    DesignFeatureKind::Loft,
    DesignFeatureKind::Thicken,
];

#[test]
fn a_member_takes_its_named_face_for_a_neighbor() {
    let topology = named(tetrahedron_topology(), &[]);
    for kind in NAMED_OPERATIONS {
        for updated in [&[100, 103][..], &[]] {
            assert_eq!(
                selected(kind.clone(), &operand(), &topology, updated),
                (vec![100], own_name()),
                "{kind:?} {updated:?}"
            );
        }
    }
}

#[test]
fn a_member_takes_its_named_face_for_a_face_without_a_name() {
    let topology = named(two_tetrahedra_topology(), &[(104, "other", 3)]);
    for kind in [DesignFeatureKind::Loft, DesignFeatureKind::Thicken] {
        assert_eq!(
            selected(kind.clone(), &operand(), &topology, &[]),
            (vec![100], own_name()),
            "{kind:?}"
        );
    }
}

#[test]
fn a_member_whose_nodes_do_not_read_takes_the_face_with_its_full_name() {
    let topology = named(tetrahedron_topology(), &[]);
    let mut operand = operand();
    operand.recipe_nodes.clear();
    for kind in NAMED_OPERATIONS {
        assert_eq!(
            selected(kind.clone(), &operand, &topology, &[]),
            (vec![100], own_name()),
            "{kind:?}"
        );
    }
}

#[test]
fn a_member_whose_names_give_two_faces_takes_none() {
    let (_, topology) = named_by_references(two_tetrahedra_topology(), [0, 1, 2, 3]);
    let mut without_nodes = operand();
    without_nodes.recipe_nodes.clear();
    for operand in [operand(), without_nodes] {
        for kind in [DesignFeatureKind::Loft, DesignFeatureKind::Thicken] {
            assert_eq!(
                selected(kind.clone(), &operand, &topology, &[103]),
                (vec![], contradicted()),
                "{kind:?}"
            );
        }
    }
}

#[test]
fn a_drafted_face_that_the_names_contradict_is_withdrawn() {
    let topology = named(tetrahedron_topology(), &[]);
    assert_eq!(
        selected(DesignFeatureKind::Draft, &operand(), &topology, &[100, 103]),
        (vec![], contradicted())
    );
}

#[test]
fn a_candidate_face_that_the_names_do_not_contradict_stays() {
    let kind = DesignFeatureKind::Thicken;
    // Face 104 carries a name of the own face too.
    let topology = named(
        two_tetrahedra_topology(),
        &[(104, "face0", 0), (104, "other", 3)],
    );
    assert_eq!(
        selected(kind.clone(), &operand(), &topology, &[104]),
        (vec![104], vec![])
    );
    // No face carries a name of the own face.
    let mut unnamed = operand();
    unnamed.recipe_references[0].token = "gone".into();
    let topology = named(tetrahedron_topology(), &[]);
    assert_eq!(
        selected(kind, &unnamed, &topology, &[]),
        (vec![103], vec![])
    );
}

#[test]
fn an_operation_with_a_rule_of_its_own_keeps_its_candidate_face() {
    let topology = named(tetrahedron_topology(), &[]);
    assert_eq!(
        selected(DesignFeatureKind::Hole, &operand(), &topology, &[]),
        (vec![103], vec![])
    );
}
