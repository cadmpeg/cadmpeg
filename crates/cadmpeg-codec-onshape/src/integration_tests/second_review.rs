// SPDX-License-Identifier: Apache-2.0
//! Stored construction and timeline regression controls.
use super::projection::{replace_query, stored_thin};
use crate::reader::id;
use crate::test_support::fixture;
use crate::test_support::regions::compact;
use crate::test_support::review::{
    decode, edit, members, parameter, two_body_step, validate, wire,
};
use base64::Engine;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;
use std::io::Write;

fn loss(result: &cadmpeg_ir::codec::DecodeResult, code: &str) {
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == code),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn proved_thin_operands_have_a_typed_design_wall() {
    for open in [false, true] {
        for flip in [false, true] {
            for thickness in [0.3, 0.7] {
                let bytes = edit(&stored_thin(open, flip, false), |path, response| {
                    if path.ends_with("features.json") {
                        parameter(&mut response["features"][1], "thickness1")["expression"] =
                            json!(format!("{thickness} mm"));
                    }
                });
                let result = decode(&bytes);
                let operation = crate::test_support::review::design_operation(result.ir(), "Plate");
                assert_eq!(operation["kind"], "extrude");
                let wall = &operation["value"]["output"]["body"]["thickness"];
                assert_eq!(wall["value"]["value"]["value"], thickness);
                assert_eq!(
                    wall["value"]["side"]["kind"],
                    match (open, flip) {
                        (true, false) => "right",
                        (true, true) => "left",
                        (false, false) => "outside",
                        (false, true) => "inside",
                    }
                );
                validate(result);
            }
        }
    }
}

fn thin_then(later: &str) -> Vec<u8> {
    let bytes = edit(&stored_thin(false, false, false), |path, response| {
        if path.ends_with("features.json") {
            let features = response["features"].as_array_mut().unwrap();
            let mut feature = if later == "new-body" {
                features[1].clone()
            } else {
                json!({"featureType":"fillet","parameters":[
                    {"parameterId":"entities","queries":[{"deterministicIds":["upright"]}]},
                    {"parameterId":"crossSection","value":"CIRCULAR"},
                    {"parameterId":"radius","expression":"0.2 mm"}
                ]})
            };
            feature["featureId"] = json!(later);
            if later == "new-body" {
                parameter(&mut feature, "bodyType")["value"] = json!("SOLID");
                parameter(&mut feature, "wallShape")["parameterId"] = json!("entities");
            }
            features.push(feature);
            response["rollbackIndex"] = json!(3);
        }
    });
    if later == "new-body" {
        members(&bytes, |members| {
            members.insert("partstudios/studio/export.step".into(), two_body_step());
        })
    } else {
        bytes
    }
}

