// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::indexing_slicing)]
use super::bundle::changed;
use crate::test_support::{fixture, review};
use cadmpeg_core::json;
use cadmpeg_ir::codec::DecodeResult;
use serde_json::Value;

const EXTENSION: &str = "onshape/extrude.face-extension-assumed";
const FIRST: &str = "onshape/extrude.first-intersection-assumed";

/// A plate, and an extrude that ends on the face `top` of the plate.
fn to_face() -> Vec<u8> {
    changed(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("features.json") {
            value["features"][2] = json!({"btType": "BTMFeature-134", "featureType": "extrude", "featureId": "toFace", "name": "To face", "parameters": [
                {"parameterId": "bodyType", "value": "SOLID"}, {"parameterId": "operationType", "value": "NEW"},
                {"parameterId": "entities", "queries": [{"btType": "BTMIndividualSketchRegionQuery-140", "featureId": "Base sketch"}]},
                {"parameterId": "endBound", "value": "UP_TO_SURFACE"},
                {"parameterId": "endBoundEntityFace", "queries": [{"btType": "BTMIndividualQuery-138", "deterministicIds": ["top"]}]}
            ]});
        }
        if path.ends_with("bodydetails/2.json") {
            let points = [
                [0.0, 0.0, 0.002],
                [0.02, 0.0, 0.002],
                [0.02, 0.01, 0.002],
                [0.0, 0.01, 0.002],
            ];
            let point = |p: [f64; 3]| json!({"x": p[0], "y": p[1], "z": p[2]});
            let edges: Vec<_> = (0..4).map(|i| {
                let a = points[i];
                let b = points[(i+1)%4];
                let delta = std::array::from_fn::<_,3,_>(|j| b[j]-a[j]);
                let length = delta.iter().map(|v| v*v).sum::<f64>().sqrt();
                json!({"id": format!("edge{i}"), "curve": {"type": "LINE", "origin": point(a), "direction": point(delta.map(|v| v/length))},
                    "geometry": {"startPoint": point(a), "endPoint": point(b), "midPoint": point(std::array::from_fn(|j| f64::midpoint(a[j], b[j])))}})
            }).collect();
            value["bodies"][0]["edges"] = json!(edges);
            value["bodies"][0]["faces"] = json!([{"id": "top", "surface": {"type": "PLANE", "origin": point(points[0]), "normal": point([0.0,0.0,1.0])},
                "loops": [{"isOuter": true, "coedges": (0..4).map(|i| json!({"edgeId": format!("edge{i}"), "orientation": true})).collect::<Vec<_>>()}]}]);
        }
    })
}

/// `bytes` with a cylinder of `radius` metres as the surface of `top`.
fn cylinder(bytes: &[u8], radius: f64) -> Vec<u8> {
    changed(bytes, |path, value| {
        if path.ends_with("features.json") {
            value["features"][0]["entities"] = json!([{
                "btType":"BTMSketchCurve-4", "entityId":"circle",
                "geometry":{"btType":"BTCurveGeometryCircle-115",
                    "xCenter":0.0,"yCenter":0.0,"radius":radius}
            }]);
            value["features"][0]["constraints"] = json!([{
                "constraintType":"RADIUS", "entityId":"radius-dimension",
                "parameters":[{"parameterId":"localFirst","value":"circle"},
                    {"parameterId":"length","expression":format!("{} mm", radius * 1000.0)}]
            }]);
        }
        if path.ends_with("bodydetails/2.json") {
            value["bodies"][0]["faces"][0]["surface"] = json!({
                "type":"CYLINDER", "origin":[0.0,0.0,0.0],
                "axis":[0.0,0.0,1.0], "radius":radius
            });
        }
    })
}

fn parameters(bytes: &[u8], rows: &[Value]) -> Vec<u8> {
    changed(bytes, |path, value| {
        if path.ends_with("features.json") {
            value["features"][2]["parameters"]
                .as_array_mut()
                .unwrap()
                .extend(rows.iter().cloned());
        }
    })
}

/// The losses of the extrude, as code and message.
fn losses(result: &DecodeResult) -> Vec<(String, String)> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.message.ends_with("subject: To face"))
        .map(|loss| (loss.code.to_string(), loss.message.clone()))
        .collect()
}

