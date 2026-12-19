// SPDX-License-Identifier: Apache-2.0
use super as topology;
use cadmpeg_core::json;
use serde_json::Value;

#[test]
fn tangent_propagation_follows_vertices_and_refuses_incomplete_chains() {
    let edge = |name: &str, vertices: Value, tangent: Value| {
        json!({"id":name,"vertices":vertices,
        "geometry":{"startVector":tangent,"endVector":tangent}})
    };
    let state = topology::State::testing(vec![
        edge("first", json!(["a", "b"]), topology::point([1.0, 0.0, 0.0])),
        edge("next", json!(["b", "c"]), topology::point([-1.0, 0.0, 0.0])),
        edge(
            "corner",
            json!(["c", "d"]),
            topology::point([0.0, 1.0, 0.0]),
        ),
    ]);
    let selected = topology::Picked {
        ids: vec!["first".to_owned()],
    };
    let expanded = state.tangent_chain(&selected).unwrap();
    assert_eq!(expanded.ids, ["first", "next"]);
    let state = topology::State::testing(vec![edge("first", json!(["a", "b"]), Value::Null)]);
    assert!(state
        .tangent_chain(&selected)
        .unwrap_err()
        .contains("endpoint tangents"));
}

fn cylinder_state(surface_type: &str) -> (topology::State, Value) {
    let circle = |name: &str, x: f64| json!({"id":name,"curve":{"type":"CIRCLE","origin":{"x":x,"y":0.0,"z":0.0}}});
    let face = json!({"id":"cyl",
        "surface":{"type":surface_type,"origin":{"x":0.04,"y":0.0,"z":0.0},
        "axis":{"x":-1.0,"y":0.0,"z":0.0},"radius":0.008},
        "loops":[{"coedges":[{"edgeId":"low"}]},{"coedges":[{"edgeId":"high"}]}]});
    let feature = json!({"parameters":[{"parameterId":"entities",
        "queries":[{"deterministicIds":["cyl"]}]}]});
    (
        topology::State::testing_faces(vec![face], vec![circle("low", 0.04), circle("high", 0.0)]),
        feature,
    )
}

#[test]
fn a_cylindrical_face_states_its_axis_radius_and_axial_extent_in_millimetres() {
    let (state, feature) = cylinder_state("CYLINDER");
    let cylinder = state.cylinder(&feature, "entities").unwrap();
    assert_eq!(cylinder.origin, [40.0, 0.0, 0.0]);
    assert_eq!(cylinder.axis, [-1.0, 0.0, 0.0]);
    assert!((cylinder.radius - 8.0).abs() < 1e-12);
    assert!((cylinder.low - 0.0).abs() < 1e-12 && (cylinder.high - 40.0).abs() < 1e-12);
}

#[test]
fn a_face_that_is_not_cylindrical_is_not_a_cylindrical_axis() {
    let (state, feature) = cylinder_state("PLANE");
    assert!(state
        .cylinder(&feature, "entities")
        .unwrap_err()
        .reason
        .contains("not cylindrical"));
}
