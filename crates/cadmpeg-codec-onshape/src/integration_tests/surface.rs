// SPDX-License-Identifier: Apache-2.0
//! Synthetic surface operation inputs.
use crate::test_support::{fixture, review};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;

#[test]
fn offset_surface_copies_faces_with_signed_distance() {
    for (reverse, distance) in [(false, 2.0), (true, -2.0)] {
        let result = review::decode(&review::plate_bundle(
            "offsetSurface",
            &json!([
                {"parameterId":"surfacesAndFaces","queries":[{"deterministicIds":["surface-face"]}]},
                {"parameterId":"offset","expression":"2 mm"},
                {"parameterId":"oppositeDirection","value":reverse}
            ]),
        ));
        let op = review::design_operation(result.ir(), "Corner round");
        assert_eq!(op["kind"], "offset");
        assert_eq!(
            op["value"]["sets"][0]["distance"],
            json!({"kind":"literal","value":distance})
        );
        assert_eq!(op["value"]["result"]["kind"], "copy");
        review::validate(result);
    }
}

#[test]
fn blind_surface_extension_states_distance_and_tangent_propagation() {
    let result = review::decode(&review::plate_bundle(
        "extendSurface",
        &json!([
            {"parameterId":"entities","queries":[{"deterministicIds":["surface-edge"]}]},
            {"parameterId":"endCondition","value":"BLIND"},
            {"parameterId":"extendDistance","expression":"3 mm"},
            {"parameterId":"oppositeDirection","value":false},
            {"parameterId":"maintainCurvature","value":false},
            {"parameterId":"tangentPropagation","value":true}
        ]),
    ));
    let op = review::design_operation(result.ir(), "Corner round");
    assert_eq!(op["kind"], "extend");
    assert_eq!(
        op["value"]["limit"],
        json!({"kind":"distance","value":{"kind":"literal","value":3.0}})
    );
    assert_eq!(op["value"]["method"]["kind"], "tangent");
    assert_eq!(
        op["value"]["edges"]["picks"]["value"]["terms"][0]["propagation"]["kind"],
        "connected"
    );
    review::validate(result);
}

#[test]
fn surface_network_and_ruled_controls_keep_native_parameters_with_named_loss() {
    for (kind, code) in [
        ("fill", "onshape/surface.fill-boundary-unresolved"),
        (
            "boundarySurface",
            "onshape/surface.boundary-network-unsupported",
        ),
        ("ruledSurface", "onshape/surface.ruled-frame-unsupported"),
    ] {
        let result = review::decode(&review::plate_bundle(
            kind,
            &json!([
                {"parameterId":"surfaceOperationType","value":"NEW"}
            ]),
        ));
        let op = review::design_operation(result.ir(), "Corner round");
        if kind == "fill" {
            assert_eq!(op["kind"], "unresolved");
            assert_eq!(op["value"]["family"], "patch");
        } else {
            assert_eq!(op["kind"], "native");
        }
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "onshape/history.not-supported"));
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == code));
    }
}

#[test]
fn full_surface_revolve_keeps_sheet_output() {
    let bytes = review::edit(&fixture("revolve"), |path, value| {
        if path.ends_with("/features.json") {
            for feature in value["features"].as_array_mut().unwrap() {
                if feature["featureType"] == "revolve" {
                    feature["parameters"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"parameterId":"surfaceOperationType","value":"NEW"}));
                    for parameter in feature["parameters"].as_array_mut().unwrap() {
                        if parameter["parameterId"] == "bodyType" {
                            parameter["value"] = json!("SURFACE");
                        }
                        if parameter["parameterId"] == "entities" {
                            parameter["parameterId"] = json!("surfaceEntities");
                        }
                    }
                }
            }
        }
    });
    let result = review::decode(&bytes);
    let op = review::design_operation(result.ir(), "Ring");
    assert_eq!(op["kind"], "revolve");
    assert_eq!(op["value"]["output"]["body"]["kind"], "sheet");
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "onshape/history.not-supported"));
    review::validate(result);
}

fn surface_parameters(kind: &str) -> Value {
    if kind == "offsetSurface" {
        json!([
            {"parameterId":"surfacesAndFaces","queries":[{"deterministicIds":["surface-face"]}]},
            {"parameterId":"offset","expression":"2 mm"},
            {"parameterId":"oppositeDirection","value":false}
        ])
    } else {
        json!([
            {"parameterId":"entities","queries":[{"deterministicIds":["surface-edge"]}]},
            {"parameterId":"endCondition","value":"BLIND"},
            {"parameterId":"extendDistance","expression":"3 mm"},
            {"parameterId":"oppositeDirection","value":false},
            {"parameterId":"maintainCurvature","value":false},
            {"parameterId":"tangentPropagation","value":true}
        ])
    }
}

