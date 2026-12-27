// SPDX-License-Identifier: Apache-2.0
use crate::test_support::{fixture, projection, review};
use cadmpeg_core::json;
use serde_json::Value;

fn expression_bundle(kind: &str, parameters: &Value) -> Vec<u8> {
    projection::with_variables(
        &review::plate_bundle(kind, parameters),
        &[projection::variable(
            "pattern-factor",
            "factor",
            "NUMBER",
            "numberValue",
            "1",
        )],
        |response| {
            for row in response["features"][2]["parameters"]
                .as_array_mut()
                .unwrap()
            {
                if let Some(expression) = row.get_mut("expression") {
                    *expression = json!(format!("{} * #factor", expression.as_str().unwrap()));
                }
            }
        },
    )
}

fn query(key: &str, id: &str) -> Value {
    json!({"parameterId":key,"queries":[{"btType":"BTMIndividualQuery-138","deterministicIds":[id]}]})
}

#[test]
fn delete_face_maps_gap_closure_and_validates() {
    for (mode, heal) in [("HEAL", "extend"), ("LEAVE_OPEN", "open"), ("CAP", "fill")] {
        let result = review::decode(&review::plate_bundle(
            "deleteFace",
            &json!([
                query("entities", "opening"), {"parameterId":"deleteFaceType","value":mode}
            ]),
        ));
        let operation = review::design_operation(result.ir(), "Corner round");
        assert_eq!(operation["kind"], "delete_faces");
        assert_eq!(operation["value"]["heal"]["kind"], heal);
        review::validate(result);
    }
}

#[test]
fn split_maps_retained_intersection_tool_and_validates() {
    for kind in ["split", "splitPart"] {
        let result = review::decode(&review::plate_bundle(
            kind,
            &json!([
                query("targets", "target"), query("tool", "cutter"),
                {"parameterId":"splitType","value":"PART"},
                {"parameterId":"keepTools","value":true}
            ]),
        ));
        let operation = review::design_operation(result.ir(), "Corner round");
        assert_eq!(operation["kind"], "split");
        assert_eq!(operation["value"]["mode"]["kind"], "by_tools");
        assert_eq!(operation["value"]["mode"]["kept"]["kind"], "all");
        review::validate(result);
    }
}

#[test]
fn circular_pattern_maps_pitch_and_validates() {
    let result = review::decode(&expression_bundle(
        "circularPattern",
        &json!([
            query("entities", "opening"), query("axis", "upright"),
            {"parameterId":"patternType","value":"FACE"},
            {"parameterId":"angle","expression":"30 deg"},
            {"parameterId":"instanceCount","expression":"4"},
            {"parameterId":"equalSpace","value":false}
        ]),
    ));
    let operation = review::design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "pattern");
    assert_eq!(operation["value"]["seeds"]["kind"], "faces");
    assert_eq!(
        operation["value"]["layout"]["value"]["angular"]["spacing"]["kind"],
        "pitch"
    );
    let spacing = &operation["value"]["layout"]["value"]["angular"]["spacing"]["value"];
    assert_eq!(spacing["count"]["kind"], "parameter");
    assert_eq!(spacing["pitch"]["kind"], "parameter");
    review::validate(result);
}

fn pattern() -> Value {
    json!([
        query("entities", "opening"), query("axis", "upright"), query("direction", "upright"),
        {"parameterId":"patternType","value":"PART"},
        {"parameterId":"operationType","value":"NEW"},
        {"parameterId":"distance","expression":"8 mm"},
        {"parameterId":"angle","expression":"30 deg"},
        {"parameterId":"instanceCount","expression":"4"},
        {"parameterId":"equalSpace","value":false}
    ])
}

fn set(parameters: &mut Value, key: &str, value: &Value) {
    let rows = parameters.as_array_mut().unwrap();
    rows.retain(|row| row["parameterId"] != key);
    rows.push(json!({"parameterId":key,"value":value.clone()}));
}

#[test]
fn pattern_refusal_controls() {
    for (key, value, reason) in [
        ("operationType", json!("ADD"), "PART ADD"),
        ("operationType", json!("REMOVE"), "PART REMOVE"),
        ("operationType", json!("INTERSECT"), "PART INTERSECT"),
        ("isCentered", json!(true), "centered pattern"),
        ("patternType", json!("UNKNOWN"), "unknown patternType"),
    ] {
        for kind in ["linearPattern", "circularPattern"] {
            let mut parameters = pattern();
            set(&mut parameters, key, &value);
            let result = review::decode(&review::plate_bundle(kind, &parameters));
            assert_eq!(
                review::design_operation(result.ir(), "Corner round")["kind"],
                "unresolved"
            );
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains(reason)));
        }
    }
}

#[test]
fn part_add_patterns_with_an_empty_merge_scope_keep_their_instances_separate() {
    for kind in ["linearPattern", "circularPattern"] {
        for (default_scope, scope, expected) in [
            (Some(false), json!([]), "pattern"),
            (Some(true), json!([]), "unresolved"),
            (None, json!([]), "unresolved"),
            (
                Some(false),
                json!([{"deterministicIds":["opening"]}]),
                "unresolved",
            ),
        ] {
            let mut parameters = pattern();
            set(&mut parameters, "operationType", &json!("ADD"));
            match default_scope {
                Some(stored) => set(&mut parameters, "defaultScope", &json!(stored)),
                None => parameters
                    .as_array_mut()
                    .unwrap()
                    .retain(|row| row["parameterId"] != "defaultScope"),
            }
            parameters
                .as_array_mut()
                .unwrap()
                .push(json!({"parameterId":"booleanScope","queries":scope}));
            let result = review::decode(&review::plate_bundle(kind, &parameters));
            let operation = review::design_operation(result.ir(), "Corner round");
            assert_eq!(operation["kind"], expected, "{default_scope:?}");
            if expected == "pattern" {
                assert_eq!(operation["value"]["seeds"]["kind"], "bodies");
                assert_eq!(operation["value"]["seeds"]["join"], false);
                review::validate(result);
            }
        }
    }
}

