// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;

fn group(role: u64, member: u32, scope: u32) -> DesignConstructionOperandGroup {
    let mut wire =
        crate::test_support::history::operand_group_wire("f3d:test:group#20", scope, &[member]);
    wire["class_tag"] = cadmpeg_core::json!("338");
    wire["record_index"] = cadmpeg_core::json!(20);
    wire["scope_reference_ordinal"] = cadmpeg_core::json!(2);
    wire["role"] = cadmpeg_core::json!(role);
    wire["paired_class_tag"] = cadmpeg_core::json!("261");
    wire["paired_byte_offset"] = cadmpeg_core::json!(0);
    json::from_value(wire).unwrap()
}
mod closing_table;
mod deleted_group;
mod drafted_face;
mod edge_treatment_face;
mod every_name;
mod full_round_center;
mod full_split_names;
mod offset_face;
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
