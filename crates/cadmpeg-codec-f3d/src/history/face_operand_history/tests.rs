// SPDX-License-Identifier: Apache-2.0
use super::is_profile_operand;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_core::serde_erase::json;

fn group(role: u64, member: u32, scope: u32) -> DesignConstructionOperandGroup {
    json::from_value(cadmpeg_core::json!({
        "id": "f3d:test:group#20", "scope_record_index": scope,
        "scope_reference_ordinal": 2, "record_index": 20,
        "byte_offset": 0, "class_tag": "338", "role": role,
        "members": [member], "member_offsets": [0], "frame": {
            "member_count_offset": 0, "opaque_index": 1,
            "opaque_index_offset": 18, "opaque_scalar": 0.0,
            "opaque_scalar_offset": 22, "variant": false
        }, "role_offset": 0, "paired_class_tag": "261", "paired_byte_offset": 0
    }))
    .unwrap()
}

#[test]
fn a_profile_group_admits_its_exact_face_member() {
    let scope = DesignParameterScope::empty("f3d:test:scope#10", DesignFeatureKind::Extrude, 10);
    assert!(is_profile_operand(
        &crate::test_support::history::face_operand_21(2, &[0, -1, 3]),
        &scope,
        &[group(0x41_0000_0000, 21, 10)]
    ));
}

#[test]
fn profile_members_require_the_role_scope_identity_and_unique_group() {
    let scope = DesignParameterScope::empty("f3d:test:scope#10", DesignFeatureKind::Extrude, 10);
    for groups in [
        vec![],
        vec![group(0x08_0000_0000, 21, 10)],
        vec![group(0x41_0000_0000, 22, 10)],
        vec![group(0x41_0000_0000, 21, 11)],
        vec![group(0x41_0000_0000, 21, 10), group(0x41_0000_0000, 21, 10)],
    ] {
        assert!(!is_profile_operand(
            &crate::test_support::history::face_operand_21(2, &[0, -1, 3]),
            &scope,
            &groups
        ));
    }
}

#[test]
fn profile_groups_accept_each_scope_reference_ordinal() {
    let scope = DesignParameterScope::empty("f3d:test:scope#10", DesignFeatureKind::Extrude, 10);
    for ordinal in [0, 1, 2, 3] {
        let mut operand = crate::test_support::history::face_operand_21(2, &[0, -1, 3]);
        operand.scope_reference_ordinal = ordinal;
        let mut group = group(0x41_0000_0000, 21, 10);
        group.scope_reference_ordinal = ordinal;
        assert!(is_profile_operand(&operand, &scope, &[group]));
    }
}

#[test]
fn a_direct_scope_operand_is_not_a_profile_member() {
    let scope = DesignParameterScope::empty("f3d:test:scope#10", DesignFeatureKind::Extrude, 10);
    let mut operand = crate::test_support::history::face_operand_21(2, &[0, -1, 3]);
    operand.group = None;
    assert!(!is_profile_operand(
        &operand,
        &scope,
        &[group(0x41_0000_0000, 21, 10)]
    ));
}

mod deleted_group;
mod drafted_face;
mod own_name;
mod prior_feature;
mod simple_recipe;
mod tagged_face;

/// The first lane names the faces 100 and 104 of two bodies, and the other
/// lanes name the feature 7 that made all faces of both.
#[test]
fn faces_with_a_discriminator_do_not_dispute_a_feature_side_profile() {
    use crate::history_records::AsmHistoricalPersistentSubentityTag;
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

    let mut operand = crate::test_support::history::four_face_bounded_operand();
    operand.recipe_references[0].candidate_faces =
        [100_i64, 104].map(crate::ids::brep_face_id).to_vec();
    for reference in &mut operand.recipe_references[1..] {
        reference.design_reference = 7;
        reference.candidate_faces.clear();
    }
    let select = |discriminator, named: bool| {
        let mut topology = crate::test_support::history::two_tetrahedra_topology();
        topology.persistent_subentity_tags = (100..108)
            .map(|face| AsmHistoricalPersistentSubentityTag {
                entity_kind: AsmHistoricalEntityKind::Face,
                entity_ref: face,
                selector: 1,
                token: "side".into(),
                token_integer: 0,
                discriminator: if face < 104 { 0 } else { discriminator },
                design_references: vec![7].into(),
                ordinal: 0,
            })
            .collect::<Vec<_>>()
            .into();
        let mut operand = operand.clone();
        if named {
            operand.recipe_references[1].discriminator = discriminator;
        }
        let index = crate::history::face_recipe::FaceRecipeIndex::new(&topology);
        super::feature_side_face(
            &operand,
            &topology,
            &mut super::RecipeTopologyCache::default(),
            &index,
        )
        .unwrap()
    };
    assert_eq!(select(0, false), Ok(None));
    assert_eq!(select(0x0400_0200, false), Ok(Some(100)));
    assert_eq!(select(0x0400_0200, true), Ok(None));
}

#[test]
fn a_stale_reference_selection_charges_its_assumption() {
    let mut operand = crate::test_support::history::four_face_bounded_operand();
    let mut withdrawals = crate::history::fallback_face::Withdrawals::default();
    super::select_recipe_face(
        &mut operand,
        100,
        super::RecipeReading::StaleReference,
        &mut withdrawals,
    );
    assert_eq!(operand.resolved_face_slots, vec![100]);
    let [loss] = withdrawals.losses.as_slice() else {
        panic!("one loss: {:?}", withdrawals.losses)
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::FeatureFaceRecipeDesignReferenceStaleAssumed.kind()
    );
    assert!(
        loss.message.contains(&operand.id)
            && loss.message.contains("preceding face 100")
            && loss.message.contains("references are stale"),
        "{}",
        loss.message
    );
}

#[test]
fn a_feature_side_profile_selection_charges_its_assumption() {
    let mut operand = crate::test_support::history::four_face_bounded_operand();
    let mut withdrawals = crate::history::fallback_face::Withdrawals::default();
    super::select_recipe_face(
        &mut operand,
        100,
        super::RecipeReading::FeatureSide,
        &mut withdrawals,
    );
    assert_eq!(operand.resolved_face_slots, vec![100]);
    assert_eq!(withdrawals.losses, vec![
        crate::loss::F3dLossCode::FeatureFaceRecipeFeatureSideAssumed.note(format!(
            "Face operand {} selects preceding face 100 by a complete counted boundary whose untagged prefix operands bind the faces of the feature they name.",
            operand.id
        ))
    ]);
}
