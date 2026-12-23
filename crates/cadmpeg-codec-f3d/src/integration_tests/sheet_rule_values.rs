// SPDX-License-Identifier: Apache-2.0
//! The bend radius and the K factor that a design states for a sheet-metal
//! rule and for the features under it.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{rows, wire};
use crate::test_support::sheet_metal_fixture::{
    f3d_with_controlled_edge_flange, f3d_with_edge_flange, f3d_with_unfold,
};
use crate::test_support::sheet_metal_rule::Rule;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

const THICKNESS_READ_AS_RADIUS: &str = "feature.edge-flange-stored-radius-inside-assumed";
const CONTROLS_NATIVE: &str = "feature.sheet-metal-rule-controls-native";
const VALUES_ASSUMED: &str = "feature.sheet-metal-rule-values-assumed";
const MASK_ORDER_ASSUMED: &str = "feature.sheet-metal-settings-mask-order-assumed";
const SLOT_ROLE_ASSUMED: &str = "feature.sheet-metal-settings-slot-role-assumed";

/// The design of `bytes`, its one sheet-metal operation, and the codes of its
/// losses.
fn sheet(bytes: &[u8]) -> (Value, Value, Vec<String>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the generated design");
    let ir = wire(result.ir());
    let mut operations = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .filter(|operation| operation["kind"] == "sheet_metal");
    let operation = operations
        .next()
        .unwrap_or_else(|| {
            panic!(
                "a sheet-metal feature: {} {:#?}",
                ir["design"]["features"],
                result.report().losses
            )
        })
        .clone();
    assert!(operations.next().is_none(), "one sheet-metal feature");
    let codes = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect();
    (ir, operation["value"].clone(), codes)
}

fn charged(codes: &[String], detail: &str) -> bool {
    codes.iter().any(|code| code.ends_with(detail))
}

/// The one rule of the design.
fn rule(ir: &Value) -> &Value {
    let rules = rows(&ir["design"]["sheet_metal_rules"]);
    assert_eq!(rules.len(), 1, "{rules:#?}");
    &rules[0]
}

fn assert_literal(value: &Value, expected: f64) {
    assert_eq!(value["kind"], "literal", "{value}");
    let actual = value["value"].as_f64().expect("a literal number");
    assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
}

#[test]
fn a_flange_leaves_its_bend_radius_to_its_rule() {
    for version in [0, 1] {
        let bytes = f3d_with_edge_flange(&synthetic_geometry_smbh(), Rule::new(version));
        let (ir, flange, codes) = sheet(&bytes);
        let flange = &flange["kind"]["value"];
        assert!(flange["bend"]["radius"].is_null(), "{flange}");
        assert!(!charged(&codes, THICKNESS_READ_AS_RADIUS), "{codes:?}");
        let rule = rule(&ir);
        assert_eq!(flange["rule"], rule["id"]);
        assert_literal(&rule["thickness"], 1.25);
        assert_literal(&rule["bend"]["radius"], 5.0);
        assert_eq!(rule["bend"]["radius_side"], "inside", "{rule}");
        assert_eq!(rule["allowance"]["kind"], "k_factor", "{rule}");
        assert_literal(&rule["allowance"]["value"], 0.3);
        assert_eq!(charged(&codes, VALUES_ASSUMED), version == 0);
    }
}

#[test]
fn assumed_settings_keep_the_rule_and_charge_the_assumption() {
    for (mask_at, order, roles) in [
        (None, false, false),
        (Some(9), false, true),
        (Some(0), true, true),
    ] {
        let mut controls = [0; 13];
        if let Some(at) = mask_at {
            controls[at] = 4;
        }
        let bytes =
            f3d_with_controlled_edge_flange(&synthetic_geometry_smbh(), Rule::new(1), controls);
        let (ir, flange, codes) = sheet(&bytes);
        assert_eq!(flange["kind"]["value"]["rule"], rule(&ir)["id"]);
        assert!(flange["kind"]["value"]["bend"]["radius"].is_null());
        assert_eq!(charged(&codes, MASK_ORDER_ASSUMED), order, "{codes:?}");
        assert_eq!(charged(&codes, SLOT_ROLE_ASSUMED), roles, "{codes:?}");
        assert!(!charged(&codes, "record.undecoded"), "{codes:?}");
    }
}

#[test]
fn a_flange_whose_rule_states_no_radius_assumes_the_sheet_thickness() {
    let unread = Rule {
        bend_radius: -0.5,
        ..Rule::new(1)
    };
    let bytes = f3d_with_edge_flange(&synthetic_geometry_smbh(), unread);
    let (_, flange, codes) = sheet(&bytes);
    assert_literal(&flange["kind"]["value"]["bend"]["radius"], 1.25);
    assert!(charged(&codes, THICKNESS_READ_AS_RADIUS), "{codes:?}");
}

#[test]
fn a_rule_of_an_unknown_version_states_its_thickness_under_a_loss() {
    let bytes = f3d_with_edge_flange(&synthetic_geometry_smbh(), Rule::new(2));
    let (ir, flange, codes) = sheet(&bytes);
    let rule = rule(&ir);
    assert_eq!(flange["kind"]["value"]["rule"], rule["id"]);
    assert_literal(&rule["thickness"], 1.25);
    assert!(rule["bend"]["radius"].is_null(), "{rule}");
    assert!(rule["allowance"].is_null(), "{rule}");
    assert!(charged(&codes, THICKNESS_READ_AS_RADIUS), "{codes:?}");
    assert!(charged(&codes, VALUES_ASSUMED), "{codes:?}");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let mut losses = result.report().losses.iter();
    assert!(losses.any(|loss| {
        loss.code.to_string().ends_with(CONTROLS_NATIVE)
            && loss
                .message
                .contains("retains its bend radius, its allowance")
    }));
}

#[test]
fn a_flange_leaves_a_sharp_bend_to_its_rule() {
    let sharp = Rule {
        bend_radius: 0.0,
        ..Rule::new(1)
    };
    let bytes = f3d_with_edge_flange(&synthetic_geometry_smbh(), sharp);
    let (ir, flange, codes) = sheet(&bytes);
    assert!(
        flange["kind"]["value"]["bend"]["radius"].is_null(),
        "{flange}"
    );
    assert!(!charged(&codes, THICKNESS_READ_AS_RADIUS), "{codes:?}");
    assert_literal(&rule(&ir)["bend"]["radius"], 0.0);
}

#[test]
fn an_unfold_states_the_k_factor_of_its_rule() {
    let bytes = f3d_with_unfold(&synthetic_geometry_smbh(), Rule::new(1));
    let (_, unfold, _) = sheet(&bytes);
    assert_literal(
        &unfold["native_options"]["f3d:unfold_k_factor"]["value"],
        0.3,
    );
}
