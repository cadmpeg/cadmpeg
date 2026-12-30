// SPDX-License-Identifier: Apache-2.0

use super::{
    FeatureIdenticalInstanceOutputLane, FeatureMultiInstanceOutputLane,
    FeaturePatternConstructionBinary64Lane, FeaturePatternTransformLane,
};
use crate::test_support::test_wire::assert_canonical_wire;
use crate::test_support::test_wire::assert_rejects_edit;
use cadmpeg_core::serde_erase::json;

use crate::native::features::test_support::check_lane_wire;

#[test]
fn pattern_fixed_lane_preserves_parallel_wire_and_requires_complete_tokens() {
    check_lane_wire::<FeaturePatternConstructionBinary64Lane>(
        r#"{"id":"lane","operation_label":"operation","construction_payload":"payload","ordinal":0,"values":[2.0,-32.0],"raw_values":["3000000000000000","b040000000000000"],"payload_offset":0,"value_payload_offsets":[18,26],"source_offset":100,"value_source_offsets":[118,126]}"#,
        &[
            "values",
            "raw_values",
            "value_payload_offsets",
            "value_source_offsets",
        ],
    );
}

#[test]
fn multi_instance_lane_preserves_wire_and_requires_complete_rows_and_references() {
    check_lane_wire::<FeatureMultiInstanceOutputLane>(
        r#"{"id":"lane","operation_label":"operation","declared_count":3,"selectors":[7,8],"raw_selectors":["07","08"],"ordinals":"0202","row_indices":[2,3],"instance_count":2,"trailing_object_indices":[9],"raw_trailing_object_indices":["09"],"source_offset":100,"selector_source_offsets":[110,120],"trailing_object_index_source_offsets":[130]}"#,
        &[
            "selectors",
            "raw_selectors",
            "ordinals",
            "row_indices",
            "selector_source_offsets",
            "trailing_object_indices",
            "raw_trailing_object_indices",
            "trailing_object_index_source_offsets",
        ],
    );
}

#[test]
fn identical_instance_lane_preserves_wire_and_requires_complete_selectors() {
    let json = r#"{"id":"lane","operation_label":"operation","leading_schema_index":4,"count_schema_index":5,"row_schema_indices":"060708","declared_count":3,"selectors":[7,8],"raw_selectors":["07","08"],"source_offset":100,"selector_source_offsets":[110,120]}"#;
    check_lane_wire::<FeatureIdenticalInstanceOutputLane>(
        json,
        &["selectors", "raw_selectors", "selector_source_offsets"],
    );
    for (field, value) in [
        ("count_schema_index", cadmpeg_core::json!(253)),
        ("row_schema_indices", cadmpeg_core::json!("060709")),
    ] {
        assert_rejects_edit::<FeatureIdenticalInstanceOutputLane>(
            json,
            &format!("/{field}"),
            value,
            field,
        );
    }
}

#[test]
fn pattern_transform_lane_preserves_wire_and_requires_complete_rows() {
    let columns = &[
        "encodings",
        "values",
        "raw_values",
        "places",
        "keys",
        "raw_instances",
        "value_source_offsets",
        "instance_source_offsets",
    ];
    check_lane_wire::<FeaturePatternTransformLane>(
        r#"{"id":"lane","operation_label":"operation","row_schema_index":3,"layout":"scalar_rows","declared_count":3,"encodings":["binary32","binary64"],"values":[2.0,1.0],"raw_values":["50200000","3010000000000000"],"places":[[1,0],[0,1]],"keys":[0,3],"raw_instances":["020101","010204"],"source_offset":100,"value_source_offsets":[110,120],"instance_source_offsets":[114,128]}"#,
        columns,
    );
    check_lane_wire::<FeaturePatternTransformLane>(
        r#"{"id":"lane","operation_label":"operation","row_schema_index":3,"layout":"wide_rows","declared_count":2,"encodings":["binary64","binary64","binary64","binary64","exact_one"],"values":[0.625,1.0,1.25,1.5,1.0],"raw_values":["3004000000000000","3010000000000000","3014000000000000","3018000000000000","01"],"places":[[1,0]],"keys":[0],"raw_instances":["020101"],"source_offset":100,"value_source_offsets":[110,118,126,134,142],"instance_source_offsets":[143]}"#,
        columns,
    );
}

