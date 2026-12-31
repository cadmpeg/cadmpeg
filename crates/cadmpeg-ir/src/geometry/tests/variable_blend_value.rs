// SPDX-License-Identifier: Apache-2.0

use crate::geometry::variable_blends::VariableBlendValue;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

#[test]
fn a_variable_blend_value_states_no_native_name_on_its_wire() {
    let wire = json!({
        "modern_flag": true, "calibrated": 3,
        "payload": {"kind": "two_ends", "discriminator": 7, "parameters": [0.25, 0.75], "radii": [15.0, 25.0]}
    });
    let value: VariableBlendValue = json::from_value(wire.clone()).unwrap();
    assert_eq!(value.payload.native_name(), "two_ends");
    assert_eq!(json::to_value(value).unwrap(), wire);

    for name in ["two_ends", "const", "unknown"] {
        let mut restated = wire.clone();
        restated
            .as_object_mut()
            .unwrap()
            .insert("name".to_string(), json!(name));
        let error = json::from_value::<VariableBlendValue>(restated).unwrap_err();
        assert!(error.to_string().contains("name"), "{error}");
    }
}

#[test]
fn variable_blend_value_keeps_every_payload_wire_and_its_outer_discriminator() {
    let function =
        json!({"kind": "line", "origin": {"u": 0.0, "v": 1.0}, "direction": {"u": 2.0, "v": 3.0}});
    let nested = json!({"modern_flag": false, "calibrated": 4, "payload": {"kind": "two_ends", "discriminator": 9, "parameters": [0.0, 1.0], "radii": [2.0, 3.0]}});
    for (discriminator, payload) in [
        (
            -3,
            json!({"kind": "fixed_width", "parameters": [0.0, 1.0], "width": 2.0}),
        ),
        (
            0,
            json!({"kind": "edge_offset", "scalars": [0.0, 1.0], "lengths": [2.0]}),
        ),
        (
            1,
            json!({"kind": "edge_offset", "scalars": [0.0, 1.0], "lengths": [2.0]}),
        ),
        (
            7,
            json!({"kind": "functional", "parameter": 0.0, "radius": 1.0, "function": function, "terminal": {"kind": "double", "value": 2.0}}),
        ),
        (
            7,
            json!({"kind": "functional", "parameter": 0.0, "radius": 1.0, "function": function, "terminal": {"kind": "text", "value": "end"}}),
        ),
        (
            7,
            json!({"kind": "constant", "parameters": [0.0, 1.0], "radius": 2.0, "variable_chamfer": 3, "chamfer_type": 4, "nested": nested}),
        ),
        (
            7,
            json!({"kind": "interpolated", "parameter": 0.0, "radius": 1.0, "function": function, "enum_count": 3, "enum_tagged": true, "points": []}),
        ),
    ] {
        let mut payload = payload;
        payload["discriminator"] = json!(discriminator);
        let wire = json!({"modern_flag": true, "calibrated": 5, "payload": payload});
        let value: VariableBlendValue = json::from_value(wire.clone()).unwrap();
        assert_eq!(value.payload.discriminator(), discriminator);
        assert_eq!(json::to_value(value).unwrap(), wire);
    }
}

#[test]
fn variable_blend_edge_offset_rejects_wrong_arity_and_discriminators() {
    let wire = json!({"modern_flag": true, "calibrated": 0, "payload": {"kind": "edge_offset", "discriminator": 1, "scalars": [0.0, 1.0], "lengths": [2.0]}});
    for code in [-1, 2, 7] {
        let mut invalid = wire.clone();
        invalid["payload"]["discriminator"] = json!(code);
        let error = json::from_value::<VariableBlendValue>(invalid).unwrap_err();
        assert!(error.to_string().contains("discriminator"), "{error}");
    }
    for (field, values) in [
        ("scalars", json!([0.0])),
        ("scalars", json!([0.0, 1.0, 2.0])),
        ("lengths", json!([])),
        ("lengths", json!([2.0, 3.0])),
    ] {
        let mut invalid = wire.clone();
        invalid["payload"][field] = values;
        assert!(json::from_value::<VariableBlendValue>(invalid).is_err());
    }
}

fn nested_constant_value(depth: usize) -> VariableBlendValue {
    use crate::geometry::variable_blends::VariableBlendValuePayload;

    let mut value = VariableBlendValue {
        modern_flag: false,
        calibrated: 0,
        payload: VariableBlendValuePayload::TwoEnds {
            discriminator: 0,
            parameters: [0.0, 1.0],
            radii: [1.0, 1.0],
        },
    };
    for _ in 0..depth {
        value = VariableBlendValue {
            modern_flag: false,
            calibrated: 0,
            payload: VariableBlendValuePayload::Constant {
                discriminator: 0,
                parameters: [0.0, 1.0],
                radius: 1.0,
                variable_chamfer: 0,
                chamfer_type: 0,
                nested: Box::new(value),
            },
        };
    }
    value
}

#[test]
fn variable_blend_constant_nesting_past_depth_limit_is_refused() {
    const LIMIT: usize = 64;
    assert!(nested_constant_value(LIMIT).admit().is_some());
    assert!(nested_constant_value(LIMIT + 1).admit().is_none());
}
