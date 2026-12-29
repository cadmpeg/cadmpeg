// SPDX-License-Identifier: Apache-2.0
use crate::test_support::{
    fixture,
    review::{decode, members},
};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

fn bundle(states: &[serde_json::Value]) -> Vec<u8> {
    bundle_of("hole", states)
}

fn bundle_of(name: &str, states: &[serde_json::Value]) -> Vec<u8> {
    members(&fixture(name), |members| {
        members.insert(
            "partstudios/studio/bodydetails/index.json".into(),
            json::to_vec(&(0..states.len()).collect::<Vec<_>>()).unwrap(),
        );
        for (index, state) in states.iter().enumerate() {
            members.insert(
                format!("partstudios/studio/bodydetails/{index}.json"),
                json::to_vec(
                    &json!({"microversionId":{"theId":"synthetic-microversion"},"bodies":state}),
                )
                .unwrap(),
            );
        }
    })
}

fn body(z: f64) -> serde_json::Value {
    json!([{"id":"plate","faces":[{"id":"entry","orientation":true,"surface":{"type":"PLANE","origin":[0.0,0.0,z],"normal":[0.0,0.0,1.0]}}],"vertices":[{"id":"a","point":[0.0,0.0,z]},{"id":"b","point":[0.01,0.0,z]}],"edges":[{"id":"side","vertices":["a","b"],"curve":{"type":"LINE","origin":[0.0,0.0,z],"direction":[1.0,0.0,0.0]}}]}])
}

#[test]
fn hole_input_evaluation_holds_extrude_body_and_carriers() {
    let result = decode(&bundle(&[json!([]), json!([]), body(0.002), body(0.002)]));
    let evaluations = &result.ir().design.evaluations;
    let state = &evaluations
        .iter()
        .map(|evaluation| &evaluation.content.as_ref().unwrap().delta)
        .find(|state| !state.records.bodies.is_empty())
        .unwrap();
    assert_eq!(state.records.bodies.len(), 1);
    assert_eq!(state.records.faces.len(), 1);
    assert_eq!(state.records.edges.len(), 1);
    assert!(state.records.edges[0].ends.is_some());
    assert_eq!(state.records.vertices.len(), 2);
    assert_eq!(state.records.surfaces.len(), 1);
    assert_eq!(state.records.curves.len(), 1);
    assert_eq!(state.owners.len(), 1);
    assert_eq!(state.records.faces[0].shell, state.records.shells[0].id);
    assert_eq!(state.records.regions[0].body, state.records.bodies[0].id);
    let positions: Vec<_> = evaluations
        .iter()
        .map(|evaluation| json::to_value(&evaluation.of).unwrap())
        .collect();
    for (i, position) in positions.iter().enumerate() {
        assert!(!positions[..i].contains(position), "{position}");
    }
}

#[test]
fn rollback_evaluations_are_deterministic_and_distinct() {
    let bytes = bundle(&[json!([]), json!([]), body(0.002), body(0.004)]);
    let first = decode(&bytes);
    let states = &first.ir().design.evaluations;
    for (i, state) in states.iter().enumerate() {
        assert!(states[..i].iter().all(|earlier| earlier.id != state.id));
    }
    assert_eq!(states, &decode(&bytes).ir().design.evaluations);
}

#[test]
fn later_rollback_state_shares_unchanged_records_with_its_base() {
    let result = decode(&bundle_of(
        "hole-forms",
        &[
            json!([]),
            json!([]),
            body(0.002),
            body(0.002),
            body(0.002),
            body(0.004),
        ],
    ));
    let states = &result.ir().design.evaluations;
    let content = |i: usize| states[i].content.as_ref().unwrap();
    let base = |i: usize| json::to_value(&content(i).base).unwrap();
    assert_eq!(states.len(), 4);
    assert_eq!(base(0), json!({"kind":"empty"}));
    for i in 1..states.len() {
        assert_eq!(
            base(i),
            json!({"kind":"evaluation","value":states[i - 1].id.as_str()})
        );
    }
    let first = &content(1).delta.records;
    assert_eq!(first.bodies.len(), 1);
    assert_eq!(first.faces.len(), 1);
    let unchanged = &content(2).delta;
    assert!(unchanged.records.bodies.is_empty());
    assert!(unchanged.records.faces.is_empty());
    assert!(unchanged.records.surfaces.is_empty());
    assert!(unchanged.removed.is_empty());
    assert!(unchanged.owners.is_empty());
    let moved = &content(3).delta.records;
    assert!(moved.bodies.is_empty());
    assert!(moved.faces.is_empty());
    assert_eq!(moved.surfaces.len(), 1);
    assert_eq!(moved.points.len(), 2);
    assert!(content(3).delta.removed.is_empty());
}