#[test]
fn a_circular_pattern_takes_its_axis_from_a_cylindrical_face_only() {
    for (surface, expected) in [("CYLINDER", "pattern"), ("PLANE", "unresolved")] {
        let mut parameters = pattern();
        parameters
            .as_array_mut()
            .unwrap()
            .retain(|row| row["parameterId"] != "axis");
        parameters
            .as_array_mut()
            .unwrap()
            .push(query("axis", "barrel"));
        set(&mut parameters, "equalSpace", &json!(true));
        let bytes = review::edit(
            &review::plate_bundle("circularPattern", &parameters),
            |path, value| {
                if path == "partstudios/studio/bodydetails/2.json" {
                    value["bodies"][0]["faces"] = json!([{
                        "id":"barrel", "loops":[],
                        "surface":{"type":surface,"radius":0.004,
                            "origin":{"x":0.01,"y":0.0,"z":0.0},
                            "axis":{"x":0.0,"y":0.0,"z":1.0}}
                    }]);
                }
            },
        );
        let result = review::decode(&bytes);
        let operation = review::design_operation(result.ir(), "Corner round");
        assert_eq!(operation["kind"], expected, "{surface}");
        if expected == "pattern" {
            review::validate(result);
        }
    }
}

#[test]
fn pattern_requires_stored_defaults() {
    for (key, reason) in [
        ("patternType", "patternType is absent"),
        ("operationType", "operationType is absent"),
        ("equalSpace", "parameter equalSpace is missing"),
    ] {
        let mut parameters = pattern();
        parameters
            .as_array_mut()
            .unwrap()
            .retain(|row| row["parameterId"] != key);
        let result = review::decode(&review::plate_bundle("circularPattern", &parameters));
        assert!(result
            .report()
            .losses
            .iter()
            .any(
                |loss| loss.code.to_string() == "onshape/pattern.default-missing"
                    && loss.message.contains(reason)
            ));
    }
}

#[test]
fn malformed_parameter_lists_keep_unresolved_code() {
    for kind in ["linearPattern", "circularPattern", "split", "deleteFace"] {
        let mut parameters = pattern();
        parameters
            .as_array_mut()
            .unwrap()
            .push(query("entities", "duplicate"));
        let result = review::decode(&review::plate_bundle(kind, &parameters));
        let operation = review::design_operation(result.ir(), "Corner round");
        assert_eq!(operation["kind"], "unresolved");
        let losses: Vec<_> = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.message.ends_with("; subject: Corner round"))
            .collect();
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code.to_string(), "onshape/history.not-supported");
        assert!(losses[0].message.contains("feature parameter keys repeat"));
    }
}

#[test]
fn split_controls_and_extension() {
    for (key, value, accepted, reason) in [
        ("inactiveTrim", json!(false), true, "inactiveTrim"),
        ("activeTrim", json!(true), false, "activeTrim"),
        ("keepTools", json!(false), false, "tool: "),
        ("splitType", json!("FACE"), false, "projectionType"),
        ("extendToCompletion", json!(true), true, ""),
    ] {
        let mut parameters = json!([query("targets", "target"), query("tool", "cutter"), {"parameterId":"splitType","value":"PART"}, {"parameterId":"keepTools","value":true}]);
        set(&mut parameters, key, &value);
        let result = review::decode(&review::plate_bundle("splitPart", &parameters));
        let op = review::design_operation(result.ir(), "Corner round");
        assert_eq!(op["kind"], if accepted { "split" } else { "unresolved" });
        if key == "extendToCompletion" {
            assert_eq!(op["value"]["mode"]["tools"]["extend"]["kind"], "extended");
        } else {
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains(reason)));
        }
    }
    let result = review::decode(&review::plate_bundle(
        "deleteFace",
        &json!([query("entities", "opening"), {"parameterId":"deleteFaceType","value":"HEAL"}, {"parameterId":"includeFillet","value":true}]),
    ));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("adjacent fillet")));
}

#[test]
fn feature_pattern_seeds_require_projected_unsuppressed_timeline_members() {
    for mode in ["outside", "suppressed", "refused", "reapply"] {
        let mut parameters = pattern();
        set(&mut parameters, "patternType", &json!("FEATURE"));
        set(
            &mut parameters,
            "reapplyFeatures",
            &json!(mode == "reapply"),
        );
        let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
            if !path.ends_with("/features.json") {
                return;
            }
            let seed = if mode == "outside" {
                json!("outside")
            } else {
                value["features"][0]["featureId"].clone()
            };
            if mode == "suppressed" {
                value["features"][0]["suppressed"] = json!(true);
            }
            if mode == "refused" {
                value["features"][0]["featureType"] = json!("unknownFeature");
            }
            let mut rows = parameters.clone();
            rows.as_array_mut()
                .unwrap()
                .push(json!({"parameterId":"instanceFunction","featureIds":[seed]}));
            value["features"][2]["featureType"] = json!("linearPattern");
            value["features"][2]["parameters"] = rows;
        });
        let result = review::decode(&bytes);
        assert_eq!(
            review::design_operation(result.ir(), "Corner round")["kind"],
            "unresolved"
        );
        let reason = if mode == "reapply" {
            "reapplyFeatures"
        } else {
            "outside the preceding timeline"
        };
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains(reason)),
            "{mode}"
        );
    }
}

#[test]
fn a_suppressed_profile_sketch_still_precedes_its_extrude() {
    for flag in ["suppressed", "parentSuppressed"] {
        let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("/features.json") {
                value["features"][0][flag] = json!(true);
            }
        });
        let result = review::decode(&bytes);
        assert_eq!(
            review::design_operation(result.ir(), "Plate")["kind"],
            "extrude",
            "{flag}"
        );
        assert!(
            !result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains("does not precede")),
            "{flag}"
        );
    }
}

