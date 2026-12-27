// SPDX-License-Identifier: Apache-2.0
use crate::loss::OnshapeLossCode;
use crate::test_support::{fixture, review};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::DecodeResult;
use serde_json::Value;

fn sweep_bundle(operation: &str, control: Option<&str>) -> Vec<u8> {
    review::edit(&fixture("plate-fillet"), |path, value| {
        if !path.ends_with("/features.json") {
            return;
        }
        let mut path_sketch = value["features"][0].clone();
        path_sketch["featureId"] = json!("path-sketch");
        path_sketch["name"] = json!("Path sketch");
        path_sketch["constraints"] = json!([]);
        path_sketch["entities"] = json!([
            {"btType":"BTMSketchCurveSegment-155", "entityId":"z-line",
             "startParam":0.0,"endParam":0.02,
             "geometry":{"btType":"BTCurveGeometryLine-117", "dirX":1.0}},
            {"btType":"BTMSketchCurveSegment-155", "entityId":"a-arc",
             "startParam":-std::f64::consts::FRAC_PI_2,"endParam":0.0,
             "geometry":{"btType":"BTCurveGeometryCircle-115", "radius":0.01,
                "xCenter":0.02,"yCenter":0.01,"xDir":1.0,"yDir":0.0}}
        ]);
        let leaves: Vec<_> = ["z-line", "a-arc"].into_iter().map(|entity| {
            format!(
                "B5$QueryM5Sa$entityTypeBa$EntityTypeS4$EDGESb$historyTypeS8$CREATIONSb$operationIdB2$IdA1S{:x}$path-sketch.wireOpS9$queryTypeB9$QueryTypeSd$SKETCH_ENTITYSe$sketchEntityIdS{:x}${entity}",
                "path-sketch.wireOp".len(), entity.len())
        }).collect();
        let compact_queries = if control.is_some() {
            vec![format!(
                "%B5$QueryM2S9$queryTypeB9$QueryTypeS5$UNIONSa$subqueriesA2{}{}",
                leaves[0], leaves[1]
            )]
        } else {
            leaves.iter().map(|leaf| format!("%{leaf}")).collect()
        };
        let queries: Vec<_> = compact_queries.iter().map(|compact| {
            json!({"queryString":format!("query=qCompressed(1.0,{},id);", json::to_string(compact).unwrap())})
        }).collect();
        let mut sweep = json!({"featureId":"swept-body", "featureType":"sweep", "name":"Sweep", "parameters":[
            {"parameterId":"bodyType","value":"SOLID"},
            {"parameterId":"operationType","value":operation},
            {"parameterId":"profiles","queries":[{"btType":"BTMIndividualSketchRegionQuery-140","featureId":"Base sketch"}]},
            {"parameterId":"path","queries":queries}
        ]});
        if let Some(control) = control {
            sweep["parameters"]
                .as_array_mut()
                .unwrap()
                .push(json!({"parameterId":"profileControl","value":control}));
        }
        let mut features = vec![value["features"][0].clone(), path_sketch];
        if operation == "ADD" {
            features.push(value["features"][1].clone());
        }
        features.push(sweep);
        value["rollbackIndex"] = json!(features.len());
        value["features"] = json!(features);
    })
}

#[test]
fn plain_sweep_resolves_profile_path_order_and_dependencies() {
    for (operation, control, expected) in [
        ("NEW", None, "new_body"),
        ("NEW", Some("NONE"), "new_body"),
        ("ADD", Some("NONE"), "join"),
    ] {
        let result = review::decode(&sweep_bundle(operation, control));
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "onshape/sweep.not-supported"));
        let design = review::design_operation(result.ir(), "swept-body");
        assert_eq!(design["kind"], "sweep");
        assert_eq!(
            design["value"]["section"]["picks"]["value"],
            json!([{"target":{"kind":"sketch","value":"onshape:model:sketch#Base%20sketch"}}])
        );
        assert_eq!(
            design["value"]["path"]["picks"]["value"],
            json!([
                {"target":{"kind":"sketch_entity","value":"onshape:model:entity#path-sketch/z-line"}},
                {"target":{"kind":"sketch_entity","value":"onshape:model:entity#path-sketch/a-arc"}}
            ])
        );
        assert_eq!(
            design["value"]["output"]["boolean"]["kind"],
            if expected == "new_body" {
                "new_body"
            } else {
                "apply"
            }
        );
        review::validate(result);
    }
}

#[test]
fn each_sweep_option_without_a_typed_form_charges_a_loss_that_names_it() {
    let refused = "sweep.not-supported";
    let unread = "history.parameter-not-projected";
    for (key, value, code, named) in [
        ("profileControl", json!("LOCK_FACES"), refused, "lockFaces"),
        (
            "profileControl",
            json!("LOCK_DIRECTION"),
            refused,
            "lockDirectionQuery",
        ),
        ("bodyType", json!("SURFACE"), refused, "bodyType"),
        ("hasTwist", json!(true), unread, "hasTwist"),
        ("hasScale", json!(true), refused, "scaleFactor"),
        ("extendToFullPath", json!(true), unread, "extendToFullPath"),
        ("trimEnds", json!(true), unread, "trimEnds"),
        ("unlistedControl", json!(false), unread, "unlistedControl"),
    ] {
        let bytes = review::edit(&sweep_bundle("NEW", Some("NONE")), |path, source| {
            if path.ends_with("/features.json") {
                let parameters = source["features"]
                    .as_array_mut()
                    .unwrap()
                    .last_mut()
                    .unwrap()["parameters"]
                    .as_array_mut()
                    .unwrap();
                parameters.retain(|p| p["parameterId"] != key);
                parameters.push(json!({"parameterId":key,"value":value}));
            }
        });
        let result = review::decode(&bytes);
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == code && loss.message.contains(named)),
            "{key}: {:?}",
            result.report().losses
        );
        review::validate(result);
    }
}