#[test]
fn rollback_edge_without_vertices_takes_its_stated_end_points() {
    let state = json!([{"id":"plate","faces":[],"vertices":[],"edges":[{"id":"upright","vertices":[],
        "curve":{"type":"LINE","origin":[0.0,0.0,0.0],"direction":[0.0,0.0,1.0]},
        "geometry":{"startPoint":{"x":0.0,"y":0.0,"z":0.0},"endPoint":{"x":0.0,"y":0.0,"z":0.002}}}]}]);
    let result = decode(&bundle(&[json!([]), json!([]), state.clone(), state]));
    let records = &result
        .ir()
        .design
        .evaluations
        .iter()
        .map(|evaluation| &evaluation.content.as_ref().unwrap().delta.records)
        .find(|records| !records.edges.is_empty())
        .unwrap();
    assert_eq!(records.edges.len(), 1);
    let rows = json::to_value(records).unwrap();
    let find = |arena: &str, id: &serde_json::Value| {
        rows[arena]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| &row["id"] == id)
            .unwrap()
            .clone()
    };
    let z = |role: &str| {
        let vertex = find("vertices", &rows["edges"][0]["ends"][role]);
        find("points", &vertex["point"])["position"]["z"]
            .as_f64()
            .unwrap()
    };
    assert!(z("start").abs() < 1e-9);
    assert!((z("end") - 2.0).abs() < 1e-9);
}

#[test]
fn rollback_records_carry_their_onshape_ids_as_native_names() {
    let result = decode(&bundle_of(
        "hole-forms",
        &[
            json!([]),
            json!([]),
            body(0.002),
            body(0.002),
            body(0.002),
            body(0.004),
        ],
    ));
    let states = &result.ir().design.evaluations;
    let names = |i: usize| &states[i].content.as_ref().unwrap().delta.names;
    let natives: std::collections::BTreeSet<(String, String)> = names(1)
        .iter()
        .map(|(entity, entry)| {
            let entity = json::to_value(entity).unwrap();
            let entry = json::to_value(entry.as_ref().unwrap()).unwrap();
            assert_eq!(entry["native"]["codec"], "onshape");
            (
                entity["kind"].as_str().unwrap().to_owned(),
                entry["native"]["value"]["value"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
            )
        })
        .collect();
    let expected: std::collections::BTreeSet<(String, String)> = [
        ("body", "plate"),
        ("face", "entry"),
        ("edge", "side"),
        ("vertex", "a"),
        ("vertex", "b"),
    ]
    .into_iter()
    .map(|(kind, native)| (kind.to_owned(), native.to_owned()))
    .collect();
    assert_eq!(natives, expected);
    assert!(names(2).is_empty());
    assert!(names(3).is_empty());
}

#[test]
fn rollback_carriers_report_each_assumption_once() {
    let mut state = body(0.002);
    state[0]["faces"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"bore","surface":{"type":"CYLINDER","origin":[0.0,0.0,0.0],"axis":[0.0,0.0,1.0],"radius":0.001}}));
    let result = decode(&bundle(&[json!([]), json!([]), state.clone(), state]));
    let codes: Vec<String> = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .filter(|code| code.ends_with("-assumed") && code.contains("evaluation"))
        .collect();
    for code in [
        "onshape/history.evaluation-face-sense-assumed",
        "onshape/history.evaluation-reference-direction-assumed",
        "onshape/history.evaluation-cylinder-axis-assumed",
    ] {
        assert_eq!(codes.iter().filter(|c| *c == code).count(), 1, "{codes:?}");
    }
}

