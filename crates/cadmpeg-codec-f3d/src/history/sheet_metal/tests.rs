// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::feature::scope::DesignFeatureKind;
use cadmpeg_core::serde_erase::json;

#[test]
fn only_settings_without_an_override_lend_the_rule_thickness() {
    let scope = DesignParameterScope::empty(
        "f3d:Design1/BulkStream.dat:scope#80",
        DesignFeatureKind::EdgeFlange,
        80,
    );
    let settings = |mask: u32, slots: [Option<u64>; 9]| -> DesignSheetMetalSettings {
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design1/BulkStream.dat:design-sheet-metal-settings#20",
            "record_index": 30, "byte_offset": 20, "paired_byte_offset": 100, "mask": mask,
            "inputs": {"version": "v3", "slots": slots, "rule_reference_tail": "010000"},
            "rule_record_index": 60, "presentation_record_index": 31,
            "owner_record_index": 80, "context_record_index": 32,
            "rule_thickness": 0.25, "rule_thickness_offset": 47,
        }))
        .unwrap()
    };
    let mut converted = [None; 9];
    converted[0] = Some(55);
    let mut radius = converted;
    radius[1] = Some(56);
    for (mask, slots, expected) in [
        (0, [None; 9], Some(2.5)),
        (0, converted, Some(2.5)),
        (4, radius, None),
        (0, radius, None),
        (4, [None; 9], None),
    ] {
        assert_eq!(
            inherited_thickness(&scope, 30, &[settings(mask, slots)]),
            expected
        );
    }
}
