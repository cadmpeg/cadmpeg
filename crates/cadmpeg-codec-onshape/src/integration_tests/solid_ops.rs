// SPDX-License-Identifier: Apache-2.0
//! Solid feature stored parameter forms.
use crate::test_support::{fixture, review};
use cadmpeg_core::json;
use serde_json::Value;

fn bundle(kind: &str, parameters: &Value) -> Vec<u8> {
    review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            let feature = &mut value["features"][2];
            feature["featureType"] = json!(kind);
            feature["parameters"] = parameters.clone();
        }
    })
}

fn selected(key: &str) -> Value {
    json!({"parameterId": key, "queries": [
        {"btType": "BTMIndividualQuery-138", "deterministicIds": ["selected"]}
    ]})
}

fn operation(kind: &str, parameters: &Value) -> Value {
    let result = review::decode(&bundle(kind, parameters));
    let operation = review::design_operation(result.ir(), "Corner round");
    review::validate(result);
    operation
}

#[test]
fn delete_selected_bodies() {
    let op = operation(
        "deleteBodies",
        &json!([
            selected("entities"), {"parameterId":"compositePartOption","value":"DELETE"},
            {"parameterId":"nonCompositeEntities","queries":[]}
        ]),
    );
    assert_eq!(op["kind"], "delete_bodies");
    assert_eq!(op["value"]["retain"], "delete_selected");
}

#[test]
fn translate_components_moves_or_copies_one_part() {
    for copy in [false, true] {
        let op = operation(
            "transform",
            &json!([
                selected("entities"), {"parameterId":"transformType","value":"TRANSLATION_3D"},
                {"parameterId":"dx","expression":"2 mm"},
                {"parameterId":"dy","expression":"3 mm"},
                {"parameterId":"dz","expression":"-4 mm"},
                {"parameterId":"makeCopy","value":copy}
            ]),
        );
        assert_eq!(op["kind"], "transform_bodies");
        assert_eq!(
            op["value"]["transformation"]["steps"][0]["kind"],
            "components"
        );
        assert_eq!(
            op["value"]["transformation"]["steps"][0]["value"]["delta"],
            json!([{"kind":"literal","value":2.0},{"kind":"literal","value":3.0},{"kind":"literal","value":-4.0}])
        );
        assert_eq!(
            op["value"]["mode"]["kind"],
            if copy { "copy" } else { "move" }
        );
    }
}

#[test]
fn mirror_parts_and_faces() {
    for kind in ["PART", "FACE"] {
        let op = operation(
            "mirror",
            &json!([
                selected(if kind == "PART" { "entities" } else { "faces" }),
                selected("mirrorPlane"), {"parameterId":"patternType","value":kind},
                {"parameterId":"operationType","value":"NEW"}
            ]),
        );
        assert_eq!(op["kind"], "pattern");
        assert_eq!(
            op["value"]["seeds"]["kind"],
            if kind == "PART" { "bodies" } else { "faces" }
        );
        assert_eq!(op["value"]["layout"]["kind"], "mirror");
    }
}

#[test]
fn thicken_symmetric_total_thickness() {
    let op = operation(
        "thicken",
        &json!([
            selected("entities"), {"parameterId":"midplane","value":true},
            {"parameterId":"keepTools","value":false},
            {"parameterId":"thickness","expression":"6 mm"},
            {"parameterId":"operationType","value":"NEW"}
        ]),
    );
    assert_eq!(op["kind"], "thicken");
    assert_eq!(
        op["value"]["thickness"],
        json!({"kind":"symmetric","value":{"kind":"literal","value":6.0}})
    );
}

#[test]
fn thicken_offsets_swap_with_opposite_direction() {
    for reverse in [false, true] {
        let op = operation(
            "thicken",
            &json!([
                selected("entities"), {"parameterId":"midplane","value":false},
                {"parameterId":"keepTools","value":false},
                {"parameterId":"oppositeDirection","value":reverse},
                {"parameterId":"thickness1","expression":"2 mm"},
                {"parameterId":"thickness2","expression":"1 mm"},
                {"parameterId":"operationType","value":"NEW"}
            ]),
        );
        assert_eq!(op["kind"], "thicken");
        assert_eq!(op["value"]["thickness"]["kind"], "offsets");
        assert_eq!(
            op["value"]["thickness"]["value"]["outside"]["value"],
            if reverse { 1.0 } else { 2.0 }
        );
        assert_eq!(
            op["value"]["thickness"]["value"]["inside"]["value"],
            if reverse { 2.0 } else { 1.0 }
        );
    }
}

