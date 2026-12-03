// SPDX-License-Identifier: Apache-2.0
//! Invalid sketch geometry and unavailable fillet edges retain native source records.
use cadmpeg_core::json;

use crate::test_support::fixture;
use crate::test_support::review::{decode, edit, validate};

#[test]
fn fillet_edges_outside_the_rollback_state_refuse_the_typed_operation() {
    let bytes = edit(&fixture("plate-fillet"), |path, response| {
        if path.ends_with("features.json") {
            for feature in response["features"].as_array_mut().unwrap() {
                if feature["featureType"] == "fillet" {
                    for parameter in feature["parameters"].as_array_mut().unwrap() {
                        if parameter["parameterId"] == "entities" {
                            parameter["queries"][0]["deterministicIds"] =
                                json!(["upright", "unavailable-edge"]);
                        }
                    }
                }
            }
        }
    });
    let result = decode(&bytes);
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains("unavailable-edge") && loss.message.contains("rollback index")
    }));
    let operation = crate::test_support::review::design_operation(result.ir(), "Corner round");
    assert_ne!(operation["kind"], "fillet");
    validate(result);
}

#[test]
fn an_invalid_circle_has_one_entity_loss_and_keeps_the_sketch() {
    for geometry in [
        json!({"btType":"BTCurveGeometryCircle-115","xCenter":"invalid","radius":0.002}),
        json!({"btType":"BTCurveGeometryCircle-115","radius":0.0}),
        json!({"btType":"BTCurveGeometryCircle-115"}),
    ] {
        let bytes = crate::test_support::projection::changed(|response| {
            response["features"][0]["entities"]
                .as_array_mut()
                .unwrap()
                .push(json!({
                    "btType":"BTMSketchCurve-4", "entityId":"invalid-circle",
                    "isConstruction":true, "geometry":geometry.clone()
                }));
        });
        let result = decode(&bytes);
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| { loss.code.to_string() == "onshape/sketch.geometry-not-supported" })
                .count(),
            1
        );
        assert_eq!(
            crate::test_support::review::design_operation(result.ir(), "drawn-profile")["kind"],
            "sketch"
        );
        validate(result);
    }
}