#[test]
fn malformed_sweep_parameters_retain_native_with_history_loss() {
    for repeat in [false, true] {
        let bytes = review::edit(&sweep_bundle("NEW", Some("NONE")), |path, source| {
            if path.ends_with("/features.json") {
                let parameters = source["features"]
                    .as_array_mut()
                    .unwrap()
                    .last_mut()
                    .unwrap()["parameters"]
                    .as_array_mut()
                    .unwrap();
                if !repeat {
                    parameters.retain(|p| p["parameterId"] != "profileControl");
                }
                parameters.push(json!({"parameterId":"profileControl","value":if repeat {json!("NONE")} else {Value::Null}}));
            }
        });
        let result = review::decode(&bytes);
        assert!(result
            .report()
            .losses
            .iter()
            .any(|l| l.code.to_string() == "onshape/history.not-supported"));
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|l| l.code.to_string() == "onshape/sweep.not-supported"));
        if repeat {
            assert!(result
                .report()
                .losses
                .iter()
                .any(|l| l.message.contains("parameter profileControl repeats")));
        }
        review::validate(result);
    }
}

#[test]
fn a_sweep_lock_query_that_no_control_uses_is_named() {
    for key in ["lockFaces", "lockDirectionQuery"] {
        let bytes = review::edit(&sweep_bundle("NEW", Some("NONE")), |path, source| {
            if path.ends_with("/features.json") {
                source["features"]
                    .as_array_mut()
                    .unwrap()
                    .last_mut()
                    .unwrap()["parameters"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"parameterId":key,"queries":[{"deterministicIds":["locked"]}]}));
            }
        });
        let result = review::decode(&bytes);
        assert!(result
            .report()
            .losses
            .iter()
            .any(|l| l.code.local_code() == "history.parameter-not-projected"
                && l.message.contains(key)));
        review::validate(result);
    }
}

fn path_query(entity: &str) -> Value {
    let compact = format!("%B5$QueryM5Sa$entityTypeBa$EntityTypeS4$EDGESb$historyTypeS8$CREATIONSb$operationIdB2$IdA1S{:x}$path-sketch.wireOpS9$queryTypeB9$QueryTypeSd$SKETCH_ENTITYSe$sketchEntityIdS{:x}${entity}", "path-sketch.wireOp".len(), entity.len());
    json!({"queryString":format!("query=qCompressed(1.0,{},id);", json::to_string(&compact).unwrap())})
}

