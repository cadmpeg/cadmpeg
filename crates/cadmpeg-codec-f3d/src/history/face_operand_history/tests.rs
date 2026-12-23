// SPDX-License-Identifier: Apache-2.0
use super::is_profile_operand;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_core::serde_erase::json;

fn operand() -> DesignFaceOperand {
    json::from_value(cadmpeg_core::json!({
        "id": "f3d:test:face-operand#21", "scope_record_index": 10,
        "scope_reference_ordinal": 2, "group_record_index": 20,
        "group_member_ordinal": 0, "record_index": 21, "byte_offset": 0,
        "class_tag": "282", "paired_byte_offset": 12, "paired_class_tag": "259",
        "recipe_record_index": 24, "recipe_record_byte_offset": 24,
        "recipe_id": "f3d:test:recipe#22", "recipe_prefix_offset": 35,
        "recipe_prefix_bytes": "", "recipe_references": [],
        "recipe_kind": "bounded_face", "recipe_program_offset": 0,
        "recipe_program": [0, -1, 3], "recipe_node_offsets": [],
        "recipe_nodes": [], "next_record_index": 23, "next_byte_offset": 36
    }))
    .unwrap()
}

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
        &operand(),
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
        assert!(!is_profile_operand(&operand(), &scope, &groups));
    }
}

#[test]
fn profile_groups_accept_each_scope_reference_ordinal() {
    let scope = DesignParameterScope::empty("f3d:test:scope#10", DesignFeatureKind::Extrude, 10);
    for ordinal in [0, 1, 2, 3] {
        let mut operand = operand();
        operand.scope_reference_ordinal = ordinal;
        let mut group = group(0x41_0000_0000, 21, 10);
        group.scope_reference_ordinal = ordinal;
        assert!(is_profile_operand(&operand, &scope, &[group]));
    }
}

#[test]
fn a_direct_scope_operand_is_not_a_profile_member() {
    let scope = DesignParameterScope::empty("f3d:test:scope#10", DesignFeatureKind::Extrude, 10);
    let mut operand = operand();
    operand.group = None;
    assert!(!is_profile_operand(
        &operand,
        &scope,
        &[group(0x41_0000_0000, 21, 10)]
    ));
}

mod prior_feature;

#[test]
fn a_feature_side_profile_selection_charges_its_assumption() {
    let mut operand = operand();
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
