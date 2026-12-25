// SPDX-License-Identifier: Apache-2.0
//! What a contour flange of the version-7 frame states.

use super::*;

/// A version-7 contour flange with 40 mm along its direction, under a rule with
/// a bend radius of 5 mm.
fn current_contour_flange(
    extent: &str,
    side: &str,
    against: Option<u32>,
    own_radius: bool,
) -> DesignContourFlangeOperation {
    let mut current = cadmpeg_core::json!({
        "extent": extent,
        "side": side,
        "profile_group": {"value": 100, "offset": 0},
        "bend_radius_override": own_radius,
    });
    if let Some(against) = against {
        current["against_owner"] = cadmpeg_core::json!({"value": against, "offset": 0});
    }
    json::from_value(cadmpeg_core::json!({
        "operation": {"value": 4, "offset": 0},
        "carrier": {"value": 120, "offset": 0},
        "inline_thickness": {"value": 0.2, "offset": 0},
        "travel": {"owner": {"value": 20, "offset": 0}},
        "rule": {
            "record_index": 160,
            "reference_assumed": false,
            "bend_radius": {"value": 0.5, "offset": 0},
            "thickness": {"value": 0.2, "offset": 0},
            "k_factor": {"value": 0.44, "offset": 0},
        },
        "current": current,
    }))
    .unwrap()
}

#[test]
fn a_current_contour_flange_takes_the_radius_of_its_rule_unless_it_has_its_own() {
    let name = cadmpeg_ir::codec_name!("f3d:contour_flange_rule_radius");
    for own_radius in [false, true] {
        let stored = current_contour_flange("one_side", "side_one", None, own_radius);
        let stated = flange_document(DesignScopePayload::ContourFlange(Some(stored))).stated();
        assert_eq!(
            sheet(&stated).native_options.get(&name),
            (!own_radius)
                .then(|| NativeOption::Length(mm(5.0, Length::new).unwrap()))
                .as_ref()
        );
        assert_eq!(stated.lost("the bend radius"), own_radius);
        assert!(!stated.noted(F3dLossCode::ContourRuleRadiusAssumed));
    }
}

#[test]
fn an_earlier_contour_flange_whose_settings_override_the_radius_states_no_rule_radius() {
    let name = cadmpeg_ir::codec_name!("f3d:contour_flange_rule_radius");
    for (mask, owner) in [(0, None), (4, Some(170)), (4, None), (0, Some(170))] {
        let overridden = mask == 4 || owner.is_some();
        let mut stored = current_contour_flange("one_side", "side_one", None, false);
        stored.current = None;
        stored.travel = None;
        stored.settings = Some(Located {
            value: SETTINGS,
            offset: 0,
        });
        let mut settings = settings(Some(0.2));
        settings.mask = mask;
        settings.inputs = DesignSheetMetalSettingsInputs::V2 {
            slots: [None, owner, None, None, None, None, None],
        };
        let mut document = flange_document(DesignScopePayload::ContourFlange(Some(stored)));
        document.records.design_sheet_metal_settings = vec![settings];
        let stated = document.stated();
        assert_eq!(
            sheet(&stated).native_options.contains_key(&name),
            !overridden
        );
        assert_eq!(stated.lost("the bend radius"), overridden);
        assert_eq!(
            stated.noted(F3dLossCode::ContourRuleRadiusAssumed),
            !overridden
        );
    }
}