fn assert_turned(construction: &Value, resolved: &Value, picked: [f64; 3], reversed: bool) {
    assert_eq!(construction["inputs"][0]["reversed"], Value::Null);
    let (after, sign) = if reversed {
        (
            json!([{"kind": "flip", "value": {"kind": "literal", "value": true}}]),
            -1.0,
        )
    } else {
        (json!([]), 1.0)
    };
    assert_eq!(construction["after"], after);
    let [x, y, z] = picked.map(|component| sign * component);
    assert_eq!(*resolved, json!({"x": x, "y": y, "z": z}));
}

#[test]
fn linear_pattern_binds_both_runs_and_encodes_direction_once() {
    for kind in ["linearPattern", "circularPattern"] {
        for reversed in [false, true] {
            let mut parameters = pattern();
            set(&mut parameters, "oppositeDirection", &json!(reversed));
            set(&mut parameters, "hasSecondDir", &json!(true));
            set(&mut parameters, "oppositeDirectionTwo", &json!(reversed));
            parameters.as_array_mut().unwrap().extend([
                query("directionTwo", "upright"),
                json!({"parameterId":"distanceTwo","expression":"16 mm"}),
                json!({"parameterId":"instanceCountTwo","expression":"2"}),
            ]);
            let result = review::decode(&expression_bundle(kind, &parameters));
            let op = review::design_operation(result.ir(), "Corner round");
            assert_eq!(op["kind"], "pattern");
            let layout = &op["value"]["layout"]["value"];
            if kind == "linearPattern" {
                for name in ["first", "second"] {
                    let run = &layout[name];
                    let direction = &run["direction"];
                    assert_turned(direction, &direction["resolved"], [0.0, 0.0, 1.0], reversed);
                    assert_eq!(run["run"]["spacing"]["value"]["pitch"]["kind"], "parameter");
                    assert_eq!(run["run"]["spacing"]["value"]["count"]["kind"], "parameter");
                    assert_eq!(run["run"]["sides"]["kind"], "one");
                    let parameters =
                        cadmpeg_core::serde_erase::json::to_value(&result.ir().design.parameters)
                            .unwrap();
                    let parameters = parameters.as_array().unwrap();
                    for (field, text) in [
                        (
                            "pitch",
                            if name == "first" {
                                "8[mm] * $0"
                            } else {
                                "16[mm] * $0"
                            },
                        ),
                        ("count", if name == "first" { "4 * $0" } else { "2 * $0" }),
                    ] {
                        let id = &run["run"]["spacing"]["value"][field]["value"];
                        let parameter = parameters.iter().find(|p| &p["id"] == id).unwrap();
                        assert_eq!(parameter["definition"]["value"]["value"]["text"], text);
                        if field == "pitch" {
                            assert_eq!(parameter["unit"], json!([{"symbol":"mm","power":1}]));
                        }
                    }
                }
                assert_ne!(
                    layout["first"]["run"]["spacing"]["value"]["pitch"],
                    layout["second"]["run"]["spacing"]["value"]["pitch"]
                );
            } else {
                let axis = &layout["axis"];
                assert_turned(
                    axis,
                    &axis["resolved"]["direction"],
                    [0.0, 0.0, 1.0],
                    reversed,
                );
                assert_eq!(
                    layout["angular"]["spacing"]["value"]["pitch"]["kind"],
                    "parameter"
                );
            }
            review::validate(result);
        }
    }
}

fn with_face(surface: &Value) -> Vec<u8> {
    let parameters = json!([
        query("entities", "opening"), {"parameterId":"deleteFaceType","value":"HEAL"}
    ]);
    review::edit(
        &review::plate_bundle("deleteFace", &parameters),
        |path, value| {
            if path.ends_with("bodydetails/2.json") {
                value["bodies"][0]["faces"] =
                    json!([{"id":"opening","loops":[],"surface":surface.clone()}]);
            }
        },
    )
}

fn face_pick(bytes: &[u8]) -> Value {
    let result = review::decode(bytes);
    let operation = review::design_operation(result.ir(), "Corner round");
    operation["value"]["faces"]["picks"]["value"][0].clone()
}

#[test]
fn plane_face_witness_is_its_origin_and_normal_in_millimetres() {
    let pick = face_pick(&with_face(&json!({"type":"PLANE",
        "origin":{"x":0.0,"y":0.0,"z":0.002},"normal":{"x":0.0,"y":0.0,"z":1.0}})));
    assert_eq!(pick["witness"]["point"], json!({"x":0.0,"y":0.0,"z":2.0}));
    assert_eq!(
        pick["witness"]["direction"],
        json!({"x":0.0,"y":0.0,"z":1.0})
    );
    assert!(pick["witness"].get("surface").is_none());
}

#[test]
fn cylinder_axis_assumption_supplies_the_witness_direction() {
    let bytes = with_face(&json!({"type":"CYLINDER","radius":0.001,
        "origin":{"x":0.001,"y":0.0,"z":0.0},"axis":{"x":0.0,"y":0.0,"z":2.0}}));
    let result = review::decode(&bytes);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| crate::loss::OnshapeLossCode::CylinderAxisAssumed.matches(loss)));
    let pick = face_pick(&bytes);
    assert_eq!(pick["witness"]["point"], json!({"x":1.0,"y":0.0,"z":0.0}));
    assert_eq!(
        pick["witness"]["direction"],
        json!({"x":0.0,"y":0.0,"z":1.0})
    );
}

