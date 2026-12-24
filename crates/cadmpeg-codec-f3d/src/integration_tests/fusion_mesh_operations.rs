// SPDX-License-Identifier: Apache-2.0
//! Mesh features on whole mesh bodies.

use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{operation, pick_records, picks, rows, wire};

/// The mesh operations that the features of `ir` state.
fn operations(ir: &Value) -> Vec<&Value> {
    rows(&ir["design"]["features"])
        .iter()
        .filter(|feature| feature["definition"]["operation"]["kind"] == "mesh")
        .map(|feature| operation(feature, "mesh"))
        .collect()
}

/// The save cuts a 20 mm cube at a work plane 8 mm above its base and keeps
/// the lower part.
#[test]
fn a_flipped_plane_cut_states_its_plane_its_side_and_its_fill() {
    let result = super::corpus_decode(include_bytes!("../../../../corpus/f3d/mesh_cut_flip.f3d"));
    let ir = wire(result.ir());
    let operations = operations(&ir);
    let [cut] = operations.as_slice() else {
        panic!("one mesh operation: {:#?}", result.report().losses)
    };
    assert_eq!(pick_records(&cut["source"]), [[213]]);
    assert_eq!(cut["kind"]["kind"], "plane_cut");
    let kind = &cut["kind"]["value"];
    assert_eq!(kind["cut"]["kind"], "trim");
    assert_eq!(kind["cut"]["flip"], true);
    assert_eq!(kind["fill"], "minimal");
    let plane = &kind["plane"];
    let [pick] = picks(&plane["inputs"][0]["reference"]["value"]) else {
        panic!("one picked plane")
    };
    assert_eq!(pick["target"]["kind"], "datum");
    let resolved = |field: &str| {
        ["x", "y", "z"].map(|axis| {
            plane["resolved"][field][axis]
                .as_f64()
                .expect("a coordinate")
        })
    };
    assert_eq!(resolved("normal"), [0.0, 0.0, 1.0]);
    assert!((resolved("origin")[2] - 8.0).abs() < 1e-9);
    let losses = &result.report().losses;
    for code in [
        F3dLossCode::FeatureNativeValueOmitted,
        F3dLossCode::MeshCutSideAssumed,
    ] {
        assert!(losses.iter().all(|loss| loss.code != code.kind()));
    }
}

/// The save merges a tool body into the imported one and separates the result
/// by shells.
#[test]
fn a_merge_and_a_separation_keep_their_selectors() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/mesh_separate_shells.f3d"
    ));
    let ir = wire(result.ir());
    let operations = operations(&ir);
    let [combine, separate] = operations.as_slice() else {
        panic!("two mesh operations: {:#?}", result.report().losses)
    };
    let integer = |operation: &Value, name: &str| {
        operation["native_options"][name]["value"]["value"]
            .as_u64()
            .expect("an integer option")
    };
    assert_eq!(pick_records(&combine["source"]), [[213]]);
    assert_eq!(combine["kind"]["kind"], "combine");
    assert_eq!(pick_records(&combine["kind"]["value"]["tools"]), [[358]]);
    assert!(combine["kind"]["value"].get("op").is_none());
    assert_eq!(integer(combine, "f3d:mesh_combine_operation"), 3);
    assert_eq!(integer(combine, "f3d:mesh_combine_algorithm"), 0);

    assert_eq!(pick_records(&separate["source"]), [[213]]);
    assert_eq!(separate["kind"]["kind"], "native");
    assert_eq!(separate["kind"]["value"], "f3d:MeshSeparate");
    assert_eq!(integer(separate, "f3d:mesh_separate_type"), 0);
    let keep = &separate["native_options"]["f3d:mesh_separate_keep_body"];
    assert_eq!(keep["value"]["value"], false);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == F3dLossCode::FeatureNativeValueOmitted.kind()
            && loss.message.contains("the separated body references")
    }));
}
