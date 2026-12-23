// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;

use crate::test_support::{projection::changed, review};

#[test]
fn symmetric_bound_refuses_a_second_direction_by_name() {
    let bytes = changed(|response| {
        let parameters = response["features"][1]["parameters"]
            .as_array_mut()
            .unwrap();
        parameters
            .iter_mut()
            .find(|p| p["parameterId"] == "endBound")
            .unwrap()["value"] = json!("SYMMETRIC");
        parameters.push(json!({"parameterId":"hasSecondDirection","value":true}));
    });
    let result = review::decode(&bytes);
    assert_eq!(
        review::design_operation(result.ir(), "raised-plate")["kind"],
        "unresolved"
    );
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("SYMMETRIC endBound with hasSecondDirection is not proved")));
}

#[test]
fn symmetric_bound_assumes_total_depth_without_caps() {
    let bytes = changed(|response| {
        let feature = &mut response["features"][1];
        *review::parameter(feature, "endBound") = json!({"btType":"BTMParameterEnum-145","parameterId":"endBound","enumName":"BoundingType","value":"SYMMETRIC"});
        *review::parameter(feature, "depth") =
            json!({"btType":"BTMParameterQuantity-147","parameterId":"depth","expression":"30 mm"});
    });
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "raised-plate");
    assert_eq!(operation["kind"], "extrude");
    assert_eq!(operation["value"]["span"]["kind"], "symmetric");
    assert_eq!(operation["value"]["span"]["measure"], "total");
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.message.contains("legacy SYMMETRIC depth is assumed"))
            .count(),
        1
    );
    review::validate(result);
}

/// Turns the solid extrude of the sample into a SYMMETRIC surface extrude.
fn as_symmetric_surface(feature: &mut serde_json::Value) {
    let parameters = feature["parameters"].as_array_mut().unwrap();
    parameters.retain(|row| row["parameterId"] != "bodyType");
    for row in parameters.iter_mut() {
        if row["parameterId"] == "entities" {
            row["parameterId"] = json!("surfaceEntities");
        } else if row["parameterId"] == "endBound" {
            row["value"] = json!("SYMMETRIC");
        }
    }
    parameters.push(json!({"parameterId":"bodyType","value":"SURFACE"}));
    parameters.push(json!({"parameterId":"surfaceOperationType","value":"NEW"}));
}

#[test]
fn a_symmetric_surface_extrude_states_the_assumed_depth_once() {
    let bytes = changed(|response| as_symmetric_surface(&mut response["features"][1]));
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "raised-plate");
    assert_eq!(operation["kind"], "extrude");
    assert_eq!(operation["value"]["span"]["kind"], "symmetric");
    assert_eq!(operation["value"]["span"]["measure"], "total");
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.message.contains("legacy SYMMETRIC depth is assumed"))
            .count(),
        1
    );
    review::validate(result);
}

#[test]
fn a_symmetric_extrude_without_a_name_states_the_assumed_depth_once() {
    for surface in [false, true] {
        for name in [None, Some(" ")] {
            let bytes = changed(|response| {
                let feature = &mut response["features"][1];
                if surface {
                    as_symmetric_surface(feature);
                } else {
                    *review::parameter(feature, "endBound") =
                        json!({"parameterId":"endBound","value":"SYMMETRIC"});
                }
                match name {
                    None => {
                        feature.as_object_mut().unwrap().remove("name");
                    }
                    Some(blank) => feature["name"] = json!(blank),
                }
            });
            let result = review::decode(&bytes);
            assert_eq!(
                result
                    .report()
                    .losses
                    .iter()
                    .filter(|loss| loss.message.contains("legacy SYMMETRIC depth is assumed"))
                    .count(),
                1,
                "surface {surface}, name {name:?}"
            );
        }
    }
}

#[test]
fn blind_symmetric_bound_keeps_the_total_length_measure() {
    let bytes = changed(|response| {
        response["features"][1]["parameters"]
            .as_array_mut()
            .unwrap()
            .push(json!({"parameterId":"symmetric","value":true}));
    });
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "raised-plate");
    assert_eq!(operation["kind"], "extrude");
    assert_eq!(operation["value"]["span"]["kind"], "symmetric");
    assert_eq!(operation["value"]["span"]["measure"], "total");
    review::validate(result);
}

#[test]
fn legacy_symmetric_direction_is_accounted_without_changing_the_span() {
    for key in ["oppositeDirection", "oppositeExtrudeDirection"] {
        let bytes = changed(|response| {
            let feature = &mut response["features"][1];
            *review::parameter(feature, "endBound") = json!({"btType":"BTMParameterEnum-145","parameterId":"endBound","enumName":"BoundingType","value":"SYMMETRIC"});
            if let Some(row) = feature["parameters"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|row| row["parameterId"] == key)
            {
                row["value"] = json!(true);
            } else {
                feature["parameters"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"parameterId":key,"value":true}));
            }
        });
        let result = review::decode(&bytes);
        let operation = review::design_operation(result.ir(), "raised-plate");
        assert_eq!(operation["value"]["span"]["kind"], "symmetric");
        assert_eq!(operation["value"]["span"]["measure"], "total");
        review::validate(result);
    }
}