#[test]
fn unsupported_face_surface_has_no_witness_and_no_loss() {
    let supported = review::decode(&with_face(&json!({"type":"PLANE",
        "origin":{"x":0.0,"y":0.0,"z":0.0},"normal":{"x":0.0,"y":0.0,"z":1.0}})));
    let other = review::decode(&with_face(&json!({"type":"TORUS",
        "origin":{"x":0.0,"y":0.0,"z":0.0},"normal":{"x":0.0,"y":0.0,"z":1.0}})));
    let operation = review::design_operation(other.ir(), "Corner round");
    let pick = &operation["value"]["faces"]["picks"]["value"][0];
    assert!(pick.get("witness").is_none());
    let losses = |result: &cadmpeg_ir::codec::DecodeResult| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                !loss
                    .code
                    .to_string()
                    .starts_with("onshape/history.evaluation-")
            })
            .count()
    };
    assert_eq!(losses(&supported), losses(&other));
}

#[test]
fn split_part_one_side_charges_the_assumed_front_side() {
    for stated in [false, true] {
        let mut parameters = json!([
            query("targets", "target"), query("tool", "cutter"),
            {"parameterId":"splitType","value":"PART"},
            {"parameterId":"keepTools","value":true},
            {"parameterId":"keepBothSides","value":false}
        ]);
        if stated {
            parameters
                .as_array_mut()
                .unwrap()
                .push(json!({"parameterId":"keepFront","value":false}));
        }
        let result = review::decode(&review::plate_bundle("splitPart", &parameters));
        let op = review::design_operation(result.ir(), "Corner round");
        assert_eq!(op["kind"], "split");
        assert_eq!(
            op["value"]["mode"]["kept"]["value"]["side"],
            json!({"kind":"literal","value":true})
        );
        let assumed = result
            .report()
            .losses
            .iter()
            .any(|loss| crate::loss::OnshapeLossCode::SplitSideAssumed.matches(loss));
        assert!(assumed);
        review::validate(result);
    }
    let result = review::decode(&review::plate_bundle(
        "splitPart",
        &json!([
            query("targets", "target"), query("tool", "cutter"),
            {"parameterId":"splitType","value":"PART"},
            {"parameterId":"keepTools","value":true}
        ]),
    ));
    let op = review::design_operation(result.ir(), "Corner round");
    assert_eq!(op["value"]["mode"]["kept"]["kind"], "all");
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| crate::loss::OnshapeLossCode::SplitSideAssumed.matches(loss)));
    review::validate(result);
}

#[test]
fn split_part_side_and_non_solid_tools() {
    for front in [true, false] {
        for body_type in ["SHEET", "WIRE"] {
            let mut tool = query("tool", "cutter");
            tool["queries"][0]["bodyType"] = json!(body_type);
            let result = review::decode(&review::plate_bundle(
                "splitPart",
                &json!([
                    query("targets", "target"), tool,
                    {"parameterId":"splitType","value":"PART"},
                    {"parameterId":"keepBothSides","value":false},
                    {"parameterId":"keepFront","value":front}
                ]),
            ));
            let op = review::design_operation(result.ir(), "Corner round");
            assert_eq!(op["kind"], "split");
            assert_eq!(
                op["value"]["mode"]["kept"]["value"]["side"],
                json!({"kind":"literal","value":!front})
            );
            review::validate(result);
        }
    }
}

#[test]
fn split_face_projection_and_refusals() {
    for projection in ["NORMAL_TO_TARGET", "DIRECTION"] {
        let parameters = json!([
            query("faceTargets", "target"), query("faceTools", "cutter"),
            query("directionQuery", "upright"),
            {"parameterId":"splitType","value":"FACE"},
            {"parameterId":"projectionType","value":projection}
        ]);
        let result = review::decode(&review::plate_bundle("splitPart", &parameters));
        assert_eq!(
            review::design_operation(result.ir(), "Corner round")["kind"],
            "split"
        );
        review::validate(result);
        for key in ["useTrimmed", "keepToolSurfaces"] {
            let mut active = parameters.clone();
            set(&mut active, key, &json!(true));
            let result = review::decode(&review::plate_bundle("splitPart", &active));
            assert_eq!(
                review::design_operation(result.ir(), "Corner round")["kind"],
                "unresolved"
            );
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains(key)));
        }
    }
    let result = review::decode(&review::plate_bundle(
        "splitPart",
        &json!([
            query("targets", "target"), query("tool", "cutter"),
            {"parameterId":"splitType","value":"PART"}
        ]),
    ));
    assert_eq!(
        review::design_operation(result.ir(), "Corner round")["kind"],
        "unresolved"
    );
}

#[test]
fn split_sketch_tool_named_only_by_its_feature_id_keeps_all_pieces() {
    let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            let sketch = value["features"][0]["featureId"].clone();
            assert_eq!(value["features"][0]["btType"], "BTMSketch-151");
            value["features"][2]["featureType"] = json!("splitPart");
            value["features"][2]["parameters"] = json!([
                query("targets", "target"),
                {"parameterId":"tool","queries":[{"btType":"BTMIndividualQuery-138","deterministicIds":[sketch]}]},
                {"parameterId":"splitType","value":"PART"}
            ]);
        }
    });
    let result = review::decode(&bytes);
    let op = review::design_operation(result.ir(), "Corner round");
    assert_eq!(op["kind"], "split");
    assert_eq!(op["value"]["mode"]["kept"]["kind"], "all");
    review::validate(result);
}

