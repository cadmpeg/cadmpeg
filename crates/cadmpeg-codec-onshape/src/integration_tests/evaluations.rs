// SPDX-License-Identifier: Apache-2.0
use crate::test_support::{
    fixture,
    review::{decode, members},
};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

fn bundle(states: &[serde_json::Value]) -> Vec<u8> {
    members(&fixture("hole"), |members| {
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
fn empty_rollback_is_a_stored_empty_evaluation() {
    let result = decode(&bundle(&[json!([])]));
    let evaluation = &result.ir().design.evaluations[0];
    assert!(matches!(
        evaluation.content.as_ref().unwrap().base,
        cadmpeg_ir::design::evaluation::StateBase::Empty
    ));
    assert!(evaluation
        .content
        .as_ref()
        .unwrap()
        .delta
        .records
        .bodies
        .is_empty());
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
