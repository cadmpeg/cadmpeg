// SPDX-License-Identifier: Apache-2.0
//! Every Part Studio states its design layer (§5.1, §5.2, §5.10, §6), and a
//! CADIR write carries its features and sketches in that layer.
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;

use crate::reader::id;
use crate::test_support::fixture;
use crate::test_support::projection::changed_fixture;
use crate::test_support::review::{
    cadir_round_trip, decode, design_operation, omitted, validate, wire,
};

#[test]
fn a_part_studio_without_a_thin_extrude_states_its_timeline() {
    let result = decode(&fixture("plate-fillet"));
    let ir = result.ir();
    let wire = wire(&result);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope: {:?}", result.report().losses);
    };
    assert_eq!(
        json::to_value(&scope.definition).unwrap(),
        wire["model"]["product_definitions"][0]["id"]
    );
    assert_eq!(
        wire["design"]["containers"][0]["value"]["members"],
        json!(["Base sketch", "Plate", "Corner round"]
            .map(|name| json!({"kind":"feature","value":id("feature", name)})))
    );
    assert_eq!(
        wire["design"]["containers"][0]["value"]["rollback"],
        json!({"kind":"end"})
    );
    assert_eq!(
        design_operation(ir, "Base sketch"),
        json!({"kind":"sketch","value":id("sketch", "Base sketch")})
    );
    let plate = design_operation(ir, "Plate");
    assert_eq!(plate["kind"], "extrude");
    assert_eq!(
        plate["value"]["profile"]["picks"]["value"],
        json!([{"target":{"kind":"sketch","value":id("sketch", "Base sketch")}}])
    );
    assert_eq!(
        plate["value"]["span"],
        json!({"kind":"between","start":{"kind":"at_origin"},
            "end":{"kind":"amount","value":{"kind":"literal","value":2.0}}})
    );
    assert_eq!(
        plate["value"]["output"]["boolean"],
        json!({"kind":"new_body"})
    );
    let fillet = design_operation(ir, "Corner round");
    assert_eq!(fillet["kind"], "fillet");
    let set = &fillet["value"]["sets"][0];
    assert_eq!(
        set["section"]["size"],
        json!({"kind":"radius","value":{"kind":"literal","value":1.0}})
    );
    let [edge] = set["edges"]["picks"]["value"]
        .as_array()
        .unwrap()
        .as_slice()
    else {
        panic!("one edge pick: {set}");
    };
    assert_eq!(
        edge["target"],
        json!({"kind":"native","value":{"within":{"kind":"feature","value":"onshape:model:feature#Plate"}}})
    );
    assert_eq!(
        edge["native"],
        json!({"codec":"onshape","value":{"kind":"text","value":"upright"}})
    );
    assert_eq!(edge["witness"]["point"], json!({"x":0.0,"y":0.0,"z":1.0}));
    assert_eq!(
        edge["witness"]["direction"],
        json!({"x":0.0,"y":0.0,"z":1.0})
    );
    assert_eq!(
        edge["witness"]["endpoints"],
        json!([{"x":0.0,"y":0.0,"z":0.0},{"x":0.0,"y":0.0,"z":2.0}])
    );
    assert!(!result.report().losses.iter().any(|loss| {
        crate::loss::OnshapeLossCode::DesignOperationUnresolved.matches(loss)
            && loss.message.ends_with("subject: Corner round")
    }));
    let names: Vec<_> = ir.design.names.entries().iter().collect();
    let [(cadmpeg_ir::design::refs::EntityRef::Body(body), entry)] = names.as_slice() else {
        panic!("one body name: {names:?}");
    };
    assert_eq!(body, &ir.geometry.bodies[0].id);
    assert_eq!(
        json::to_value(&entry.name).unwrap(),
        json!({"kind":"generated","value":{"kind":"body","feature":id("feature", "Plate"),"role":{"kind":"body"}}})
    );
    assert_eq!(ir.design.sketches.len(), 1);
    // The four lines, and the two ends of the line the length constraint
    // dimensions.
    assert_eq!(ir.design.sketch_entities.len(), 6);
    assert_eq!(ir.design.sketch_constraints.len(), 2);
    validate(result);
}