#[test]
fn split_tool_consumption_reports_retained_bodies() {
    for (field, kind, body) in [
        ("bodyType", "SHEET", true),
        ("bodyType", "WIRE", true),
        ("entityType", "PLANE", false),
        ("entityType", "SKETCH", false),
        ("entityType", "FACE", false),
        ("entityType", "EDGE", false),
    ] {
        for keep in [None, Some(false), Some(true)] {
            let mut tool = query("tool", "cutter");
            tool["queries"][0][field] = json!(kind);
            let mut parameters = json!([
                query("targets", "target"), tool,
                {"parameterId":"splitType","value":"PART"}
            ]);
            if let Some(keep) = keep {
                set(&mut parameters, "keepTools", &json!(keep));
            }
            let result = review::decode(&review::plate_bundle("splitPart", &parameters));
            assert_eq!(
                review::design_operation(result.ir(), "Corner round")["kind"],
                "split"
            );
            let losses: Vec<_> = result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code.to_string() == "onshape/split.consumed-tool-retained")
                .collect();
            assert_eq!(
                losses.len(),
                usize::from(body && keep != Some(true)),
                "{kind} {keep:?}"
            );
            for loss in losses {
                assert!(loss.message.contains("cutter"));
            }
            review::validate(result);
        }
    }
}

#[test]
fn circular_feature_patterns_account_for_whole_feature_selection() {
    for whole in [None, Some(true), Some(false)] {
        for (equal, angle, spacing) in [
            (true, "360 deg", "span"),
            (true, "120 deg", "span"),
            (false, "30 deg", "pitch"),
        ] {
            let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
                if !path.ends_with("/features.json") {
                    return;
                }
                let seed = value["features"][1]["featureId"].clone();
                let mut parameters = json!([
                    {"parameterId":"patternType","value":"FEATURE"},
                    {"parameterId":"instanceFunction","featureIds":[seed]},
                    {"parameterId":"reapplyFeatures","value":false},
                    query("axis", "upright"),
                    {"parameterId":"angle","expression":angle},
                    {"parameterId":"instanceCount","expression":"4"},
                    {"parameterId":"equalSpace","value":equal},
                    {"parameterId":"isCentered","value":false},
                    {"parameterId":"oppositeDirection","value":false},
                    {"parameterId":"skipInstances","value":true}
                ]);
                if let Some(whole) = whole {
                    set(&mut parameters, "fullFeaturePattern", &json!(whole));
                }
                value["features"][2]["featureType"] = json!("circularPattern");
                value["features"][2]["parameters"] = parameters;
            });
            let result = review::decode(&bytes);
            let op = review::design_operation(result.ir(), "Corner round");
            assert_eq!(
                result.report().losses.iter().any(|loss| {
                    loss.code.to_string() == "onshape/history.parameter-not-projected"
                        && loss.message.contains("fullFeaturePattern")
                }),
                whole == Some(false),
                "{whole:?}: {:?}",
                result.report().losses
            );
            {
                assert_eq!(op["kind"], "pattern");
                assert_eq!(op["value"]["seeds"]["kind"], "features");
                assert_eq!(op["value"]["seeds"]["method"]["kind"], "identical");
                assert_eq!(
                    op["value"]["layout"]["value"]["angular"]["spacing"]["kind"],
                    spacing
                );
                assert!(result.report().losses.iter().any(|loss| {
                    loss.code.to_string() == "onshape/history.parameter-not-projected"
                        && loss.message.contains("skipInstances")
                }));
                for key in [
                    "instanceFunction",
                    "reapplyFeatures",
                    "equalSpace",
                    "isCentered",
                ] {
                    assert!(
                        !result.report().losses.iter().any(|loss| {
                            loss.code.to_string() == "onshape/history.parameter-not-projected"
                                && loss.message.contains(key)
                        }),
                        "{key}: {:?}",
                        result.report().losses
                    );
                }
            }
            review::validate(result);
        }
    }
}

#[test]
fn circular_feature_pattern_refusals_preserve_native_parameters() {
    for mode in ["later", "missing", "reapply", "centered", "malformed"] {
        let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
            if !path.ends_with("/features.json") {
                return;
            }
            let seed = match mode {
                "later" => {
                    let mut later = value["features"][1].clone();
                    later["featureId"] = json!("LaterExtrude");
                    later["name"] = json!("Later extrude");
                    value["features"].as_array_mut().unwrap().push(later);
                    json!("LaterExtrude")
                }
                "missing" => json!("MissingFeature"),
                _ => value["features"][1]["featureId"].clone(),
            };
            value["features"][2]["featureType"] = json!("circularPattern");
            value["features"][2]["parameters"] = json!([
                {"parameterId":"patternType","value":"FEATURE"},
                {"parameterId":"instanceFunction","featureIds":[seed]},
                {"parameterId":"reapplyFeatures","value":mode == "reapply"},
                {"parameterId":"fullFeaturePattern","value":if mode == "malformed" {json!("invalid")} else {json!(true)}},
                query("axis", "upright"),
                {"parameterId":"angle","expression":"120 deg"},
                {"parameterId":"instanceCount","expression":"4"},
                {"parameterId":"equalSpace","value":true},
                {"parameterId":"isCentered","value":mode == "centered"}
            ]);
        });
        let result = review::decode(&bytes);
        assert_eq!(
            review::design_operation(result.ir(), "Corner round")["kind"],
            "unresolved",
            "{mode}"
        );
        let reason = match mode {
            "later" | "missing" => "outside the preceding timeline",
            "reapply" => "reapplyFeatures requires",
            "centered" => "centered pattern count and extent are unresolved",
            _ => "fullFeaturePattern",
        };
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains(reason)),
            "{mode}: {:?}",
            result.report().losses
        );
        if mode == "centered" {
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.to_string() == "onshape/pattern.centered-unresolved"));
        }
        review::validate(result);
    }
}

