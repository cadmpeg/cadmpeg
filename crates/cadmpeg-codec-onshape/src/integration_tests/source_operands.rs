// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;
use cadmpeg_test_support::decode::demanding;
use serde_json::Value;

use crate::reader::id;
use crate::test_support::fixture;
use crate::test_support::projection::with_variables;
use crate::test_support::review::{
    cadir_round_trip, decode, design_operation, edit, parameter, validate, variable, wire,
};

fn feature(id: &str, kind: &str, parameters: Value) -> Value {
    let mut feature = json!({"featureId":id,"name":id,"featureType":kind});
    feature["parameters"] = parameters;
    feature
}

fn rows(feature: &mut Value) -> &mut Vec<Value> {
    feature["parameters"].as_array_mut().unwrap()
}

fn part_studio(fixture_name: &str, mut update: impl FnMut(&mut Value)) -> Vec<u8> {
    edit(&fixture(fixture_name), |path, document| {
        if path == "partstudios/studio/features.json" {
            update(document);
        }
    })
}

fn parameter_wire<'a>(wire: &'a Value, native: &str) -> &'a Value {
    let id = id("parameter", native);
    cadmpeg_test_support::wire::row(&wire["design"]["parameters"], "id", &id)
}

fn parameter_loss(result: &cadmpeg_ir::codec::DecodeResult, key: &str, subject: &str) -> bool {
    result.report().losses.iter().any(|loss| {
        loss.code.local_code() == "history.parameter-not-projected"
            && loss.message.starts_with(&format!("parameter {key} "))
            && loss.message.ends_with(&format!("; subject: {subject}"))
    })
}

fn unstated(result: &cadmpeg_ir::codec::DecodeResult, native: &str) -> bool {
    let id = id("feature", native);
    result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == id)
        .unwrap_or_else(|| panic!("{native} has no design feature"))
        .unstated
        .is_some()
}

#[test]
fn a_fallback_operation_states_the_stored_parameters() {
    let bytes = part_studio("plate-fillet", |document| {
        document["features"][1] = feature(
            "Plate",
            "extrude",
            json!([
                {"parameterId":"bodyType","value":"UNKNOWN"},
                {"parameterId":"depth","expression":"5 mm"},
                {"parameterId":"hasDraft","value":false},
                {"parameterId":"entities","queries":[
                    {"deterministicIds":[],"queryString":"query = stored;"},
                    {"deterministicIds":[],"featureId":"Base sketch"}
                ]}
            ]),
        );
    });
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Plate");
    assert_eq!(
        crate::test_support::review::family(&operation),
        Some("extrude")
    );
    assert_eq!(
        operation["value"]["native_options"],
        json!({
            "onshape:bodyType":{"kind":"text","value":{"kind":"literal","value":"UNKNOWN"}},
            "onshape:depth":{"kind":"text","value":{"kind":"literal","value":"5 mm"}},
            "onshape:hasDraft":{"kind":"bool","value":{"kind":"literal","value":false}},
            "onshape:entities":{"kind":"list","value":[
                {"kind":"text","value":{"kind":"literal","value":"query = stored;"}},
                {"kind":"text","value":{"kind":"literal","value":"Base sketch"}}
            ]}
        })
    );
    assert!(!unstated(&result, "Plate"));
    let (read_back, _) = cadir_round_trip(&result);
    assert_eq!(design_operation(&read_back, "Plate"), operation);
    validate(result);
}

#[test]
fn boolean_scope_keeps_selected_targets_without_a_false_loss() {
    for (fixture, subject) in [("plate-fillet", "Plate"), ("revolve", "Ring")] {
        let bytes = part_studio(fixture, |document| {
            let operation = &mut document["features"][1];
            parameter(operation, "operationType")["value"] = json!("REMOVE");
            rows(operation).extend([
                json!({"parameterId":"defaultScope","value":false}),
                json!({"parameterId":"booleanScope","queries":[{"deterministicIds":["body"]}]}),
            ]);
        });
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), subject);
        let targets = &operation["value"]["output"]["boolean"]["targets"];
        assert_eq!(targets["kind"], "selected");
        assert_eq!(
            targets["picks"]["value"][0]["native"]["value"]["value"],
            "body"
        );
        assert!(!parameter_loss(&result, "defaultScope", subject));
        assert!(!parameter_loss(&result, "booleanScope", subject));
        validate(result);
    }
}

#[test]
fn an_empty_or_unread_explicit_scope_never_selects_all_bodies() {
    for (queries, expected) in [
        (json!([]), "named"),
        (
            json!([{"deterministicIds":[],"queryString":"query=qEverything(EntityType.BODY);"}]),
            "unread",
        ),
        (
            json!([{"queryString":"query=qEverything(EntityType.BODY);"}]),
            "unread",
        ),
    ] {
        let bytes = part_studio("plate-fillet", |document| {
            let extrude = &mut document["features"][1];
            parameter(extrude, "operationType")["value"] = json!("REMOVE");
            rows(extrude).extend([
                json!({"parameterId":"defaultScope","value":false}),
                json!({"parameterId":"booleanScope","queries":queries}),
            ]);
        });
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Plate");
        let boolean = &operation["value"]["output"]["boolean"];
        assert_eq!(boolean["kind"], "apply");
        assert_eq!(boolean["targets"]["kind"], "selected");
        assert_eq!(boolean["targets"]["picks"]["kind"], expected);
        if expected == "named" {
            assert_eq!(boolean["targets"]["picks"]["value"], json!([]));
        }
        assert_eq!(
            parameter_loss(&result, "booleanScope", "Plate"),
            expected == "unread"
        );
        validate(result);
    }
}

#[test]
fn direct_selection_keeps_resolved_ids_and_reports_only_unread_queries() {
    for (last_row, missing_ids) in [
        (json!({"deterministicIds":[]}), false),
        (
            json!({"deterministicIds":[],"queryString":"query=qEverything(EntityType.FACE);"}),
            true,
        ),
        (
            json!({"queryString":"query=qEverything(EntityType.FACE);"}),
            true,
        ),
    ] {
        let bytes = part_studio("plate-fillet", |document| {
            document["features"][2] = feature(
                "Wall",
                "shell",
                json!([
                    {"parameterId":"entities","queries":[{"deterministicIds":["entry-face"]},last_row]},
                    {"parameterId":"thickness","expression":"2 mm"},
                ]),
            );
        });
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Wall");
        let removed = operation["value"]["removed"]["picks"]["value"]
            .as_array()
            .unwrap();
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0]["native"]["value"]["value"], "entry-face");
        assert_eq!(parameter_loss(&result, "entities", "Wall"), missing_ids);
        validate(result);
    }
}

#[test]
fn symmetric_draft_uses_the_span_rule_and_clears_the_legacy_loss() {
    for (end_bound, stale_second) in [("BLIND", false), ("BLIND", true), ("THROUGH_ALL", false)] {
        let bytes = part_studio("plate-fillet", |document| {
            let extrude = &mut document["features"][1];
            parameter(extrude, "endBound")["value"] = json!(end_bound);
            rows(extrude).extend([
                json!({"parameterId":"symmetric","value":true}),
                json!({"parameterId":"hasDraft","value":true}),
                json!({"parameterId":"draftAngle","expression":"5 deg"}),
                json!({"parameterId":"draftPullDirection","value":true}),
            ]);
            if stale_second {
                rows(extrude).extend([
                    json!({"parameterId":"hasSecondDirection","value":true}),
                    json!({"parameterId":"hasSecondDirectionDraft","value":true}),
                ]);
            }
        });
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Plate");
        let extrude = &operation["value"];
        let draft = &extrude["draft"];
        assert_eq!(
            draft["end"],
            json!({"kind":"literal","value":5_f64.to_radians()})
        );
        if end_bound == "BLIND" {
            assert_eq!(extrude["span"]["kind"], "symmetric");
            assert!(draft.get("start").is_none());
        } else {
            assert_eq!(extrude["span"]["start"]["kind"], "through_all");
            assert_eq!(extrude["span"]["end"]["kind"], "through_all");
            assert_eq!(draft["start"], draft["end"]);
        }
        assert!(!result.report().losses.iter().any(|loss| {
            loss.message.starts_with("hasDraft ") || loss.message.starts_with("hasSecondDirection ")
        }));
        validate(result);
    }
}