#[test]
fn unsupported_solid_forms_keep_parameters_and_named_losses() {
    for (kind, code) in [
        ("draft", "draft.form-unsupported"),
        ("rib", "rib.form-unsupported"),
        ("enclose", "enclose.cells-unresolved"),
        ("transform", "transform.form-unsupported"),
        ("mirror", "mirror.form-unsupported"),
        ("deleteBodies", "delete-bodies.form-unsupported"),
        ("thicken", "thicken.form-unsupported"),
    ] {
        let result = review::decode(&bundle(
            kind,
            &json!([
                selected("entities"),
                {"parameterId":"transformType","value":"OTHER"},
                {"parameterId":"patternType","value":"OTHER"},
                {"parameterId":"compositePartOption","value":"DISSOLVE"},
                {"parameterId":"keepTools","value":true}
            ]),
        ));
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.to_string() == format!("onshape/{code}")),
            "{kind}"
        );
        let op = review::design_operation(result.ir(), "Corner round");
        assert_eq!(op["kind"], "unresolved");
        assert!(!op["value"]["native_options"]
            .as_object()
            .unwrap()
            .is_empty());
        review::validate(result);
    }
}

#[test]
fn rotate_about_a_straight_input_edge() {
    let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            value["features"][2]["featureType"] = json!("transform");
            value["features"][2]["parameters"] = json!([
                selected("entities"),
                {"parameterId":"transformType","value":"ROTATION"},
                {"parameterId":"transformAxis","queries":[{"deterministicIds":["upright"]}]},
                {"parameterId":"angle","expression":"90 deg"},
                {"parameterId":"oppositeDirection","value":true},
                {"parameterId":"makeCopy","value":false}
            ]);
        }
    });
    let result = review::decode(&bytes);
    let op = review::design_operation(result.ir(), "Corner round");
    assert_eq!(op["kind"], "transform_bodies");
    let step = &op["value"]["transformation"]["steps"][0];
    assert_eq!(step["kind"], "rotate");
    let angle = step["value"]["angle"]["value"].as_f64().unwrap();
    assert!((angle + std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    review::validate(result);
}

#[test]
fn expression_dimensions_keep_owned_bindings() {
    for (kind, parameters, path) in [
        (
            "transform",
            json!([
                selected("entities"), {"parameterId":"transformType","value":"TRANSLATION_3D"},
                {"parameterId":"dx","expression":"#gap * 2"},
                {"parameterId":"dy","expression":"0 mm"},
                {"parameterId":"dz","expression":"0 mm"},
                {"parameterId":"makeCopy","value":false}
            ]),
            "/value/transformation/steps/0/value/delta/0",
        ),
        (
            "thicken",
            json!([
                selected("entities"), {"parameterId":"midplane","value":true},
                {"parameterId":"keepTools","value":false},
                {"parameterId":"thickness","expression":"#gap * 2"},
                {"parameterId":"operationType","value":"NEW"}
            ]),
            "/value/thickness/value",
        ),
    ] {
        let bytes = crate::test_support::projection::with_variables(
            &bundle(kind, &parameters),
            &[crate::test_support::projection::variable(
                "gap-variable",
                "gap",
                "LENGTH",
                "lengthValue",
                "3 mm",
            )],
            |_| {},
        );
        let result = review::decode(&bytes);
        let op = review::design_operation(result.ir(), "Corner round");
        let dimension = op.pointer(path).unwrap();
        assert_eq!(dimension["kind"], "parameter");
        assert!(dimension["value"].as_str().is_some());
        review::validate(result);
    }
}

#[test]
fn missing_and_malformed_solid_controls_remain_unresolved() {
    for control in [None, Some(json!("false"))] {
        let mut parameters = json!([
            selected("entities"), {"parameterId":"transformType","value":"TRANSLATION_3D"},
            {"parameterId":"dx","expression":"2 mm"},
            {"parameterId":"dy","expression":"3 mm"},
            {"parameterId":"dz","expression":"4 mm"}
        ]);
        if let Some(value) = control {
            parameters
                .as_array_mut()
                .unwrap()
                .push(json!({"parameterId":"makeCopy","value":value}));
        }
        let result = review::decode(&bundle("transform", &parameters));
        assert_eq!(
            review::design_operation(result.ir(), "Corner round")["kind"],
            "unresolved"
        );
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "onshape/history.design-operation-unresolved"));
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "onshape/transform.form-unsupported"));
        review::validate(result);
    }
}

