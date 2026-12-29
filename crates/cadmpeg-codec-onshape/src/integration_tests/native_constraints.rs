// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;

use crate::reader::id;
use crate::test_support::projection::changed;

#[test]
fn an_unread_constraint_is_native_with_its_curves_and_parameters() {
    let bytes = changed(|response| {
        response["features"][0]["constraints"] = json!([
            {"constraintType":"PIERCE","entityId":"pierce","parameters":[
                {"parameterId":"localFirst","value":"line0.end"},
                {"parameterId":"localSecond","value":"outline.side1"},
                {"parameterId":"externalFirst","queries":[{"deterministicIds":["JHD"]}]}]},
            {"constraintType":"LENGTH","entityId":"driven","drivenDimension":true,"parameters":[
                {"parameterId":"localFirst","value":"outline.side0"},
                {"parameterId":"length","expression":"20 mm"}]}
        ]);
    });
    let result = crate::test_support::review::decode(&bytes);
    let wire = crate::test_support::review::wire(&result);
    let native = wire["design"]["features"][0]["id"].as_str().unwrap();
    let native = native.rsplit_once('#').unwrap().1;
    let constraint = |name: &str| {
        wire["design"]["sketch_constraints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id("constraint", &format!("{native}/{name}")))
            .unwrap_or_else(|| panic!("{}", wire["design"]["sketch_constraints"]))
            .clone()
    };
    let curve =
        |name: &str| json!({"kind":"entity","value":id("entity", &format!("{native}/{name}"))});
    let pierce = constraint("pierce");
    assert_eq!(pierce["relation"]["kind"], "native");
    assert_eq!(pierce["relation"]["value"]["kind"], "onshape:PIERCE");
    assert_eq!(
        pierce["relation"]["value"]["operands"],
        json!([curve("outline.side0.end"), curve("outline.side1")])
    );
    assert_eq!(
        pierce["native_options"]["onshape:externalFirst"]["value"]["picks"]["value"][0]["native"]
            ["value"],
        json!({"kind":"text","value":"JHD"})
    );
    let driven = constraint("driven");
    assert_eq!(driven["relation"]["value"]["kind"], "onshape:LENGTH");
    assert_eq!(
        driven["relation"]["value"]["operands"],
        json!([curve("outline.side0")])
    );
    assert_eq!(
        driven["native_options"]["onshape:length"]["value"]["value"],
        "20 mm"
    );
    assert!(wire["design"]["features"][0].get("unstated").is_none());
    crate::test_support::review::validate(result);
}

#[test]
fn a_constraint_no_relation_holds_leaves_its_sketch_unstated_in_part() {
    let bytes = changed(|response| {
        response["features"][0]["constraints"] = json!([
            {"constraintType":"PIERCE","parameters":[
                {"parameterId":"localFirst","value":"outline.side0"}]}
        ]);
    });
    let result = crate::test_support::review::decode(&bytes);
    let wire = crate::test_support::review::wire(&result);
    assert_eq!(wire["design"]["features"][0]["unstated"], "members");
    crate::test_support::review::validate(result);
}

fn constraint(result: &cadmpeg_ir::codec::DecodeResult, name: &str) -> serde_json::Value {
    let wire = crate::test_support::review::wire(result);
    let id = id("constraint", &format!("drawn-profile/{name}"));
    wire["design"]["sketch_constraints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not stated"))
        .clone()
}

fn wave(poles: [f64; 8], first_knot: f64) -> serde_json::Value {
    json!({
        "btType":"BTMSketchCurveSegment-155","entityId":"wave","startPointId":"wave.start","endPointId":"wave.end",
        "startParam":0.0,"endParam":2.0,
        "geometry":{"btType":"BTCurveGeometrySpline-118","isPeriodic":false,"isRational":false,"dimension":2,"degree":3,
            "controlPointCount":4,"controlPoints":poles,
            "knots":[first_knot,0.0,0.0,0.0,2.0,2.0,2.0,2.0]}})
}