#[test]
fn zero_literal_extrude_draft_is_omitted() {
    let bytes = part_studio("plate-fillet", |document| {
        let extrude = &mut document["features"][1];
        rows(extrude).extend([
            json!({"parameterId":"hasDraft","value":true}),
            json!({"parameterId":"draftAngle","expression":"0 deg"}),
            json!({"parameterId":"draftPullDirection","value":true}),
        ]);
    });
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Plate");
    assert!(
        operation["value"].get("draft").is_none(),
        "unexpected zero draft: {:?}",
        operation["value"].get("draft")
    );
    validate(result);
}

#[test]
fn an_explicit_sketch_hole_start_is_charged_without_losing_the_bore() {
    for start in ["PART", "SKETCH"] {
        let bytes = part_studio("hole-forms", |document| {
            let hole = &mut document["features"][5];
            rows(hole).push(json!({"parameterId":"startStyle","value":start}));
        });
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Tapped");
        assert_eq!(operation["kind"], "hole");
        assert_eq!(operation["value"]["positions"]["kind"], "points");
        assert_eq!(operation["value"]["extent"]["kind"], "amount");
        assert_eq!(
            parameter_loss(&result, "startStyle", "Tapped"),
            start == "SKETCH"
        );
        if start == "SKETCH" {
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message == "parameter startStyle uses SKETCH as the hole depth reference; subject: Tapped"));
        }
        validate(result);
    }
}

#[test]
fn chamfer_angle_measure_and_per_edge_override_come_from_its_parameters() {
    for (measure, expected) in [
        ("FACE_OFFSET", json!({"kind":"offset_faces"})),
        ("APEX_RANGE", json!({"kind":"native","value":"APEX_RANGE"})),
    ] {
        let bytes = edit(&fixture("plate-fillet"), |path, document| {
            if path == "partstudios/studio/bodydetails/2.json" {
                let edges = document["bodies"][0]["edges"].as_array_mut().unwrap();
                let mut edge = edges[0].clone();
                edge["id"] = json!("other");
                edges.push(edge);
            }
            if path == "partstudios/studio/features.json" {
                document["features"][2] = feature(
                    "Corner bevel",
                    "chamfer",
                    json!([
                        {"parameterId":"chamferType","value":"OFFSET_ANGLE"},
                        {"parameterId":"width","expression":"1 mm"},
                        {"parameterId":"angle","expression":"30 deg"},
                        {"parameterId":"chamferMethod","value":measure},
                        {"parameterId":"tangentPropagation","value":false},
                        {"parameterId":"oppositeDirection","value":false},
                        {"parameterId":"directionOverrides","queries":[{"deterministicIds":["other"]}]},
                        {"parameterId":"entities","queries":[{"deterministicIds":["upright","other"]}]}
                    ]),
                );
            }
        });
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Corner bevel");
        let sets = operation["value"]["sets"].as_array().unwrap();
        assert_eq!(sets.len(), 2);
        for (set, (edge, flipped)) in sets.iter().zip([("upright", false), ("other", true)]) {
            assert_eq!(set["size"]["kind"], "distance_angle");
            assert_eq!(set["size"]["value"]["distance"]["value"], 1.0);
            assert!(
                (set["size"]["value"]["angle"]["value"].as_f64().unwrap()
                    - std::f64::consts::FRAC_PI_6)
                    .abs()
                    < 1e-12
            );
            assert_eq!(set["measure"], expected);
            assert_eq!(set["flip"]["value"], flipped);
            assert_eq!(
                set["edges"]["picks"]["value"]["terms"][0]["seeds"][0]["native"]["value"]["value"],
                edge
            );
        }
        assert_eq!(
            parameter_loss(&result, "chamferMethod", "Corner bevel"),
            measure == "APEX_RANGE"
        );
        assert!(!unstated(&result, "Corner bevel"));
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| { loss.code.local_code() == "history.chamfer-side-assumed" }));
        let feature = id("feature", "Corner bevel");
        let fields = result.source_fidelity().annotations.exactness()[feature.as_str()].fields();
        for index in 0..sets.len() {
            let path = format!("definition.operation.value.sets.{index}.size.value.distance");
            assert!(fields.iter().any(|(field, exactness)| {
                field.as_str() == path && *exactness == cadmpeg_ir::Exactness::Inferred
            }));
        }
        validate(result);
    }
}

