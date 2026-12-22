// SPDX-License-Identifier: Apache-2.0
//! Plain-text stored queries select what their compressed forms select.
#![allow(clippy::indexing_slicing, clippy::panic)]
use cadmpeg_core::json;
use serde_json::Value;

use crate::test_support::fixture;
use crate::test_support::review::{decode, design_operation, validate};

use super::bundle::changed;

fn not_supported(result: &cadmpeg_ir::codec::DecodeResult, needle: &str) -> bool {
    result.report().losses.iter().any(|loss| {
        loss.code.to_string() == "onshape/history.not-supported" && loss.message.contains(needle)
    })
}

fn plate(query: &Value) -> cadmpeg_ir::codec::DecodeResult {
    decode(&changed(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("features.json") {
            value["features"][1]["parameters"][2]["queries"][0] = query.clone();
        }
    }))
}

#[test]
fn a_plain_region_string_selects_the_regions_the_typed_query_selects() {
    for flag in [false, true] {
        let string = format!("query = qSketchRegion(id + \"Base sketch\", {flag});");
        let typed = plate(&json!({
            "btType": "BTMIndividualSketchRegionQuery-140",
            "featureId": "Base sketch",
            "filterInnerLoops": flag,
            "deterministicIds": ["JGC"],
            "queryString": string,
        }));
        let plain = plate(&json!({
            "btType": "BTMIndividualQuery-138",
            "deterministicIds": ["JGC"],
            "queryString": string,
        }));
        let operation = design_operation(plain.ir(), "Plate");
        assert_eq!(operation["kind"], "extrude", "{:?}", plain.report().losses);
        assert_eq!(
            operation["value"]["profile"],
            design_operation(typed.ir(), "Plate")["value"]["profile"],
            "{flag}"
        );
        assert!(!not_supported(&plain, "sketch-region subsets"));
        assert_eq!(loss_codes(&plain), loss_codes(&typed), "{flag}");
        validate(plain);
        let without_ids = plate(&json!({
            "btType": "BTMIndividualQuery-138",
            "queryString": string,
        }));
        assert!(
            without_ids
                .report()
                .losses
                .iter()
                .all(|loss| !loss.message.contains("no resolved producer")),
            "{:?}",
            without_ids.report().losses
        );
    }
}