#[test]
fn rollback_stored_loops_keep_order_roles_and_repeated_edge_uses() {
    let mut state = body(0.002);
    state[0]["faces"][0]["loops"] = json!([{"isOuter":true,"coedges":[
        {"edgeId":"side","orientation":true},
        {"edgeId":"side","orientation":false}]}]);
    let result = decode(&bundle(&[json!([]), json!([]), state]));
    let records = result
        .ir()
        .design
        .evaluations
        .iter()
        .map(|evaluation| &evaluation.content.as_ref().unwrap().delta.records)
        .find(|records| !records.faces.is_empty())
        .unwrap();
    let rows = json::to_value(records).unwrap();
    assert_eq!(rows["faces"][0]["loops"]["kind"], "classified");
    assert_eq!(records.loops.len(), 1);
    assert_eq!(records.coedges.len(), 2);
    assert_eq!(rows["coedges"][0]["sense"], "forward");
    assert_eq!(rows["coedges"][1]["sense"], "reversed");
    assert_eq!(records.coedges[0].radial_next, records.coedges[1].id);
    assert_eq!(records.coedges[1].radial_next, records.coedges[0].id);
    assert!(records.shells[0].members.is_empty());
}

#[test]
fn rollback_missing_edge_keeps_only_the_proven_loops() {
    let mut state = body(0.002);
    state[0]["faces"][0]["loops"] = json!([
        {"isOuter":true,"coedges":[{"edgeId":"side","orientation":true}]},
        {"isOuter":false,"coedges":[{"edgeId":"absent","orientation":false}]}]);
    let result = decode(&bundle(&[json!([]), json!([]), state]));
    let records = result
        .ir()
        .design
        .evaluations
        .iter()
        .map(|evaluation| &evaluation.content.as_ref().unwrap().delta.records)
        .find(|records| !records.faces.is_empty())
        .unwrap();
    assert!(records.faces[0].loops.is_partial());
    assert_eq!(records.loops.len(), 1);
    assert_eq!(records.coedges.len(), 1);
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("rollback face boundary is incomplete")
        && loss.message.contains("subject: entry")));
}

#[test]
fn rollback_point_body_has_a_free_vertex_shell() {
    let state =
        json!([{"id":"point-body","type":"POINT","vertices":[{"id":"tip","point":[0.0,0.0,0.0]}]}]);
    let result = decode(&bundle(&[state]));
    let records = &result.ir().design.evaluations[0]
        .content
        .as_ref()
        .unwrap()
        .delta
        .records;
    assert_eq!(records.bodies.len(), 1);
    assert_eq!(records.vertices.len(), 1);
    let shell = json::to_value(&records.shells[0]).unwrap();
    assert_eq!(shell["members"][0]["kind"], "free_vertex");
    assert_eq!(
        shell["members"][0]["id"],
        json::to_value(&records.vertices[0].id).unwrap()
    );
}

#[test]
fn rollback_leftover_vertex_is_kept_as_a_free_vertex() {
    let state = json!([{"id":"filtered","type":"SOLID","vertices":[{"id":"unused","point":[0.001,0.002,0.003]}]}]);
    let result = decode(&bundle(&[state]));
    let records = &result.ir().design.evaluations[0]
        .content
        .as_ref()
        .unwrap()
        .delta
        .records;
    assert_eq!(records.vertices.len(), 1);
    let position = json::to_value(&records.points[0]).unwrap()["position"].clone();
    for (axis, expected) in [("x", 1.0), ("y", 2.0), ("z", 3.0)] {
        assert!((position[axis].as_f64().unwrap() - expected).abs() < 1e-9);
    }
    let shell = json::to_value(&records.shells[0]).unwrap();
    assert_eq!(
        shell["members"],
        json!([{"kind": "free_vertex", "id": records.vertices[0].id}])
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code.to_string() == "onshape/history.evaluation-vertex-unowned" }));
    crate::test_support::review::validate(result);
}

