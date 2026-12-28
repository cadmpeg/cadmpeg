// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;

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
mod closing_table;
mod deleted_group;
mod drafted_face;
mod edge_treatment_face;
mod every_name;
mod full_round_center;
mod full_split_names;
mod own_name;
mod prior_feature;
mod profile_copy;
mod recipe_names;
mod simple_recipe;
mod tagged_face;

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
fn a_face_read_beyond_its_rule_names_its_operand_and_face() {
    use crate::loss::F3dLossCode;
    let operand = "f3d:test:operand#20";
    for (note, code) in [
        (
            super::thread_face_above_major_note(operand, 31),
            F3dLossCode::ThreadFaceRadiusAboveMajorAssumed,
        ),
        (
            super::changed_support_note(operand, 31),
            F3dLossCode::FeatureExtrudeTerminationChangedSupportAssumed,
        ),
    ] {
        assert_eq!(note.code, code.kind());
        assert!(note.message.contains(operand), "{}", note.message);
        assert!(note.message.contains("face 31"), "{}", note.message);
    }
}