#[test]
fn linear_feature_pattern_directions_and_refusals() {
    for (second, reversed, direction, seed, kind, reason) in [
        (false, false, "upright", "Plate", "FEATURE", None),
        (true, false, "upright", "Plate", "FEATURE", None),
        (false, true, "upright", "Plate", "FEATURE", None),
        (
            false,
            false,
            "missing",
            "Plate",
            "FEATURE",
            Some("directionOne"),
        ),
        (
            false,
            false,
            "upright",
            "missing",
            "FEATURE",
            Some("missing"),
        ),
    ] {
        let parameters = json!([
            {"btType":"BTMParameterEnum-145","parameterId":"patternType","value":kind},
            {"btType":"BTMParameterFeatureList-1749","parameterId":"instanceFunction","featureIds":[seed]},
            query("directionOne", direction),
            {"parameterId":"distance","expression":"8 mm"},
            {"parameterId":"instanceCount","expression":"4"},
            {"parameterId":"oppositeDirection","value":reversed},
            {"parameterId":"hasSecondDir","value":second},
            query("directionTwo", "upright"),
            {"parameterId":"distanceTwo","expression":"16 mm"},
            {"parameterId":"instanceCountTwo","expression":"2"},
            {"parameterId":"oppositeDirectionTwo","value":false}
        ]);
        let result = review::decode(&review::plate_bundle("linearPattern", &parameters));
        let op = review::design_operation(result.ir(), "Corner round");
        if let Some(reason) = reason {
            assert_eq!(op["kind"], "unresolved");
            assert!(result.report().losses.iter().any(|loss| {
                loss.message.contains(reason)
                    && (reason != "directionOne"
                        || loss.code.to_string() == "onshape/history.design-operation-unresolved")
            }));
        } else {
            assert_eq!(op["kind"], "pattern", "{:?}", result.report().losses);
            assert_eq!(op["value"]["seeds"]["kind"], "features");
            let layout = &op["value"]["layout"]["value"];
            let direction = &layout["first"]["direction"];
            assert_turned(direction, &direction["resolved"], [0.0, 0.0, 1.0], reversed);
            assert_eq!(!layout["second"].is_null(), second);
        }
        review::validate(result);
    }
}

#[test]

fn cylinder_without_axis_charges_loss_and_has_no_direction() {
    let bytes = with_face(&json!({"type":"CYLINDER","radius":0.001,
        "origin":{"x":0.001,"y":0.0,"z":0.0},
        "normal":{"x":0.0,"y":0.0,"z":1.0}}));
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "Corner round");
    let pick = &operation["value"]["faces"]["picks"]["value"][0];
    assert!(pick["witness"].get("direction").is_none());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| crate::loss::OnshapeLossCode::CylinderAxisMissing.matches(loss)));
}

#[test]
fn sheet_metal_unfold_fixed_face_has_an_input_witness() {
    sheet_metal_face_witness("sheetMetalUnfold", "holdEntity", true);
}

#[test]
fn sheet_metal_refold_selected_face_has_an_input_witness() {
    sheet_metal_face_witness("sheetMetalRefold", "toRefold", false);
}

fn sheet_metal_face_witness(kind: &str, key: &str, unfold: bool) {
    let bytes = review::edit(
        &with_face(&json!({"type":"PLANE",
            "origin":{"x":0.0,"y":0.0,"z":0.002},
            "normal":{"x":0.0,"y":0.0,"z":1.0}})),
        |path, value| {
            if path.ends_with("/features.json") {
                value["features"][2]["featureType"] = json!(kind);
                value["features"][2]["parameters"] = if unfold {
                    json!([query(key, "opening"), {"parameterId":"unfoldAll","value":true}])
                } else {
                    json!([query(key, "opening")])
                };
            }
        },
    );
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "sheet_metal");
    let value = &operation["value"]["kind"]["value"];
    let selection = if unfold {
        &value["fixed"]
    } else {
        &value["bends"]
    };
    let witness = &selection["picks"]["value"][0]["witness"];
    assert_eq!(witness["point"], json!({"x":0.0,"y":0.0,"z":2.0}));
    assert_eq!(witness["direction"], json!({"x":0.0,"y":0.0,"z":1.0}));
}

#[test]
fn a_revolve_axis_on_a_cylindrical_face_keeps_its_dependency_and_no_fallback_loss() {
    let bytes = review::edit(
        &crate::test_support::fixture("plate-fillet"),
        |path, value| {
            if path.ends_with("/features.json") {
                value["features"][2]["featureType"] = json!("revolve");
                value["features"][2]["parameters"] = json!([
                    {"parameterId":"bodyType","value":"SOLID"},
                    {"parameterId":"operationType","value":"NEW"},
                    {"parameterId":"entities","queries":[
                        {"btType":"BTMIndividualSketchRegionQuery-140","featureId":"Base sketch"}]},
                    {"parameterId":"axis","queries":[{"deterministicIds":["barrel"]}]},
                    {"parameterId":"revolveType","value":"FULL"}
                ]);
            }
            if path.ends_with("/bodydetails/2.json") {
                value["bodies"][0]["faces"] = json!([{
                    "id":"barrel", "loops":[],
                    "surface":{"type":"CYLINDER","radius":0.004,
                        "origin":{"x":0.0,"y":-1.0,"z":0.0},
                        "axis":{"x":1.0,"y":0.0,"z":0.0}}
                }]);
            }
        },
    );
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "revolve", "{:?}", result.report().losses);
    assert!(
        !result.report().losses.iter().any(|loss| {
            loss.code.to_string() == "onshape/history.not-supported"
                && loss.message.ends_with("subject: Corner round")
        }),
        "{:?}",
        result.report().losses
    );
    review::validate(result);
}