/// The report's loss codes, sorted; the plain and the typed query charge the same ones.
fn loss_codes(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<String> {
    let mut codes: Vec<_> = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect();
    codes.sort();
    codes
}

#[test]
fn a_plain_string_that_is_not_the_whole_sketch_stays_a_refused_subset() {
    for string in [
        "query = qUnion([qSketchRegion(id + \"Base sketch\", false)]);",
        "query = qSketchRegion(id + \"Base sketch\" + \"x\", false);",
        "query = qSketchRegion(\"Base sketch\", false);",
    ] {
        let result = plate(&json!({
            "btType": "BTMIndividualQuery-138",
            "deterministicIds": ["JGC"],
            "queryString": string,
        }));
        assert!(
            not_supported(&result, "deterministic sketch-region subsets"),
            "{string}: {:?}",
            result.report().losses
        );
    }
}

#[test]
fn a_plain_sketch_entity_query_names_a_revolve_axis_as_its_compressed_form_does() {
    let revolve = |axis: Option<&str>, with_ids: bool| {
        decode(&changed(&fixture("revolve"), |path, value| {
            let (true, Some(string)) = (path.ends_with("features.json"), axis) else {
                return;
            };
            for parameter in value["features"][1]["parameters"].as_array_mut().unwrap() {
                if parameter["parameterId"] == "axis" {
                    parameter["queries"][0] = json!({"queryString": string});
                    if with_ids {
                        parameter["queries"][0]["deterministicIds"] = json!(["unlisted-axis"]);
                    }
                }
            }
        }))
    };
    let compressed = revolve(None, false);
    for query in [
        "query=sketchEntityQuery(id+\"Ring sketch.wireOp\",EntityType.EDGE,\"axis\");",
        "query=sketchEntityQuery(makeId(\"Ring sketch\"),EntityType.EDGE,\"axis\");",
    ] {
        for with_ids in [false, true] {
            let plain = revolve(Some(query), with_ids);
            let operation = design_operation(plain.ir(), "Ring");
            assert_eq!(operation["kind"], "revolve", "{:?}", plain.report().losses);
            assert_eq!(
                operation["value"]["axis"],
                design_operation(compressed.ir(), "Ring")["value"]["axis"]
            );
            validate(plain);
        }
    }
}

#[test]
fn a_plain_dummy_query_names_a_built_in_sketch_plane() {
    use super::bundle::{design_kinds, read};
    let sketch_plane =
        |query: &Value| {
            let bytes = changed(&fixture("revolve"), |path, value| {
                if path.ends_with("features.json") {
                    value["features"][0]["parameters"][0]["queries"][0] = query.clone();
                }
            });
            let (model, report) = read(&bytes).unwrap();
            (
                design_kinds(&model),
                model.ir.design.sketches.first().map(|sketch| {
                    cadmpeg_core::serde_erase::json::to_value(&sketch.plane).unwrap()
                }),
                report,
            )
        };
    let (kinds, expected, _) = sketch_plane(&json!({
        "btType": "BTMIndividualQuery-138",
        "queryString": "qCreatedBy(makeId(\"Top\"),EntityType.FACE);",
    }));
    assert_eq!(kinds, ["sketch", "revolve"]);
    let (kinds, plane, report) = sketch_plane(&json!({
        "btType": "BTMIndividualQuery-138",
        "queryString": "query=dummyQuery(id+\"Top.planeOp\",EntityType.FACE);",
    }));
    assert_eq!(kinds, ["sketch", "revolve"], "{:?}", report.losses());
    assert!(expected.is_some());
    assert_eq!(plane, expected);
    let (kinds, _, _) = sketch_plane(&json!({
        "btType": "BTMIndividualQuery-138",
        "queryString": "query=dummyQuery(id+\"Nowhere.planeOp\",EntityType.FACE);",
    }));
    assert_ne!(kinds, ["sketch", "revolve"]);
}

#[test]
fn a_plain_sketch_entity_query_selects_a_thin_wall_curve_as_its_compressed_form_does() {
    let thin = |plain: bool| {
        decode(&changed(
            &super::projection::stored_thin(true, false, false),
            |path, value| {
                if !plain || !path.ends_with("features.json") {
                    return;
                }
                for parameter in value["features"][1]["parameters"].as_array_mut().unwrap() {
                    if parameter["parameterId"] == "wallShape" {
                        parameter["queries"][0] = json!({"queryString":
                        "query=sketchEntityQuery(id+\"Base sketch.wireOp\",EntityType.EDGE,\"line0\");"});
                    }
                }
            },
        ))
    };
    let compressed = thin(false);
    let plain = thin(true);
    let operation = design_operation(plain.ir(), "Plate");
    assert_eq!(operation["kind"], "extrude", "{:?}", plain.report().losses);
    assert_eq!(
        operation["value"]["profile"],
        design_operation(compressed.ir(), "Plate")["value"]["profile"]
    );
    validate(plain);
}

#[test]
fn two_named_sketch_lines_do_not_supply_one_revolve_axis() {
    let result = decode(&changed(&fixture("revolve"), |path, value| {
        if !path.ends_with("features.json") {
            return;
        }
        for parameter in value["features"][1]["parameters"].as_array_mut().unwrap() {
            if parameter["parameterId"] == "axis" {
                parameter["queries"] = json!([
                    {"queryString":"query=sketchEntityQuery(makeId(\"Ring sketch\"),EntityType.EDGE,\"axis\");"},
                    {"queryString":"query=sketchEntityQuery(makeId(\"Ring sketch\"),EntityType.EDGE,\"line0\");"}
                ]);
            }
        }
    }));
    assert!(
        not_supported(&result, "a revolve axis needs exactly one sketch line"),
        "{:?}",
        result.report().losses
    );
    validate(result);
}
