// SPDX-License-Identifier: Apache-2.0
use crate::test_support::{fixture, review};
use cadmpeg_core::json;
use serde_json::Value;

fn bundle(kind: &str, parameters: &Value) -> Vec<u8> {
    review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            value["features"][2]["featureType"] = json!(kind);
            value["features"][2]["parameters"] = parameters.clone();
        }
    })
}

fn query(key: &str, id: &str) -> Value {
    json!({"parameterId":key,"queries":[{"btType":"BTMIndividualQuery-138","deterministicIds":[id]}]})
}

#[test]
fn delete_face_maps_gap_closure_and_validates() {
    for (mode, heal) in [("HEAL", "extend"), ("LEAVE_OPEN", "open"), ("CAP", "fill")] {
        let result = review::decode(&bundle(
            "deleteFace",
            &json!([
                query("entities", "opening"), {"parameterId":"deleteFaceType","value":mode}
            ]),
        ));
        let operation = review::design_operation(result.ir(), "Corner round");
        assert_eq!(operation["kind"], "delete_faces");
        assert_eq!(operation["value"]["heal"]["kind"], heal);
        review::validate(result);
    }
}

#[test]
fn split_maps_retained_intersection_tool_and_validates() {
    for kind in ["split", "splitPart"] {
        let result = review::decode(&bundle(
            kind,
            &json!([
                query("targets", "target"), query("tool", "cutter"),
                {"parameterId":"splitType","value":"PART"},
                {"parameterId":"keepTools","value":true}
            ]),
        ));
        let operation = review::design_operation(result.ir(), "Corner round");
        assert_eq!(operation["kind"], "split");
        assert_eq!(operation["value"]["mode"]["kind"], "by_tools");
        assert_eq!(operation["value"]["mode"]["kept"]["kind"], "all");
        review::validate(result);
    }
}

#[test]
fn circular_pattern_maps_pitch_and_validates() {
    let result = review::decode(&bundle(
        "circularPattern",
        &json!([
            query("entities", "opening"), query("axis", "upright"),
            {"parameterId":"patternType","value":"FACE"},
            {"parameterId":"angle","expression":"30 deg"},
            {"parameterId":"instanceCount","expression":"4"},
            {"parameterId":"equalSpace","value":false}
        ]),
    ));
    let operation = review::design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "pattern");
    assert_eq!(operation["value"]["seeds"]["kind"], "faces");
    assert_eq!(
        operation["value"]["layout"]["value"]["angular"]["spacing"]["kind"],
        "pitch"
    );
    assert_eq!(
        operation["value"]["layout"]["value"]["angular"]["spacing"]["value"]["count"],
        json!({"kind":"literal","value":4})
    );
    let pitch = operation["value"]["layout"]["value"]["angular"]["spacing"]["value"]["pitch"]
        ["value"]
        .as_f64()
        .unwrap();
    assert!((pitch - std::f64::consts::PI / 6.0).abs() < 1e-12);
    review::validate(result);
}

#[test]
fn circular_pattern_defaults_to_equal_spacing_and_validates() {
    for equal_space in [None, Some(true)] {
        let mut parameters = json!([
            query("entities", "opening"), query("axis", "upright"),
            {"parameterId":"patternType","value":"FACE"},
            {"parameterId":"angle","expression":"30 deg"},
            {"parameterId":"instanceCount","expression":"4"}
        ]);
        if let Some(value) = equal_space {
            parameters.as_array_mut().unwrap().push(json!({
                "parameterId":"equalSpace", "value":value
            }));
        }
        let result = review::decode(&bundle("circularPattern", &parameters));
        let operation = review::design_operation(result.ir(), "Corner round");
        assert_eq!(operation["kind"], "pattern");
        let spacing = &operation["value"]["layout"]["value"]["angular"]["spacing"];
        assert_eq!(spacing["kind"], "span");
        assert_eq!(
            spacing["value"]["count"],
            json!({"kind":"literal","value":4})
        );
        assert_eq!(spacing["value"]["span"]["kind"], "literal");
        let span = spacing["value"]["span"]["value"].as_f64().unwrap();
        assert!((span - std::f64::consts::PI / 6.0).abs() < 1e-12);
        review::validate(result);
    }
}

#[test]
fn unsupported_controls_keep_the_complete_native_form() {
    for kind in ["circularPattern", "split", "splitPart", "deleteFace"] {
        let result = review::decode(&bundle(
            kind,
            &json!([
                {"parameterId":"unmappedControl","value":true}
            ]),
        ));
        let operation = review::design_operation(result.ir(), "Corner round");
        assert_eq!(operation["kind"], "unresolved");
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string()
                == if kind == "circularPattern" {
                    "onshape/pattern.not-supported"
                } else {
                    "onshape/split-delete-face.not-supported"
                }));
        review::validate(result);
    }
}