#[test]
fn an_asymmetric_fillet_keeps_its_ordered_seeds_and_compound_radius() {
    let bytes = edit(&fixture("plate-fillet"), |path, document| {
        if path == "partstudios/studio/bodydetails/2.json" {
            let edges = document["bodies"][0]["edges"].as_array_mut().unwrap();
            let mut edge = edges[0].clone();
            edge["id"] = json!("a-first-in-sort");
            edges.push(edge);
        }
        if path == "partstudios/studio/features.json" {
            let fillet = &mut document["features"][2];
            parameter(fillet, "entities")["queries"][0]["deterministicIds"] =
                json!(["upright", "a-first-in-sort"]);
            parameter(fillet, "radius")["expression"] = json!("2 mm + 3 mm");
            rows(fillet).extend([
                json!({"parameterId":"otherRadius","expression":"2 mm"}),
                json!({"parameterId":"isAsymmetric","value":true}),
                json!({"parameterId":"flipAsymmetric","value":true}),
                json!({"parameterId":"tangentPropagation","value":false}),
            ]);
        }
    });
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Corner round");
    let set = &operation["value"]["sets"][0];
    assert_eq!(
        set["section"]["size"],
        json!({"kind":"offsets","value":{
            "first":{"kind":"literal","value":2.0},
            "second":{"kind":"parameter","value":id("parameter", "Corner round/radius")}
        }})
    );
    let seeds = set["edges"]["picks"]["value"]["terms"][0]["seeds"]
        .as_array()
        .unwrap();
    assert_eq!(
        seeds
            .iter()
            .map(|pick| pick["native"]["value"]["value"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["upright", "a-first-in-sort"]
    );
    let wire = wire(&result);
    let radius = parameter_wire(&wire, "Corner round/radius");
    assert_eq!(
        radius["definition"]["value"]["value"]["text"],
        "2[mm] + 3[mm]"
    );
    assert!(radius.get("value").is_none());
    validate(result);
}

#[test]
fn a_hole_keeps_its_start_flat_bottom_and_active_thread_bindings() {
    for (bore, tap_through, full) in [
        ("BLIND", false, false),
        ("BLIND", true, false),
        ("THROUGH", false, false),
        ("THROUGH", true, true),
    ] {
        let bytes = with_variables(
            &fixture("hole-forms"),
            &[
                variable("major", "thread-major", "LENGTH", "4 mm"),
                variable("threadDepth", "thread-depth", "LENGTH", "5 mm"),
            ],
            |document| {
                let hole = document["features"]
                    .as_array_mut()
                    .unwrap()
                    .last_mut()
                    .unwrap();
                parameter(hole, "majorDiameter")["expression"] = json!("#major");
                parameter(hole, "tappedDepth")["expression"] = json!("#threadDepth");
                parameter(hole, "endStyle")["value"] = json!(bore);
                parameter(hole, "isTappedThrough")["value"] = json!(tap_through);
                parameter(hole, "standardTappedOrClearance")["value"]["pitch"] =
                    json!("1.25 mm (M)");
                rows(hole).extend([
                    json!({"parameterId":"startStyle","value":"PLANE"}),
                    json!({"parameterId":"startBoundEntity","queries":[{"deterministicIds":["entry-plane"]}]}),
                    json!({"parameterId":"tipAngleStyle","value":"FLAT"}),
                ]);
                if bore == "THROUGH" {
                    rows(hole).retain(|parameter| parameter["parameterId"] != "tipAngle");
                }
            },
        );
        let result = decode(&bytes);
        let wire = wire(&result);
        let feature = wire["design"]["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|feature| {
                feature
                    .pointer("/definition/operation/value/thread")
                    .is_some()
            })
            .unwrap();
        let operation = &feature["definition"]["operation"]["value"];
        assert_eq!(
            operation["start"]["picks"]["value"][0]["native"]["value"]["value"],
            "entry-plane"
        );
        if bore == "BLIND" {
            assert_eq!(operation["shape"]["bottom"], json!({"kind":"flat"}));
        } else {
            assert!(operation["shape"].get("bottom").is_none());
        }
        assert_eq!(operation["thread"]["major_diameter"]["kind"], "parameter");
        assert_eq!(
            operation["thread"]["pitch"],
            json!({"kind":"literal","value":1.25})
        );
        assert_eq!(
            operation["thread"]["length"]["kind"],
            if full { "full" } else { "blind" }
        );
        if !full {
            assert_eq!(operation["thread"]["length"]["value"]["kind"], "parameter");
        }
        assert!(result
            .report()
            .losses
            .iter()
            .all(|loss| { loss.code.local_code() != "history.variable-evaluated" }));
        validate(result);
    }
}

#[test]
fn peer_booleans_use_the_stored_tool_order_without_a_target() {
    for (kind, expected) in [("UNION", "join"), ("INTERSECTION", "intersect")] {
        let bytes = part_studio("derived", |document| {
            document["features"][3] = feature(
                "Cut",
                "booleanBodies",
                json!([
                    {"parameterId":"operationType","value":kind},
                    {"parameterId":"tools","queries":[{"deterministicIds":["inserted","base"]}]},
                    {"parameterId":"keepTools","value":true},
                ]),
            );
        });
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Cut");
        let record = &operation["value"];
        assert_eq!(operation["kind"], "combine");
        assert!(record.get("target").is_none());
        assert_eq!(record["op"]["kind"], expected);
        assert_eq!(record["tools_after"], "kept");
        let tools = record["tools"]["picks"]["value"].as_array().unwrap();
        assert_eq!(
            tools
                .iter()
                .map(|pick| pick["native"]["value"]["value"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["inserted", "base"]
        );
        validate(result);
    }
}

#[test]
fn a_boolean_with_a_feature_script_version_tag_still_decodes() {
    let bytes = part_studio("derived", |document| {
        document["features"][3] = feature(
            "Cut",
            "booleanBodies",
            json!([
                {"parameterId":"operationType","value":"UNION"},
                {"parameterId":"tools","queries":[{"deterministicIds":["inserted","base"]}]},
                {"parameterId":"keepTools","value":false},
                {"parameterId":"asVersion","value":"V608_MERGE_FROM_TOOLS"},
            ]),
        );
    });
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Cut");
    assert_eq!(operation["kind"], "combine");
    assert_eq!(operation["value"]["op"]["kind"], "join");
    validate(result);
}

#[test]
fn boolean_tools_keep_their_deterministic_ids_beside_a_query_string() {
    let bytes = part_studio("derived", |document| {
        document["features"][3] = feature(
            "Cut",
            "booleanBodies",
            json!([
                {"parameterId":"operationType","value":"UNION"},
                {"parameterId":"tools","queries":[
                    {"queryString":"query=makeQuery(id + \"Plate\", \"SWEPT_BODY\", EntityType.BODY, {});",
                     "deterministicIds":["inserted","base"]}
                ]},
            ]),
        );
    });
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Cut");
    assert_eq!(operation["kind"], "combine");
    validate(result);
}

#[test]
fn a_two_direction_extrude_states_its_second_extent_without_the_legacy_loss() {
    let bytes = part_studio("plate-fillet", |document| {
        let extrude = &mut document["features"][1];
        parameter(extrude, "endBound")["value"] = json!("THROUGH_ALL");
        rows(extrude).extend([
            json!({"parameterId":"hasSecondDirection","value":true}),
            json!({"parameterId":"secondDirectionBound","value":"BLIND"}),
            json!({"parameterId":"secondDirectionDepth","expression":"3 mm"}),
        ]);
    });
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Plate");
    let span = &operation["value"]["span"];
    assert_eq!(span["kind"], "between");
    assert_eq!(span["start"]["kind"], "amount");
    assert_eq!(span["end"]["kind"], "through_all");
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.starts_with("hasSecondDirection ")));
    validate(result);
}

fn amount(limit: &Value) -> f64 {
    assert_eq!(limit["kind"], "amount");
    limit["value"]["value"].as_f64().unwrap()
}

#[test]
fn the_ends_of_an_extrude_lie_on_the_sides_that_its_flags_state() {
    for (reversed, opposite, start) in [
        (false, false, 3.0),
        (false, true, -3.0),
        (true, false, -3.0),
        (true, true, 3.0),
    ] {
        let bytes = part_studio("plate-fillet", |document| {
            let extrude = &mut document["features"][1];
            rows(extrude).retain(|row| row["parameterId"] != "oppositeDirection");
            rows(extrude).extend([
                json!({"parameterId":"oppositeDirection","value":reversed}),
                json!({"parameterId":"hasSecondDirection","value":true}),
                json!({"parameterId":"secondDirectionBound","value":"BLIND"}),
                json!({"parameterId":"secondDirectionDepth","expression":"3 mm"}),
                json!({"parameterId":"secondDirectionOppositeDirection","value":opposite}),
            ]);
        });
        let result = decode(&bytes);
        let extrude = &design_operation(result.ir(), "Plate")["value"];
        assert_eq!(extrude["direction"]["reversed"]["value"], json!(reversed));
        assert_eq!(
            amount(&extrude["span"]["start"]),
            start,
            "{reversed} {opposite}"
        );
        assert!(amount(&extrude["span"]["end"]) > 0.0);
    }
}

#[test]
fn a_revolve_with_a_second_end_turns_forward_from_its_start_to_its_end() {
    for (reversed, back, start, end) in [
        (false, "30 deg", -30.0, 90.0),
        (false, "330 deg", 30.0, 90.0),
        (true, "30 deg", 30.0, -90.0),
        (true, "330 deg", -30.0, -90.0),
    ] {
        let bytes = part_studio("revolve", |document| {
            let revolve = &mut document["features"][1];
            parameter(revolve, "revolveType")["value"] = json!("ONE_DIRECTION");
            rows(revolve).retain(|row| row["parameterId"] != "oppositeDirection");
            rows(revolve).extend([
                json!({"parameterId":"oppositeDirection","value":reversed}),
                json!({"parameterId":"angle","expression":"90 deg"}),
                json!({"parameterId":"hasStartBound","value":true}),
                json!({"parameterId":"startBound","value":"BLIND"}),
                json!({"parameterId":"angleBack","expression":back}),
            ]);
        });
        let result = decode(&bytes);
        let span = &design_operation(result.ir(), "Ring")["value"]["span"];
        for (side, degrees) in [("start", start), ("end", end)] {
            let read = amount(&span[side]).to_degrees();
            assert!(
                (read - degrees).abs() < 1e-9,
                "{reversed} {back} {side}: {read}"
            );
        }
        assert!(parameter_loss(&result, "angleBack", "Ring"));
    }
}

#[test]
fn an_up_to_face_extrude_extends_and_translates_its_limit() {
    for flip in [false, true] {
        let bytes = part_studio("plate-fillet", |document| {
            let extrude = &mut document["features"][1];
            parameter(extrude, "endBound")["value"] = json!("UP_TO_SURFACE");
            rows(extrude).extend([
                json!({"parameterId":"endBoundEntityFace","queries":[{"deterministicIds":["limit-face"]}]}),
                json!({"parameterId":"hasOffset","value":true}),
                json!({"parameterId":"offsetDistance","expression":"2 mm"}),
                json!({"parameterId":"offsetOppositeDirection","value":flip}),
            ]);
        });
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Plate");
        let limit = &operation["value"]["span"]["end"];
        assert_eq!(limit["kind"], "to_geometry");
        assert_eq!(
            limit["value"]["extend"],
            json!({"kind":"literal","value":true})
        );
        assert_eq!(
            limit["value"]["offset"],
            json!({"kind":"translated","value":{
                "kind":"literal","value": if flip { 2.0 } else { -2.0 }
            }})
        );
        validate(result);
    }
}

#[test]
fn shell_sense_and_closed_hollow_use_the_source_controls() {
    for outward in [false, true] {
        let bytes = part_studio("plate-fillet", |document| {
            document["features"][2] = feature(
                "Wall",
                "shell",
                json!([
                    {"parameterId":"isHollow","value":true},
                    {"parameterId":"parts","queries":[{"deterministicIds":["body"]}]},
                    {"parameterId":"thickness","expression":"2 mm"},
                    {"parameterId":"oppositeDirection","value":outward},
                ]),
            );
        });
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Wall");
        assert_eq!(operation["kind"], "shell");
        assert_eq!(
            operation["value"]["thickness"]["value"]["side"]["kind"],
            if outward { "outside" } else { "inside" }
        );
        assert_eq!(
            operation["value"]["bodies"]["picks"]["value"][0]["native"]["value"]["value"],
            "body"
        );
        assert_eq!(operation["value"]["removed"]["picks"]["value"], json!([]));
        validate(result);
    }
}

#[test]
fn a_sketch_quantity_keeps_raw_definition_and_stored_cache_independently() {
    for (expression, stored, units, kind, canonical, cache) in [
        (
            "(2 * inch)",
            Some(2.0),
            "in",
            "neutral",
            Some("2 * 1[in]"),
            Some(50.8),
        ),
        (
            "sqrt(4) * #wall",
            Some(20.0),
            "mm",
            "source",
            None,
            Some(20.0),
        ),
        ("1 in", None, "in", "neutral", Some("1[in]"), None),
    ] {
        let bytes = with_variables(
            &fixture("plate-fillet"),
            &[
                variable("inch", "inch-variable", "LENGTH", "10 mm"),
                variable("wall", "wall-variable", "LENGTH", "10 mm"),
            ],
            |document| {
                let constraint = &mut document["features"][0]["constraints"][1];
                let value = parameter(constraint, "length");
                value["expression"] = json!(expression);
                value["units"] = json!(units);
                if let Some(stored) = stored {
                    value["value"] = json!(stored);
                }
            },
        );
        let result = decode(&bytes);
        let wire = wire(&result);
        let parameter = parameter_wire(&wire, "Base sketch/length");
        let definition = &parameter["definition"]["value"];
        assert_eq!(definition["kind"], kind);
        assert_eq!(definition["value"]["text"].as_str(), canonical);
        assert_eq!(parameter["unit"][0]["symbol"], units);
        assert_eq!(parameter["value"]["value"].as_f64(), cache);
        assert_eq!(
            parameter["source_settings"]["onshape:source_expression"]["value"]["value"],
            expression
        );
        validate(result);
    }
}

#[test]
fn suppressed_variables_keep_their_owned_definition_and_derived_features_keep_the_pin() {
    let mut variable = variable("wall", "suppressed-wall", "LENGTH", "1 in");
    variable["suppressed"] = json!(true);
    let bytes = with_variables(&fixture("plate-fillet"), &[variable], |_| {});
    let result = decode(&bytes);
    let wire_value = wire(&result);
    let parameter = parameter_wire(&wire_value, "suppressed-wall");
    assert_eq!(
        parameter["owner"]["value"],
        id("feature", "suppressed-wall")
    );
    assert_eq!(parameter["definition"]["value"]["value"]["text"], "1[in]");
    validate(result);

    for suppressed in [false, true] {
        let bytes = part_studio("derived", |document| {
            document["features"][2]["suppressed"] = json!(suppressed);
            document["features"].as_array_mut().unwrap().pop();
        });
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Derived");
        assert_eq!(operation["kind"], "stored");
        assert_eq!(operation["value"]["origin"]["kind"], "linked");
        let definition = &operation["value"]["origin"]["document"]["definition"];
        let (written, _) = cadir_round_trip(&result);
        let wire = cadmpeg_core::serde_erase::json::to_value(&written).unwrap();
        let definition_record = wire["model"]["product_definitions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|record| record["id"] == *definition)
            .unwrap();
        if suppressed {
            assert_eq!(
                definition_record["storage"],
                json!({"kind":"external","document_id":"111111111111111111111111",
                "version":"222222222222222222222222","object":"444444444444444444444444"})
            );
        } else {
            assert_eq!(definition_record["storage"]["kind"], "file");
            assert_eq!(
                definition_record["storage"]["document"],
                json!({
                    "document_id":"111111111111111111111111",
                    "version":"222222222222222222222222",
                    "object":"444444444444444444444444",
                    "path":"references/111111111111111111111111/222222222222222222222222/444444444444444444444444/partstudios/444444444444444444444444/export.step"
                })
            );
            assert!(definition_record["storage"]["source"].is_object());
        }
        validate(result);
    }
}

#[test]
fn accounting_distinguishes_disabled_and_unsupported_fillet_controls() {
    for active in [false, true] {
        let bytes = part_studio("plate-fillet", |document| {
            let fillet = &mut document["features"][2];
            rows(fillet).extend([
                json!({"parameterId":"isVariable","value":active}),
                json!({"parameterId":"isPartial","value":false}),
                json!({"parameterId":"allowEdgeOverflow","value":false}),
                json!({"parameterId":"smoothCorners","value":false}),
                json!({"parameterId":"smoothTransition","value":false}),
                json!({"parameterId":"futureFlag","value":true}),
            ]);
        });
        let result = decode(&bytes);
        assert_eq!(
            design_operation(result.ir(), "Corner round")["kind"],
            "fillet"
        );
        assert!(
            !parameter_loss(&result, "isVariable", "Corner round"),
            "isVariable {active}"
        );
        for key in [
            "isPartial",
            "allowEdgeOverflow",
            "smoothCorners",
            "smoothTransition",
        ] {
            assert!(!parameter_loss(&result, key, "Corner round"), "{key}");
        }
        assert!(parameter_loss(&result, "futureFlag", "Corner round"));
        validate(result);
    }
}

#[test]
fn accounting_omits_disabled_extrusion_controls_and_charges_active_second_offset() {
    for offset in [false, true] {
        let bytes = part_studio("plate-fillet", |document| {
            rows(&mut document["features"][1]).extend([
                json!({"parameterId":"hasExtrudeDirection","value":false}),
                json!({"parameterId":"hasSecondDirection","value":true}),
                json!({"parameterId":"secondDirectionBound","value":"UP_TO_NEXT"}),
                json!({"parameterId":"hasSecondDirectionOffset","value":offset}),
                json!({"parameterId":"secondDirectionOffsetDistance","expression":"1 mm"}),
            ]);
        });
        let result = decode(&bytes);
        assert_eq!(design_operation(result.ir(), "Plate")["kind"], "extrude");
        assert_eq!(
            design_operation(result.ir(), "Plate")["value"]["span"].is_null(),
            offset
        );
        assert!(!parameter_loss(&result, "hasExtrudeDirection", "Plate"));
        assert_eq!(
            parameter_loss(&result, "hasSecondDirectionOffset", "Plate"),
            offset
        );
        assert_eq!(
            parameter_loss(&result, "secondDirectionOffsetDistance", "Plate"),
            offset
        );
        validate(result);
    }
}

#[test]
fn active_direction_and_next_offset_are_not_stated_as_default_values() {
    for control in ["direction", "offset"] {
        let bytes = part_studio("plate-fillet", |document| {
            let extrude = &mut document["features"][1];
            if control == "direction" {
                rows(extrude).extend([
                    json!({"parameterId":"hasExtrudeDirection","value":true}),
                    json!({"parameterId":"extrudeDirection","queries":[{"deterministicIds":["edge"]}]}),
                ]);
            } else {
                parameter(extrude, "endBound")["value"] = json!("UP_TO_NEXT");
                rows(extrude).extend([
                    json!({"parameterId":"hasOffset","value":true}),
                    json!({"parameterId":"offsetDistance","expression":"1 mm"}),
                ]);
            }
        });
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Plate");
        let field = if control == "direction" {
            "direction"
        } else {
            "span"
        };
        assert!(operation["value"][field].is_null());
        let key = if control == "direction" {
            "hasExtrudeDirection"
        } else {
            "hasOffset"
        };
        assert!(parameter_loss(&result, key, "Plate"));
        validate(result);
    }
}

#[test]
fn shallow_part_studio_reports_omitted_design() {
    use cadmpeg_core::decode::DecodeDepth;
    let result = demanding(
        &crate::test_support::codec(),
        &fixture("plate-fillet"),
        DecodeDepth::Geometry,
    )
    .unwrap();
    assert!(result.ir().design.features.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "depth.not-delivered"));
    validate(result);
}

#[test]
fn accounting_treats_a_plain_hole_as_deliberately_unthreaded() {
    let bytes = part_studio("hole", |document| {
        let hole = document["features"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|feature| feature["featureType"] == "hole")
            .unwrap();
        rows(hole).retain(|row| {
            row["parameterId"] != "isTapped" && row["parameterId"] != "standardTappedOrClearance"
        });
        rows(hole).extend([
            json!({"parameterId":"isTapped","value":false}),
            json!({"parameterId":"standardTappedOrClearance","value":null}),
            json!({"parameterId":"hasClearance","value":false}),
            json!({"parameterId":"standardBlindInLast","value":false}),
        ]);
    });
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Bore");
    assert_eq!(operation["kind"], "hole");
    assert!(operation["value"]["thread"].is_null());
    for key in [
        "isTapped",
        "standardTappedOrClearance",
        "hasClearance",
        "standardBlindInLast",
    ] {
        assert!(!parameter_loss(&result, key, "Bore"), "{key}");
    }
    validate(result);
}

#[test]
fn accounting_reports_a_formula_that_evaluates_to_a_flat_drill_bottom() {
    let bytes = part_studio("hole-forms", |document| {
        let hole = &mut document["features"][5];
        rows(hole).retain(|row| row["parameterId"] != "tipAngleStyle");
        rows(hole).push(json!({"parameterId":"tipAngleStyle","value":"CUSTOM"}));
        parameter(hole, "tipAngle")["expression"] = json!("90 deg + 90 deg");
    });
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Tapped");
    assert_eq!(
        operation["value"]["shape"]["bottom"]["kind"], "flat",
        "{operation}"
    );
    assert!(parameter_loss(&result, "tipAngle", "Tapped"));
    assert!(!unstated(&result, "Tapped"));
    validate(result);
}

#[test]
fn accounting_reports_a_suppressed_derived_selector_beyond_the_document_pin() {
    for part in ["part-one", "part-two"] {
        let bytes = part_studio("derived", |document| {
            document["features"].as_array_mut().unwrap().truncate(3);
            let derived = &mut document["features"][2];
            derived["suppressed"] = json!(true);
            rows(derived).retain(|row| row["parameterId"] != "newUI");
            rows(derived).push(json!({"parameterId":"newUI","value":true}));
            parameter(derived, "partStudio")["partQuery"] =
                json!({"queries":[{"deterministicIds":[part]}]});
        });
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Derived");
        assert_eq!(operation["value"]["origin"]["kind"], "linked");
        assert!(!parameter_loss(&result, "newUI", "Derived"));
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| {
                    loss.code.local_code() == "history.parameter-not-projected"
                        && loss.message.starts_with("parameter partStudio ")
                        && loss.message.contains("partQuery")
                        && loss.message.ends_with("; subject: Derived")
                })
                .count(),
            1
        );
        validate(result);
    }
}