fn charged(result: &DecodeResult, code: &str) -> usize {
    losses(result)
        .iter()
        .filter(|(found, _)| found == code)
        .count()
}

/// The end limit of the extrude, which spans from its profile to a face.
fn end(result: &DecodeResult) -> Value {
    let operation = review::design_operation(result.ir(), "toFace");
    assert_eq!(operation["kind"], "extrude", "{:?}", losses(result));
    assert_eq!(operation["value"]["span"]["kind"], "between");
    let end = &operation["value"]["span"]["end"];
    assert_eq!(end["kind"], "to_geometry");
    assert_eq!(
        end["value"]["extend"],
        json!({"kind":"literal","value":true})
    );
    assert_eq!(end["value"]["target"]["at"]["kind"], "input");
    assert_eq!(
        end["value"]["target"]["picks"]["value"][0]["native"]["value"]["value"],
        "top"
    );
    end["value"].clone()
}

#[test]
fn a_cylinder_ends_an_extrude_by_its_input_reference() {
    let result = review::decode(&cylinder(&to_face(), 0.003));
    let end = end(&result);
    assert!(end.get("offset").is_none_or(Value::is_null));
    let pick = &end["target"]["picks"]["value"][0];
    assert_eq!(
        pick["target"]["value"]["within"]["value"],
        "onshape:model:feature#Plate"
    );
    assert_eq!(
        pick["witness"]["direction"],
        json!({"x":0.0,"y":0.0,"z":1.0})
    );
    assert_eq!(charged(&result, EXTENSION), 1);
    assert_eq!(charged(&result, FIRST), 1);
    assert_eq!(losses(&result).len(), 2, "{:?}", losses(&result));
}

#[test]
fn a_plane_has_no_intersection_choice() {
    let result = review::decode(&to_face());
    end(&result);
    assert_eq!(charged(&result, EXTENSION), 1);
    assert_eq!(charged(&result, FIRST), 0);
}

#[test]
fn an_offset_from_a_cylinder_keeps_its_distance_and_assumptions() {
    for flip in [false, true] {
        let result = review::decode(&parameters(
            &cylinder(&to_face(), 0.003),
            &[
                json!({"parameterId":"hasOffset","value":true}),
                json!({"parameterId":"offsetDistance","expression":"1 mm"}),
                json!({"parameterId":"offsetOppositeDirection","value":flip}),
            ],
        ));
        assert_eq!(
            end(&result)["offset"],
            json!({"kind":"translated","value":{
                "kind":"literal","value": if flip { 1.0 } else { -1.0 }
            }})
        );
        assert_eq!(charged(&result, EXTENSION), 1);
        assert_eq!(charged(&result, FIRST), 1);
    }
}

#[test]
fn a_radius_edit_leaves_the_terminating_reference_unchanged() {
    let limits = [0.003, 0.005].map(|radius| {
        let result = review::decode(&cylinder(&to_face(), radius));
        end(&result)
    });
    assert_eq!(limits[0], limits[1]);
}

#[test]
fn a_surface_without_a_carrier_keeps_its_reference_and_a_loss() {
    let result = review::decode(&changed(&to_face(), |path, value| {
        if path.ends_with("bodydetails/2.json") {
            value["bodies"][0]["faces"][0]["surface"] = json!({
                "type":"CONE", "origin":[0.0,0.0,0.0],
                "axis":[0.0,0.0,1.0], "radius":0.003, "halfAngle":0.5
            });
        }
    }));
    let end = end(&result);
    assert!(end["target"]["picks"]["value"][0].get("witness").is_none());
    assert!(losses(&result)
        .iter()
        .any(|(_, message)| message
            .contains("terminating face: rollback carrier type CONE is not supported")));
    assert_eq!(charged(&result, FIRST), 1);
}

#[test]
fn a_face_absent_from_the_input_state_keeps_its_reference_and_a_loss() {
    let result = review::decode(&changed(&to_face(), |path, value| {
        if path.ends_with("bodydetails/2.json") {
            value["bodies"][0]["faces"] = json!([]);
        }
    }));
    let end = end(&result);
    assert!(end["target"]["picks"]["value"][0].get("witness").is_none());
    assert!(losses(&result)
        .iter()
        .any(|(_, message)| message.contains("top is absent at this feature's rollback index")));
    assert_eq!(charged(&result, FIRST), 1);
}
