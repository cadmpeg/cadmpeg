// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of Trims with a known removed piece.

use serde_json::Value;

use crate::test_support::design_facts::{rows, sole_operation, wire};

/// The index and the count of the one piece that the Trim removes.
fn removed_piece(bytes: &'static [u8]) -> [Value; 2] {
    let result = super::corpus_decode(bytes);
    let ir = wire(result.ir());
    let split = sole_operation(&ir, "split", &result.report().losses);
    let kept = &split["mode"]["kept"];
    assert_eq!(kept["kind"], "pieces", "{split}");
    let [pick] = rows(&kept["value"]["remove"]["picks"]["value"]) else {
        panic!("one removed piece: {kept}")
    };
    let [face] = rows(&pick["resolved"]) else {
        panic!("one face: {pick}")
    };
    assert_eq!(face["kind"], "face", "{pick}");
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::FeatureDesignOperandOmitted.kind()));
    ["index", "count"].map(|key| pick["domain"]["value"][key].clone())
}

#[test]
fn a_trim_names_the_removed_part_above_a_plane() {
    let removed = removed_piece(include_bytes!(
        "../../../../corpus/f3d/trim_plane_upper.f3d"
    ));
    assert_eq!(removed, [1, 2].map(Value::from));
}

#[test]
fn a_trim_names_the_removed_disc_inside_a_circle() {
    let removed = removed_piece(include_bytes!(
        "../../../../corpus/f3d/trim_circle_inside.f3d"
    ));
    assert_eq!(removed, [0, 2].map(Value::from));
}