#[test]
fn pattern_rows_reject_scalar_families_outside_their_layout() {
    let narrow = r#"{"id":"lane","operation_label":"operation","row_schema_index":3,"layout":"scalar_rows","declared_count":2,"encodings":["exact_one"],"values":[1.0],"raw_values":["01"],"places":[[1,0]],"keys":[0],"raw_instances":["020101"],"source_offset":100,"value_source_offsets":[110],"instance_source_offsets":[111]}"#;
    assert!(serde_json::from_str::<FeaturePatternTransformLane>(narrow).is_err());
    let wide = r#"{"id":"lane","operation_label":"operation","row_schema_index":3,"layout":"wide_rows","declared_count":2,"encodings":["binary64","binary64","binary64","binary64","exact_one"],"values":[0.625,1.0,1.25,1.5,1.0],"raw_values":["3004000000000000","3010000000000000","3014000000000000","3018000000000000","01"],"places":[[1,0]],"keys":[0],"raw_instances":["020101"],"source_offset":100,"value_source_offsets":[110,118,126,134,142],"instance_source_offsets":[143]}"#;
    let mut wrong_first: serde_json::Value = serde_json::from_str(wide).unwrap();
    wrong_first["encodings"][0] = cadmpeg_core::json!("binary32");
    wrong_first["raw_values"][0] = cadmpeg_core::json!("50200000");
    assert!(json::from_value::<FeaturePatternTransformLane>(wrong_first).is_err());
    let mut wrong_terminal: serde_json::Value = serde_json::from_str(wide).unwrap();
    wrong_terminal["encodings"][4] = cadmpeg_core::json!("binary64");
    wrong_terminal["raw_values"][4] = cadmpeg_core::json!("2ff0000000000000");
    assert!(json::from_value::<FeaturePatternTransformLane>(wrong_terminal).is_err());
    assert!(serde_json::from_str::<FeaturePatternTransformLane>(
        &wide.replace("\"row_schema_index\":3", "\"row_schema_index\":0")
    )
    .is_err());
}

#[test]
fn pattern_transform_values_follow_the_quarter_scaled_atom_reading() {
    let json = r#"{"id":"lane","operation_label":"operation","row_schema_index":3,"layout":"scalar_rows","declared_count":2,"encodings":["binary32"],"values":[2.0],"raw_values":["50200000"],"places":[[1,0]],"keys":[0],"raw_instances":["020101"],"source_offset":100,"value_source_offsets":[110],"instance_source_offsets":[114]}"#;
    check_lane_wire::<FeaturePatternTransformLane>(json, &[]);
    let binary32_reading = json.replace("\"values\":[2.0]", "\"values\":[2.5]");
    assert!(serde_json::from_str::<FeaturePatternTransformLane>(&binary32_reading).is_err());
}

#[test]
fn pattern_transform_instances_require_matching_tokens() {
    let json = r#"{"id":"lane","operation_label":"operation","row_schema_index":3,"layout":"scalar_rows","declared_count":2,"encodings":["binary32"],"values":[2.0],"raw_values":["50200000"],"places":[[128,1]],"keys":[300],"raw_instances":["808002812c"],"source_offset":100,"value_source_offsets":[110],"instance_source_offsets":[114]}"#;
    check_lane_wire::<FeaturePatternTransformLane>(json, &[]);
    for (field, value) in [
        ("places", cadmpeg_core::json!([[127, 1]])),
        ("places", cadmpeg_core::json!([[128, 2]])),
        ("keys", cadmpeg_core::json!([299])),
        ("raw_instances", cadmpeg_core::json!(["80800281"])),
        ("raw_instances", cadmpeg_core::json!(["808002812c00"])),
        ("raw_instances", cadmpeg_core::json!(["808000812c"])),
    ] {
        assert_rejects_edit::<FeaturePatternTransformLane>(
            json,
            &format!("/{field}"),
            value,
            "raw_instances",
        );
    }
}

#[test]
fn identical_instance_selectors_check_tokens_and_terminal_count_capacity() {
    let json = r#"{"id":"lane","operation_label":"operation","leading_schema_index":4,"count_schema_index":5,"row_schema_indices":"060708","declared_count":2,"selectors":[4096],"raw_selectors":["9000"],"source_offset":100,"selector_source_offsets":[110]}"#;
    check_lane_wire::<FeatureIdenticalInstanceOutputLane>(json, &[]);
    for (field, value) in [
        ("selectors", cadmpeg_core::json!([4097])),
        ("raw_selectors", cadmpeg_core::json!(["90"])),
        ("raw_selectors", cadmpeg_core::json!(["900000"])),
        ("raw_selectors", cadmpeg_core::json!(["ff"])),
    ] {
        assert_rejects_edit::<FeatureIdenticalInstanceOutputLane>(
            json,
            &format!("/{field}"),
            value,
            "selectors",
        );
    }
    for count in [253, 254] {
        let mut wire: serde_json::Value = serde_json::from_str(json).unwrap();
        wire["declared_count"] = cadmpeg_core::json!(count + 1);
        wire["selectors"] = cadmpeg_core::json!(vec![1; count]);
        wire["raw_selectors"] = cadmpeg_core::json!(vec![
                cadmpeg_ir::native::bytes::NativeBytes::from(vec![1]);
                count
            ]);
        wire["selector_source_offsets"] = cadmpeg_core::json!(vec![110; count]);
        let result = json::from_value::<FeatureIdenticalInstanceOutputLane>(wire.clone());
        if count == 253 {
            assert_eq!(json::to_value(result.unwrap()).unwrap(), wire);
        } else {
            assert!(result.unwrap_err().to_string().contains("selectors"));
        }
    }
}