#[test]
fn expression_surface_distances_keep_owned_bindings_and_direction() {
    use crate::test_support::projection::{variable, with_variables};
    for (kind, key, path) in [
        ("offsetSurface", "offset", "/value/sets/0/distance"),
        ("extendSurface", "extendDistance", "/value/limit/value"),
    ] {
        for reverse in [false, true] {
            if kind == "extendSurface" && reverse {
                continue;
            }
            let bytes = with_variables(
                &fixture("plate-fillet"),
                &[variable(
                    "gap-variable",
                    "gap",
                    "LENGTH",
                    "lengthValue",
                    "3 mm",
                )],
                |response| {
                    let feature = &mut response["features"][2];
                    feature["featureType"] = json!(kind);
                    feature["parameters"] = surface_parameters(kind);
                    for parameter in feature["parameters"].as_array_mut().unwrap() {
                        if parameter["parameterId"] == key {
                            parameter["expression"] = json!("#gap * 2");
                        }
                        if parameter["parameterId"] == "oppositeDirection" {
                            parameter["value"] = json!(reverse);
                        }
                    }
                },
            );
            let result = review::decode(&bytes);
            let op = review::design_operation(result.ir(), "Corner round");
            let design = json::to_value(&result.ir().design).unwrap();
            let owned = design["parameters"]
                .as_array()
                .unwrap()
                .iter()
                .find(|parameter| {
                    parameter["source_settings"]["onshape:source_expression"]["value"]["value"]
                        == "#gap * 2"
                })
                .unwrap();
            assert_eq!(
                op.pointer(path).unwrap(),
                &json!({
                    "kind": if reverse { "negated" } else { "parameter" }, "value": owned["id"]
                })
            );
            assert_eq!(owned["definition"]["value"]["value"]["text"], "$0 * 2");
            review::validate(result);
        }
    }
}

#[test]
fn absent_surface_controls_refuse_without_default_assumptions() {
    for (kind, keys) in [
        ("offsetSurface", &["oppositeDirection"][..]),
        (
            "extendSurface",
            &[
                "oppositeDirection",
                "maintainCurvature",
                "tangentPropagation",
                "endCondition",
            ][..],
        ),
    ] {
        for key in keys {
            let mut parameters = surface_parameters(kind);
            parameters
                .as_array_mut()
                .unwrap()
                .retain(|parameter| parameter["parameterId"] != *key);
            let result = review::decode(&review::plate_bundle(kind, &parameters));
            assert_eq!(
                review::design_operation(result.ir(), "Corner round")["kind"],
                "unresolved"
            );
            assert!(
                result
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.code.to_string()
                        == "onshape/history.design-operation-unresolved")
            );
        }
    }
}

#[test]
fn malformed_surface_records_keep_unresolved_loss() {
    for kind in ["offsetSurface", "extendSurface"] {
        let mut parameters = surface_parameters(kind);
        let duplicate = parameters[0].clone();
        parameters.as_array_mut().unwrap().push(duplicate);
        let result = review::decode(&review::plate_bundle(kind, &parameters));
        assert_eq!(
            review::design_operation(result.ir(), "Corner round")["kind"],
            "unresolved"
        );
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "onshape/history.design-operation-unresolved"));
    }
}

#[test]
fn reversed_extension_keeps_unresolved_loss() {
    let mut parameters = surface_parameters("extendSurface");
    parameters[3]["value"] = json!(true);
    let result = review::decode(&review::plate_bundle("extendSurface", &parameters));
    assert_eq!(
        review::design_operation(result.ir(), "Corner round")["kind"],
        "unresolved"
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "onshape/history.design-operation-unresolved"));
}

#[test]
fn absent_surface_boolean_refuses_without_default_assumption() {
    let bytes = review::edit(&fixture("revolve"), |path, value| {
        if path.ends_with("/features.json") {
            for feature in value["features"].as_array_mut().unwrap() {
                if feature["featureType"] == "revolve" {
                    feature["parameters"]
                        .as_array_mut()
                        .unwrap()
                        .retain(|parameter| parameter["parameterId"] != "surfaceOperationType");
                    for parameter in feature["parameters"].as_array_mut().unwrap() {
                        if parameter["parameterId"] == "bodyType" {
                            parameter["value"] = json!("SURFACE");
                        }
                        if parameter["parameterId"] == "entities" {
                            parameter["parameterId"] = json!("surfaceEntities");
                        }
                    }
                }
            }
        }
    });
    let add = review::edit(&bytes, |path, value| {
        if path.ends_with("/features.json") {
            for feature in value["features"].as_array_mut().unwrap() {
                if feature["featureType"] == "revolve" {
                    let parameters = feature["parameters"].as_array_mut().unwrap();
                    parameters
                        .retain(|parameter| parameter["parameterId"] != "defaultSurfaceScope");
                    parameters.push(json!({"parameterId":"surfaceOperationType","value":"ADD"}));
                }
            }
        }
    });
    for input in [&bytes, &add] {
        let result = review::decode(input);
        assert_eq!(
            review::design_operation(result.ir(), "Ring")["kind"],
            "unresolved"
        );
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "onshape/history.design-operation-unresolved"));
    }
}

#[test]
fn unreadable_suppression_on_skipped_replay_features_still_charges_loss() {
    for (kind, expected_code) in [
        ("loft", "onshape/loft.not-supported"),
        ("ruledSurface", "onshape/history.not-supported"),
    ] {
        let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("/features.json") {
                let feature = &mut value["features"][2];
                feature["featureType"] = json!(kind);
                feature["suppressed"] = json!("yes");
                feature["parameters"] = json!([]);
            }
        });
        let result = review::decode(&bytes);
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.to_string() == expected_code
                    && loss.message.contains("suppressed")),
            "{kind}: expected {expected_code} with suppression loss, got {:?}",
            result.report().losses
        );
    }
}