#[test]
fn sweep_path_connectivity_orders_selection_and_refuses_disconnected_or_construction_curves() {
    for mode in ["open", "closed", "disconnected", "construction", "branch"] {
        let bytes = review::edit(&sweep_bundle("NEW", Some("NONE")), |path, source| {
            if !path.ends_with("/features.json") {
                return;
            }
            source["features"][1]["entities"] = json!([
                {"btType":"BTMSketchCurveSegment-155","entityId":"first","startParam":0.0,"endParam":0.01,
                 "isConstruction":mode=="construction", "geometry":{"btType":"BTCurveGeometryLine-117","dirX":1.0}},
                {"btType":"BTMSketchCurveSegment-155","entityId":"middle","startParam":0.01,"endParam":0.02,
                 "geometry":{"btType":"BTCurveGeometryLine-117","dirX":1.0}},
                {"btType":"BTMSketchCurveSegment-155","entityId":"last","startParam":if mode=="disconnected" {0.04} else {0.02},"endParam":0.03,
                 "geometry":{"btType":"BTCurveGeometryLine-117","dirX":1.0}}
            ]);
            if mode == "closed" {
                source["features"][1]["entities"][2]["startParam"] = json!(0.0);
                source["features"][1]["entities"][2]["endParam"] = json!(0.02);
            } else if mode == "branch" {
                source["features"][1]["entities"][2]["startParam"] = json!(0.0);
                source["features"][1]["entities"][2]["endParam"] = json!(0.01);
                source["features"][1]["entities"][2]["geometry"]["dirX"] = json!(0.0);
                source["features"][1]["entities"][2]["geometry"]["dirY"] = json!(1.0);
                source["features"][1]["entities"][2]["geometry"]["pntX"] = json!(0.01);
            }
            let params = source["features"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap()["parameters"]
                .as_array_mut()
                .unwrap();
            params
                .iter_mut()
                .find(|p| p["parameterId"] == "path")
                .unwrap()["queries"] = json!([
                path_query("middle"),
                path_query("first"),
                path_query("last")
            ]);
        });
        let result = review::decode(&bytes);
        let definition = review::design_operation(result.ir(), "swept-body");
        if matches!(mode, "open" | "closed") {
            assert_eq!(
                definition["kind"],
                "sweep",
                "{mode}: {:?}",
                result.report().losses
            );
            if mode == "open" {
                let picks = &definition["value"]["path"]["picks"]["value"];
                assert_eq!(
                    picks,
                    &json!([
                        {"target":{"kind":"sketch_entity","value":"onshape:model:entity#path-sketch/first"}},
                        {"target":{"kind":"sketch_entity","value":"onshape:model:entity#path-sketch/middle"}},
                        {"target":{"kind":"sketch_entity","value":"onshape:model:entity#path-sketch/last"}}
                    ])
                );
            }
        } else {
            assert!(
                result
                    .report()
                    .losses
                    .iter()
                    .any(|l| l.code.to_string() == "onshape/sweep.not-supported"),
                "{mode}"
            );
        }
        review::validate(result);
    }
}

#[test]
fn disabled_sweep_twist_and_scale_expressions_are_unused() {
    let bytes = review::edit(&sweep_bundle("NEW", Some("NONE")), |path, source| {
        if path.ends_with("/features.json") {
            let params = source["features"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap()["parameters"]
                .as_array_mut()
                .unwrap();
            for key in ["turns", "angle", "pitch", "scaleFactor"] {
                params.push(json!({"parameterId":key,"expression":"#unused","value":1.0}));
            }
            for key in ["hasTwist", "hasScale"] {
                params.push(json!({"parameterId":key,"value":false}));
            }
            for key in ["lockFaces", "lockDirectionQuery"] {
                params.push(json!({"parameterId":key,"queries":[]}));
            }
        }
    });
    let result = review::decode(&bytes);
    assert_eq!(
        review::design_operation(result.ir(), "swept-body")["kind"],
        "sweep"
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|l| l.code.to_string() == "onshape/history.variable-evaluated"));
    review::validate(result);
}

#[test]
fn sweep_design_keeps_cut_intersect_scale_and_profile_lock_and_leaves_twist_unstated() {
    for (operation, boolean) in [("REMOVE", "cut"), ("INTERSECT", "intersect")] {
        let bytes = crate::test_support::review::edit(
            &sweep_bundle(operation, Some("KEEP_ORIENTATION")),
            |path, response| {
                if path.ends_with("/features.json") {
                    let feature = response["features"]
                        .as_array_mut()
                        .unwrap()
                        .last_mut()
                        .unwrap();
                    feature["parameters"].as_array_mut().unwrap().extend([
                        json!({"parameterId":"hasTwist","value":true}),
                        json!({"parameterId":"twistType","value":"ANGLE"}),
                        json!({"parameterId":"angle","expression":"45 deg"}),
                        json!({"parameterId":"ccw","value":true}),
                        json!({"parameterId":"hasScale","value":true}),
                        json!({"parameterId":"scaleFactor","expression":"2"}),
                    ]);
                }
            },
        );
        let result = crate::test_support::review::decode(&bytes);
        let wire = crate::test_support::review::wire(&result);
        let op = wire["design"]["features"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|feature| {
                feature
                    .pointer("/definition/operation")
                    .filter(|op| op["kind"] == "sweep")
            })
            .unwrap_or_else(|| panic!("{:?}", result.report().losses));
        assert_eq!(op["value"]["output"]["boolean"]["op"]["kind"], boolean);
        assert_eq!(op["value"]["controls"]["orientation"]["kind"], "fixed");
        assert!(op["value"]["controls"].get("twist").is_none());
        for key in ["twistType", "angle", "ccw"] {
            assert!(
                result.report().losses.iter().any(|loss| {
                    OnshapeLossCode::DesignParameterUnprojected.matches(loss)
                        && loss.message.contains(&format!("parameter {key} "))
                }),
                "{key}"
            );
        }
        assert_eq!(
            op["value"]["controls"]["scaling"]["value"]["value"]["end"]["value"],
            2.0
        );
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| OnshapeLossCode::SweepScaleAssumed.matches(loss)));
        crate::test_support::review::validate(result);
    }
}

#[test]
fn a_stated_pitch_twist_stays_untyped() {
    let bytes = review::edit(&sweep_bundle("NEW", Some("NONE")), |path, source| {
        if path.ends_with("/features.json") {
            let feature = source["features"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap();
            feature["parameters"].as_array_mut().unwrap().extend([
                json!({"parameterId":"hasTwist","value":true}),
                json!({"parameterId":"twistType","value":"PITCH"}),
                json!({"parameterId":"pitch","expression":"10 mm"}),
                json!({"parameterId":"ccw","value":true}),
            ]);
        }
    });
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "swept-body");
    assert!(operation["value"]["controls"].get("twist").is_none());
    for key in ["twistType", "pitch", "ccw"] {
        assert!(
            result.report().losses.iter().any(|loss| {
                OnshapeLossCode::DesignParameterUnprojected.matches(loss)
                    && loss.message.contains(&format!("parameter {key} "))
            }),
            "{key}"
        );
    }
    review::validate(result);
}

#[test]
fn an_active_face_lock_is_a_sweep_orientation() {
    let bytes = review::edit(&sweep_bundle("NEW", Some("LOCK_FACES")), |path, source| {
        if path.ends_with("/features.json") {
            source["features"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap()["parameters"]
                .as_array_mut()
                .unwrap()
                .push(json!({
                    "parameterId":"lockFaces","queries":[{"deterministicIds":["support"]}]
                }));
        }
    });
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "swept-body");
    let lock = &operation["value"]["controls"]["orientation"];
    assert_eq!(lock["kind"], "surface");
    assert_eq!(
        lock["value"]["picks"]["value"][0]["native"]["value"]["value"],
        "support"
    );
    review::validate(result);
}