#[test]
fn linear_patterns_use_default_plane_normals_for_each_seed_form() {
    for kind in ["PART", "FEATURE", "FACE"] {
        for (plane, expected) in [
            ("Top", [0.0, 0.0, 1.0]),
            ("Front", [0.0, -1.0, 0.0]),
            ("Right", [1.0, 0.0, 0.0]),
        ] {
            let mut parameters = pattern();
            set(&mut parameters, "patternType", &json!(kind));
            if kind == "FEATURE" {
                set(&mut parameters, "fullFeaturePattern", &json!(true));
            }
            set(&mut parameters, "hasSecondDir", &json!(true));
            set(&mut parameters, "oppositeDirectionTwo", &json!(true));
            for key in ["directionOne", "directionTwo"] {
                parameters.as_array_mut().unwrap().push(json!({
                    "parameterId":key,
                    "queries":[{"deterministicIds":["synthetic-plane"],"queryString":format!(
                        "query=dummyQuery(id+\"{plane}.planeOp\",EntityType.FACE);"
                    )}]
                }));
            }
            parameters.as_array_mut().unwrap().extend([
                json!({"parameterId":"instanceFunction","featureIds":["Plate"]}),
                json!({"parameterId":"distanceTwo","expression":"16 mm"}),
                json!({"parameterId":"instanceCountTwo","expression":"2"}),
            ]);
            let result = review::decode(&review::plate_bundle("linearPattern", &parameters));
            let op = review::design_operation(result.ir(), "Corner round");
            assert_eq!(op["kind"], "pattern", "{kind} {plane}");
            assert!(!result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains("fullFeaturePattern")));
            for run in ["first", "second"] {
                let direction = &op["value"]["layout"]["value"][run]["direction"];
                assert_turned(direction, &direction["resolved"], expected, run == "second");
            }
            review::validate(result);
        }
    }
}

fn input_face_split(target: &str, tool: &Value) -> Vec<u8> {
    review::edit(
        &review::plate_bundle(
            "splitPart",
            &json!([
                query("targets", target), tool,
                {"parameterId":"splitType","value":"PART"}
            ]),
        ),
        |path, value| {
            if path.ends_with("/bodydetails/2.json") {
                value["bodies"][0]["faces"] = json!([{
                    "id":"splitter",
                    "surface":{"type":"PLANE","origin":{"x":0,"y":0,"z":0},
                        "normal":{"x":0,"y":0,"z":1}},
                    "loops":[]
                }]);
            }
        },
    )
}

#[test]
fn split_part_resolves_unclassified_face_at_input() {
    let result = review::decode(&input_face_split("body", &query("tool", "splitter")));
    let op = review::design_operation(result.ir(), "Corner round");
    assert_eq!(op["kind"], "split");
    assert_eq!(op["value"]["mode"]["method"]["kind"], "intersect");
    assert_eq!(op["value"]["mode"]["kept"]["kind"], "all");
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| crate::loss::OnshapeLossCode::SplitDeleteFaceNotSupported.matches(loss)));
    review::validate(result);
}

#[test]
fn split_part_refuses_operands_absent_at_input() {
    for (target, ids, parameter) in [
        ("missing", vec!["splitter"], "targets"),
        ("body", vec!["missing"], "tool"),
        ("body", vec!["splitter", "missing"], "tool"),
        ("body", vec!["body"], "tool"),
        ("body", vec![], "tool"),
    ] {
        let mut tool = query("tool", "splitter");
        tool["queries"][0]["deterministicIds"] = json!(ids);
        let result = review::decode(&input_face_split(target, &tool));
        assert_eq!(
            review::design_operation(result.ir(), "Corner round")["kind"],
            "unresolved"
        );
        assert!(result.report().losses.iter().any(|loss| {
            crate::loss::OnshapeLossCode::SplitDeleteFaceNotSupported.matches(loss)
                && loss.message.contains(parameter)
        }));
    }
}

#[test]
fn split_default_plane_intersects_faces_and_checks_body_targets() {
    for (kind, target, tool) in [
        ("FACE", "faceTargets", "faceTools"),
        ("PART", "targets", "tool"),
    ] {
        for plane in ["Top", "Front", "Right", "unknown-plane"] {
            let parameters = json!([
                query(target, "target"),
                {"parameterId":tool,"queries":[{
                    "btType":"BTMIndividualQuery-138",
                    "queryString":format!("query=dummyQuery(id+\"{plane}.planeOp\",EntityType.FACE);"),
                    "deterministicIds":["construction-face"]
                }]},
                {"parameterId":"splitType","value":kind}
            ]);
            let result = review::decode(&review::plate_bundle("splitPart", &parameters));
            let op = review::design_operation(result.ir(), "Corner round");
            let accepted = kind == "FACE" && plane != "unknown-plane";
            assert_eq!(op["kind"], if accepted { "split" } else { "unresolved" });
            if accepted {
                assert_eq!(op["value"]["mode"]["method"]["kind"], "intersect");
                review::validate(result);
            }
        }
    }
}

fn keep_side_split(plane: &str, both: bool, front: bool) -> Vec<u8> {
    let tool = json!({"parameterId":"tool","queries":[{
        "btType":"BTMIndividualQuery-138",
        "queryString":format!("query=dummyQuery(id+\"{plane}.planeOp\",EntityType.FACE);"),
        "deterministicIds":["construction-face"]
    }]});
    review::edit(&input_face_split("body", &tool), |path, value| {
        if path.ends_with("/features.json") {
            let parameters = value["features"][2]["parameters"].as_array_mut().unwrap();
            parameters.push(json!({"parameterId":"keepBothSides","value":both}));
            parameters.push(json!({"parameterId":"keepFront","value":front}));
        }
    })
}

#[test]
fn split_plane_part_keeps_both_or_one_side() {
    for (both, front) in [(true, false), (false, false), (false, true)] {
        let bytes = keep_side_split("Top", both, front);
        let result = review::decode(&bytes);
        let op = review::design_operation(result.ir(), "Corner round");
        assert_eq!(op["kind"], "split");
        assert_eq!(
            op["value"]["mode"]["kept"]["kind"],
            if both { "all" } else { "side" }
        );
        review::validate(result);
    }
}