#[test]
fn final_thin_scope_follows_the_complete_source_timeline() {
    for later in ["modifier", "new-body"] {
        let result = decode(&thin_then(later));
        let wire = wire(&result);
        assert_eq!(
            result.ir().geometry.bodies.len(),
            if later == "new-body" { 2 } else { 1 }
        );
        let members = &wire["design"]["containers"][0]["value"]["members"];
        assert_eq!(
            members,
            &json!(["Base sketch", "Plate", later]
                .map(|name| json!({"kind":"feature","value":id("feature", name)})))
        );
        let current = &wire["design"]["scopes"][0]["current"][0];
        assert_eq!(
            current["at"],
            json!({"kind":"after","value":{"kind":"feature","value":id("feature", later)}})
        );
        assert_eq!(
            current["bodies"].as_array().unwrap().len(),
            if later == "new-body" { 2 } else { 1 }
        );
        assert_eq!(
            current["bodies"],
            wire["model"]["product_definitions"][0]["bodies"]
        );
        let operation = &wire["design"]["features"][2]["definition"]["operation"];
        if later == "new-body" {
            assert_eq!(
                crate::test_support::review::family(operation),
                Some("extrude")
            );
        } else {
            assert_eq!(operation["kind"], "fillet");
        }
        validate(result);
        let bytes = edit(&thin_then(later), |path, response| {
            if path.ends_with("features.json") {
                for feature in response["features"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .skip(1)
                {
                    feature["parameters"]
                        .as_array_mut()
                        .unwrap()
                        .retain(|p| p["parameterId"] != "domain");
                }
            }
        });
        let result = decode(&bytes);
        assert_eq!(
            crate::test_support::review::family(&crate::test_support::review::design_operation(
                result.ir(),
                "Plate"
            )),
            Some("extrude")
        );
        loss(&result, "onshape/extrude.thin-not-supported");
        validate(result);
    }
}

fn changed_edge(producer: Option<&str>, compact: bool) -> Vec<u8> {
    let bytes = edit(&fixture("plate-fillet"), |path, response| {
        if path.ends_with("features.json") {
            let features = response["features"].as_array_mut().unwrap();
            let mut independent = features[0].clone();
            independent["featureId"] = json!("independent");
            let mut modifier = features[1].clone();
            modifier["featureId"] = json!("modifier");
            parameter(&mut modifier, "operationType")["value"] = json!("REMOVE");
            features.insert(2, independent);
            features.insert(3, modifier);
            let query = &mut parameter(&mut features[4], "entities")["queries"][0];
            if let Some(producer) = producer {
                if compact {
                    replace_query(
                        query,
                        &json!({"operationId":[format!("{producer}.opFillet")]}),
                    );
                } else {
                    query["featureId"] = json!(producer);
                }
            }
        }
    });
    members(&bytes, |members| {
        let current = members
            .remove("partstudios/studio/bodydetails/2.json")
            .unwrap();
        let mut before: Value = json::from_slice(&current).unwrap();
        before["bodies"][0]["edges"][0]["geometry"]["endPoint"]["z"] = json!(0.001);
        before["bodies"][0]["edges"][0]["geometry"]["midPoint"]["z"] = json!(0.0005);
        members.insert(
            "partstudios/studio/bodydetails/3.json".into(),
            json::to_vec(&before).unwrap(),
        );
        members.insert("partstudios/studio/bodydetails/4.json".into(), current);
        members.insert(
            "partstudios/studio/bodydetails/index.json".into(),
            b"[3,4]".to_vec(),
        );
    })
}

#[test]
fn explicit_provenance_agrees_with_the_selected_stored_topology_revision() {
    for compact in [false, true] {
        for producer in [None, Some("modifier")] {
            let result = decode(&changed_edge(producer, compact));
            assert_eq!(
                crate::test_support::review::design_operation(result.ir(), "Corner round")["kind"],
                "fillet"
            );
            assert!(!result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.to_string() == "onshape/history.not-supported"));
            validate(result);
        }
    }
}

#[test]
fn unrelated_and_unproved_explicit_producers_refuse_history() {
    for compact in [false, true] {
        for producer in ["independent", "Base sketch"] {
            let result = decode(&changed_edge(Some(producer), compact));
            loss(&result, "onshape/history.not-supported");
            validate(result);
        }
        let bytes = members(&changed_edge(Some("modifier"), compact), |members| {
            members.remove("partstudios/studio/bodydetails/3.json");
            members.insert(
                "partstudios/studio/bodydetails/index.json".into(),
                b"[4]".to_vec(),
            );
        });
        let result = decode(&bytes);
        loss(&result, "onshape/history.not-supported");
        validate(result);
    }
}

fn creation_query(producer: &str) -> Vec<u8> {
    edit(&changed_edge(None, true), |path, response| {
        if path.ends_with("features.json") {
            let query = &mut parameter(&mut response["features"][4], "entities")["queries"][0];
            replace_query(
                query,
                &json!({"historyType":"CREATION","operationId":[format!("{producer}.opFillet")]}),
            );
        }
    })
}

#[test]
fn a_creation_query_names_the_earlier_creator_of_an_operand_a_later_feature_re_identified() {
    let result = decode(&creation_query("Plate"));
    assert_eq!(
        crate::test_support::review::design_operation(result.ir(), "Corner round")["kind"],
        "fillet",
        "{:?}",
        result.report().losses
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "onshape/history.not-supported"));
    validate(result);
    for producer in ["independent", "Base sketch"] {
        let result = decode(&creation_query(producer));
        loss(&result, "onshape/history.not-supported");
        validate(result);
    }
}