#[test]
fn an_active_end_trim_or_twist_leaves_the_sweep_stated_in_part() {
    for (key, active) in [
        ("trimEnds", true),
        ("trimEnds", false),
        ("hasTwist", true),
        ("hasTwist", false),
    ] {
        let bytes = review::edit(&sweep_bundle("NEW", Some("NONE")), |path, source| {
            if path.ends_with("/features.json") {
                source["features"]
                    .as_array_mut()
                    .unwrap()
                    .last_mut()
                    .unwrap()["parameters"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"parameterId":key,"value":active}));
            }
        });
        let result = review::decode(&bytes);
        let sweep = result.ir().design.features.last().unwrap();
        assert!(matches!(
            sweep.definition.operation,
            cadmpeg_ir::design::feature::FeatureOperation::Sweep(_)
        ));
        assert_eq!(sweep.unstated.is_some(), active, "{key}");
        review::validate(result);
    }
}

fn helix_bundle(law: &str, reverse: bool, hand: &str) -> Vec<u8> {
    review::edit(&sweep_bundle("NEW", Some("NONE")), |path, source| {
        if !path.ends_with("/features.json") {
            return;
        }
        source["features"][1]["entities"].as_array_mut().unwrap().extend([
            json!({"btType":"BTMSketchCurveSegment-155","entityId":"axis","isConstruction":true,
                "startParam":0.0,"endParam":0.02,"geometry":{"btType":"BTCurveGeometryLine-117","dirY":1.0}}),
            json!({"btType":"BTMSketchPoint-158","entityId":"start","x":0.003,"y":0.004})
        ]);
        let selected = |entity: &str, kind: &str| {
            let mut query = json!({});
            super::projection::replace_query(
                &mut query,
                &json!({"entityType":kind,"historyType":"CREATION",
                "queryType":"SKETCH_ENTITY","operationId":["path-sketch.wireOp"],"sketchEntityId":entity}),
            );
            query
        };
        let helix = json!({"featureId":"helix","featureType":"helix","name":"Helix","parameters":[
            {"parameterId":"axisType","value":"AXIS"}, {"parameterId":"startType","value":"START_POINT"},
            {"parameterId":"axis","queries":[selected("axis", "EDGE")]},
            {"parameterId":"startPoint","queries":[selected("start", "VERTEX")]},
            {"parameterId":"pathType","value":law}, {"parameterId":"endType","value":"HEIGHT"},
            {"parameterId":"helicalPitch","expression":"2 mm"}, {"parameterId":"height","expression":"6 mm"},
            {"parameterId":"revolutions","expression":"3"}, {"parameterId":"oppositeDirection","value":reverse},
            {"parameterId":"handedness","value":hand}
        ]});
        let mut query = json!({});
        super::projection::replace_query(
            &mut query,
            &json!({"entityType":"EDGE","historyType":"CREATION",
            "queryType":"CREATED_BY","operationId":["helix.wireOp"]}),
        );
        let features = source["features"].as_array_mut().unwrap();
        features.insert(2, helix);
        features[3]["parameters"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|p| p["parameterId"] == "path")
            .unwrap()["queries"] = json!([query]);
        source["rollbackIndex"] = json!(4);
    })
}

fn helix_along(result: &DecodeResult, op: &Value) -> Value {
    assert_eq!(op["kind"], "sweep", "{:?}", result.report().losses);
    assert_eq!(
        op["value"]["path"]["picks"]["value"],
        json!([{"target":{"kind":"feature_result","value":"onshape:model:feature#helix"}}])
    );
    assert_eq!(
        op["value"]["controls"]["orientation"]["kind"],
        "follow_path"
    );
    let feature = review::design_operation(result.ir(), "helix");
    assert_eq!(feature["kind"], "curve");
    assert_eq!(feature["value"]["definition"]["kind"], "helix");
    feature["value"]["definition"]["value"].clone()
}

#[test]
fn helix_laws_direction_hand_and_start_point_reach_solid_sweep() {
    for (source_law, law) in [
        ("TURNS_PITCH", "pitch_turns"),
        ("TURNS", "height_turns"),
        ("PITCH", "pitch_height"),
    ] {
        for reverse in [false, true] {
            for (hand, expected) in [("CW", "right"), ("CCW", "left")] {
                let result = review::decode(&helix_bundle(source_law, reverse, hand));
                let op = review::design_operation(result.ir(), "swept-body");
                assert_eq!(op["value"]["section"]["kind"], "profile");
                assert_eq!(
                    op["value"]["section"]["picks"]["value"],
                    json!([{"target":{"kind":"sketch","value":"onshape:model:sketch#Base%20sketch"}}])
                );
                let helix = helix_along(&result, &op);
                assert_eq!(helix["hand"]["value"], expected);
                let frame = &helix["placement"]["resolved"];
                let start = &helix["start"]["resolved"];
                let vector = |value: &Value| -> Vec<f64> {
                    ["x", "y", "z"]
                        .iter()
                        .map(|key| value[key].as_f64().unwrap())
                        .collect()
                };
                let origin = vector(&frame["origin"]);
                let point = vector(start);
                assert_eq!(frame["origin"], json!({"x":0.0,"y":4.0,"z":0.0}));
                assert_eq!(start, &json!({"x":3.0,"y":4.0,"z":0.0}));
                let radius = point
                    .iter()
                    .zip(&origin)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    .sqrt();
                assert!((radius - 3.0).abs() < 1e-12);
                assert_eq!(
                    frame["z_axis"],
                    json!({"x":0.0,"y":if reverse {-1.0} else {1.0},"z":0.0})
                );
                let z = vector(&frame["z_axis"]);
                assert!((z.iter().map(|v| v * v).sum::<f64>() - 1.0).abs() < 1e-12);
                let actual_law = &helix["shape"]["value"]["law"];
                assert_eq!(actual_law["kind"], law);
                let values = &actual_law["value"];
                let quantity = |key: &str| values[key]["value"].as_f64().unwrap();
                let (pitch, turns, height) = match law {
                    "pitch_turns" => (
                        quantity("pitch"),
                        quantity("turns"),
                        quantity("pitch") * quantity("turns"),
                    ),
                    "height_turns" => (
                        quantity("height") / quantity("turns"),
                        quantity("turns"),
                        quantity("height"),
                    ),
                    _ => (
                        quantity("pitch"),
                        quantity("height") / quantity("pitch"),
                        quantity("height"),
                    ),
                };
                assert!((pitch - 2.0).abs() < 1e-12);
                assert!((turns - 3.0).abs() < 1e-12);
                assert!((height - 6.0).abs() < 1e-12);
                assert_eq!(op["value"]["output"]["body"]["kind"], "solid");
                review::validate(result);
            }
        }
    }
}