#[test]
fn rollback_evaluation_resolves_fillet_edge_picks() {
    let result = decode(&fixture("plate-fillet"));
    let op = crate::test_support::review::design_operation(result.ir(), "Corner round");
    assert_eq!(
        op["value"]["sets"][0]["edges"]["picks"]["value"][0]["resolved"],
        json!([{"kind": "edge", "value": "onshape:model:edge#upright"}]),
        "{op}"
    );
}

#[test]
fn rollback_evaluation_resolves_fillet_edge_picks_with_tangent_propagation() {
    let bytes = crate::test_support::review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            value["features"][2]["parameters"]
                .as_array_mut()
                .unwrap()
                .push(json!({"parameterId": "tangentPropagation", "value": true}));
        }
    });
    let result = decode(&bytes);
    let op = crate::test_support::review::design_operation(result.ir(), "Corner round");
    let picks = &op["value"]["sets"][0]["edges"]["picks"];
    assert_eq!(picks["kind"], "rule", "{op}");
    assert_eq!(
        picks["value"]["terms"][0]["seeds"][0]["resolved"],
        json!([{"kind": "edge", "value": "onshape:model:edge#upright"}]),
        "{op}"
    );
    crate::test_support::review::validate(result);
}

#[test]
fn rollback_evaluation_resolves_combine_and_extrude_body_picks() {
    let combine_bytes =
        crate::test_support::review::edit(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("/bodydetails/2.json") {
                let mut second = value["bodies"][0].clone();
                second["id"] = json!("tool");
                value["bodies"].as_array_mut().unwrap().push(second);
            }
            if path.ends_with("/features.json") {
                value["features"][2] = json!({
                    "featureId": "Cut",
                    "featureType": "booleanBodies",
                    "name": "Cut",
                    "parameters": [
                        {"parameterId": "operationType", "value": "SUBTRACTION"},
                        {"parameterId": "targets", "queries": [{"deterministicIds": ["body"]}]},
                        {"parameterId": "tools", "queries": [{"deterministicIds": ["tool"]}]},
                        {"parameterId": "keepTools", "value": false}
                    ]
                });
            }
        });
    let combine_result = decode(&combine_bytes);
    let combine = crate::test_support::review::design_operation(combine_result.ir(), "Cut");
    assert_eq!(
        combine["value"]["target"]["picks"]["value"][0]["resolved"],
        json!([{"kind": "body", "value": "onshape:model:body#body"}]),
        "{combine}"
    );
    assert_eq!(
        combine["value"]["tools"]["picks"]["value"][0]["resolved"],
        json!([{"kind": "body", "value": "onshape:model:body#tool"}]),
        "{combine}"
    );
    let pocket_bytes = crate::test_support::review::edit(
        &fixture("plate-fillet"),
        |path, value| {
            if path.ends_with("/features.json") {
                value["features"][2] = json!({
                    "featureId": "Pocket",
                    "featureType": "extrude",
                    "name": "Pocket",
                    "parameters": [
                        {"parameterId": "bodyType", "value": "SOLID"},
                        {"parameterId": "operationType", "value": "REMOVE"},
                        {"parameterId": "entities", "queries": [{"btType": "BTMIndividualSketchRegionQuery-140", "featureId": "Base sketch"}]},
                        {"parameterId": "endBound", "value": "BLIND"},
                        {"parameterId": "depth", "expression": "1 mm"},
                        {"parameterId": "defaultScope", "value": false},
                        {"parameterId": "booleanScope", "queries": [{"deterministicIds": ["body"]}]}
                    ]
                });
            }
        },
    );
    let pocket_result = decode(&pocket_bytes);
    let pocket = crate::test_support::review::design_operation(pocket_result.ir(), "Pocket");
    assert_eq!(
        pocket["value"]["output"]["boolean"]["targets"]["picks"]["value"][0]["resolved"],
        json!([{"kind": "body", "value": "onshape:model:body#body"}]),
        "{pocket}"
    );
}
