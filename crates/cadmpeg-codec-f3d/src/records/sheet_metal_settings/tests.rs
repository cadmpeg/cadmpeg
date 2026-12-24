// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn settings_wire_couples_version_arity_and_source_identity() {
    use super::DesignSheetMetalSettings;
    for (version, count, tail) in [
        ("v2", 7, None),
        ("v3", 9, Some("0000")),
        ("v3", 9, Some("010000")),
    ] {
        let mut wire = cadmpeg_core::json!({
            "id": "f3d:Design1/BulkStream.dat:design-sheet-metal-settings#20",
            "record_index": 50, "byte_offset": 20, "paired_byte_offset": 100,
            "mask": 240, "inputs": {"version": version, "slots": (0..count).map(|_| None::<u64>).collect::<Vec<_>>()},
            "rule_record_index": 51, "presentation_record_index": 52,
            "owner_record_index": 53, "context_record_index": 54,
        });
        if let Some(tail) = tail {
            wire["inputs"]["rule_reference_tail"] = cadmpeg_core::json!(tail);
        }
        let record: DesignSheetMetalSettings = json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(record).unwrap(), wire);
        let mut invalid = wire.clone();
        invalid["inputs"]["rule_reference_tail"] = cadmpeg_core::json!("000000");
        assert!(json::from_value::<DesignSheetMetalSettings>(invalid).is_err());
        if tail.is_some() {
            let mut invalid = wire.clone();
            invalid["inputs"]
                .as_object_mut()
                .unwrap()
                .remove("rule_reference_tail");
            assert!(json::from_value::<DesignSheetMetalSettings>(invalid).is_err());
        }
        for (field, value) in [
            ("byte_offset", cadmpeg_core::json!(21)),
            ("paired_byte_offset", cadmpeg_core::json!(20)),
            ("unexpected", cadmpeg_core::json!(0)),
        ] {
            let mut invalid = wire.clone();
            invalid[field] = value;
            assert!(json::from_value::<DesignSheetMetalSettings>(invalid).is_err());
        }
        let mut invalid = wire;
        invalid["inputs"]["slots"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::Value::Null);
        assert!(json::from_value::<DesignSheetMetalSettings>(invalid).is_err());
    }
}

#[test]
fn settings_wire_repeats_the_name_and_the_reliefs_of_the_rule() {
    use super::DesignSheetMetalSettings;
    let wire = cadmpeg_core::json!({
        "id": "f3d:Design1/BulkStream.dat:design-sheet-metal-settings#20",
        "record_index": 50, "byte_offset": 20, "paired_byte_offset": 100, "mask": 0,
        "inputs": {"version": "v2", "slots": [null, null, null, null, null, null, null]},
        "rule_record_index": 51, "presentation_record_index": 52,
        "owner_record_index": 53, "context_record_index": 54,
        "rule_name": "Alloy (mm)",
        "rule_reliefs": {
            "three_bend_shape": 3, "three_bend_radius": 0.125, "depth": 0.0625,
            "remnant": 0.25, "shape": 0, "width": 0.13, "two_bend_placement": 0,
            "two_bend_shape": 3, "two_bend_size": 0.5, "gap": 0.07, "gap_assumed": true,
        },
    });
    let record: DesignSheetMetalSettings = json::from_value(wire.clone()).unwrap();
    assert_eq!(json::to_value(&record).unwrap(), wire);
    for field in ["rule_name", "rule_reliefs"] {
        let mut null = wire.clone();
        null[field] = serde_json::Value::Null;
        assert!(json::from_value::<DesignSheetMetalSettings>(null).is_err());
    }
}

#[test]
fn settings_wire_requires_its_mask_and_references_each_present_slot() {
    use super::DesignSheetMetalSettings;
    let wire = cadmpeg_core::json!({
        "id": "f3d:Design1/BulkStream.dat:design-sheet-metal-settings#20",
        "record_index": 50, "byte_offset": 20, "paired_byte_offset": 100, "mask": 4,
        "inputs": {
            "version": "v3",
            "slots": [55, 56, null, null, null, null, null, null, null],
            "rule_reference_tail": "010000",
        },
        "rule_record_index": 51, "presentation_record_index": 52,
        "owner_record_index": 53, "context_record_index": 54,
    });
    let record: DesignSheetMetalSettings = json::from_value(wire.clone()).unwrap();
    assert_eq!(json::to_value(&record).unwrap(), wire);
    assert_eq!(
        record.record_references().collect::<Vec<_>>(),
        [50, 55, 56, 51, 52, 53, 54]
    );
    let mut unmasked = wire;
    unmasked.as_object_mut().unwrap().remove("mask");
    assert!(json::from_value::<DesignSheetMetalSettings>(unmasked).is_err());
}

#[test]
fn settings_wire_states_an_assumed_mask_order_of_version_three_alone() {
    use super::DesignSheetMetalSettings;
    for (version, count) in [("v2", 7), ("v3", 9)] {
        let mut wire = cadmpeg_core::json!({
            "id": "f3d:Design1/BulkStream.dat:design-sheet-metal-settings#20",
            "record_index": 50, "byte_offset": 20, "paired_byte_offset": 100, "mask": 4,
            "inputs": {"version": version, "slots": (0..count).map(|_| None::<u64>).collect::<Vec<_>>()},
            "rule_record_index": 51, "presentation_record_index": 52,
            "owner_record_index": 53, "context_record_index": 54,
            "mask_order_assumed": true, "slot_roles_assumed": true,
        });
        if version == "v3" {
            wire["inputs"]["rule_reference_tail"] = cadmpeg_core::json!("0000");
        }
        let record = json::from_value::<DesignSheetMetalSettings>(wire.clone());
        if version == "v3" {
            assert_eq!(json::to_value(record.unwrap()).unwrap(), wire);
        } else {
            assert!(record.is_err());
        }
    }
}
