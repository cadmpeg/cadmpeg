// SPDX-License-Identifier: Apache-2.0
//! A face pick whose recipe binds the face and a face of a copied body.

use super::deleted_group::bind_operation;
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    face_name_tag, standard_prefix_operand, two_tetrahedra_topology,
};
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

/// The recipe of face 100, whose prefix operands name each face by two Design
/// references, and two bodies. The faces 100 to 103 carry both references, and
/// the faces 104 to 107 of the second body carry `copied` of them.
fn named_twice(copied: impl Fn(i64) -> Vec<i64>) -> (DesignFaceOperand, AsmHistoricalTopology) {
    let mut topology = two_tetrahedra_topology();
    let token = |face: i64| format!("face{face}");
    let own = (0..4).map(|face| face_name_tag(100 + face, &token(face), &[face, 20 + face]));
    let copies = (0..4).map(|face| face_name_tag(104 + face, &token(face), &copied(face)));
    topology.persistent_subentity_tags = own.chain(copies).collect();
    let mut operand = standard_prefix_operand();
    operand.recipe_references = operand
        .recipe_references
        .into_iter()
        .flat_map(|reference| {
            let mut second = reference.clone();
            second.design_reference += 20;
            [reference, second]
        })
        .collect();
    (operand, topology)
}

#[test]
fn a_face_pick_of_any_operation_takes_the_face_with_every_name() {
    let every_name = F3dLossCode::FeatureExtrudeFaceRecipeEveryNameAssumed.kind();
    for kind in [DesignFeatureKind::Thicken, DesignFeatureKind::OffsetFaces] {
        let bind = |copied: fn(i64) -> Vec<i64>| {
            let (operand, topology) = named_twice(copied);
            let states = (topology.clone(), topology);
            bind_operation(kind.clone(), operand, states, &[])
        };
        assert_eq!(
            bind(|face| vec![face]),
            (vec![100], vec![every_name.clone()]),
            "{kind:?}"
        );
        let (_, losses) = bind(|face| vec![face, 20 + face]);
        assert!(!losses.contains(&every_name), "{kind:?}");
    }
}

#[test]
fn an_offset_takes_no_face_with_every_name_that_it_leaves_unmoved() {
    let (operand, topology) = named_twice(|face| vec![face]);
    let states = (topology.clone(), topology);
    assert_eq!(
        bind_operation(DesignFeatureKind::OffsetFaces, operand, states, &[104]),
        (vec![], vec![])
    );
}