#[test]
fn multi_instance_groups_preserve_interleaving_and_reject_invalid_ordinals() {
    let json = r#"{"id":"lane","operation_label":"operation","declared_count":5,"selectors":[7,8,7,8],"raw_selectors":["07","08","8007","8008"],"ordinals":"02020303","row_indices":[2,3,4,5],"instance_count":3,"trailing_object_indices":[9,256],"raw_trailing_object_indices":["09","900100"],"source_offset":100,"selector_source_offsets":[110,120,130,140],"trailing_object_index_source_offsets":[150,160]}"#;
    check_lane_wire::<FeatureMultiInstanceOutputLane>(json, &[]);
    for (field, value, error_field) in [
        ("ordinals", cadmpeg_core::json!("01020303"), "ordinals"),
        ("ordinals", cadmpeg_core::json!("02020203"), "ordinals"),
        ("ordinals", cadmpeg_core::json!("02020403"), "ordinals"),
        (
            "raw_selectors",
            cadmpeg_core::json!(["07", "08", "ff", "8008"]),
            "selectors",
        ),
        (
            "raw_trailing_object_indices",
            cadmpeg_core::json!(["09", "f001"]),
            "trailing_object_indices",
        ),
        (
            "trailing_object_indices",
            cadmpeg_core::json!([9, 257]),
            "trailing_object_indices",
        ),
    ] {
        assert_rejects_edit::<FeatureMultiInstanceOutputLane>(
            json,
            &format!("/{field}"),
            value,
            error_field,
        );
    }
    let mut incomplete: serde_json::Value = serde_json::from_str(json).unwrap();
    incomplete["declared_count"] = cadmpeg_core::json!(4);
    for field in [
        "selectors",
        "raw_selectors",
        "ordinals",
        "row_indices",
        "selector_source_offsets",
    ] {
        if let serde_json::Value::String(bytes) = &mut incomplete[field] {
            bytes.truncate(bytes.len() - 2);
        } else {
            incomplete[field].as_array_mut().unwrap().pop();
        }
    }
    let error = json::from_value::<FeatureMultiInstanceOutputLane>(incomplete).unwrap_err();
    assert!(error.to_string().contains("trailing_object_indices"));
}

#[test]
fn pattern_counted_references_require_nonempty_framed_payload_tokens() {
    let json = r#"{"id":"lane","operation_label":"operation","declared_count":3,"object_indices":[1,258],"raw_object_indices":["f001","f10102"],"data_blocks":[null,"block"],"source_offset":18,"object_index_source_offsets":[20,22]}"#;
    assert_canonical_wire::<super::FeaturePatternCountedReferenceLane>(json);
    for (field, value) in [
        ("object_index_source_offsets", cadmpeg_core::json!([20, 23])),
        ("source_offset", cadmpeg_core::json!(u64::MAX)),
        ("raw_object_indices", cadmpeg_core::json!(["01", "f10102"])),
    ] {
        let mut wire: serde_json::Value = serde_json::from_str(json).unwrap();
        wire[field] = value;
        let error = json::from_value::<super::FeaturePatternCountedReferenceLane>(wire)
            .unwrap_err()
            .to_string();
        assert!(error.contains(field), "{error}");
    }
    let mut empty: serde_json::Value = serde_json::from_str(json).unwrap();
    empty["declared_count"] = cadmpeg_core::json!(1);
    for field in [
        "object_indices",
        "raw_object_indices",
        "data_blocks",
        "object_index_source_offsets",
    ] {
        empty[field] = cadmpeg_core::json!([]);
    }
    let error = json::from_value::<super::FeaturePatternCountedReferenceLane>(empty)
        .unwrap_err()
        .to_string();
    assert!(error.contains("declared_count"), "{error}");
}