#[test]
fn accounting_reports_an_unresolved_operation_once() {
    let bytes = part_studio("plate-fillet", |document| {
        parameter(&mut document["features"][1], "endBound")["value"] = json!("UP_TO_VERTEX");
    });
    let result = decode(&bytes);
    assert_eq!(design_operation(result.ir(), "Plate")["kind"], "unresolved");
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.local_code() == "history.design-operation-unresolved"
            && loss.message.ends_with("; subject: Plate")
    }));
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code.local_code() == "history.parameter-not-projected"
            && loss.message.ends_with("; subject: Plate")
    }));
    validate(result);
}

#[test]
fn accounting_reports_active_sketch_imprinting_control() {
    let bytes = part_studio("plate-fillet", |document| {
        let sketch = &mut document["features"][0];
        rows(sketch).retain(|row| row["parameterId"] != "disableImprinting");
        rows(sketch).push(json!({"parameterId":"disableImprinting","value":true}));
    });
    let result = decode(&bytes);
    assert_eq!(
        design_operation(result.ir(), "Base sketch")["kind"],
        "sketch"
    );
    assert!(parameter_loss(&result, "disableImprinting", "Base sketch"));
    assert!(!parameter_loss(&result, "sketchPlane", "Base sketch"));
    validate(result);
}