#[test]
fn helix_limits_and_twisted_sweep_retain_native_forms() {
    for (key, value) in [
        ("axisType", json!("SURFACE")),
        ("axisType", json!("CIRCLE")),
        ("startType", json!("START_ANGLE")),
        ("endType", json!("END_POINT")),
        ("endRadToggle", json!(true)),
        ("roundUpPitch", json!(true)),
        ("roundUpTurns", json!(true)),
        ("oppositeOrigin", json!(true)),
        ("hasTwist", json!(true)),
    ] {
        let bytes = review::edit(&helix_bundle("TURNS", false, "CW"), |path, source| {
            if !path.ends_with("/features.json") {
                return;
            }
            let index = if key == "hasTwist" { 3 } else { 2 };
            let params = source["features"][index]["parameters"]
                .as_array_mut()
                .unwrap();
            params.retain(|p| p["parameterId"] != key);
            params.push(json!({"parameterId":key,"value":value}));
        });
        let result = review::decode(&bytes);
        if key == "hasTwist" {
            let op = review::design_operation(result.ir(), "swept-body");
            helix_along(&result, &op);
        } else {
            let helix = review::design_operation(result.ir(), "helix");
            assert_ne!(helix["kind"], "curve", "{key}");
        }
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains(key)),
            "{key}: {:?}",
            result.report().losses
        );
        review::validate(result);
    }
}

fn sweep_scale_losses(extra: &[Value]) -> Vec<String> {
    let extra = extra.to_vec();
    let bytes = review::edit(&sweep_bundle("NEW", Some("NONE")), |path, source| {
        if path.ends_with("/features.json") {
            source["features"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap()["parameters"]
                .as_array_mut()
                .unwrap()
                .extend(extra.clone());
        }
    });
    let result = review::decode(&bytes);
    assert_eq!(
        review::design_operation(result.ir(), "swept-body")["kind"],
        "sweep"
    );
    result
        .report()
        .losses
        .iter()
        .filter(|loss| OnshapeLossCode::SweepScaleAssumed.matches(loss))
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_sweep_without_scale_charges_no_interpolation_assumption() {
    assert!(sweep_scale_losses(&[]).is_empty());
    assert!(sweep_scale_losses(&[json!({"parameterId":"hasScale","value":false})]).is_empty());
}

#[test]
fn sweep_path_can_join_edges_from_two_sketches() {
    let bytes = review::edit(&sweep_bundle("NEW", None), |path, source| {
        if !path.ends_with("/features.json") {
            return;
        }
        let features = source["features"].as_array_mut().unwrap();
        let mut second = features[1].clone();
        second["featureId"] = json!("second-path");
        second["entities"] = json!([second["entities"][1].clone()]);
        features[1]["entities"] = json!([features[1]["entities"][0].clone()]);
        let query = &mut review::parameter(features.last_mut().unwrap(), "path")["queries"][1]
            ["queryString"];
        let compact = "%B5$QueryM5Sa$entityTypeBa$EntityTypeS4$EDGESb$historyTypeS8$CREATIONSb$operationIdB2$IdA1S12$second-path.wireOpS9$queryTypeB9$QueryTypeSd$SKETCH_ENTITYSe$sketchEntityIdS5$a-arc";
        *query = json!(format!(
            "query=qCompressed(1.0,{},id);",
            json::to_string(compact).unwrap()
        ));
        features.insert(2, second);
        source["rollbackIndex"] = json!(features.len());
    });
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "swept-body");
    assert_eq!(operation["kind"], "sweep");
    assert_eq!(
        operation["value"]["path"]["picks"]["value"],
        json!([
            {"target":{"kind":"sketch_entity","value":"onshape:model:entity#path-sketch/z-line"}},
            {"target":{"kind":"sketch_entity","value":"onshape:model:entity#second-path/a-arc"}}
        ])
    );
    review::validate(result);
}

fn helix_face_bundle(hand: &str, reverse: bool, revolutions: &str) -> Vec<u8> {
    let point = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
    review::edit(&helix_bundle("TURNS", false, "CW"), |path, value| {
        if path.ends_with("bodydetails/2.json") {
            let ring = |id: &str, z: f64| {
                json!({"id": id, "curve": {"type": "CIRCLE", "origin": point(0.0, 0.0, z)},
                    "geometry": {"startPoint": point(0.003, 0.0, z), "endPoint": point(0.003, 0.0, z)}})
            };
            let body = &mut value["bodies"][0];
            body["edges"] = json!([ring("ring-low", 0.002), ring("ring-high", 0.012)]);
            body["faces"] = json!([{"id": "barrel",
                "surface": {"type": "CYLINDER", "origin": point(0.0, 0.0, 0.002),
                    "axis": point(0.0, 0.0, 1.0), "radius": 0.003},
                "loops": [{"coedges": [
                    {"edgeId": "ring-low", "orientation": true},
                    {"edgeId": "ring-high", "orientation": true}]}]}]);
        }
        if path.ends_with("/features.json") {
            value["features"][2]["parameters"] = json!([
                {"parameterId": "helixType", "value": "TURNS"},
                {"parameterId": "entities", "queries": [{"deterministicIds": ["barrel"]}]},
                {"parameterId": "handedness", "value": hand},
                {"parameterId": "helicalPitch", "expression": "25 mm"},
                {"parameterId": "revolutions", "expression": revolutions},
                {"parameterId": "startAngle", "expression": "0 degree"},
                {"parameterId": "oppositeDirection", "value": reverse}
            ]);
        }
    })
}

#[test]
fn a_helix_on_a_cylindrical_face_takes_its_axis_radius_and_height_from_the_face() {
    for (reverse, z, origin_z, start) in [
        (false, 1.0, 2.0, [0.0, -3.0, 2.0]),
        (true, -1.0, 12.0, [0.0, -3.0, 12.0]),
    ] {
        let result = review::decode(&helix_face_bundle("CW", reverse, "2"));
        let op = review::design_operation(result.ir(), "swept-body");
        let helix = helix_along(&result, &op);
        assert_eq!(helix["hand"]["value"], "right");
        let frame = &helix["placement"]["resolved"];
        assert_eq!(frame["origin"], json!({"x": 0.0, "y": 0.0, "z": origin_z}));
        assert_eq!(frame["z_axis"], json!({"x": 0.0, "y": 0.0, "z": z}));
        let law = &helix["shape"]["value"]["law"];
        assert_eq!(law["kind"], "height_turns");
        assert!((law["value"]["height"]["value"].as_f64().unwrap() - 10.0).abs() < 1e-9);
        assert!((law["value"]["turns"]["value"].as_f64().unwrap() - 2.0).abs() < 1e-9);
        let begin = &helix["start"]["resolved"];
        for (axis, expected) in ["x", "y", "z"].into_iter().zip(start) {
            assert!(
                (begin[axis].as_f64().unwrap() - expected).abs() < 1e-9,
                "{axis}"
            );
        }
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| OnshapeLossCode::HelixFaceFrameAssumed.matches(loss)),
            "{:?}",
            result.report().losses
        );
        review::validate(result);
    }
}