#[test]
fn a_cadir_write_carries_the_restated_features_and_sketches() {
    let result = decode(&fixture("plate-fillet"));
    let (written, losses) = cadir_round_trip(&result);
    assert_eq!(written.design.features, result.ir().design.features);
    assert_eq!(written.design.sketches, result.ir().design.sketches);
    assert_eq!(
        written.design.sketch_entities,
        result.ir().design.sketch_entities
    );
    assert!(omitted(&losses, &id("feature", "Base sketch")).is_empty());
    assert!(omitted(&losses, &id("feature", "Plate")).is_empty());
}

#[test]
fn a_revolve_about_a_sketch_line_states_its_axis_pick() {
    let result = decode(&fixture("revolve"));
    let ring = design_operation(result.ir(), "Ring");
    assert_eq!(ring["kind"], "revolve", "{:?}", result.report().losses);
    assert_eq!(
        ring["value"]["span"],
        json!({"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"through_all"}})
    );
    let axis = &ring["value"]["axis"];
    assert_eq!(
        axis["inputs"][0]["role"],
        json!({"subject":"whole","relation":{"kind":"coincident"}})
    );
    assert_eq!(
        axis["inputs"][0]["reference"]["value"]["picks"]["value"][0]["target"],
        json!({"kind":"sketch_entity","value":id("entity", "Ring sketch/axis")})
    );
    assert_eq!(
        axis["resolved"]["direction"],
        json!({"x":0.0,"y":1.0,"z":0.0})
    );
    validate(result);
}

fn variable_depth() -> Vec<u8> {
    crate::test_support::projection::with_variables(
        &fixture("plate-fillet"),
        &[crate::test_support::projection::variable(
            "width-variable",
            "width",
            "LENGTH",
            "lengthValue",
            "3 mm",
        )],
        |response| {
            let parameters = response["features"][1]["parameters"]
                .as_array_mut()
                .unwrap();
            let index = parameters
                .iter()
                .position(|parameter| parameter["parameterId"] == "depth")
                .unwrap();
            let mut depth = parameters.remove(index);
            depth["expression"] = json!("#width * 2");
            parameters.insert(2, depth);
        },
    )
}

#[test]
fn variables_and_owned_dimensions_are_design_parameters() {
    let result = decode(&variable_depth());
    let ir = result.ir();
    let wire = wire(&result);
    let parameter = |owner: Option<&str>| {
        wire["design"]["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p.pointer("/owner/value").and_then(|o| o.as_str()) == owner)
            .unwrap_or_else(|| panic!("{owner:?}: {:?}", result.report().losses))
            .clone()
    };
    let width = parameter(None);
    assert_eq!(width["id"], id("parameter", "width-variable"));
    assert_eq!(width["name"], "width");
    assert_eq!(width["position"], 0);
    assert_eq!(
        width["definition"],
        json!({"kind":"expression","value":{"kind":"neutral","value":{"text":"3[mm]","refs":[],"measures":[]}}})
    );
    assert!(width.get("value").is_none());
    let plate = id("feature", "Plate");
    let depth = parameter(Some(&plate));
    assert_eq!(depth["position"], 2);
    assert_eq!(
        depth["definition"]["value"]["value"],
        json!({"text":"$0 * 2","refs":[{"target":{"kind":"parameter","value":id("parameter", "width-variable")}}],"measures":[]})
    );
    assert!(depth.get("value").is_none());
    assert_eq!(
        design_operation(ir, "Plate")["value"]["span"]["end"]["value"],
        json!({"kind":"parameter","value":depth["id"]})
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| { crate::loss::OnshapeLossCode::ParameterExpressionText.matches(loss) }));
    validate(result);
}

#[test]
fn a_cadir_write_carries_the_restated_parameters() {
    let result = decode(&variable_depth());
    let (written, losses) = cadir_round_trip(&result);
    assert_eq!(written.design.parameters, result.ir().design.parameters);
    assert!(!result.ir().design.parameters.is_empty());
    let evaluated = id("parameter", "Base sketch/length");
    assert!(omitted(&losses, &evaluated).is_empty());
}

#[test]
fn sketch_constraints_are_design_relations_on_stated_points() {
    let result = decode(&fixture("plate-fillet"));
    let wire = wire(&result);
    let constraint = |native: &str| {
        wire["design"]["sketch_constraints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id("constraint", native))
            .unwrap()
            .clone()
    };
    let line = id("entity", "Base sketch/line0");
    assert_eq!(
        constraint("Base sketch/horizontal")["relation"],
        json!({"kind":"horizontal","value":{"a":{"kind":"entity","value":line}}})
    );
    let length = constraint("Base sketch/length");
    assert_eq!(length["relation"]["kind"], "distance");
    assert_eq!(
        length["relation"]["value"]["a"],
        json!({"kind":"entity","value":format!("{line}.start")})
    );
    assert_eq!(
        length["relation"]["value"]["b"],
        json!({"kind":"entity","value":format!("{line}.end")})
    );
    assert_eq!(
        length["relation"]["value"]["value"],
        json!({"kind":"parameter","value":id("parameter", "Base sketch/length")})
    );
    let end = wire["design"]["sketch_entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == format!("{line}.end"))
        .unwrap();
    assert_eq!(
        end["definition"],
        json!({"kind":"free","value":{"kind":"point","value":{"u":20.0,"v":0.0}}})
    );
    assert_eq!(end["roles"], json!([{"of":line,"role":{"kind":"end"}}]));
    assert_eq!(
        end["native"],
        json!({"codec":"onshape","value":{"kind":"text","value":"line0.end"}})
    );
    validate(result);
}

#[test]
fn a_clockwise_arc_end_keeps_the_stored_point_id_of_its_geometric_end() {
    let bytes = crate::test_support::review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            let sketch = &mut value["features"][0];
            sketch["entities"].as_array_mut().unwrap().push(json!({
                "btType":"BTMSketchCurveSegment-155","entityId":"bend",
                "startPointId":"bend.from","endPointId":"bend.to","centerId":"bend.middle",
                "startParam":0.0,"endParam":std::f64::consts::FRAC_PI_2,
                "geometry":{"btType":"BTCurveGeometryCircle-115","xCenter":0.0,"yCenter":0.0,
                    "radius":0.005,"xDir":1.0,"yDir":0.0,"clockwise":true}
            }));
            sketch["constraints"].as_array_mut().unwrap().push(json!({
                "btType":"BTMSketchConstraint-2","constraintType":"COINCIDENT","entityId":"joined",
                "parameters":[
                    {"btType":"BTMParameterString-149","parameterId":"localFirst","value":"bend.from"},
                    {"btType":"BTMParameterString-149","parameterId":"localSecond","value":"line0.start"}
                ]
            }));
        }
    });
    let result = decode(&bytes);
    let wire = wire(&result);
    let arc = id("entity", "Base sketch/bend");
    let point = wire["design"]["sketch_entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["native"]["value"]["value"] == "bend.from")
        .unwrap_or_else(|| panic!("{:?}", result.report().losses));
    assert_eq!(point["id"], format!("{arc}.end"));
    assert_eq!(point["roles"], json!([{"of":arc,"role":{"kind":"end"}}]));
    // The arc runs clockwise from angle 0, so Onshape's start point is at
    // (5, 0) and the counterclockwise curve ends there.
    let at = &point["definition"]["value"]["value"];
    assert!((at["u"].as_f64().unwrap() - 5.0).abs() < 1e-9, "{at}");
    assert!(at["v"].as_f64().unwrap().abs() < 1e-9, "{at}");
    validate(result);
}

#[test]
fn a_cadir_write_carries_the_restated_constraints() {
    let result = decode(&fixture("plate-fillet"));
    let (written, _) = cadir_round_trip(&result);
    assert_eq!(
        written.design.sketch_constraints,
        result.ir().design.sketch_constraints
    );
}

/// The plate-fillet bundle with its fillet replaced by a chamfer of the
/// parameters `parameters`.
fn chamfer(parameters: &Value) -> Vec<u8> {
    crate::test_support::review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            let feature = &mut value["features"][2];
            feature["featureType"] = json!("chamfer");
            let mut rows = vec![json!({"parameterId":"entities","queries":[
                {"btType":"BTMIndividualQuery-138","deterministicIds":["upright"]}]})];
            rows.extend(parameters.as_array().unwrap().iter().cloned());
            feature["parameters"] = Value::Array(rows);
        }
    })
}