fn cap_frame(start: bool, sense: f64, missing: Option<&str>) -> Vec<u8> {
    edit(&fixture("plate-fillet"), |path, response| {
        if path.ends_with("features.json") {
            let features = response["features"].as_array_mut().unwrap();
            features.truncate(2);
            let mut sketch = features[0].clone();
            sketch["featureId"] = json!("cap-sketch");
            sketch["plane"] = json!({"origin":{"x":0.04,"y":0.07,"z":if start {0.0} else {0.002}},
                "normal":{"x":0.0,"y":0.0,"z":sense},"x":{"x":0.0,"y":1.0,"z":0.0}});
            let query = &mut parameter(&mut sketch, "sketchPlane")["queries"][0];
            *query = json!({});
            let cap = json!({"entityType":"FACE","historyType":"CREATION","queryType":"CAP_FACE","operationId":["Plate.opExtrude"],"isStart":start});
            let literal = format!("%{}", compact(&cap));
            let mut encoder =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(literal.as_bytes()).unwrap();
            let encoded = format!(
                "&{:x}${}",
                literal.len(),
                base64::engine::general_purpose::STANDARD.encode(encoder.finish().unwrap())
            );
            query["queryString"] = json!(format!(
                "query=qCompressed(1.0,{},id);",
                json::to_string(&encoded).unwrap()
            ));
            if let Some(missing) = missing {
                if missing == "plane" {
                    sketch.as_object_mut().unwrap().remove(missing);
                } else {
                    sketch["plane"].as_object_mut().unwrap().remove(missing);
                }
            }
            features.push(sketch);
        }
    })
}

#[test]
fn complete_stored_cap_frames_keep_both_ends_and_attachment_senses() {
    for start in [false, true] {
        for sense in [-1.0, 1.0] {
            let result = decode(&cap_frame(start, sense, None));
            let operation =
                crate::test_support::review::design_operation(result.ir(), "cap-sketch");
            assert_eq!(operation["kind"], "sketch", "{:?}", result.report().losses);
            let sketch = result
                .ir()
                .design
                .sketches
                .iter()
                .find(|sketch| sketch.id.as_str() == id("sketch", "cap-sketch"))
                .unwrap();
            let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(plane) = &sketch.plane else {
                panic!("expected a placed sketch");
            };
            let frame = json::to_value(plane.resolved.as_ref().unwrap()).unwrap();
            let support = json::to_value(&plane.inputs).unwrap();
            assert_eq!(
                support[0]["reference"]["value"]["picks"]["value"][0]["target"],
                json!({"kind":"feature","value":"onshape:model:feature#Plate"})
            );
            assert_eq!(
                frame["origin"],
                json!({"x":40.0,"y":70.0,"z":if start {0.0} else {2.0}})
            );
            assert_eq!(frame["z_axis"], json!({"x":0.0,"y":0.0,"z":sense}));
            assert_eq!(frame["x_axis"], json!({"x":0.0,"y":1.0,"z":0.0}));
            validate(result);
        }
    }
}

#[test]
fn each_absent_cap_frame_datum_refuses_both_ends_and_senses() {
    for start in [false, true] {
        for sense in [-1.0, 1.0] {
            for missing in ["plane", "origin", "normal", "x"] {
                let result = decode(&cap_frame(start, sense, Some(missing)));
                loss(&result, "onshape/history.not-supported");
                validate(result);
            }
        }
    }
}

fn propagated_edge(ambiguous: bool) -> Vec<u8> {
    edit(&changed_edge(Some("modifier"), false), |path, response| {
        if path.ends_with("features.json") {
            if ambiguous {
                response["features"][2] = response["features"][1].clone();
                response["features"][2]["featureId"] = json!("independent");
            }
            response["features"][4]["parameters"]
                .as_array_mut()
                .unwrap()
                .push(json!({"parameterId":"tangentPropagation","value":true}));
        }
        if path.ends_with("bodydetails/3.json") || path.ends_with("bodydetails/4.json") {
            let body = &mut response["bodies"][0];
            body["vertices"] = json!([{"id":"a"},{"id":"b"},{"id":"c"}]);
            let edge = &mut body["edges"][0];
            edge["vertices"] = json!(["a", "b"]);
            edge["geometry"]["startVector"] = json!({"z":1.0});
            edge["geometry"]["endVector"] = json!({"z":1.0});
            let next = json!({"id":"propagated","vertices":["b","c"],
                "curve":{"type":"LINE","origin":{"z":0.002},"direction":{"z":1.0}},
                "geometry":{"startPoint":{"z":0.002},"endPoint":{"z":0.004},"midPoint":{"z":0.003},
                    "startVector":{"z":1.0},"endVector":{"z":1.0}}});
            body["edges"].as_array_mut().unwrap().push(next);
        }
    })
}