#[test]
fn a_helix_on_a_face_refuses_a_start_angle_and_a_type_other_than_turns() {
    for (key, value) in [
        ("startAngle", json!("30 degree")),
        ("helixType", json!("PITCH")),
    ] {
        let bytes = review::edit(&helix_face_bundle("CW", false, "2"), |path, source| {
            if path.ends_with("/features.json") {
                let parameters = source["features"][2]["parameters"].as_array_mut().unwrap();
                let row = parameters
                    .iter_mut()
                    .find(|p| p["parameterId"] == key)
                    .unwrap();
                if key == "helixType" {
                    row["value"] = value.clone();
                } else {
                    row["expression"] = value.clone();
                }
            }
        });
        let result = review::decode(&bytes);
        let helix = review::design_operation(result.ir(), "helix");
        assert_ne!(helix["kind"], "curve", "{key}");
        review::validate(result);
    }
}

fn helix_plane_bundle(origin: [f64; 3]) -> Vec<u8> {
    let turn = std::f64::consts::TAU * 3.0;
    let length = turn.hypot(10.0);
    let normal = [turn / length, 0.0, 10.0 / length];
    let metres = |v: [f64; 3]| json!({"x": v[0] / 1000.0, "y": v[1] / 1000.0, "z": v[2] / 1000.0});
    review::edit(&helix_face_bundle("CW", false, "1"), |path, value| {
        if !path.ends_with("/features.json") {
            return;
        }
        let mut sketch = value["features"][0].clone();
        sketch["featureId"] = json!("plane-sketch");
        sketch["name"] = json!("Plane sketch");
        sketch["constraints"] = json!([]);
        sketch["parameters"] = json!([{"parameterId": "sketchPlane", "queries": [
            {"queryString": "query=dummyQuery(id+\"cplane.planeOp\",EntityType.FACE);"}]}]);
        sketch["plane"] = json!({"origin": metres(origin),
            "normal": json!({"x": normal[0], "y": normal[1], "z": normal[2]}),
            "x": json!({"x": 0.0, "y": 1.0, "z": 0.0})});
        let plane = json!({"featureId": "cplane", "featureType": "cPlane", "name": "Plane",
            "parameters": [
                {"parameterId": "cplaneType", "value": "CURVE_POINT"},
                {"parameterId": "entities", "queries": [
                    {"queryString": "query=dummyQuery(id+\"helix.opHelix\",EntityType.VERTEX,1.0);",
                     "deterministicIds": ["end"]},
                    {"queryString": "query=dummyQuery(id+\"helix.opHelix\",EntityType.EDGE);",
                     "deterministicIds": ["curve"]}]}]});
        let features = value["features"].as_array_mut().unwrap();
        features.push(plane);
        features.push(sketch);
        value["rollbackIndex"] = json!(features.len());
    })
}

fn plane_datum(ir: &cadmpeg_ir::CadIr) -> Value {
    review::design_operation(ir, "cplane")["value"]["element"]["value"].clone()
}