#[test]
fn a_chamfer_states_its_setbacks_and_flip() {
    let result = decode(&chamfer(&json!([
        {"parameterId":"chamferType","value":"EQUAL_OFFSETS"},
        {"parameterId":"width","expression":"0.5 mm"}
    ])));
    let operation = design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "chamfer");
    let set = &operation["value"]["sets"][0];
    assert_eq!(
        set["size"],
        json!({"kind":"distance","value":{"kind":"literal","value":0.5}})
    );
    assert_eq!(set["flip"], json!({"kind":"literal","value":false}));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| crate::loss::OnshapeLossCode::ChamferSideAssumed.matches(loss)));
    validate(result);

    let result = decode(&chamfer(&json!([
        {"parameterId":"chamferType","value":"TWO_OFFSETS"},
        {"parameterId":"width1","expression":"0.5 mm"},
        {"parameterId":"width2","expression":"0.25 mm"},
        {"parameterId":"oppositeDirection","value":true}
    ])));
    let operation = design_operation(result.ir(), "Corner round");
    let set = &operation["value"]["sets"][0];
    assert_eq!(
        set["size"],
        json!({"kind":"distances","value":{"first":{"kind":"literal","value":0.5},
            "second":{"kind":"literal","value":0.25}}})
    );
    assert_eq!(set["flip"], json!({"kind":"literal","value":true}));
    assert!(result.report().losses.iter().any(|loss| {
        crate::loss::OnshapeLossCode::ChamferSideAssumed.matches(loss)
            && loss.message.ends_with("subject: Corner round")
    }));
    validate(result);
}