#[test]
fn a_relation_at_a_spline_end_names_its_outer_pole() {
    let bytes = changed(|response| {
        let sketch = &mut response["features"][0];
        let poles = [0.02, 0.0, 0.025, 0.005, 0.03, 0.0, 0.035, 0.005];
        sketch["entities"]
            .as_array_mut()
            .unwrap()
            .push(wave(poles, 0.0));
        sketch["constraints"] = json!([
            {"constraintType":"COINCIDENT","entityId":"joined","parameters":[
                {"parameterId":"localFirst","value":"line0.end"},
                {"parameterId":"localSecond","value":"wave.start"}]}
        ]);
    });
    let result = crate::test_support::review::decode(&bytes);
    let point = |name: &str| json!({"kind":"entity","value":id("entity", &format!("drawn-profile/{name}"))});
    assert_eq!(
        constraint(&result, "joined")["relation"],
        json!({"kind":"coincident","value":{"a":point("outline.side0.end"),"b":point("wave.start")}})
    );
    crate::test_support::review::validate(result);
}

#[test]
fn a_relation_at_a_spline_end_keeps_its_other_operand_and_its_dimension() {
    let bytes = changed(|response| {
        let sketch = &mut response["features"][0];
        let poles = [0.0, 0.03, 0.005, 0.035, 0.01, 0.03, 0.015, 0.035];
        sketch["entities"]
            .as_array_mut()
            .unwrap()
            .push(wave(poles, -1.0));
        sketch["constraints"] = json!([
            {"constraintType":"COINCIDENT","entityId":"joined","parameters":[
                {"parameterId":"localFirst","value":"line0.end"},
                {"parameterId":"localSecond","value":"wave.start"}]},
            {"constraintType":"DISTANCE","entityId":"apart","parameters":[
                {"parameterId":"localFirst","value":"wave.start"},
                {"parameterId":"localSecond","value":"line0.end"},
                {"parameterId":"distance","expression":"30 mm"},
                {"parameterId":"direction","value":"MINIMUM"}]}
        ]);
    });
    let result = crate::test_support::review::decode(&bytes);
    let end = json!({"kind":"entity","value":id("entity", "drawn-profile/outline.side0.end")});
    let wave = json!({"kind":"text","value":{"kind":"literal","value":"wave.start"}});
    let joined = constraint(&result, "joined");
    assert_eq!(
        joined["relation"],
        json!({"kind":"native","value":{"kind":"onshape:COINCIDENT","operands":[end],"values":[]}})
    );
    assert_eq!(
        joined["native_options"],
        json!({"onshape:localSecond":wave})
    );
    let apart = constraint(&result, "apart");
    assert_eq!(
        apart["relation"],
        json!({"kind":"native","value":{"kind":"onshape:DISTANCE","operands":[end],"values":[
            {"kind":"length","value":{"kind":"parameter","value":id("parameter", "drawn-profile/apart")}}]}})
    );
    assert_eq!(
        apart["native_options"],
        json!({"onshape:localFirst":wave,
            "onshape:direction":{"kind":"text","value":{"kind":"literal","value":"MINIMUM"}}})
    );
    crate::test_support::review::validate(result);
}

#[test]
fn stored_length_quantities_and_point_axes_are_typed() {
    for (direction, axis) in [
        ("MINIMUM", "aligned"),
        ("HORIZONTAL", "horizontal"),
        ("VERTICAL", "vertical"),
    ] {
        let bytes = changed(|response| {
            response["features"][0]["constraints"] = json!([
                {"constraintType":"DISTANCE","entityId":"spacing","parameters":[
                    {"parameterId":"localFirst","value":"line0.start"},
                    {"parameterId":"localSecond","value":if direction == "VERTICAL" { "line1.end" } else { "line0.end" }},
                    {"parameterId":"length","expression":if direction == "VERTICAL" { "10 mm" } else { "20 mm" }},
                    {"parameterId":"direction","value":direction}]},
                {"constraintType":"HORIZONTAL","entityId":"axis","parameters":[
                    {"parameterId":"localFirst","value":"line0.start"},
                    {"parameterId":"localSecond","value":"line0.end"}]}
            ]);
        });
        let result = crate::test_support::review::decode(&bytes);
        let distance = constraint(&result, "spacing");
        assert_eq!(distance["relation"]["kind"], "distance");
        assert_eq!(distance["relation"]["value"]["along"]["kind"], axis);
        assert_eq!(
            constraint(&result, "axis")["relation"]["kind"],
            "horizontal"
        );
        crate::test_support::review::validate(result);
    }
}