#[test]
fn a_curve_point_plane_at_a_helix_end_takes_the_frame_that_a_sketch_on_it_stores() {
    let result = review::decode(&helix_plane_bundle([0.0, -3.0, 12.0]));
    let plane = plane_datum(result.ir());
    let relations: Vec<_> = plane["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|input| input["role"]["relation"]["kind"].clone())
        .collect();
    assert_eq!(relations, [json!("perpendicular"), json!("coincident")]);
    let origin = &plane["resolved"]["origin"];
    for (axis, expected) in ["x", "y", "z"].into_iter().zip([0.0, -3.0, 12.0]) {
        assert!(
            (origin[axis].as_f64().unwrap() - expected).abs() < 1e-9,
            "{axis}"
        );
    }
    assert!(axis_assumed(&result), "{:?}", result.report().losses);
    review::validate(result);
}

fn axis_assumed(result: &cadmpeg_ir::codec::DecodeResult) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| crate::loss::OnshapeLossCode::PlaneAxisAssumed.matches(loss))
}

#[test]
fn a_curve_point_plane_off_the_helix_end_has_no_plane_value() {
    let result = review::decode(&helix_plane_bundle([0.0, -3.0, 13.0]));
    let plane = plane_datum(result.ir());
    assert_eq!(plane["inputs"].as_array().unwrap().len(), 2);
    assert!(plane["resolved"].is_null(), "{plane}");
    assert!(!axis_assumed(&result), "{:?}", result.report().losses);
    review::validate(result);
}

fn not_supported(result: &DecodeResult) -> Vec<&str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| OnshapeLossCode::SweepNotSupported.matches(loss))
        .map(|loss| loss.message.as_str())
        .collect()
}

fn with_sweep_rows(control: &str, first: &[Value], last: &[Value]) -> DecodeResult {
    review::decode(&review::edit(
        &sweep_bundle("NEW", Some(control)),
        |path, source| {
            if path.ends_with("/features.json") {
                let rows = source["features"]
                    .as_array_mut()
                    .unwrap()
                    .last_mut()
                    .unwrap()["parameters"]
                    .as_array_mut()
                    .unwrap();
                rows.splice(0..0, first.iter().cloned());
                rows.extend(last.iter().cloned());
            }
        },
    ))
}

#[test]
fn a_sweep_that_the_design_states_charges_no_refusal() {
    let lock = json!({"parameterId":"lockFaces","queries":[{"deterministicIds":["support"]}]});
    let turned = json!({"parameterId":"pathOppositeDirection","value":true});
    let locked = with_sweep_rows("LOCK_FACES", &[lock], &[]);
    let reversed = with_sweep_rows("NONE", &[], &[turned]);
    let along_helix = review::decode(&helix_bundle("TURNS", false, "CW"));
    for (result, name) in [
        (&locked, "lock"),
        (&reversed, "reversed"),
        (&along_helix, "helix"),
    ] {
        let sweep = review::design_operation(result.ir(), "swept-body");
        assert_eq!(sweep["kind"], "sweep", "{name}");
        assert_eq!(not_supported(result), Vec::<&str>::new(), "{name}");
    }
    let path = review::design_operation(reversed.ir(), "swept-body");
    assert_eq!(
        path["value"]["path"]["picks"]["value"][0]["target"]["value"],
        "onshape:model:entity#path-sketch/a-arc"
    );
    for result in [locked, reversed, along_helix] {
        review::validate(result);
    }
}

fn chosen_directions(entities: &Value, order: &[&str]) -> usize {
    let bytes = review::edit(&sweep_bundle("NEW", Some("NONE")), |path, source| {
        if path.ends_with("/features.json") {
            source["features"][1]["entities"] = entities.clone();
            let sweep = source["features"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap();
            review::parameter(sweep, "path")["queries"] = json!(order
                .iter()
                .map(|name| path_query(name))
                .collect::<Vec<_>>());
        }
    });
    let result = review::decode(&bytes);
    assert_eq!(
        review::design_operation(result.ir(), "swept-body")["kind"],
        "sweep",
        "{:?}",
        result.report().losses
    );
    let count = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "sweep.path-direction-assumed")
        .count();
    review::validate(result);
    count
}

#[test]
fn a_sweep_path_whose_curves_do_not_state_its_direction_charges_the_choice() {
    let line = |name: &str, from: f64, to: f64, sense: f64, at: f64| {
        json!({"btType":"BTMSketchCurveSegment-155","entityId":name,"startParam":from,"endParam":to,
            "geometry":{"btType":"BTCurveGeometryLine-117","pntX":at,"dirX":sense}})
    };
    let forward = line("one", 0.0, 0.01, 1.0, 0.0);
    let next = line("two", 0.01, 0.02, 1.0, 0.0);
    let against = line("two", 0.0, 0.01, -1.0, 0.02);
    let back = line("two", 0.0, 0.01, -1.0, 0.01);
    for order in [["one", "two"], ["two", "one"]] {
        assert_eq!(chosen_directions(&json!([forward, next]), &order), 0);
        assert_eq!(chosen_directions(&json!([forward, against]), &order), 1);
        assert_eq!(chosen_directions(&json!([forward, back]), &order), 1);
    }
}

fn helix_plane(edit: impl Fn(&mut Value)) -> DecodeResult {
    review::decode(&review::edit(
        &helix_plane_bundle([0.0, -3.0, 12.0]),
        |path, value| {
            if path.ends_with("/features.json") {
                edit(value);
            }
        },
    ))
}