#[test]
fn split_plane_face_intersects_with_stored_projection_controls() {
    for projection in ["NORMAL_TO_TARGET", "DIRECTION"] {
        for sketch_direction in [false, true] {
            let parameters = json!([
                query("faceTargets", "target"),
                {"parameterId":"faceTools","queries":[{
                    "btType":"BTMIndividualQuery-138",
                    "queryString":"query=dummyQuery(id+\"Top.planeOp\",EntityType.FACE);",
                    "deterministicIds":["construction-face"]
                }]},
                {"parameterId":"splitType","value":"FACE"},
                {"parameterId":"projectionType","value":projection},
                {"parameterId":"useSketchPlaneDirection","value":sketch_direction},
                {"parameterId":"directionQuery","queries":[]}
            ]);
            let result = review::decode(&review::plate_bundle("splitPart", &parameters));
            let op = review::design_operation(result.ir(), "Corner round");
            assert_eq!(op["kind"], "split");
            assert_eq!(op["value"]["mode"]["method"]["kind"], "intersect");
            assert_eq!(op["value"]["mode"]["tools"]["kind"], "plane");
            review::validate(result);
        }
    }
}

#[test]
fn split_front_plane_keeps_the_side_of_the_stored_front_normal() {
    for (plane, opposite) in [("Top", false), ("Front", true), ("Right", false)] {
        for front in [false, true] {
            let bytes = keep_side_split(plane, false, front);
            let result = review::decode(&bytes);
            let mode = &review::design_operation(result.ir(), "Corner round")["value"]["mode"];
            assert_eq!(mode["tools"]["kind"], "plane");
            assert_eq!(
                mode["kept"]["value"]["side"],
                json!({"kind":"literal","value":front == opposite})
            );
            review::validate(result);
        }
    }
}

#[test]
fn split_face_tracks_an_earlier_offset_plane_and_refuses_inactive_planes() {
    for (mode, offset) in [
        ("earlier", "2 mm"),
        ("earlier", "9 mm"),
        ("later", "2 mm"),
        ("suppressed", "2 mm"),
    ] {
        let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
            if !path.ends_with("/features.json") {
                return;
            }
            value["features"][2]["featureType"] = json!("split");
            value["features"][2]["parameters"] = json!([
                query("faceTargets", "target"),
                {"parameterId":"faceTools","queries":[{
                    "btType":"BTMIndividualQuery-138",
                    "queryString":"query=dummyQuery(id+\"split-datum.planeOp\",EntityType.FACE);",
                    "deterministicIds":["construction-face"]
                }]},
                {"parameterId":"splitType","value":"FACE"}
            ]);
            let plane = json!({
                "btType":"BTMFeature-134","featureId":"split-datum","name":"Split datum",
                "featureType":"cPlane","suppressed":mode == "suppressed","parameters":[
                    {"parameterId":"cplaneType","value":"OFFSET"},
                    {"parameterId":"entities","queries":[{
                        "btType":"BTMIndividualCreatedByQuery-137","featureId":"Top"
                    }]},
                    {"parameterId":"offset","expression":offset},
                    {"parameterId":"oppositeDirection","value":false}
                ]
            });
            let features = value["features"].as_array_mut().unwrap();
            let index = if mode == "later" { features.len() } else { 2 };
            features.insert(index, plane);
        });
        let result = review::decode(&bytes);
        let op = review::design_operation(result.ir(), "Corner round");
        assert_eq!(
            op["kind"],
            if mode == "earlier" {
                "split"
            } else {
                "unresolved"
            }
        );
        if mode == "earlier" {
            assert_eq!(op["value"]["mode"]["tools"]["kind"], "plane");
            review::validate(result);
        }
    }
}

#[test]
fn split_part_datum_plane_preserves_dependency_with_inactive_path_control() {
    use std::io::{Cursor, Read, Write};
    let base = fixture("plate-fillet");
    let mut zip = zip::ZipArchive::new(Cursor::new(&base)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    let mut state2 = Vec::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut buf = Vec::new();
        file.read_to_end(&mut buf).unwrap();
        if name == "partstudios/studio/bodydetails/2.json" {
            state2 = buf.clone();
        } else if name == "partstudios/studio/bodydetails/index.json" {
            buf = br#"[2,3]"#.to_vec();
        } else if name.ends_with("/features.json") {
            let mut value: Value = cadmpeg_core::serde_erase::json::from_slice(&buf).unwrap();
            value["features"][2]["featureType"] = json!("split");
            value["features"][2]["parameters"] = json!([
                query("targets", "body"),
                {"parameterId":"tool","queries":[{
                    "btType":"BTMIndividualQuery-138",
                    "queryString":"query=dummyQuery(id+\"split-datum.planeOp\",EntityType.FACE);",
                    "deterministicIds":["construction-face"]
                }]},
                {"parameterId":"splitType","value":"PART"},
                {"parameterId":"path","value":false}
            ]);
            let plane = json!({
                "btType":"BTMFeature-134","featureId":"split-datum","name":"Split datum",
                "featureType":"cPlane","suppressed":false,"parameters":[
                    {"parameterId":"cplaneType","value":"OFFSET"},
                    {"parameterId":"entities","queries":[{
                        "btType":"BTMIndividualCreatedByQuery-137","featureId":"Top"
                    }]},
                    {"parameterId":"offset","expression":"2 mm"},
                    {"parameterId":"oppositeDirection","value":false}
                ]
            });
            value["features"].as_array_mut().unwrap().insert(2, plane);
            value["rollbackIndex"] = json!(4);
            buf = cadmpeg_core::serde_erase::json::to_vec(&value).unwrap();
        }
        out.start_file(name, opts).unwrap();
        out.write_all(&buf).unwrap();
    }
    out.start_file("partstudios/studio/bodydetails/3.json", opts)
        .unwrap();
    out.write_all(&state2).unwrap();
    let bytes = out.finish().unwrap().into_inner();
    let result = review::decode(&bytes);
    let op = review::design_operation(result.ir(), "Corner round");
    assert_eq!(op["kind"], "split", "{:?}", result.report().losses);
    assert_eq!(op["value"]["mode"]["tools"]["kind"], "plane");
}