#[test]
fn a_point_and_line_midpoint_is_typed_and_a_line_point_is_native() {
    for (point, expected) in [("middle-point", "midpoint"), ("outline.side0", "native")] {
        let bytes = changed(|response| {
            response["features"][0]["entities"]
                .as_array_mut()
                .unwrap()
                .push(json!({
                    "btType":"BTMSketchPoint-158","entityId":"middle-point","x":0.02,"y":0.005
                }));
            response["features"][0]["constraints"] = json!([
                {"constraintType":"MIDPOINT","entityId":"middle","parameters":[
                    {"parameterId":"localEntity1","value":point},
                    {"parameterId":"localEntity2","value":"outline.side1"}]}
            ]);
        });
        let result = crate::test_support::review::decode(&bytes);
        assert_eq!(constraint(&result, "middle")["relation"]["kind"], expected);
        crate::test_support::review::validate(result);
    }
}

#[test]
fn origin_constraints_accept_either_coincident_operand_order() {
    for (kind, external, local, expected) in [
        ("COINCIDENT", "externalFirst", "localSecond", "coincident"),
        ("HORIZONTAL", "externalSecond", "localFirst", "horizontal"),
        ("VERTICAL", "externalSecond", "localFirst", "vertical"),
    ] {
        let bytes = changed(|response| {
            response["features"][0]["constraints"] = json!([
                {"constraintType":kind,"entityId":"at-origin","parameters":[
                    {"parameterId":local,"value":"line0.start"},
                    {"parameterId":external,"queries":[{"queryString":"qOrigin(EntityType.VERTEX)"}]}]}
            ]);
        });
        let result = crate::test_support::review::decode(&bytes);
        assert_eq!(
            constraint(&result, "at-origin")["relation"]["kind"],
            expected
        );
        crate::test_support::review::validate(result);
    }
}

#[test]
fn ellipse_diameters_and_invalid_radial_carriers_stay_native() {
    let bytes = changed(|response| {
        response["features"][0]["constraints"] = json!([
            {"constraintType":"MAJOR_DIAMETER","entityId":"major","parameters":[
                {"parameterId":"localFirst","value":"outline.side0"},
                {"parameterId":"length","expression":"20 mm"}]},
            {"constraintType":"MINOR_DIAMETER","entityId":"minor","parameters":[
                {"parameterId":"localFirst","value":"outline.side0"},
                {"parameterId":"length","expression":"10 mm"}]},
            {"constraintType":"RADIUS","entityId":"bad-radius","parameters":[
                {"parameterId":"localFirst","value":"outline.side0"},
                {"parameterId":"length","expression":"10 mm"}]}
        ]);
    });
    let result = crate::test_support::review::decode(&bytes);
    for name in ["major", "minor", "bad-radius"] {
        assert_eq!(constraint(&result, name)["relation"]["kind"], "native");
    }
    crate::test_support::review::validate(result);
}

#[test]
fn an_unstated_distance_keeps_its_decoded_quantity() {
    let bytes = changed(|response| {
        response["features"][0]["constraints"] = json!([
            {"constraintType":"DISTANCE","entityId":"unknown-axis","parameters":[
                {"parameterId":"localFirst","value":"line0.start"},
                {"parameterId":"localSecond","value":"line0.end"},
                {"parameterId":"length","expression":"20 mm"},
                {"parameterId":"direction","value":"OTHER"}]}
        ]);
    });
    let result = crate::test_support::review::decode(&bytes);
    let row = constraint(&result, "unknown-axis");
    assert_eq!(row["relation"]["kind"], "native");
    assert_eq!(
        row["relation"]["value"]["values"],
        json!([
            {"kind":"length","value":{"kind":"parameter","value":id("parameter", "drawn-profile/unknown-axis")}}
        ])
    );
    crate::test_support::review::validate(result);
}