fn at(value: &mut Value, native: &str) -> usize {
    value["features"]
        .as_array()
        .unwrap()
        .iter()
        .position(|feature| feature["featureId"] == native)
        .unwrap()
}

/// The feature after a datum plane that the design does not state has no plane.
fn sketch_has_no_frame(result: &DecodeResult) {
    let sketch = review::design_operation(result.ir(), "plane-sketch");
    assert_ne!(sketch["kind"], "sketch", "{sketch}");
}

#[test]
fn a_helix_end_plane_needs_one_end_vertex_and_one_edge_in_their_own_queries() {
    for form in ["edge", "union"] {
        let result = helix_plane(|value| {
            let plane = at(value, "cplane");
            let queries = &mut value["features"][plane]["parameters"][1]["queries"];
            if form == "edge" {
                queries.as_array_mut().unwrap().remove(0);
            } else {
                let leaf = |kind: &str| {
                    json!({"queryType":"DUMMY","entityType":kind,"historyType":"CREATION",
                        "operationId":["helix.opHelix"]})
                };
                let mut vertex = leaf("VERTEX");
                vertex["dummyParameter"] = json!(1.0);
                *queries = json!([{"queryType":"UNION","subqueries":[vertex, leaf("EDGE")],
                    "deterministicIds":["end","curve"]}]);
            }
        });
        let plane = review::design_operation(result.ir(), "cplane");
        assert!(plane["value"]["element"]["value"]["resolved"].is_null());
        sketch_has_no_frame(&result);
        review::validate(result);
    }
}

#[test]
fn a_helix_end_plane_needs_an_earlier_helix_with_positive_turns() {
    let later = helix_plane(|value| {
        let (helix, plane) = (at(value, "helix"), at(value, "cplane"));
        let rows = value["features"].as_array_mut().unwrap();
        let helix = rows.remove(helix);
        rows.push(helix);
        assert!(plane > 0);
    });
    let negative = helix_plane(|value| {
        let helix = at(value, "helix");
        review::parameter(&mut value["features"][helix], "revolutions")["expression"] = json!("0");
        let sketch = at(value, "plane-sketch");
        value["features"][sketch]["plane"]["normal"] = json!({"x":0.0,"y":0.0,"z":1.0});
    });
    for result in [later, negative] {
        assert_ne!(
            review::design_operation(result.ir(), "cplane")["kind"],
            "datum"
        );
        sketch_has_no_frame(&result);
        review::validate(result);
    }
}

#[test]
fn a_plane_at_the_end_of_a_helix_about_a_sketch_axis_has_a_frame() {
    let (radius, rise) = (3.0, 6.0);
    let turn = std::f64::consts::TAU * radius * 3.0;
    let length = f64::hypot(turn, rise);
    let source = helix_bundle("TURNS", false, "CW");
    let mut parameters = Value::Null;
    review::edit(&source, |path, value| {
        if path.ends_with("/features.json") {
            parameters = value["features"][2]["parameters"].clone();
        }
    });
    let result = helix_plane(|value| {
        let helix = at(value, "helix");
        value["features"][helix]["parameters"] = parameters.clone();
        let sketch = at(value, "plane-sketch");
        value["features"][sketch]["plane"] = json!({
            "origin":{"x":0.003,"y":0.01,"z":0.0},
            "normal":{"x":0.0,"y":rise / length,"z":-turn / length},
            "x":{"x":1.0,"y":0.0,"z":0.0}});
    });
    let plane = plane_datum(result.ir());
    assert_eq!(
        plane["resolved"]["origin"],
        json!({"x":3.0,"y":10.0,"z":0.0})
    );
    assert!(axis_assumed(&result));
    review::validate(result);
}

#[test]
fn a_helix_about_a_sketch_axis_binds_its_driving_quantities() {
    for (law, keys) in [
        (
            "TURNS_PITCH",
            [("pitch", "helicalPitch"), ("turns", "revolutions")],
        ),
        ("TURNS", [("height", "height"), ("turns", "revolutions")]),
        ("PITCH", [("pitch", "helicalPitch"), ("height", "height")]),
    ] {
        let bytes = review::edit(&helix_bundle(law, false, "CW"), |path, value| {
            if path.ends_with("/features.json") {
                let helix = &mut value["features"][2];
                for (key, unit) in [
                    ("helicalPitch", " mm"),
                    ("height", " mm"),
                    ("revolutions", ""),
                ] {
                    review::parameter(helix, key)["expression"] = json!(format!("3{unit} * 1.5"));
                }
                review::parameter(helix, "revolutions")["value"] = json!(4.5);
            }
        });
        let result = review::decode(&bytes);
        let helix = review::design_operation(result.ir(), "helix");
        let stated = &helix["value"]["definition"]["value"]["shape"]["value"]["law"]["value"];
        for (field, native) in keys {
            assert_eq!(
                stated[field],
                json!({"kind":"parameter",
                    "value":crate::reader::id("parameter", &format!("helix/{native}"))}),
                "{law} {field}: {helix}"
            );
            let id = crate::reader::id("parameter", &format!("helix/{native}"));
            let parameters = &result.ir().design.parameters;
            let bound = parameters.iter().find(|row| row.id.as_str() == id).unwrap();
            if native == "revolutions" {
                assert_eq!(
                    serde_json::to_value(&bound.value).unwrap()["value"],
                    json!(4.5),
                    "{law}: {bound:?}"
                );
            }
        }
        review::validate(result);
    }
}
