// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves whose sheet-metal rule differs from the default rule
//! in one value.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{feature, wire};
use crate::F3dCodec;

const RADIUS: &[u8] = include_bytes!("../../../../corpus/f3d/sheet_rule_radius.f3d");
const K_FACTOR: &[u8] = include_bytes!("../../../../corpus/f3d/sheet_rule_k_factor.f3d");

fn decode(bytes: &[u8]) -> Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    wire(result.ir())
}

/// The sheet-metal operation of the feature `name`.
fn sheet<'a>(ir: &'a Value, name: &str) -> &'a Value {
    let operation = &feature(ir, name)["definition"]["operation"];
    assert_eq!(operation["kind"], "sheet_metal", "{operation}");
    &operation["value"]
}

/// The rule that `flange` names, with its thickness, radius and K factor.
fn rule_values(ir: &Value, flange: &Value) -> [f64; 3] {
    let id = &flange["kind"]["value"]["rule"];
    let rule = ir["design"]["sheet_metal_rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|rule| rule["id"] == *id)
        .expect("the rule of the flange");
    assert_eq!(rule["bend"]["radius_side"], "inside", "{rule}");
    assert_eq!(rule["allowance"]["kind"], "k_factor", "{rule}");
    [
        &rule["thickness"],
        &rule["bend"]["radius"],
        &rule["allowance"]["value"],
    ]
    .map(|value| {
        assert_eq!(value["kind"], "literal", "{rule}");
        value["value"].as_f64().unwrap()
    })
}

fn assert_near(actual: [f64; 3], expected: [f64; 3]) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }
}

#[test]
fn a_flange_leaves_its_bend_radius_to_the_rule() {
    let ir = decode(RADIUS);
    let flange = sheet(&ir, "EdgeFlange1");
    assert!(flange["kind"]["value"]["bend"]["radius"].is_null());
    assert_near(rule_values(&ir, flange), [2.0, 5.0, 0.44]);
}

#[test]
fn an_unfold_states_the_k_factor_of_the_rule() {
    let ir = decode(K_FACTOR);
    for name in ["EdgeFlange1", "EdgeFlange2"] {
        assert_near(rule_values(&ir, sheet(&ir, name)), [2.0, 2.0, 0.3]);
    }
    let factor = &sheet(&ir, "Unfold1")["native_options"]["f3d:unfold_k_factor"];
    assert_eq!(factor["value"]["value"], 0.3, "{factor}");
}
