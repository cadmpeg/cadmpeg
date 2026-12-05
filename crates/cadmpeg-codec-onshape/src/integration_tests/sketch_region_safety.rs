// SPDX-License-Identifier: Apache-2.0
//! Invalid sketch geometry and unavailable fillet edges retain native source records.
use cadmpeg_core::json;
use serde_json::Value;

use crate::test_support::fixture;
use crate::test_support::review::{decode, design_operation, edit, members, validate};

/// The blend feature of the plate fixture as `kind`, with the edge ids `ids`.
fn blend(kind: &str, ids: Value) -> Vec<u8> {
    edit(&fixture("plate-fillet"), |path, response| {
        if path.ends_with("features.json") {
            let feature = &mut response["features"][2];
            feature["featureType"] = json!(kind);
            for parameter in feature["parameters"].as_array_mut().unwrap() {
                if parameter["parameterId"] == "entities" {
                    parameter["queries"][0]["deterministicIds"] = ids.clone();
                }
                if kind == "chamfer" && parameter["parameterId"] == "radius" {
                    parameter["parameterId"] = json!("width");
                }
            }
        }
    })
}

/// The design-layer losses that refuse the typed operation of `Corner round`
/// for `reason`.
fn refusals(result: &cadmpeg_ir::codec::DecodeResult, reason: &str) -> usize {
    let message = format!(
        "{reason}; the design states the stored parameters that have a value; subject: Corner round"
    );
    result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code.to_string() == "onshape/history.design-operation-unresolved"
                && loss.message == message
        })
        .count()
}

fn absence_losses(result: &cadmpeg_ir::codec::DecodeResult) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.message
                .contains("absent at this feature's rollback index")
        })
        .count()
}

#[test]
fn fillet_edges_outside_the_rollback_state_refuse_the_typed_operation() {
    let result = decode(&blend("fillet", json!(["upright", "unavailable-edge"])));
    assert_eq!(
        refusals(
            &result,
            "fillet edges are absent at this feature's rollback index: unavailable-edge"
        ),
        1,
        "{:?}",
        result.report().losses
    );
    let operation = design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "unresolved");
    validate(result);
}

#[test]
fn chamfer_edges_outside_the_rollback_state_refuse_the_typed_operation() {
    let result = decode(&blend("chamfer", json!(["upright", "unavailable-edge"])));
    assert_eq!(
        refusals(
            &result,
            "chamfer edges are absent at this feature's rollback index: unavailable-edge"
        ),
        1,
        "{:?}",
        result.report().losses
    );
    let operation = design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "unresolved");
    validate(result);
}

#[test]
fn a_repeated_fillet_edge_refuses_the_typed_operation() {
    let result = decode(&blend("fillet", json!(["upright", "upright"])));
    assert_eq!(
        refusals(&result, "a deterministic selection repeats an id"),
        1,
        "{:?}",
        result.report().losses
    );
    let operation = design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "unresolved");
    validate(result);
}

#[test]
fn a_fillet_without_its_rollback_state_keeps_the_typed_operation() {
    let bytes = members(&fixture("plate-fillet"), |members| {
        members.retain(|name, _| !name.ends_with("bodydetails/2.json"));
    });
    let result = decode(&bytes);
    assert_eq!(absence_losses(&result), 0, "{:?}", result.report().losses);
    assert_eq!(
        design_operation(result.ir(), "Corner round")["kind"],
        "fillet"
    );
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