#[test]
fn a_refused_blend_operand_has_one_loss() {
    for edit in [
        |fillet: &mut Value| parameter(fillet, "entities")["queries"] = json!(null),
        |fillet: &mut Value| parameter(fillet, "entities")["queries"] = json!([]),
        |fillet: &mut Value| {
            parameter(fillet, "entities")["queries"][0]["deterministicIds"] = json!("upright");
        },
        |fillet: &mut Value| {
            parameter(fillet, "entities")["queries"][0]["deterministicIds"] = json!([1]);
        },
        |fillet: &mut Value| rows(fillet).retain(|row| row["parameterId"] != "radius"),
    ] {
        let bytes = part_studio("plate-fillet", |document| {
            edit(&mut document["features"][2]);
        });
        let result = decode(&bytes);
        assert_eq!(
            crate::test_support::review::family(&design_operation(result.ir(), "Corner round")),
            Some("fillet")
        );
        let losses: Vec<_> = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.message.ends_with("; subject: Corner round"))
            .map(|loss| loss.message.as_str())
            .collect();
        assert!(losses.len() == 1, "{losses:?}");
        validate(result);
    }
}

fn vertex_item(vertex: &str, radius: &str) -> Value {
    json!({"parameters":[
        {"parameterId":"vertex","queries":[{"deterministicIds":[vertex]}]},
        {"parameterId":"vertexRadius","expression":radius},
        {"parameterId":"vertexOtherRadius","expression":"1 mm"},
        {"parameterId":"variableMagnitude","expression":"1"},
        {"parameterId":"variableRho","expression":"0.5"},
        {"parameterId":"vertexFlipAsymmetric","value":false}
    ]})
}

