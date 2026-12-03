// SPDX-License-Identifier: Apache-2.0
//! Synthetic surface operation inputs.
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

#[test]
fn offset_surface_copies_faces_with_signed_distance() {
    for (reverse, distance) in [(false, 2.0), (true, -2.0)] {
        let result = review::decode(&bundle(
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
    let result = review::decode(&bundle(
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
        let result = review::decode(&bundle(
            kind,
            &json!([
                {"parameterId":"surfaceOperationType","value":"NEW"}
            ]),
        ));
        let op = review::design_operation(result.ir(), "Corner round");
        assert_eq!(op["kind"], "native");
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
    review::validate(result);
}
