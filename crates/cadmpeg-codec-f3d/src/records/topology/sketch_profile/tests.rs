// SPDX-License-Identifier: Apache-2.0
//! Sketch-profile operands and profile region members.

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

fn sketch_profile_operand() -> super::DesignSketchProfileOperand {
    json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": 7, "byte_offset": 0,
        "class_tag": "300", "paired_class_tag": "301", "paired_byte_offset": 160,
        "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", "asset_id_offset": 32,
        "entity_id": "Sketch_1", "entity_suffix": 1, "entity_reference_offset": 80
    }))
    .unwrap()
}

#[test]
fn sketch_profile_operand_borrowed_wire_matches_owned_wire_bytes() {
    let mut operand = sketch_profile_operand();
    for selection in [
        None,
        Some(super::DesignSketchProfileRegionSelection {
            atomic_regions: Vec::new(),
            record_index: 8,
            byte_offset: 90,
            class_tag: "302".to_owned().try_into().unwrap(),
            region_count_offset: 100,
            regions: Vec::new(),
            companion_class_tag: "303".to_owned().try_into().unwrap(),
            companion_byte_offset: 140,
        }),
    ] {
        operand.region_selection = selection;
        let owned = super::DesignSketchProfileOperandWire::from(operand.clone());
        assert_eq!(
            json::to_vec(&operand).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn a_member_of_kind_zero_reports_the_assumed_kind() {
    let member = |kind: u32| {
        json!({
            "kind": kind, "kind_offset": 0, "curve_primary_id": 5, "curve_primary_id_offset": 4,
            "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8,
        })
    };
    let selection = |own: u32, atomic: u32| -> super::DesignSketchProfileRegionSelection {
        json::from_value(json!({
            "record_index": 8, "byte_offset": 90, "class_tag": "302", "region_count_offset": 100,
            "regions": [{"member_count_offset": 104, "members": [member(own)]}],
            "atomic_regions": [{
                "region_ordinal": 0, "loop_count_offset": 150,
                "loops": [{"member_count_offset": 154, "members": [member(atomic)]}],
            }],
            "companion_class_tag": "303", "companion_byte_offset": 200,
        }))
        .unwrap()
    };
    let mut operand = sketch_profile_operand();
    assert!(operand.member_kind_assumption_loss().is_none());
    for (own, atomic, assumed) in [(2, 3, false), (0, 0, true), (3, 0, true), (0, 3, true)] {
        operand.region_selection = Some(selection(own, atomic));
        assert_eq!(
            operand.member_kind_assumption_loss().map(|loss| loss.code),
            assumed.then(|| crate::loss::F3dLossCode::FeatureProfileEntryKindAssumed.kind())
        );
    }
}

#[test]
fn sketch_profile_operand_native_retained_limit_refuses_before_clone() {
    let operand = sketch_profile_operand();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:sketch-profile#0",
        &operand,
        "design_parameter_scopes",
        &super::SKETCH_PROFILE_OPERAND_CLONE_COUNT,
    );
}