fn variable_fillet(items: &[Value], mut update: impl FnMut(&mut Value)) -> Vec<u8> {
    edit(&fixture("plate-fillet"), |path, document| {
        if path == "partstudios/studio/bodydetails/2.json" {
            document["bodies"][0]["vertices"] = json!([{"id":"v0"},{"id":"v1"}]);
            document["bodies"][0]["edges"][0]["vertices"] = json!(["v0", "v1"]);
        }
        if path == "partstudios/studio/features.json" {
            let fillet = &mut document["features"][2];
            rows(fillet).extend([
                json!({"parameterId":"isVariable","value":true}),
                json!({"parameterId":"blendControlType","value":"RADIUS"}),
                json!({"parameterId":"smoothTransition","value":false}),
                json!({"parameterId":"tangentPropagation","value":false}),
                json!({"parameterId":"pointOnEdgeSettings","items":[]}),
                json!({"parameterId":"vertexSettings","items":items}),
            ]);
            update(fillet);
        }
    })
}

fn station_radii(operation: &Value) -> (Vec<(f64, f64)>, Value) {
    let size = &operation["value"]["sets"][0]["section"]["size"];
    assert_eq!(size["kind"], "variable", "{size}");
    let points = size["value"]["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|point| {
            (
                point["at"]["value"]["fraction"]["value"].as_f64().unwrap(),
                point["value"]["value"].as_f64().unwrap(),
            )
        })
        .collect();
    (points, size["value"]["law"].clone())
}

#[test]
fn a_variable_fillet_states_the_radius_at_each_edge_end() {
    let bytes = variable_fillet(
        &[vertex_item("v0", "3 mm"), vertex_item("v1", "5 mm")],
        |_| {},
    );
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "fillet");
    let (points, law) = station_radii(&operation);
    assert_eq!(points, [(0.0, 3.0), (1.0, 5.0)]);
    assert_eq!(law, json!({"kind":"linear"}));
    assert!(!end_radius_assumed(&result));
    for key in [
        "isVariable",
        "vertexSettings",
        "pointOnEdgeSettings",
        "smoothTransition",
    ] {
        assert!(!parameter_loss(&result, key, "Corner round"), "{key}");
    }
    validate(result);
}

#[test]
fn a_constant_fillet_without_a_cross_section_reads_as_circular_and_charges_it() {
    let bytes = edit(&fixture("plate-fillet"), |path, document| {
        if path == "partstudios/studio/features.json" {
            rows(&mut document["features"][2]).retain(|row| row["parameterId"] != "crossSection");
        }
    });
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "fillet");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "history.fillet-cross-section-assumed"));
    validate(result);
}

#[test]
fn a_variable_fillet_without_a_cross_section_stays_refused() {
    let bytes = variable_fillet(&[vertex_item("v0", "3 mm")], |fillet| {
        rows(fillet).retain(|row| row["parameterId"] != "crossSection");
    });
    let result = decode(&bytes);
    assert_ne!(
        design_operation(result.ir(), "Corner round")["kind"],
        "fillet"
    );
}

#[test]
fn a_variable_fillet_end_without_a_setting_takes_the_default_radius() {
    let bytes = variable_fillet(&[vertex_item("v1", "5 mm")], |_| {});
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "fillet");
    let (points, _) = station_radii(&operation);
    assert_eq!(points, [(0.0, 1.0), (1.0, 5.0)]);
    assert!(end_radius_assumed(&result));
    validate(result);
}

fn end_radius_assumed(result: &cadmpeg_ir::codec::DecodeResult) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "history.fillet-end-radius-assumed")
}

#[test]
fn a_variable_fillet_outside_the_circular_vertex_form_is_refused() {
    type Update = fn(&mut Value);
    let cases: [(&str, Vec<Value>, Update); 11] = [
        (
            "smoothTransition",
            vec![vertex_item("v0", "3 mm")],
            |fillet| parameter(fillet, "smoothTransition")["value"] = json!(true),
        ),
        (
            "tangentPropagation",
            vec![vertex_item("v0", "3 mm")],
            |fillet| parameter(fillet, "tangentPropagation")["value"] = json!(true),
        ),
        (
            "pointOnEdgeSettings",
            vec![vertex_item("v0", "3 mm")],
            |fillet| parameter(fillet, "pointOnEdgeSettings")["items"] = json!([{"parameters":[]}]),
        ),
        ("crossSection", vec![vertex_item("v0", "3 mm")], |fillet| {
            parameter(fillet, "crossSection")["value"] = json!("CONIC");
        }),
        ("crossSection", vec![vertex_item("v0", "3 mm")], |fillet| {
            parameter(fillet, "crossSection")["value"] = json!("CURVATURE");
        }),
        (
            "blendControlType",
            vec![vertex_item("v0", "3 mm")],
            |fillet| parameter(fillet, "blendControlType")["value"] = json!("WIDTH"),
        ),
        ("vertexFlipAsymmetric", vec![], |_| {}),
        (
            "not an end of a selected edge",
            vec![vertex_item("elsewhere", "3 mm")],
            |_| {},
        ),
        (
            "two items name one vertex",
            vec![vertex_item("v0", "3 mm"), vertex_item("v0", "4 mm")],
            |_| {},
        ),
        (
            "vertexRadius",
            vec![vertex_item("v0", "#size * 1 mm")],
            |_| {},
        ),
        (
            "vertexSettings",
            vec![json!({"parameters":[{"parameterId":"future","value":true}]})],
            |_| {},
        ),
    ];
    for (reason, mut items, update) in cases {
        if reason == "vertexFlipAsymmetric" {
            let mut item = vertex_item("v0", "3 mm");
            item["parameters"][5]["value"] = json!(true);
            items.push(item);
        }
        let bytes = variable_fillet(&items, update);
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Corner round");
        assert_ne!(operation["kind"], "fillet", "{reason}");
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains(reason)),
            "{reason}"
        );
        validate(result);
    }
}

#[test]
fn a_variable_fillet_edge_without_two_end_vertices_is_refused() {
    let bytes = edit(&fixture("plate-fillet"), |path, document| {
        if path == "partstudios/studio/features.json" {
            let fillet = &mut document["features"][2];
            rows(fillet).extend([
                json!({"parameterId":"isVariable","value":true}),
                json!({"parameterId":"vertexSettings","items":[vertex_item("v0", "3 mm")]}),
            ]);
        }
    });
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Corner round");
    assert_ne!(operation["kind"], "fillet");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("no two end vertices")));
    validate(result);
}

