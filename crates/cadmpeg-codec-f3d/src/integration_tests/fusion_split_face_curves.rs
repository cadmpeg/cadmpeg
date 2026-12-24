// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a Split Face by a Sketch curve.

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{sole_operation, wire};

/// The Split Face of `bytes` projects its curve along the normal of its Sketch,
/// and no loss calls the cut assumed.
fn assert_projected_along_sketch_normal(bytes: &'static [u8]) {
    let result = super::corpus_decode(bytes);
    let losses = &result.report().losses;
    let ir = wire(result.ir());
    let split = sole_operation(&ir, "split", losses);
    let method = &split["mode"]["method"];
    assert_eq!(method["kind"], "project", "{split}");
    assert_eq!(method["value"]["kind"], "sketch_normal", "{split}");
    let tools = &split["mode"]["tools"]["tools"]["picks"]["value"];
    assert_eq!(tools[0]["target"]["kind"], "sketch_entity", "{split}");
    for code in [
        F3dLossCode::FeatureSplitToolFaceUnresolved,
        F3dLossCode::FeatureSplitSketchNormalAssumed,
    ] {
        assert!(!losses.iter().any(|loss| loss.code == code.kind()));
    }
}

#[test]
fn a_line_on_the_face_divides_it() {
    assert_projected_along_sketch_normal(include_bytes!(
        "../../../../corpus/f3d/split_face_line_on_face.f3d"
    ));
}

#[test]
fn a_circle_in_an_inclined_sketch_cuts_along_its_own_sketch_normal() {
    assert_projected_along_sketch_normal(include_bytes!(
        "../../../../corpus/f3d/split_face_inclined_circle.f3d"
    ));
}

/// The included line rises through its Sketch plane, so its cut along the
/// normal of that plane is an assumption.
#[test]
fn a_line_of_a_spatial_sketch_is_assumed_to_cut_along_the_stored_sketch_normal() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/split_face_spatial_line.f3d"
    ));
    let losses = &result.report().losses;
    let ir = wire(result.ir());
    let split = sole_operation(&ir, "split", losses);
    let method = &split["mode"]["method"];
    assert_eq!(method["kind"], "project", "{split}");
    assert_eq!(method["value"]["kind"], "along", "{split}");
    let normal = &method["value"]["value"]["resolved"];
    assert_eq!(
        ["x", "y", "z"].map(|axis| normal[axis].as_f64()),
        [Some(0.0), Some(0.0), Some(1.0)],
        "{split}"
    );
    let tools = &split["mode"]["tools"]["tools"]["picks"]["value"];
    assert_eq!(
        tools[0]["target"]["kind"], "spatial_sketch_entity",
        "{split}"
    );
    let noted = |code: F3dLossCode| losses.iter().any(|loss| loss.code == code.kind());
    assert!(noted(F3dLossCode::FeatureSplitSketchNormalAssumed));
    assert!(!noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
}
