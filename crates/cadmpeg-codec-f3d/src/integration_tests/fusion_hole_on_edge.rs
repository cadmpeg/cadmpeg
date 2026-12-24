// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion API save of a Hole placed at the midpoint of an edge.

use cadmpeg_core::json;

use crate::test_support::design_facts::{feature, operation, picks, rows, wire};

#[test]
fn a_hole_at_the_midpoint_of_an_edge_states_the_edge_and_its_half() {
    // Fusion: position (20, 0, 10) mm, the midpoint of the edge from
    // (0, 0, 10) to (40, 0, 10) mm.
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/hole_on_edge_midpoint.f3d"
    ));
    let ir = wire(result.ir());
    let positions = &operation(feature(&ir, "Hole1"), "hole")["positions"];
    assert_eq!(positions["kind"], "placed", "{positions}");
    let [position] = rows(&positions["value"]) else {
        panic!("one position: {positions}");
    };
    assert_eq!(
        position["resolved"],
        json!({"x": 20.0, "y": 0.0, "z": 10.0})
    );
    let [input] = rows(&position["inputs"]) else {
        panic!("one input: {position}");
    };
    assert_eq!(input["role"]["relation"]["kind"], "at_parameter", "{input}");
    assert_eq!(
        input["value"],
        json!({"kind": "ratio", "value": {"kind": "literal", "value": 0.5}})
    );
    let [edge] = picks(&input["reference"]["value"]) else {
        panic!("one edge pick: {input}");
    };
    assert_eq!(
        edge["witness"]["endpoints"],
        json!([
            {"x": 0.0, "y": 0.0, "z": 10.0},
            {"x": 40.0, "y": 0.0, "z": 10.0}
        ])
    );
    let assumed = crate::loss::F3dLossCode::HoleEdgeFractionAssumed.kind();
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != assumed));
}