#[test]
fn a_typed_feature_names_the_body_it_makes() {
    for (bound, named) in [("THROUGH_ALL", true), ("UNKNOWN", false)] {
        let bytes = part_studio("plate-fillet", |document| {
            let plate = &mut document["features"][1];
            parameter(plate, "endBound")["value"] = json!(bound);
            rows(plate).push(json!({"parameterId":"symmetric","value":true}));
        });
        let result = decode(&bytes);
        let plate = id("feature", "Plate");
        let by_plate = result.ir().design.names.entries().values().any(|entry| {
            matches!(&entry.name, Some(cadmpeg_ir::design::names::TopoName::Generated { feature, .. })
                if feature.as_str() == plate)
        });
        assert_eq!(by_plate, named, "{bound}");
        validate(result);
    }
}

#[test]
fn versioned_hole_dimensions_match_legacy_dimensions() {
    let legacy = decode(&fixture("hole-forms"));
    for version in ["V2", "V3"] {
        let bytes = part_studio("hole-forms", |document| {
            for hole in document["features"].as_array_mut().unwrap() {
                if hole["featureType"] != "hole" {
                    continue;
                }
                for row in rows(hole).iter_mut() {
                    let key = row["parameterId"].as_str().unwrap();
                    if matches!(
                        key,
                        "style"
                            | "endStyle"
                            | "holeDiameter"
                            | "tapDrillDiameter"
                            | "majorDiameter"
                            | "cBoreDiameter"
                            | "cBoreDepth"
                            | "cSinkDiameter"
                            | "cSinkAngle"
                            | "holeDepth"
                            | "tipAngle"
                            | "depthToTip"
                            | "tappedDepth"
                            | "isTappedThrough"
                    ) {
                        row["parameterId"] = json!(format!("{key}V2"));
                    }
                }
                rows(hole).extend([
                    json!({"parameterId":"isV2","value":true}),
                    json!({"parameterId":"holeVersion","value":version}),
                ]);
            }
        });
        let result = decode(&bytes);
        for name in ["Counterbore", "Countersink", "Tapped"] {
            let actual = design_operation(result.ir(), name);
            let expected = design_operation(legacy.ir(), name);
            assert_eq!(actual["kind"], "hole");
            assert_eq!(actual["value"]["shape"], expected["value"]["shape"]);
            assert_eq!(actual["value"]["thread"], expected["value"]["thread"]);
            assert_eq!(actual["value"]["extent"], expected["value"]["extent"]);
        }
        validate(result);
    }
}

#[test]
fn the_v2_row_of_a_versioned_hole_drives_its_dimension() {
    for (legacy, versioned) in [
        ("6 mm", Some("#bore")),
        ("#bore", Some("9 mm")),
        ("#bore", None),
    ] {
        let bytes = with_variables(
            &fixture("hole-forms"),
            &[variable("bore", "bore-variable", "LENGTH", "9 mm")],
            |document| {
                let hole = &mut document["features"][3];
                parameter(hole, "cBoreDiameter")["expression"] = json!(legacy);
                rows(hole).push(json!({"parameterId":"isV2","value":true}));
                if let Some(expression) = versioned {
                    rows(hole)
                        .push(json!({"parameterId":"cBoreDiameterV2","expression":expression}));
                }
            },
        );
        let result = decode(&bytes);
        let operation = design_operation(result.ir(), "Counterbore");
        let expected = match (legacy, versioned) {
            (_, Some("#bore")) => {
                json!({"kind":"parameter","value":id("parameter", "Counterbore/cBoreDiameterV2")})
            }
            (_, Some(_)) => json!({"kind":"literal","value":9.0}),
            (_, None) => {
                json!({"kind":"parameter","value":id("parameter", "Counterbore/cBoreDiameter")})
            }
        };
        assert_eq!(
            operation["value"]["shape"]["head"]["value"]["diameter"], expected,
            "{legacy} {versioned:?}"
        );
        assert!(result.report().losses.iter().all(|loss| {
            !crate::loss::OnshapeLossCode::VariableEvaluated.matches(loss)
                && !crate::loss::OnshapeLossCode::HistoryNotSupported.matches(loss)
        }));
        validate(result);
    }
}

#[test]
fn v3_hole_dimension_has_a_named_refusal() {
    let bytes = part_studio("hole-forms", |document| {
        rows(&mut document["features"][3]).extend([
            json!({"parameterId":"isV2","value":true}),
            json!({"parameterId":"holeVersion","value":"V3"}),
            json!({"parameterId":"holeDiameterV3","expression":"4 mm"}),
        ]);
    });
    let result = decode(&bytes);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "hole.version-unsupported"));
    validate(result);
}

#[test]
fn versioned_hole_reads_a_resolved_iso_tapped_entry() {
    let bytes = part_studio("hole-forms", |document| {
        let hole = &mut document["features"][5];
        parameter(hole, "standardTappedOrClearance")["parameterId"] = json!("isoHoleTableEx");
        rows(hole).push(json!({"parameterId":"isV2","value":true}));
    });
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Tapped");
    assert_eq!(operation["kind"], "hole");
    assert!(!operation["value"]["thread"].is_null());
    validate(result);
}

#[test]
fn a_versioned_hole_is_not_judged_by_a_row_it_replaced() {
    let bytes = part_studio("hole-forms", |document| {
        let hole = &mut document["features"][5];
        parameter(hole, "isTappedThrough")["value"] = json!("stale");
        rows(hole).extend([
            json!({"parameterId":"isV2","value":true}),
            json!({"parameterId":"isTappedThroughV2","value":false}),
        ]);
    });
    let result = decode(&bytes);
    assert_eq!(design_operation(result.ir(), "Tapped")["kind"], "hole");
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !crate::loss::OnshapeLossCode::HistoryNotSupported.matches(loss)));
    validate(result);
}

#[test]
fn an_unread_pitch_of_an_iso_tapped_entry_is_reported() {
    let bytes = part_studio("hole-forms", |document| {
        let row = parameter(&mut document["features"][5], "standardTappedOrClearance");
        row["parameterId"] = json!("isoHoleTableEx");
        row["value"]["pitch"] = json!("unread");
    });
    let result = decode(&bytes);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| crate::loss::OnshapeLossCode::RecordMalformed.matches(loss)));
    validate(result);
}

#[test]
fn versioned_hole_refuses_an_additional_dimension() {
    let bytes = part_studio("hole-forms", |document| {
        rows(&mut document["features"][3]).extend([
            json!({"parameterId":"isV2","value":true}),
            json!({"parameterId":"neckDiameterV2","expression":"4 mm"}),
        ]);
    });
    let result = decode(&bytes);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "hole.version-unsupported"
            && loss.message.contains("neckDiameterV2")));
    validate(result);
}

fn body_face_extrude(surface: &str, selected: &str, reversed: bool) -> Vec<u8> {
    edit(&fixture("plate-fillet"), |path, document| {
        if path == "partstudios/studio/features.json" {
            let mut extrude = document["features"][1].clone();
            extrude["featureId"] = json!("Face cut");
            extrude["name"] = json!("Face cut");
            parameter(&mut extrude, "operationType")["value"] = json!("REMOVE");
            rows(&mut extrude).push(json!({"parameterId":"defaultScope","value":true}));
            rows(&mut extrude).push(json!({"parameterId":"hasExtrudeDirection","value":false}));
            parameter(&mut extrude, "entities")["queries"] = json!([{
                "btType":"BTMIndividualQuery-138",
                "queryString":"query = makeQuery({queryType: CAP_FACE});",
                "deterministicIds":[selected]
            }]);
            rows(&mut extrude).push(json!({"parameterId":"oppositeDirection","value":reversed}));
            document["features"][2] = extrude;
        }
        if path == "partstudios/studio/bodydetails/2.json" {
            document["bodies"][0]["faces"] = json!([{
                "id":"profile-face", "loops":[], "orientation":true,
                "surface":{"type":surface,
                    "origin":{"x":0,"y":0,"z":0},
                    "normal":{"x":0,"y":0,"z":1}}
            }]);
        }
    })
}

