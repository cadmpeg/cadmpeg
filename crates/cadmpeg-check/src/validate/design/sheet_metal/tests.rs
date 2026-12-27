// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;

use crate::validate::design::fixture::assert_finding;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::test_support::design::document;

fn operation(value: &serde_json::Value) -> FeatureOperation {
    cadmpeg_core::serde_erase::json::from_value(json!({"kind":"sheet_metal", "value":{
        "kind":value,"native_options":{},"source_settings":{}
    }}))
    .unwrap()
}

#[test]
fn attached_plate_requires_named_profile_and_attachment() {
    let mut ir = document();
    ir.design.features[0].definition.operation =
        operation(&json!({"kind":"attached_plate","value":{
            "profile":{"at":{"kind":"input"},"picks":{"kind":"unread"},"native":["profile"]},
            "thickness":{"kind":"literal","value":2.0},"side":"along",
            "attachment":{"at":{"kind":"input"},"picks":{"kind":"unread"},"native":["edges"]}
        }}));
    assert_finding(&ir, "design.attached-sheet-metal-selection-resolved");
}

#[test]
fn unchanged_corner_requires_an_attached_bend() {
    let mut ir = document();
    ir.design.features[1].definition.operation =
        operation(&json!({"kind":"unchanged_corner","value":{
            "bend":ir.design.features[0].id
        }}));
    assert_finding(&ir, "design.attached-sheet-metal-reference-preceding");
    ir.design.features[1].definition.operation =
        operation(&json!({"kind":"unchanged_corner","value":{
            "bend":"test:design:feature#absent"
        }}));
    assert_finding(&ir, "design.attached-sheet-metal-reference-preceding");
}

#[test]
fn unchanged_bend_requires_a_preceding_wall() {
    use crate::validate::design::fixture::assert_no_design_finding;
    let mut ir = document();
    let first = ir.design.features[0].id.clone();
    ir.design.features[1].definition.operation =
        operation(&json!({"kind":"unchanged_bend","value":{"plate":first}}));
    ir.design.features[0].definition.operation =
        operation(&json!({"kind":"wall","value":{"profile":named()}}));
    assert_no_design_finding(&ir);
    ir.design.features[0].definition.operation = operation(&plate());
    assert_finding(&ir, "design.attached-sheet-metal-reference-preceding");
}

fn named() -> serde_json::Value {
    json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}},
        "native":{"codec":"test","value":{"kind":"text","value":"edge"}}
    }]}})
}

fn plate() -> serde_json::Value {
    json!({"kind":"attached_plate","value":{
        "profile":named(),"thickness":{"kind":"literal","value":2.0},
        "side":"along","attachment":named()
    }})
}

fn bend(plate: &str) -> serde_json::Value {
    json!({"kind":"attached_bend","value":{
        "plate":plate,"attachment":named(),"inside_radius":{"kind":"literal","value":1.0},
        "relief":{"form":"style_default","width":{"kind":"literal","value":2.0},
            "depth":{"kind":"literal","value":3.0},"minimum_remnant":{"kind":"literal","value":0.0},
            "seam_gap":{"kind":"literal","value":0.0}},
        "transition_form":"style_default","transition_radius":{"kind":"literal","value":0.0}
    }})
}

#[test]
fn attached_bend_accepts_positive_lengths_and_zero_clearances() {
    use crate::validate::design::fixture::assert_no_design_finding;
    let mut ir = document();
    ir.design.features[0].definition.operation = operation(&plate());
    ir.design.features[1].definition.operation =
        operation(&bend(ir.design.features[0].id.as_str()));
    assert_no_design_finding(&ir);
}

#[test]
fn attachment_references_require_the_input_history() {
    let mut ir = document();
    ir.design.features[1].definition.operation = operation(&plate());
    ir.design.features[0].definition.operation =
        operation(&bend(ir.design.features[1].id.as_str()));
    assert_finding(&ir, "design.attached-sheet-metal-reference-preceding");
}

#[test]
fn attached_dimensions_check_parameter_kind_range_and_negation() {
    use crate::validate::design::fixture::{assert_no_design_finding, assert_warning};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::test_support::design::parameter;
    let mut ir = document();
    let mut length = parameter("thickness", ValueKind::Quantity(Quantity::LENGTH));
    length.value = Some(ParameterValue::Number(FiniteReal::new(0.0).unwrap()));
    let mut value = plate();
    value["value"]["thickness"] = json!({"kind":"parameter","value":length.id});
    ir.design.features[0].definition.operation = operation(&value);
    ir.design.parameters.push(length);
    assert_warning(&ir, "design.dimension-binds-cached-value-does-not");
    ir.design.parameters[0].value = Some(ParameterValue::Number(FiniteReal::new(2.0).unwrap()));
    assert_no_design_finding(&ir);
    value["value"]["thickness"]["kind"] = json!("negated");
    ir.design.features[0].definition.operation = operation(&value);
    assert_warning(&ir, "design.dimension-binds-cached-value-does-not");
    ir.design.parameters[0].kind = Some(ValueKind::Boolean);
    assert_finding(&ir, "design.dimension-binds-kind");
}

#[test]
fn attached_selection_members_must_pick_edges() {
    let mut ir = document();
    let mut value = plate();
    value["value"]["attachment"]["picks"]["value"][0]["target"] =
        json!({"kind":"feature","value":ir.design.features[1].id});
    ir.design.features[0].definition.operation = operation(&value);
    assert_finding(&ir, "design.attached-sheet-metal-attachment-edge-picks");
}

#[test]
fn attachments_select_the_feature_input_state() {
    let mut ir = document();
    let mut value = plate();
    value["value"]["attachment"]["at"] = json!({"kind":"current"});
    ir.design.features[0].definition.operation = operation(&value);
    assert_finding(&ir, "design.attached-sheet-metal-attachment-input-state");
}