#[test]
fn origin_coincident_on_tilted_offset_plane_keeps_typed_relation() {
    let d = std::f64::consts::FRAC_1_SQRT_2;
    let base = super::projection::face_sketch_bundle([d, d, 0.0], true);
    let bytes = crate::test_support::projection::rewritten(&base, |name, bytes| {
        if name.ends_with("bodydetails/2.json") {
            let mut value: serde_json::Value =
                cadmpeg_core::serde_erase::json::from_slice(bytes).unwrap();
            value["bodies"][0]["faces"][0]["surface"]["origin"] = json!([0.01 * d, 0.01 * d, 0.0]);
            *bytes = cadmpeg_core::serde_erase::json::to_vec(&value).unwrap();
        } else if name.ends_with("features.json") {
            let mut response: serde_json::Value =
                cadmpeg_core::serde_erase::json::from_slice(bytes).unwrap();
            response["features"][2]["plane"] = json!({
                "origin": {"x": 0.01 * d + 1e-10 * d, "y": 0.01 * d - 1e-10 * d, "z": 0.0},
                "normal": {"x": d, "y": d, "z": 0.0},
                "x": {"x": d, "y": -d, "z": 0.0}
            });
            response["features"][2]["constraints"] = json!([
                {"constraintType": "COINCIDENT", "entityId": "on-origin", "parameters": [
                    {"parameterId": "localFirst", "value": "line0.start"},
                    {"parameterId": "externalSecond", "queries": [{"deterministicIds": ["IB"]}]}
                ]}
            ]);
            *bytes = cadmpeg_core::serde_erase::json::to_vec(&response).unwrap();
        }
    });
    let result = crate::test_support::review::decode(&bytes);
    let wire = crate::test_support::review::wire(&result);
    let target = id("constraint", "side-sketch/on-origin");
    let row = wire["design"]["sketch_constraints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == target)
        .unwrap_or_else(|| panic!("{}", wire["design"]["sketch_constraints"]));
    assert_eq!(row["relation"]["kind"], "coincident", "{row}");
    crate::test_support::review::validate(result);
}

#[test]
fn horizontal_to_model_origin_on_offset_face_does_not_target_sketch_origin() {
    let base = super::projection::face_sketch_bundle([0.0, 0.0, 1.0], true);
    let bytes = crate::test_support::projection::rewritten(&base, |name, bytes| {
        if name.ends_with("bodydetails/2.json") {
            let mut value: serde_json::Value =
                cadmpeg_core::serde_erase::json::from_slice(bytes).unwrap();
            value["bodies"][0]["faces"][0]["surface"]["origin"] = json!([0.01, 0.02, 0.005]);
            *bytes = cadmpeg_core::serde_erase::json::to_vec(&value).unwrap();
        } else if name.ends_with("features.json") {
            let mut response: serde_json::Value =
                cadmpeg_core::serde_erase::json::from_slice(bytes).unwrap();
            response["features"][2]["plane"] = json!({
                "origin": {"x": 0.01, "y": 0.02, "z": 0.005},
                "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                "x": {"x": 1.0, "y": 0.0, "z": 0.0}
            });
            response["features"][2]["constraints"] = json!([
                {"constraintType": "HORIZONTAL", "entityId": "horiz-origin", "parameters": [
                    {"parameterId": "localFirst", "value": "line0.start"},
                    {"parameterId": "externalSecond", "queries": [{"queryString": "qOrigin(EntityType.VERTEX)"}]}
                ]}
            ]);
            *bytes = cadmpeg_core::serde_erase::json::to_vec(&response).unwrap();
        }
    });
    let result = crate::test_support::review::decode(&bytes);
    let wire = crate::test_support::review::wire(&result);
    let target = id("constraint", "side-sketch/horiz-origin");
    let row = wire["design"]["sketch_constraints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == target)
        .unwrap_or_else(|| panic!("{}", wire["design"]["sketch_constraints"]));
    assert_ne!(
        row["relation"]["value"]["b"],
        json!({"kind": "frame", "value": "origin"}),
        "{row}"
    );
    crate::test_support::review::validate(result);
}

#[test]
fn repeated_endpoint_id_keeps_sketch_geometry() {
    let bytes = changed(|response| {
        response["features"][0]["entities"][1]["startPointId"] = json!("line0.start");
        response["features"][0]["constraints"] = json!([
            {"constraintType":"COINCIDENT","entityId":"dup-coincident","parameters":[
                {"parameterId":"localFirst","value":"line0.start"},
                {"parameterId":"localSecond","value":"line2.start"}
            ]},
            {"constraintType":"HORIZONTAL","entityId":"unrelated-horiz","parameters":[
                {"parameterId":"localFirst","value":"outline.side0"}
            ]}
        ]);
    });
    let result = crate::test_support::review::decode(&bytes);
    let wire = crate::test_support::review::wire(&result);
    assert!(
        wire["design"]["sketch_entities"].as_array().unwrap().len() >= 4,
        "sketch geometry must be kept despite repeated endpoint id"
    );
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code.to_string() == "onshape/record.malformed"
                && loss.message.contains("line0.start")
        }),
        "expected record.malformed loss for line0.start: {:?}",
        result.report().losses
    );
    assert_eq!(
        constraint(&result, "dup-coincident")["relation"]["kind"],
        "native"
    );
    assert_eq!(
        constraint(&result, "unrelated-horiz")["relation"]["kind"],
        "horizontal"
    );
    crate::test_support::review::validate(result);
}