/// The flip and the side assumption of the first set of a chamfer with the
/// parameters `parameters`.
fn chamfer_side(parameters: &Value) -> (Value, bool) {
    let result = decode(&chamfer(parameters));
    let operation = design_operation(result.ir(), "Corner round");
    let flip = operation["value"]["sets"][0]["flip"].clone();
    let assumed = result
        .report()
        .losses
        .iter()
        .any(|loss| crate::loss::OnshapeLossCode::ChamferSideAssumed.matches(loss));
    validate(result);
    (flip, assumed)
}

#[test]
fn opposite_direction_exchanges_the_faces_of_each_chamfer_type() {
    let literal = |flag| json!({"kind":"literal","value":flag});
    for stored in [None, Some(false), Some(true)] {
        let flag = |rows: &mut Vec<Value>| {
            if let Some(value) = stored {
                rows.push(json!({"parameterId":"oppositeDirection","value":value}));
            }
        };
        let mut two = vec![
            json!({"parameterId":"chamferType","value":"TWO_OFFSETS"}),
            json!({"parameterId":"width1","expression":"0.5 mm"}),
            json!({"parameterId":"width2","expression":"0.25 mm"}),
        ];
        flag(&mut two);
        assert_eq!(
            chamfer_side(&Value::Array(two)),
            (literal(stored == Some(true)), true)
        );
        let mut angled = vec![
            json!({"parameterId":"chamferType","value":"OFFSET_ANGLE"}),
            json!({"parameterId":"width","expression":"0.5 mm"}),
            json!({"parameterId":"angle","expression":"30 deg"}),
        ];
        flag(&mut angled);
        assert_eq!(
            chamfer_side(&Value::Array(angled)),
            (literal(stored == Some(true)), true)
        );
        let mut equal = vec![
            json!({"parameterId":"chamferType","value":"EQUAL_OFFSETS"}),
            json!({"parameterId":"width","expression":"0.5 mm"}),
        ];
        flag(&mut equal);
        assert_eq!(chamfer_side(&Value::Array(equal)), (literal(false), false));
    }
}

#[test]
fn tangent_propagation_is_a_rule_on_the_selected_edges() {
    for stored in [true, false] {
        let bytes = crate::test_support::review::edit(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("/bodydetails/2.json") {
                let body = &mut value["bodies"][0];
                body["vertices"] = json!([{"id":"low"},{"id":"high"}]);
                body["edges"][0]["vertices"] = json!(["low", "high"]);
            }
            if path.ends_with("/features.json") {
                value["features"][2]["parameters"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"parameterId":"tangentPropagation","value":stored}));
            }
        });
        let result = decode(&bytes);
        let fillet = design_operation(result.ir(), "Corner round");
        let picks = &fillet["value"]["sets"][0]["edges"]["picks"];
        assert_eq!(picks["kind"], "rule", "{fillet}");
        let [term] = picks["value"]["terms"].as_array().unwrap().as_slice() else {
            panic!("one term: {picks}");
        };
        assert_eq!(term["rule"], json!({"kind":"explicit"}));
        assert_eq!(
            term["seeds"][0]["native"]["value"]["value"],
            json!("upright")
        );
        assert_eq!(
            term["propagation"],
            if stored {
                json!({"kind":"connected","value":{"continuity":{"kind":"g1"}}})
            } else {
                json!({"kind":"off"})
            }
        );
        assert!(picks["value"].get("resolved").is_none());
        validate(result);
    }
}

