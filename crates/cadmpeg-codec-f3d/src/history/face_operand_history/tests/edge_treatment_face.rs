// SPDX-License-Identifier: Apache-2.0
//! The face that a `Fillet` or `Chamfer` member selects, beside the faces that
//! carry the Design reference of its recipe.

use super::deleted_group::{bind_recipe_member, named_by_references, operation_scope};
use super::prior_feature::{scope_transition, without_face};
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    changed_boundary_operand, face_name_tag, standard_prefix_operand, tetrahedron_topology,
    two_tetrahedra_topology,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalEnvelope, AsmHistoricalPersistentSubentityTag,
    AsmHistoricalPlane, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::identity::RecordedValue;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossKind;

/// The recipe of `operand`, whose Design reference is the last one of its last
/// prefix operand.
pub(super) fn recipe_of(operand: &DesignFaceOperand) -> ConstructionRecipe {
    let last = operand.recipe_references.last().unwrap().design_reference;
    ConstructionRecipe {
        id: operand.recipe_id.clone(),
        byte_offset: 0,
        kind: ConstructionRecipeKind::BoundedFace,
        design: None,
        recipe_index: 0,
        record_index: Some(RecordedValue {
            value: i32::try_from(last).unwrap(),
            offset: 0,
        }),
    }
}

/// The faces and the loss codes of a member with the recipe of `operand`. The
/// operation updates the faces `updated`.
fn treated(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    updated: &[i64],
) -> (Vec<i64>, Vec<LossKind>) {
    let recipe = recipe_of(operand);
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

/// `topology` with `tags` in the order of a decoded state: by face, with the
/// ordinal of each tag on its face.
fn tagged(
    mut topology: AsmHistoricalTopology,
    mut tags: Vec<AsmHistoricalPersistentSubentityTag>,
) -> AsmHistoricalTopology {
    tags.sort_by_key(|tag| tag.entity_ref);
    let mut previous = None;
    for tag in &mut tags {
        tag.ordinal = match previous {
            Some((face, ordinal)) if face == tag.entity_ref => ordinal + 1,
            _ => 0,
        };
        previous = Some((tag.entity_ref, tag.ordinal));
    }
    topology.persistent_subentity_tags = tags.into();
    topology
}

/// `topology` with the names of the faces 100 to 103, and the tags `others`.
pub(super) fn named(
    topology: AsmHistoricalTopology,
    others: &[(i64, &str, i64)],
) -> AsmHistoricalTopology {
    let own = (0..4).map(|face| face_name_tag(100 + face, &format!("face{face}"), &[face]));
    let others = others
        .iter()
        .map(|&(face, token, reference)| face_name_tag(face, token, &[reference]));
    tagged(topology, own.chain(others).collect())
}

/// Two bodies whose faces carry the same names, with one more tag on face 104.
fn two_bodies_with(other: AsmHistoricalPersistentSubentityTag) -> AsmHistoricalTopology {
    let (_, topology) = named_by_references(two_tetrahedra_topology(), [0, 1, 2, 3]);
    let mut tags = topology
        .persistent_subentity_tags
        .iter()
        .cloned()
        .collect::<Vec<_>>();
    tags.push(other);
    tagged(topology, tags)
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
}

#[test]
fn a_treated_face_whose_own_face_the_operation_keeps_stays_a_candidate() {
    let operand = changed_boundary_operand();
    let topology = named(tetrahedron_topology(), &[]);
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
}

#[test]
fn a_candidate_face_that_is_one_of_two_equal_own_faces_stays() {
    let operand = changed_boundary_operand();
    let topology = two_bodies_with(face_name_tag(104, "other", &[3]));
    assert_eq!(
        treated(&operand, &topology, &[100, 104]),
        (vec![104], vec![])
    );
}

/// A Fillet scope whose prefix lists one full round of the member 21 of group
/// 20, with the center point `center` in centimetres.
fn full_round_scope(center: [f64; 3]) -> DesignParameterScope {
    let face = |record_index: u32, point: [f64; 3]| {
        cadmpeg_core::json!({
            "record_index": record_index,
            "byte_offset": 0,
            "recipe_record_index": record_index - 1,
            "parameters": [0.0, 0.0],
            "point": point
        })
    };
    let list = cadmpeg_core::json!({"rounds": [{
        "record_index": 19,
        "byte_offset": 0,
        "group_record_index": 20,
        "selection": {
            "record_index": 21,
            "byte_offset": 0,
            "asset_id": "00000000-0000-0000-0000-00000000000a",
            "context_id": "00000000-0000-0000-0000-00000000000b",
            "identity_record_indices": [],
            "tail_record_index": 1,
            "tail_word": 0,
            "tail_scalar": 0.0,
            "center": face(25, center),
            "sides": [face(27, [0.0; 3]), face(29, [0.0; 3])]
        }
    }]});
    let mut scope = operation_scope(DesignFeatureKind::Fillet);
    let DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() else {
        panic!("fillet scope")
    };
    slot.full_rounds = Some(json::from_value(list).unwrap());
    scope
}

/// `topology` with the face 100 in the plane z = 1 and the face 102 in the
/// plane z = 2, in millimetres.
fn on_two_planes(mut topology: AsmHistoricalTopology) -> AsmHistoricalTopology {
    for (face, height) in [(100, 1.0), (102, 2.0)] {
        let surface = face + 800;
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier: surface,
        });
        topology.surface_planes.push(AsmHistoricalPlane {
            surface,
            origin: Point3::new(0.0, 0.0, height),
            normal: Vector3::new(0.0, 0.0, 1.0),
        });
        topology.face_envelopes.push(AsmHistoricalEnvelope {
            entity: face,
            boundary: Vec::new(),
            low: Point3::new(0.0, 0.0, height),
            high: Point3::new(4.0, 4.0, height),
        });
    }
    topology
}

#[test]
fn a_listed_full_round_member_is_the_deleted_face_at_its_center_point() {
    // The own names of the recipe give the face 100, which the Fillet deletes
    // too, and no candidate rule gives a face.
    let previous = on_two_planes(named(tetrahedron_topology(), &[]));
    let mut result = without_face(&without_face(&previous, 100), 102);
    result
        .face_surfaces
        .retain(|row| ![100, 102].contains(&row.entity));
    result.face_envelopes.retain(|_| false);
    let center_point = vec![F3dLossCode::FeatureFilletFullRoundCenterPointAssumed.kind()];
    for (face, height) in [(102, 0.2), (100, 0.1)] {
        let (operand, losses) = scope_transition(
            &full_round_scope([0.1, 0.1, height]),
            &super::group(0x4_0000_0000, 21, 10),
            (previous.clone(), result.clone()),
            (true, true),
            |operand| *operand = changed_boundary_operand(),
        );
        assert_eq!(operand.resolved_face_slots, [face]);
        assert_eq!(losses, center_point);
    }
}