#[test]
fn tangent_added_edges_require_their_own_stored_producer_proof() {
    let result = decode(&propagated_edge(false));
    let operation = crate::test_support::review::design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "fillet", "{:?}", result.report().losses);
    let term = &operation["value"]["sets"][0]["edges"]["picks"]["value"]["terms"][0];
    assert_eq!(term["seeds"][0]["native"]["value"]["value"], "upright");
    assert_eq!(
        term["propagation"],
        json!({"kind":"connected","value":{"continuity":{"kind":"g1"}}})
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "onshape/history.not-supported"));
    validate(result);
    let result = decode(&propagated_edge(true));
    loss(&result, "onshape/history.not-supported");
    validate(result);
}

#[test]
fn mixed_historical_edges_axes_and_faces_reconcile_explicit_provenance() {
    for (operand, key, expected) in [
        ("edge", "entities", "fillet"),
        ("axis", "axis", "revolve"),
        ("face", "endBoundEntityFace", "extrude"),
    ] {
        for compact in [false, true] {
            for producer in ["Plate", "independent"] {
                let bytes = edit(&super::rereview::separated(operand), |path, response| {
                    if path.ends_with("features.json") {
                        let query = &mut parameter(&mut response["features"][3], key)["queries"][0];
                        if compact {
                            replace_query(
                                query,
                                &json!({"operationId":[format!("{producer}.operation")]}),
                            );
                        } else {
                            query["featureId"] = json!(producer);
                        }
                    }
                });
                let result = decode(&bytes);
                if producer == "Plate" {
                    let feature = if operand == "edge" {
                        "Corner round"
                    } else {
                        "consumer"
                    };
                    assert_eq!(
                        crate::test_support::review::design_operation(result.ir(), feature)["kind"],
                        expected,
                        "{operand}: {:?}",
                        result.report().losses
                    );
                    assert!(!result
                        .report()
                        .losses
                        .iter()
                        .any(|loss| loss.code.to_string() == "onshape/history.not-supported"));
                }
                if producer == "independent" {
                    loss(&result, "onshape/history.not-supported");
                }
                validate(result);
            }
        }
    }
}

fn blends_after_tangent_fillet(compact: bool, creator: &str) -> Vec<u8> {
    let bytes = edit(&propagated_edge(false), |path, response| {
        if path.ends_with("features.json") {
            let features = response["features"].as_array_mut().unwrap();
            let mut first = features[4].clone();
            first["featureId"] = json!("first-round");
            first["name"] = json!("First round");
            parameter(&mut first, "entities")["queries"][0] =
                json!({"deterministicIds":["upright"]});
            features[2] = first;
            let mut second = features[4].clone();
            second["featureId"] = json!("second-round");
            second["name"] = json!("Second round");
            features[3] = second;
            features[4]["featureType"] = json!("chamfer");
            features[4]["parameters"] = json!([
                {"parameterId":"entities","queries":[{}]},
                {"parameterId":"chamferType","value":"EQUAL_OFFSETS"},
                {"parameterId":"width","expression":"0.1 mm"}
            ]);
            for feature in &mut features[3..] {
                let query = &mut parameter(feature, "entities")["queries"][0];
                *query = json!({"deterministicIds":["upright"]});
                if compact {
                    replace_query(
                        query,
                        &json!({"historyType":"CREATION",
                        "operationId":[format!("{creator}.opExtrude")]}),
                    );
                } else {
                    query["featureId"] = json!(creator);
                    query["historyType"] = json!("CREATION");
                }
            }
            response["rollbackIndex"] = json!(5);
        }
    });
    members(&bytes, |members| {
        let mut before: Value = json::from_slice(
            members
                .get("partstudios/studio/bodydetails/3.json")
                .unwrap(),
        )
        .unwrap();
        before["bodies"][0]["edges"][0]["geometry"]["endPoint"]["z"] = json!(0.003);
        before["bodies"][0]["edges"][0]["geometry"]["midPoint"]["z"] = json!(0.0015);
        members.insert(
            "partstudios/studio/bodydetails/2.json".into(),
            json::to_vec(&before).unwrap(),
        );
        members.insert(
            "partstudios/studio/bodydetails/index.json".into(),
            b"[2,3,4]".to_vec(),
        );
    })
}