#[test]
fn holes_state_their_bore_head_extent_and_thread() {
    let result = decode(&fixture("hole-forms"));
    let ir = result.ir();
    let counterbore = design_operation(ir, "Counterbore");
    assert_eq!(counterbore["kind"], "hole");
    assert_eq!(
        counterbore["value"]["positions"]["kind"], "points",
        "{counterbore}"
    );
    assert_eq!(counterbore["value"]["shape"]["head"]["kind"], "counterbore");
    assert_eq!(
        counterbore["value"]["extent"],
        json!({"kind":"through_all"})
    );
    let countersink = design_operation(ir, "Countersink");
    assert_eq!(countersink["value"]["shape"]["head"]["kind"], "countersink");
    let tapped = design_operation(ir, "Tapped");
    assert_eq!(tapped["kind"], "hole", "{:?}", result.report().losses);
    let thread = &tapped["value"]["thread"];
    assert_eq!(
        thread["major_diameter"],
        json!({"kind":"literal","value":4.0})
    );
    assert!(thread["standard"]["standard"].is_string(), "{thread}");
    assert!(tapped["value"]["standard"].is_null());
    validate(result);
}

/// The design parameter `native` of the decode of `bytes`, and the decode.
fn design_parameter(bytes: &[u8], native: &str) -> (Value, cadmpeg_ir::codec::DecodeResult) {
    let result = decode(bytes);
    let parameter = wire(&result)["design"]["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id("parameter", native))
        .unwrap_or_else(|| panic!("{native}: {:?}", result.report().losses))
        .clone();
    (parameter, result)
}

/// The plate-fillet bundle with the sketch length dimension stored as
/// `expression`.
fn sketch_length(expression: &str) -> Vec<u8> {
    crate::test_support::review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            value["features"][0]["constraints"][1]["parameters"][1]["expression"] =
                json!(expression);
        }
    })
}

#[test]
fn a_sketch_dimension_keeps_the_unit_and_structure_of_its_expression() {
    for (expression, text, unit) in [
        ("1 in", "1[in]", "in"),
        ("10 mm + 10 mm", "10[mm] + 10[mm]", "mm"),
        ("2 cm", "2[cm]", "cm"),
    ] {
        let (parameter, result) =
            design_parameter(&sketch_length(expression), "Base sketch/length");
        assert_eq!(
            parameter["definition"],
            json!({"kind":"expression","value":{"kind":"neutral","value":{"text":text,"refs":[],"measures":[]}}}),
            "{expression}"
        );
        assert_eq!(
            parameter["unit"],
            json!([{"symbol":unit,"power":1}]),
            "{expression}"
        );
        assert!(parameter.get("value").is_none(), "{expression}");
        validate(result);
    }
}

#[test]
fn an_expression_the_reader_does_not_evaluate_keeps_its_source_text() {
    let (parameter, result) =
        design_parameter(&sketch_length("(10 + 10) mm"), "Base sketch/length");
    assert_eq!(parameter["definition"]["value"]["kind"], "source");
    assert_eq!(
        parameter["definition"]["value"]["value"]["tokens"],
        json!([{"kind":"text","value":"(10 + 10) mm"}])
    );
    assert!(parameter.get("unit").is_none());
    assert!(parameter.get("value").is_none());
    validate(result);
}

#[test]
fn a_flat_chain_remains_a_neutral_sum_and_keeps_its_source_text() {
    let chain = vec!["1 mm"; 300].join(" + ");
    let bytes = crate::test_support::projection::with_variables(
        &fixture("plate-fillet"),
        &[crate::test_support::projection::variable(
            "long-variable",
            "long",
            "LENGTH",
            "lengthValue",
            &chain,
        )],
        |_| {},
    );
    let (parameter, result) = design_parameter(&bytes, "long-variable");
    assert_eq!(parameter["definition"]["value"]["kind"], "neutral");
    assert_eq!(
        parameter["source_settings"]["onshape:source_expression"]["value"]["value"],
        chain
    );
    validate(result);
}