#[test]
fn expression_rotation_encodes_reverse_once() {
    for reverse in [false, true] {
        let bytes = crate::test_support::projection::with_variables(
            &bundle(
                "transform",
                &json!([
                    selected("entities"), {"parameterId":"transformType","value":"ROTATION"},
                    {"parameterId":"transformAxis","queries":[{"deterministicIds":["upright"]}]},
                    {"parameterId":"angle","expression":"#turn * 2"},
                    {"parameterId":"oppositeDirection","value":reverse},
                    {"parameterId":"makeCopy","value":false}
                ]),
            ),
            &[crate::test_support::projection::variable(
                "turn-variable",
                "turn",
                "ANGLE",
                "angleValue",
                "45 deg",
            )],
            |_| {},
        );
        let result = review::decode(&bytes);
        let op = review::design_operation(result.ir(), "Corner round");
        let step = &op["value"]["transformation"]["steps"][0]["value"];
        assert_eq!(
            step["angle"]["kind"],
            if reverse { "negated" } else { "parameter" }
        );
        assert!(step["axis"]["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|input| input["reversed"].is_null()));
        review::validate(result);
    }
}

#[test]
fn feature_mirror_seeds_plane_refusals_and_replay() {
    for mode in [
        "typed", "later", "plane", "boolean", "scope", "reapply", "unread",
    ] {
        let mut seed_id = Value::Null;
        let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
            if !path.ends_with("/features.json") {
                return;
            }
            seed_id = value["features"][1]["featureId"].clone();
            let seed = if mode == "later" {
                let mut later = value["features"][1].clone();
                later["featureId"] = json!("LaterExtrude");
                later["name"] = json!("Later extrude");
                value["features"].as_array_mut().unwrap().push(later);
                json!("LaterExtrude")
            } else {
                seed_id.clone()
            };
            let mut parameters = json!([
                {"parameterId":"patternType","value":"FEATURE"},
                {"parameterId":"instanceFunction","featureIds":[seed]},
                {"parameterId":"operationType","value":if mode == "boolean" {"ADD"} else {"NEW"}},
                {"parameterId":"reapplyFeatures","value":mode == "reapply"},
                selected("mirrorPlane")
            ]);
            if mode == "plane" {
                parameters[4]["queries"] = json!([]);
            }
            if mode == "scope" {
                parameters
                    .as_array_mut()
                    .unwrap()
                    .push(selected("booleanScope"));
            }
            if mode == "unread" {
                parameters.as_array_mut().unwrap().push(json!({"parameterId":"featurePatternScope","queries":[{"deterministicIds":["selected"]}]}));
            }
            value["features"][2]["featureType"] = json!("mirror");
            value["features"][2]["parameters"] = parameters;
        });
        let result = review::decode(&bytes);
        let op = review::design_operation(result.ir(), "Corner round");
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "onshape/history.not-supported"));
        if mode == "typed" || mode == "unread" {
            assert_eq!(op["kind"], "pattern");
            assert_eq!(op["value"]["seeds"]["kind"], "features");
            assert!(op["value"]["seeds"]
                .to_string()
                .contains(&crate::reader::id("feature", seed_id.as_str().unwrap())));
            assert_eq!(op["value"]["layout"]["kind"], "mirror");
            assert!(op["value"]["layout"]["value"]["plane"]["inputs"]
                .to_string()
                .contains("selected"));
            assert!(!result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.to_string() == "onshape/mirror.form-unsupported"));
            if mode == "unread" {
                assert!(result
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.code.to_string()
                        == "onshape/history.parameter-not-projected"
                        && loss.message.contains("featurePatternScope")));
            }
        } else {
            assert_eq!(op["kind"], "unresolved", "{mode}");
        }
        if mode == "later" {
            let codes: Vec<_> = result
                .report()
                .losses
                .iter()
                .map(|loss| loss.code.to_string())
                .collect();
            assert!(
                codes
                    .iter()
                    .any(|code| code == "onshape/history.design-operation-unresolved"),
                "{codes:?}"
            );
            assert!(
                !codes
                    .iter()
                    .any(|code| code == "onshape/mirror.form-unsupported"),
                "{codes:?}"
            );
        }
        review::validate(result);
    }
}

