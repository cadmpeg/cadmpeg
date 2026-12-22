// SPDX-License-Identifier: Apache-2.0
//! A suppressed feature keeps its typed operation and its input selections.
use crate::test_support::{fixture, review};
use cadmpeg_core::json;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use serde_json::Value;

const QUERY: &str = "query=qCreatedBy(makeId(\"earlier\"), EntityType.EDGE);";

fn suppressed(edit: impl Fn(&mut Value)) -> Vec<u8> {
    review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            let feature = &mut value["features"][2];
            feature["suppressed"] = json!(true);
            edit(feature);
        }
    })
}

fn unresolved(feature: &mut Value) {
    review::parameter(feature, "entities")["queries"] =
        json!([{"deterministicIds": [], "queryString": QUERY}]);
}

/// The messages of the losses of `Corner round` under `code`.
fn losses<'r>(result: &'r DecodeResult, code: &str) -> Vec<&'r str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.to_string() == code && loss.message.contains("Corner round"))
        .map(|loss| loss.message.as_str())
        .collect()
}

fn assert_suppressed(result: &DecodeResult, kind: &str) {
    let id = crate::reader::id("feature", "Corner round");
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == id)
        .unwrap();
    assert_eq!(feature.suppressed, Some(Dimension::Literal(true)));
    let operation = review::design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], kind);
    assert!(losses(result, "onshape/history.not-supported").is_empty());
}

fn edges(result: &DecodeResult, native: &str) -> Value {
    review::design_operation(result.ir(), native)["value"]["sets"][0]["edges"].clone()
}

#[test]
fn a_suppressed_fillet_keeps_its_input_edge_witness() {
    let result = review::decode(&suppressed(|_| {}));
    assert_suppressed(&result, "fillet");
    let edges = edges(&result, "Corner round");
    let pick = &edges["picks"]["value"][0];
    assert_eq!(pick["native"]["value"]["value"], "upright", "{edges}");
    assert_eq!(
        pick["witness"]["endpoints"],
        json!([{"x":0.0,"y":0.0,"z":0.0},{"x":0.0,"y":0.0,"z":2.0}]),
        "{edges}"
    );
    assert!(losses(&result, "onshape/history.parameter-not-projected").is_empty());
    review::validate(result);
}

#[test]
fn a_suppressed_fillet_keeps_an_unknown_edge_as_a_native_pick() {
    let result = review::decode(&suppressed(|feature| {
        review::parameter(feature, "entities")["queries"][0]["deterministicIds"] =
            json!(["unknown-edge"]);
    }));
    assert_suppressed(&result, "fillet");
    let edges = edges(&result, "Corner round");
    let pick = &edges["picks"]["value"][0];
    assert_eq!(pick["native"]["value"]["value"], "unknown-edge", "{edges}");
    assert!(pick.get("witness").is_none_or(Value::is_null), "{edges}");
    let unprojected = losses(&result, "onshape/history.parameter-not-projected");
    assert!(
        matches!(unprojected.as_slice(), [loss] if loss.contains("unknown-edge")),
        "{unprojected:?}"
    );
    review::validate(result);
}

#[test]
fn a_suppressed_feature_names_a_query_without_ids_by_its_text() {
    for kind in ["fillet", "chamfer", "shell"] {
        let result = review::decode(&suppressed(|feature| {
            feature["featureType"] = json!(kind);
            if kind == "chamfer" {
                feature["parameters"] = json!([
                    {"parameterId": "entities"},
                    {"parameterId": "chamferType", "value": "EQUAL_OFFSETS"},
                    {"parameterId": "width", "expression": "1 mm"},
                    {"parameterId": "tangentPropagation", "value": false}
                ]);
            }
            if kind == "shell" {
                feature["parameters"] = json!([
                    {"parameterId": "entities"},
                    {"parameterId": "thickness", "expression": "0.5 mm"},
                    {"parameterId": "oppositeDirection", "value": false}
                ]);
            }
            unresolved(feature);
        }));
        assert_suppressed(&result, kind);
        let operation = review::design_operation(result.ir(), "Corner round").to_string();
        assert!(operation.contains("qCreatedBy"), "{operation}");
        assert!(!operation.contains("\"point\""), "{operation}");
        let unprojected = losses(&result, "onshape/history.parameter-not-projected");
        assert!(
            matches!(unprojected.as_slice(), [loss] if loss.contains("entities")),
            "{kind}: {unprojected:?}"
        );
        review::validate(result);
    }
}

#[test]
fn an_active_fillet_does_not_name_a_query_by_its_text() {
    let result = review::decode(&review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            unresolved(&mut value["features"][2]);
        }
    }));
    let operation = review::design_operation(result.ir(), "Corner round");
    assert_eq!(review::family(&operation), Some("fillet"), "{operation}");
    assert_eq!(losses(&result, "onshape/history.not-supported").len(), 1);
    review::validate(result);
}

#[test]
fn a_later_fillet_reads_the_body_that_a_suppressed_fillet_leaves_unchanged() {
    let bytes = review::members(&suppressed(|_| {}), |members| {
        let state = members["partstudios/studio/bodydetails/2.json"].clone();
        members.insert("partstudios/studio/bodydetails/3.json".into(), state);
    });
    let bytes = review::edit(&bytes, |path, value| {
        if path.ends_with("/bodydetails/index.json") {
            *value = json!([2, 3]);
        }
        if path.ends_with("/features.json") {
            let mut later = value["features"][2].clone();
            later["featureId"] = json!("Later round");
            later["name"] = json!("Later round");
            later["suppressed"] = json!(false);
            value["features"].as_array_mut().unwrap().push(later);
            value["rollbackIndex"] = json!(4);
        }
    });
    let result = review::decode(&bytes);
    assert_suppressed(&result, "fillet");
    assert_eq!(
        review::design_operation(result.ir(), "Later round")["kind"],
        "fillet"
    );
    let later = edges(&result, "Later round");
    assert!(later["picks"]["value"][0]["witness"].is_object(), "{later}");
    assert_eq!(later, edges(&result, "Corner round"));
    let suppressed = crate::reader::id("feature", "Corner round");
    assert!(!later.to_string().contains(&suppressed), "{later}");
    review::validate(result);
}