#[test]
fn a_fillet_radius_from_a_variable_binds_its_owned_parameter() {
    let bytes = crate::test_support::projection::with_variables(
        &fixture("plate-fillet"),
        &[crate::test_support::projection::variable(
            "round-variable",
            "round",
            "LENGTH",
            "lengthValue",
            "1 mm",
        )],
        |response| {
            for p in response["features"][2]["parameters"]
                .as_array_mut()
                .unwrap()
            {
                if p["parameterId"] == "radius" {
                    p["expression"] = json!("#round");
                }
            }
        },
    );
    let result = crate::test_support::review::decode(&bytes);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|l| l.code.to_string() == "onshape/history.variable-evaluated"));
    let fillet = crate::test_support::review::design_operation(result.ir(), "Corner round");
    assert_eq!(
        fillet["value"]["sets"][0]["section"]["size"],
        json!({"kind":"radius","value":{"kind":"parameter","value":id("parameter", "Corner round/radius")}})
    );
    crate::test_support::review::validate(result);
}

#[test]
fn a_tapped_major_diameter_binds_its_owned_parameter() {
    let bytes = crate::test_support::projection::with_variables(
        &fixture("hole-forms"),
        &[crate::test_support::projection::variable(
            "major-variable",
            "major",
            "LENGTH",
            "lengthValue",
            "4 mm",
        )],
        |response| {
            for feature in response["features"].as_array_mut().unwrap() {
                for p in feature["parameters"].as_array_mut().into_iter().flatten() {
                    if p["parameterId"] == "majorDiameter" {
                        p["expression"] = json!("#major");
                    }
                }
            }
        },
    );
    let result = decode(&bytes);
    let operation = design_operation(result.ir(), "Tapped");
    assert_eq!(
        operation["value"]["thread"]["major_diameter"],
        json!({"kind":"parameter","value":id("parameter", "Tapped/majorDiameter")})
    );
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !crate::loss::OnshapeLossCode::VariableEvaluated.matches(loss)));
    validate(result);
}