#[test]
fn planar_body_face_extrude_keeps_profile_and_direction() {
    for reversed in [false, true] {
        let result = decode(&body_face_extrude("PLANE", "profile-face", reversed));
        let operation = design_operation(result.ir(), "Face cut");
        assert_eq!(operation["kind"], "extrude");
        assert_eq!(operation["value"]["direction"]["kind"], "profile_normal");
        assert_eq!(
            operation["value"]["direction"]["reversed"],
            json!({"kind":"literal","value":reversed})
        );
        assert!(operation["value"]["profile"]
            .to_string()
            .contains("profile-face"));
        assert!(operation["value"]["profile"]
            .to_string()
            .contains(&id("feature", "Plate")));
        validate(result);
    }
}

#[test]
fn body_face_extrude_refuses_non_planar_and_missing_faces() {
    for (surface, selected, reason) in [
        ("CYLINDER", "profile-face", "not planar"),
        ("PLANE", "absent-face", "absent"),
    ] {
        let result = decode(&body_face_extrude(surface, selected, false));
        assert!(result
            .report()
            .losses
            .iter()
            .any(
                |loss| loss.code.local_code() == "extrude.body-face-unsupported"
                    && loss.message.contains(reason)
            ));
        assert_ne!(design_operation(result.ir(), "Face cut")["kind"], "extrude");
    }
}

#[test]
fn body_face_extrude_refuses_separate_planes() {
    let bytes = edit(
        &body_face_extrude("PLANE", "profile-face", false),
        |path, document| {
            if path == "partstudios/studio/bodydetails/2.json" {
                let mut face = document["bodies"][0]["faces"][0].clone();
                face["id"] = json!("other-face");
                face["surface"]["origin"]["z"] = json!(0.01);
                document["bodies"][0]["faces"]
                    .as_array_mut()
                    .unwrap()
                    .push(face);
            }
            if path == "partstudios/studio/features.json" {
                parameter(&mut document["features"][2], "entities")["queries"][0]
                    ["deterministicIds"] = json!(["profile-face", "other-face"]);
            }
        },
    );
    let result = decode(&bytes);
    assert!(result
        .report()
        .losses
        .iter()
        .any(
            |loss| loss.code.local_code() == "extrude.body-face-unsupported"
                && loss.message.contains("not coplanar")
        ));
    assert_ne!(design_operation(result.ir(), "Face cut")["kind"], "extrude");
}

#[test]
fn body_face_extrude_witness_uses_the_oriented_face_normal() {
    for aligned in [false, true] {
        let bytes = edit(
            &body_face_extrude("PLANE", "profile-face", false),
            |path, document| {
                if path == "partstudios/studio/bodydetails/2.json" {
                    document["bodies"][0]["faces"][0]["orientation"] = json!(aligned);
                }
            },
        );
        let result = decode(&bytes);
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "extrude.face-orientation-assumed"));
        let operation = design_operation(result.ir(), "Face cut");
        let pick = &operation["value"]["profile"]["picks"]["value"][0];
        assert_eq!(
            pick["witness"]["direction"]["z"],
            json!(if aligned { 1.0 } else { -1.0 })
        );
        validate(result);
    }
}

#[test]
fn body_face_extrude_refuses_up_to_next() {
    let bytes = edit(
        &body_face_extrude("PLANE", "profile-face", false),
        |path, document| {
            if path == "partstudios/studio/features.json" {
                parameter(&mut document["features"][2], "endBound")["value"] = json!("UP_TO_NEXT");
            }
        },
    );
    let result = decode(&bytes);
    assert_ne!(design_operation(result.ir(), "Face cut")["kind"], "extrude");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "extrude.body-face-unsupported"));
}

#[test]
fn an_extrude_charges_each_side_that_no_stored_rule_gives_a_sign() {
    let draft = [
        json!({"parameterId":"hasDraft","value":true}),
        json!({"parameterId":"draftAngle","expression":"5 deg"}),
        json!({"parameterId":"draftPullDirection","value":true}),
    ];
    let offset = [
        json!({"parameterId":"endBoundEntityFace","queries":[{"deterministicIds":["limit-face"]}]}),
        json!({"parameterId":"hasOffset","value":true}),
        json!({"parameterId":"offsetDistance","expression":"2 mm"}),
        json!({"parameterId":"offsetOppositeDirection","value":false}),
    ];
    for (drafted, translated) in [(false, false), (true, false), (false, true), (true, true)] {
        let bytes = part_studio("plate-fillet", |document| {
            let extrude = &mut document["features"][1];
            if drafted {
                rows(extrude).extend(draft.clone());
            }
            if translated {
                parameter(extrude, "endBound")["value"] = json!("UP_TO_SURFACE");
                rows(extrude).extend(offset.clone());
            }
        });
        let result = decode(&bytes);
        assert_eq!(design_operation(result.ir(), "Plate")["kind"], "extrude");
        for (code, charged) in [
            ("history.draft-side-assumed", drafted),
            ("history.limit-offset-side-assumed", translated),
        ] {
            let count = result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code.local_code() == code)
                .count();
            assert_eq!(count, usize::from(charged), "{code}");
        }
        validate(result);
    }
}

fn unprojected(result: &cadmpeg_ir::codec::DecodeResult, key: &str) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code.local_code() == "history.parameter-not-projected"
                && loss.message.contains(key)
        })
        .count()
}

#[test]
fn a_native_feature_names_a_selection_of_an_unknown_shape() {
    let bytes = part_studio("plate-fillet", |document| {
        document["features"][2] = feature(
            "Unknown",
            "syntheticFeature",
            json!([
                {"parameterId":"picked","queries":[{"btType":"SyntheticQuery-1","token":"x"}]},
                {"parameterId":"empty","queries":[]},
                {"parameterId":"amount","expression":"2 mm"}
            ]),
        );
    });
    let result = decode(&bytes);
    assert_eq!(
        unprojected(&result, "picked"),
        1,
        "{:?}",
        result.report().losses
    );
    assert_eq!(unprojected(&result, "empty"), 0);
    assert_eq!(unprojected(&result, "amount"), 0);
    validate(result);
}

#[test]
fn a_native_sketch_constraint_names_a_row_that_it_cannot_state() {
    let bytes = part_studio("plate-fillet", |document| {
        document["features"][0]["constraints"]
            .as_array_mut()
            .unwrap()
            .push(json!({"btType":"BTMSketchConstraint-2","entityId":"odd","constraintType":"SYNTHETIC",
                "parameters":[
                    {"parameterId":"stated","value":"text"},
                    {"parameterId":"odd-shape","value":{"nested":1}}
                ]}));
    });
    let result = decode(&bytes);
    assert_eq!(
        unprojected(&result, "odd-shape"),
        1,
        "{:?}",
        result.report().losses
    );
    assert_eq!(unprojected(&result, "stated"), 0);
    validate(result);
}
