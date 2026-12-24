// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a Ruled Surface, a Split Face, and a Silhouette
//! Split along an origin axis.

use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{rows, sole_operation, wire};

/// `direction` has one input, which picks the origin `axis`, and the solved
/// unit vector `vector`.
fn assert_axis(direction: &Value, axis: &str, vector: [f64; 3]) {
    let [input] = rows(&direction["inputs"]) else {
        panic!("one input: {direction}")
    };
    assert_eq!(input["role"]["relation"]["kind"], "parallel", "{input}");
    assert!(input["reversed"].is_null(), "{input}");
    let [pick] = rows(&input["reference"]["value"]["picks"]["value"]) else {
        panic!("one pick: {input}")
    };
    assert_eq!(pick["target"]["kind"], "principal", "{pick}");
    assert_eq!(pick["target"]["value"]["entity"], axis, "{pick}");
    let resolved = ["x", "y", "z"].map(|key| direction["resolved"][key].as_f64().expect(key));
    for (value, expected) in resolved.into_iter().zip(vector) {
        assert!((value - expected).abs() < 1.0e-12, "{resolved:?}");
    }
}

#[test]
fn a_ruled_surface_names_the_origin_axis_of_its_direction() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/ruled_origin_axis.f3d"
    ));
    let ir = wire(result.ir());
    let ruled = sole_operation(&ir, "implicit_sweep", &result.report().losses);
    let mode = &ruled["section"]["value"]["mode"];
    assert_eq!(mode["kind"], "direction", "{mode}");
    assert_axis(&mode["value"]["direction"], "y_axis", [0.0, 1.0, 0.0]);
}

#[test]
fn a_split_face_names_the_origin_axis_of_its_projection() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/split_face_origin_axis.f3d"
    ));
    let losses = &result.report().losses;
    let ir = wire(result.ir());
    let split = sole_operation(&ir, "split", losses);
    let method = &split["mode"]["method"];
    assert_eq!(method["kind"], "project", "{method}");
    assert_eq!(method["value"]["kind"], "along", "{method}");
    assert_axis(&method["value"]["value"], "z_axis", [0.0, 0.0, 1.0]);
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureSplitFaceGroupsUnresolved.kind()));
}

/// The component of the split is turned by 180 degrees about X, and the vector
/// and the axis have the frame of that component.
#[test]
fn a_silhouette_split_in_a_turned_component_points_along_its_own_axis() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/silhouette_split_turned_component.f3d"
    ));
    let ir = wire(result.ir());
    let split = sole_operation(&ir, "split", &result.report().losses);
    let direction = &split["mode"]["tools"];
    assert_eq!(direction["kind"], "silhouette", "{split}");
    assert_axis(direction, "z_axis", [0.0, 0.0, 1.0]);
}
