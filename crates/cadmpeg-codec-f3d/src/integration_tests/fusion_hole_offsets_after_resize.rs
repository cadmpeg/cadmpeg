// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save of a Hole dimensioned from two edges of its face, after
//! an edit that moves the face centre where its point record lies.

use crate::test_support::design_facts::{feature, operation, rows, wire};

#[test]
fn a_resized_face_places_the_hole_at_its_edge_distances() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/hole_offsets_after_face_resize.f3d"
    ));
    let ir = wire(result.ir());
    let positions = &operation(feature(&ir, "Hole4"), "hole")["positions"];
    assert_eq!(positions["kind"], "placed", "{positions}");
    let [position] = rows(&positions["value"]) else {
        panic!("one position: {positions}");
    };
    let resolved = &position["resolved"];
    let coordinates = ["x", "y", "z"].map(|axis| resolved[axis].as_f64().unwrap());
    for (actual, expected) in coordinates
        .into_iter()
        .zip([51.042_546_720_383_51, 0.0, 5.0])
    {
        assert!((actual - expected).abs() < 1.0e-9, "{resolved}");
    }
    let inputs = rows(&position["inputs"]);
    assert_eq!(inputs.len(), 2, "{position}");
    assert!(inputs
        .iter()
        .all(|input| input["role"]["relation"]["kind"] == "offset"));
    let omitted = crate::loss::F3dLossCode::FeatureDesignOperandOmitted.kind();
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != omitted || !loss.message.contains("the positions")));
}