#[test]
fn creation_edges_follow_rollback_producers_after_tangent_blends() {
    for compact in [false, true] {
        let result = decode(&blends_after_tangent_fillet(compact, "Plate"));
        for (feature, kind) in [
            ("first-round", "fillet"),
            ("second-round", "fillet"),
            ("Corner round", "chamfer"),
        ] {
            let operation = crate::test_support::review::design_operation(result.ir(), feature);
            assert_eq!(operation["kind"], kind, "{:?}", result.report().losses);
            if feature != "first-round" {
                let picks = operation["value"]["sets"][0]["edges"].to_string();
                assert!(
                    picks.contains(if feature == "second-round" {
                        "onshape:model:feature#first-round"
                    } else {
                        "onshape:model:feature#second-round"
                    }),
                    "{picks}"
                );
            }
        }
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "onshape/history.not-supported"));
        validate(result);
    }
}

#[test]
fn creation_edges_with_non_body_creators_stay_native() {
    for compact in [false, true] {
        let result = decode(&blends_after_tangent_fillet(compact, "Base sketch"));
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code.to_string() == "onshape/history.not-supported")
                .count(),
            2
        );
        validate(result);
    }
}

#[test]
fn an_earlier_explicit_creator_without_creation_type_follows_the_rollback_producer() {
    for compact in [false, true] {
        let result = decode(&changed_edge(Some("Plate"), compact));
        assert_eq!(
            crate::test_support::review::design_operation(result.ir(), "Corner round")["kind"],
            "fillet",
            "{:?}",
            result.report().losses
        );
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "onshape/history.not-supported"));
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code.to_string() == "onshape/history.producer-assumed")
                .count(),
            1
        );
        validate(result);
    }
}

fn untyped_blends(compact: bool) -> Vec<u8> {
    edit(
        &blends_after_tangent_fillet(compact, "Plate"),
        |path, response| {
            if path.ends_with("features.json") {
                for feature in &mut response["features"].as_array_mut().unwrap()[3..] {
                    let query = &mut parameter(feature, "entities")["queries"][0];
                    if compact {
                        replace_query(query, &json!({"operationId":["Plate.opExtrude"]}));
                    } else {
                        query.as_object_mut().unwrap().remove("historyType");
                    }
                }
            }
        },
    )
}

#[test]
fn blends_on_edges_a_tangent_fillet_touched_map_with_a_named_producer_loss() {
    for compact in [false, true] {
        let result = decode(&untyped_blends(compact));
        for (feature, kind) in [
            ("first-round", "fillet"),
            ("second-round", "fillet"),
            ("Corner round", "chamfer"),
        ] {
            let operation = crate::test_support::review::design_operation(result.ir(), feature);
            assert_eq!(operation["kind"], kind, "{:?}", result.report().losses);
        }
        let losses = &result.report().losses;
        assert!(!losses
            .iter()
            .any(|loss| loss.code.to_string() == "onshape/history.not-supported"));
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code.to_string() == "onshape/history.producer-assumed")
                .count(),
            2
        );
        validate(result);
    }
}

#[test]
fn typed_revision_producers_cannot_follow_an_earlier_body_feature() {
    for compact in [false, true] {
        let bytes = edit(&changed_edge(Some("Plate"), compact), |path, response| {
            if path.ends_with("features.json") {
                let query = &mut parameter(&mut response["features"][4], "entities")["queries"][0];
                if compact {
                    replace_query(
                        query,
                        &json!({
                            "operationId":["Plate.opFillet"], "historyType":"MODIFICATION"
                        }),
                    );
                } else {
                    query["historyType"] = json!("MODIFICATION");
                }
            }
        });
        let result = decode(&bytes);
        loss(&result, "onshape/history.not-supported");
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "onshape/history.producer-assumed"));
        validate(result);
    }
}