#[test]
fn mirror_plane_frames_follow_plane_equations() {
    for (name, normal, axis) in [
        ("Top", [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ("Front", [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        ("Right", [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ("dummy", [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ("offset", [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ("face", [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    ] {
        let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("bodydetails/2.json") && name == "face" {
                value["bodies"][0]["faces"] = json!([{"id":"support-face","loops":[],
                    "surface":{"type":"PLANE","origin":[0.0,0.0,0.007],"normal":[0.0,0.0,1.0]}}]);
            }
            if !path.ends_with("features.json") {
                return;
            }
            let plane = if name == "face" {
                json!({"deterministicIds":["support-face"]})
            } else if name == "dummy" {
                json!({"queryString":"query=dummyQuery(id+\"Top.planeOp\",EntityType.FACE);","deterministicIds":["synthetic-plane"]})
            } else if name == "offset" {
                json!({"featureId":name})
            } else {
                json!({"queryString":format!("query=qCreatedBy(makeId(\"{name}\"), EntityType.FACE);"),"deterministicIds":["synthetic-plane"]})
            };
            value["features"][2]["featureType"] = json!("mirror");
            value["features"][2]["parameters"] = json!([
                selected("entities"), {"parameterId":"patternType","value":"PART"},
                {"parameterId":"operationType","value":"NEW"},
                {"parameterId":"mirrorPlane","queries":[plane]}
            ]);
            if name == "offset" {
                value["features"][1] = json!({"btType":"BTMFeature-134","featureId":"offset","name":"Offset",
                    "featureType":"cPlane","parameters":[
                    {"parameterId":"cplaneType","value":"OFFSET"},
                    {"parameterId":"entities","queries":[{"featureId":"Top"}]},
                    {"parameterId":"offset","expression":"7 mm"},
                    {"parameterId":"oppositeDirection","value":false}]});
            }
        });
        let result = review::decode(&bytes);
        let op = review::design_operation(result.ir(), "Corner round");
        assert_eq!(op["kind"], "pattern", "{name}");
        let frame = &op["value"]["layout"]["value"]["plane"]["resolved"];
        let point = |v: [f64; 3]| json!({"x":v[0],"y":v[1],"z":v[2]});
        assert_eq!(
            frame["origin"],
            point([
                0.0,
                0.0,
                if name == "offset" || name == "face" {
                    7.0
                } else {
                    0.0
                }
            ]),
            "{name}"
        );
        assert_eq!(frame["normal"], point(normal), "{name}");
        assert_eq!(frame["x_axis"], point(axis), "{name}");
        review::validate(result);
    }
}

#[test]
fn mirror_plane_without_a_source_reference_is_an_unsupported_form() {
    for query in [json!({}), json!({"queryString": ""})] {
        let bytes = bundle(
            "mirror",
            &json!([
                selected("entities"), {"parameterId":"patternType","value":"PART"},
                {"parameterId":"operationType","value":"NEW"},
                {"parameterId":"mirrorPlane","queries":[query]}
            ]),
        );
        let result = review::decode(&bytes);
        let codes: Vec<_> = result
            .report()
            .losses
            .iter()
            .map(|loss| loss.code.to_string())
            .collect();
        assert!(
            codes.contains(&"onshape/mirror.form-unsupported".to_owned()),
            "{query}: {codes:?}"
        );
        assert!(
            !codes.contains(&"onshape/history.design-operation-unresolved".to_owned()),
            "{query}: {codes:?}"
        );
        review::validate(result);
    }
}

#[test]
fn mirror_unknown_plane_keeps_named_refusal() {
    let bytes = bundle(
        "mirror",
        &json!([
            selected("entities"), {"parameterId":"patternType","value":"PART"},
            {"parameterId":"operationType","value":"NEW"},
            {"parameterId":"mirrorPlane","queries":[{"queryType":"SYNTHETIC_UNKNOWN","deterministicIds":["selected"]}]}
        ]),
    );
    let result = review::decode(&bytes);
    assert_eq!(
        review::design_operation(result.ir(), "Corner round")["kind"],
        "pattern"
    );
    let op = review::design_operation(result.ir(), "Corner round");
    assert!(op["value"]["layout"]["value"]["plane"]["resolved"].is_null());
    assert!(op["value"]["layout"]["value"]["plane"]["inputs"]
        .to_string()
        .contains("selected"));
    assert!(result
        .report()
        .losses
        .iter()
        .any(
            |loss| loss.code.to_string() == "onshape/mirror.plane-unresolved"
                && loss.message.contains("SYNTHETIC_UNKNOWN")
        ));
    review::validate(result);
}
