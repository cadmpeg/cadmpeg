// SPDX-License-Identifier: Apache-2.0
//! Invalid sketch geometry retains native records; blends retain absent edge picks.
use cadmpeg_core::json;
use serde_json::Value;

use crate::test_support::fixture;
use crate::test_support::review::{decode, design_operation, edit, members, validate};

/// The blend feature of the plate fixture as `kind`, with the edge ids `ids`.
fn blend(kind: &str, ids: &Value) -> Vec<u8> {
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

/// Count the history losses with the specified reason.
fn refusals(result: &cadmpeg_ir::codec::DecodeResult, reason: &str) -> usize {
    let message = format!("{reason}; kept the final STEP geometry; subject: Corner round");
    result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code.to_string() == "onshape/history.not-supported" && loss.message == message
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
fn fillet_edges_outside_the_rollback_state_keep_the_typed_operation() {
    let result = decode(&blend("fillet", &json!(["upright", "unavailable-edge"])));
    assert_eq!(
        refusals(
            &result,
            "deterministic edges id unavailable-edge is absent at this feature's rollback index; no captured state; no input edge identity is proved"
        ),
        1,
        "{:?}",
        result.report().losses
    );
    let operation = design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "fillet");
    let set = &operation["value"]["sets"][0];
    assert_eq!(
        set["section"]["size"],
        json!({"kind":"radius","value":{"kind":"literal","value":1.0}})
    );
    let picks = set["edges"]["picks"]["value"].as_array().unwrap();
    assert_eq!(picks.len(), 2);
    assert_eq!(picks[0]["native"]["value"]["value"], "upright");
    assert_eq!(picks[0]["target"]["kind"], "native");
    assert!(picks[0].get("witness").is_some());
    assert_eq!(picks[1]["native"]["value"]["value"], "unavailable-edge");
    assert_eq!(picks[1]["target"]["kind"], "native");
    assert!(picks[1].get("witness").is_none());
    validate(result);
}

#[test]
fn chamfer_edges_outside_the_rollback_state_keep_the_typed_operation() {
    let result = decode(&blend("chamfer", &json!(["upright", "unavailable-edge"])));
    assert_eq!(
        refusals(
            &result,
            "deterministic edges id unavailable-edge is absent at this feature's rollback index; no captured state; no input edge identity is proved"
        ),
        1,
        "{:?}",
        result.report().losses
    );
    let operation = design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "chamfer");
    let set = &operation["value"]["sets"][0];
    assert_eq!(
        set["size"],
        json!({"kind":"distance","value":{"kind":"literal","value":1.0}})
    );
    let picks = set["edges"]["picks"]["value"].as_array().unwrap();
    assert_eq!(picks.len(), 2);
    let pick = |id: &str| {
        picks
            .iter()
            .find(|pick| pick["native"]["value"]["value"] == id)
            .unwrap_or_else(|| panic!("no pick {id}: {picks:?}"))
    };
    assert_eq!(pick("upright")["target"]["kind"], "native");
    assert!(pick("upright").get("witness").is_some());
    assert_eq!(pick("unavailable-edge")["target"]["kind"], "native");
    assert!(pick("unavailable-edge").get("witness").is_none());
    validate(result);
}

#[test]
fn a_repeated_fillet_edge_refuses_the_typed_operation() {
    let result = decode(&blend("fillet", &json!(["upright", "upright"])));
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
