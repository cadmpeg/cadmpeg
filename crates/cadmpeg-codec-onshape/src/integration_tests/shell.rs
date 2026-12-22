// SPDX-License-Identifier: Apache-2.0
//! Face-removal shell features map to the typed Shell operation.
use crate::test_support::{fixture, review};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;

fn shell_bundle(edit: impl Fn(&mut Vec<Value>)) -> Vec<u8> {
    review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/bodydetails/2.json") {
            value["bodies"][0]["faces"] = json!([{
                "id": "opening", "type": "PLANE",
                "surface": {"type": "PLANE", "origin": {"x": 0, "y": 0, "z": 0.002},
                    "normal": {"x": 0.0, "y": 0.0, "z": 1.0}},
                "loops": [{"coedges": [{"edgeId": "upright"}]}]
            }]);
        }
        if path.ends_with("/features.json") {
            let feature = &mut value["features"][2];
            feature["featureType"] = json!("shell");
            feature["name"] = json!("Wall");
            let mut parameters = vec![
                json!({"parameterId": "entities", "queries": [
                    {"btType": "BTMIndividualQuery-138", "deterministicIds": ["opening"]}]}),
                json!({"parameterId": "thickness", "expression": "0.5 mm"}),
                json!({"parameterId": "oppositeDirection", "value": false}),
            ];
            edit(&mut parameters);
            feature["parameters"] = Value::Array(parameters);
        }
    })
}

fn losses(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect()
}

#[test]
fn an_inward_face_removal_shell_maps_with_its_thickness_and_dependency() {
    let result = review::decode(&shell_bundle(|_| {}));
    assert!(!losses(&result).iter().any(|code| code.contains("shell")));
    let design = review::design_operation(result.ir(), "Corner round");
    assert_eq!(design["kind"], "shell");
    assert_eq!(
        design["value"]["removed"]["picks"]["value"],
        json!([{"target":{"kind":"native","value":{"within":{"kind":"feature","value":"onshape:model:feature#Plate"}}},
            "native":{"codec":"onshape","value":{"kind":"text","value":"opening"}},"resolved":[{"kind":"face","value":"onshape:model:face#opening"}],"witness":{"curves":[],"point":{"x":0.0,"y":0.0,"z":2.0},"direction":{"x":0.0,"y":0.0,"z":1.0}}}])
    );
    assert_eq!(
        design["value"]["thickness"],
        json!({"kind":"one_side","value":{"value":{"kind":"literal","value":0.5},"side":{"kind":"inside"}}})
    );
    let evaluation = result
        .ir()
        .design
        .evaluations
        .iter()
        .find(|evaluation| {
            evaluation.content.as_ref().is_some_and(|content| {
                content
                    .delta
                    .records
                    .faces
                    .iter()
                    .any(|face| face.id.as_str() == "onshape:model:face#opening")
            })
        })
        .expect("the stored input face has an evaluation");
    let records = &evaluation.content.as_ref().unwrap().delta.records;
    let face = records
        .faces
        .iter()
        .find(|face| face.id.as_str() == "onshape:model:face#opening")
        .unwrap();
    let shell = records
        .shells
        .iter()
        .find(|shell| shell.id == face.shell)
        .unwrap();
    let region = records
        .regions
        .iter()
        .find(|region| region.id == shell.region)
        .unwrap();
    assert!(records.bodies.iter().any(|body| body.id == region.body));
    review::validate(result);
}

#[test]
fn shell_controls_outside_the_stored_forms_keep_the_feature_native_with_a_named_loss() {
    type Edit = Box<dyn Fn(&mut Vec<Value>)>;
    let cases: Vec<(&str, Edit)> = vec![
        (
            "hollow",
            Box::new(|p| p.push(json!({"parameterId": "isHollow", "value": true}))),
        ),
        (
            "part selection",
            Box::new(|p| p.push(json!({"parameterId": "parts", "queries": []}))),
        ),
        (
            "repeated part selection",
            Box::new(|p| {
                p.push(json!({"parameterId": "parts", "queries": []}));
                p.push(json!({"parameterId": "parts", "queries": []}));
            }),
        ),
        (
            "unlisted control",
            Box::new(|p| p.push(json!({"parameterId": "unlisted", "value": false}))),
        ),
    ];
    for (name, edit) in cases {
        let result = review::decode(&shell_bundle(edit));
        let codes = losses(&result);
        // A repeated parameter is a malformed record, refused before shell support is assessed.
        let want = if name == "unlisted control" || name == "repeated part selection" {
            "onshape/history.not-supported"
        } else {
            "onshape/shell.not-supported"
        };
        assert!(codes.iter().any(|code| code == want), "{name}: {codes:?}");
    }
}

#[test]
fn a_shell_without_a_resolvable_removed_face_stays_native() {
    for ids in [json!(["absent"]), json!([])] {
        let result = review::decode(&shell_bundle(|p| {
            p[0] = json!({"parameterId": "entities", "queries": [
                {"btType": "BTMIndividualQuery-138", "deterministicIds": ids.clone()}]});
        }));
        assert!(losses(&result)
            .iter()
            .any(|code| code == "onshape/history.not-supported"));
    }
}

#[test]
fn a_shell_does_not_resolve_faces_from_an_unreadable_input_evaluation() {
    let bytes = review::edit(&shell_bundle(|_| {}), |path, value| {
        if path.ends_with("/bodydetails/2.json") {
            value["bodies"][0]["vertices"] = json!([{"id":"invalid-point"}]);
        }
    });
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "shell");
    assert!(operation["value"]["removed"]["picks"]["value"][0]
        .get("resolved")
        .is_none());
    assert!(losses(&result)
        .iter()
        .any(|code| code == "onshape/history.evaluation-unresolved"));
}

#[test]
fn a_shell_resolves_faces_from_a_state_first_stored_at_an_earlier_sketch() {
    let bytes = review::members(&shell_bundle(|_| {}), |members| {
        let studio = "partstudios/studio/";
        let read = |members: &std::collections::BTreeMap<String, Vec<u8>>, name: &str| -> Value {
            json::from_slice(&members[&format!("{studio}{name}")]).unwrap()
        };
        let mut features = read(members, "features.json");
        let mut sketch = features["features"][0].clone();
        sketch["featureId"] = json!("Spare sketch");
        sketch["name"] = json!("Spare sketch");
        features["features"]
            .as_array_mut()
            .unwrap()
            .insert(2, sketch);
        features["rollbackIndex"] = json!(4);
        let input = read(members, "bodydetails/2.json");
        for (name, value) in [
            ("features.json", features),
            ("bodydetails/3.json", input),
            ("bodydetails/index.json", json!([2, 3])),
        ] {
            members.insert(format!("{studio}{name}"), json::to_vec(&value).unwrap());
        }
    });
    let result = review::decode(&bytes);
    let holder = result
        .ir()
        .design
        .evaluations
        .iter()
        .find(|evaluation| {
            evaluation.content.as_ref().is_some_and(|content| {
                let faces = &content.delta.records.faces;
                faces
                    .iter()
                    .any(|face| face.id.as_str() == "onshape:model:face#opening")
            })
        })
        .expect("the stored input face has an evaluation");
    assert!(
        holder.id.as_str().ends_with('2'),
        "the sketch stores the state first: {}",
        holder.id.as_str()
    );
    let operation = review::design_operation(result.ir(), "Corner round");
    assert_eq!(
        operation["value"]["removed"]["picks"]["value"][0]["resolved"],
        json!([{"kind": "face", "value": "onshape:model:face#opening"}])
    );
}