#[test]
fn any_numeric_variables_keep_units_and_extrude_references() {
    for expression in ["#width", "#width * 2"] {
        let bytes = crate::test_support::projection::with_variables(
            &fixture("plate-fillet"),
            &[crate::test_support::projection::variable(
                "width-variable",
                "width",
                "ANY",
                "anyValue",
                "3 mm",
            )],
            |response| {
                for parameter in response["features"][1]["parameters"]
                    .as_array_mut()
                    .unwrap()
                {
                    if parameter["parameterId"] == "depth" {
                        parameter["expression"] = json!(expression);
                    }
                }
            },
        );
        let result = decode(&bytes);
        let serialized = wire(&result);
        let width = serialized["design"]["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "width")
            .unwrap();
        assert_eq!(width["definition"]["value"]["value"]["text"], "3[mm]");
        let parameters = serialized["design"]["parameters"].as_array().unwrap();
        assert!(parameters
            .iter()
            .any(|p| p["definition"]["value"]["value"]["refs"]
                .as_array()
                .is_some_and(|refs| refs.iter().any(|r| r["target"]["value"] == width["id"]))));
        assert_eq!(design_operation(result.ir(), "Plate")["kind"], "extrude");
        validate(result);
    }
}

#[test]
fn linear_and_circular_pattern_seed_kinds() {
    use crate::test_support::review::edit;
    for (kind, seed, expected) in [
        ("linearPattern", "PART", "bodies"),
        ("linearPattern", "FEATURE", "features"),
        ("linearPattern", "FACE", "faces"),
        ("circularPattern", "PART", "bodies"),
        ("circularPattern", "FEATURE", "features"),
        ("circularPattern", "FACE", "faces"),
    ] {
        let bundle = crate::test_support::review::members(&fixture("revolve"), |members| {
            let state = members["partstudios/studio/bodydetails/1.json"].clone();
            members.insert("partstudios/studio/bodydetails/2.json".into(), state);
        });
        let bytes = edit(&bundle, |path, value| {
            if path.ends_with("bodydetails/index.json") {
                value.as_array_mut().unwrap().push(json!(2));
            }
            if !path.ends_with("features.json") {
                return;
            }
            value["features"].as_array_mut().unwrap().push(json!({
            "btType":"BTMFeature-134", "featureId":"Pattern", "name":"Pattern",
            "featureType":kind, "parameters":[
                {"parameterId":"patternType","value":seed},
                {"parameterId":"operationType","value":"NEW"},
                {"parameterId":"entities","queries":[{"deterministicIds":["body"]}]},
                {"parameterId":"faces","queries":[{"deterministicIds":["face"]}]},
                {"parameterId":"instanceFunction","featureIds":["Ring"]},
                {"parameterId":"axis","queries":[{"deterministicIds":["axis"]}]},
                {"parameterId":"direction","queries":[{"deterministicIds":["axis"]}]},
                {"parameterId":"distance","expression":"8 mm"},
                {"parameterId":"angle","expression":"360 deg"},
                {"parameterId":"equalSpace","value":true},
                {"parameterId":"instanceCount","expression":"3"}
            ]}));
            value["rollbackIndex"] = json!(3);
        });
        let result = decode(&bytes);
        let op = design_operation(result.ir(), "Pattern");
        assert_eq!(
            op["kind"],
            "pattern",
            "{kind} {seed}: {:?}",
            result.report().losses
        );
        assert_eq!(op["value"]["seeds"]["kind"], expected);
        if kind == "circularPattern" {
            assert_eq!(
                op["value"]["layout"]["value"]["angular"]["spacing"],
                json!({
                    "kind":"span",
                    "value":{
                        "count":{"kind":"literal","value":3},
                        "span":{"kind":"literal","value":std::f64::consts::TAU}
                    }
                })
            );
        }
        validate(result);
    }
}

#[test]
fn horizontal_and_vertical_between_points_state_two_points_and_never_invalidate_the_model() {
    let bytes = changed_fixture(&fixture("plate-fillet"), |response| {
        response["features"][0]["entities"]
            .as_array_mut()
            .unwrap()
            .extend([
                json!({"btType":"BTMSketchPoint-158","entityId":"mid","x":0.010,"y":0.004}),
                json!({"btType":"BTMSketchPoint-158","entityId":"peer","x":0.010,"y":0.020}),
            ]);
        let origin =
            json!([{"btType":"BTMIndividualQuery-138","queryString":"","deterministicIds":["IB"]}]);
        response["features"][0]["constraints"] = json!([
            {"constraintType":"HORIZONTAL","entityId":"mid.snap-origin","parameters":[
                {"parameterId":"localFirst","value":"mid"},
                {"parameterId":"externalSecond","queries":origin}]},
            {"constraintType":"VERTICAL","entityId":"mid.snap-peer","parameters":[
                {"parameterId":"localFirst","value":"mid"},
                {"parameterId":"localSecond","value":"peer"}]},
            {"constraintType":"VERTICAL","entityId":"mid.snap-lone","parameters":[
                {"parameterId":"localFirst","value":"mid"}]},
            {"constraintType":"HORIZONTAL","entityId":"line-and-point","parameters":[
                {"parameterId":"localFirst","value":"line0"},
                {"parameterId":"localSecond","value":"peer"}]},
            {"constraintType":"HORIZONTAL","entityId":"line-only","parameters":[
                {"parameterId":"localFirst","value":"line0"}]}
        ]);
    });
    let result = decode(&bytes);
    let wire = wire(&result);
    let relation = |native: &str| {
        wire["design"]["sketch_constraints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id("constraint", &format!("Base sketch/{native}")))
            .unwrap()["relation"]
            .clone()
    };
    let mid = id("entity", "Base sketch/mid");
    let peer = id("entity", "Base sketch/peer");
    assert_eq!(
        relation("mid.snap-origin"),
        json!({"kind":"horizontal","value":{"a":{"kind":"entity","value":mid},
            "b":{"kind":"frame","value":"origin"}}})
    );
    assert_eq!(
        relation("mid.snap-peer"),
        json!({"kind":"vertical","value":{"a":{"kind":"entity","value":mid},
            "b":{"kind":"entity","value":peer}}})
    );
    assert_eq!(relation("mid.snap-lone")["kind"], "native");
    assert_eq!(relation("line-and-point")["kind"], "native");
    assert_eq!(relation("line-only")["kind"], "horizontal");
    validate(result);
}

#[test]
fn a_variable_value_no_parameter_drives_is_a_named_loss() {
    let bytes = crate::test_support::projection::with_variables(
        &fixture("plate-fillet"),
        &[crate::test_support::projection::variable(
            "round-variable",
            "round",
            "LENGTH",
            "lengthValue",
            "1 mm",
        )],
        |response| {
            let parameters = response["features"][2]["parameters"]
                .as_array_mut()
                .unwrap();
            for p in parameters.iter_mut() {
                if p["parameterId"] == "radius" {
                    p["expression"] = json!("#round");
                }
            }
            // No parameter of the fillet is owned for this key.
            parameters.push(json!({"parameterId":"spacing","expression":"#round","value":1.0}));
        },
    );
    let result = decode(&bytes);
    let losses: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|l| crate::loss::OnshapeLossCode::VariableEvaluated.matches(l))
        .collect();
    assert_eq!(losses.len(), 1, "{:?}", result.report().losses);
    assert!(losses[0]
        .message
        .starts_with("spacing uses Part Studio variables"));
    validate(result);
}

#[test]
fn linear_pattern_directions_and_unprojected_controls() {
    use crate::test_support::review::edit;
    for (direction, both, extra) in [
        ("directionOne", false, None),
        ("direction", false, None),
        ("directionOne", true, None),
        (
            "directionOne",
            false,
            Some(json!({"parameterId":"skipInstances","value":true})),
        ),
        (
            "directionOne",
            false,
            Some(json!({"parameterId":"skippedInstances","value":[[1,0]]})),
        ),
        (
            "directionOne",
            false,
            Some(json!({"parameterId":"fullFeaturePattern","value":true})),
        ),
    ] {
        let bundle = crate::test_support::review::members(&fixture("revolve"), |members| {
            let state = members["partstudios/studio/bodydetails/1.json"].clone();
            members.insert("partstudios/studio/bodydetails/2.json".into(), state);
        });
        let bytes = edit(&bundle, |path, value| {
            if path.ends_with("bodydetails/index.json") {
                value.as_array_mut().unwrap().push(json!(2));
            }
            if !path.ends_with("features.json") {
                return;
            }
            value["features"].as_array_mut().unwrap().push(json!({
            "btType":"BTMFeature-134", "featureId":"Pattern", "name":"Pattern",
            "featureType":"linearPattern", "parameters":[
                {"parameterId":"patternType","value":"PART"},
                {"parameterId":"operationType","value":"NEW"},
                {"parameterId":"entities","queries":[{"deterministicIds":["body"]}]},
                {"parameterId":"faces","queries":[{"deterministicIds":["face"]}]},
                {"parameterId":"instanceFunction","featureIds":["Ring"]},
                {"parameterId":"axis","queries":[{"deterministicIds":["axis"]}]},
                {"parameterId":direction,"queries":[{"deterministicIds":["axis"]}]},
                {"parameterId":"hasSecondDir","value":true},
                {"parameterId":"directionTwo","queries":[{"deterministicIds":["axis"]}]},
                {"parameterId":"distanceTwo","expression":"12 mm"},
                {"parameterId":"instanceCountTwo","expression":"2"},
                {"parameterId":"distance","expression":"8 mm"},
                {"parameterId":"angle","expression":"360 deg"},
                {"parameterId":"equalSpace","value":true},
                {"parameterId":"instanceCount","expression":"3"}
            ]}));
            let parameters = value["features"][2]["parameters"].as_array_mut().unwrap();
            if both {
                parameters.push(
                    json!({"parameterId":"direction","queries":[{"deterministicIds":["missing"]}]}),
                );
            }
            if let Some(parameter) = extra.clone() {
                parameters.push(parameter);
            }
            value["rollbackIndex"] = json!(3);
        });
        let result = decode(&bytes);
        let op = design_operation(result.ir(), "Pattern");
        assert_eq!(op["kind"], "pattern", "{:?}", result.report().losses);
        let layout = &op["value"]["layout"]["value"];
        for (key, count, pitch) in [("first", 3, 8.0), ("second", 2, 12.0)] {
            assert_eq!(
                layout[key]["direction"]["resolved"],
                json!({"x":0.0,"y":1.0,"z":0.0})
            );
            assert_eq!(
                layout[key]["run"]["spacing"],
                json!({
                    "kind":"pitch",
                    "value":{
                        "count":{"kind":"literal","value":count},
                        "pitch":{"kind":"literal","value":pitch}
                    }
                })
            );
        }
        assert!(!result.report().losses.iter().any(|loss| {
            crate::loss::OnshapeLossCode::DesignParameterUnprojected.matches(loss)
                && loss.message.starts_with(&format!("parameter {direction} "))
        }));
        if let Some(parameter) = extra {
            let key = parameter["parameterId"].as_str().unwrap();
            assert!(result.report().losses.iter().any(|loss| {
                crate::loss::OnshapeLossCode::DesignParameterUnprojected.matches(loss)
                    && loss.message.starts_with(&format!("parameter {key} "))
            }));
        }
        validate(result);
    }
}
