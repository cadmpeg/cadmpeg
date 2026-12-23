// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a Split Face by a Sketch curve.

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{sole_operation, wire};

/// The Split Face of `bytes` states `method`, and its curve tool needs no
/// surface.
fn assert_curve_tool(bytes: &'static [u8], method: &str) {
    let result = super::corpus_decode(bytes);
    let losses = &result.report().losses;
    let ir = wire(result.ir());
    let split = sole_operation(&ir, "split", losses);
    assert_eq!(split["mode"]["method"]["kind"], method, "{split}");
    let tools = &split["mode"]["tools"]["tools"]["picks"]["value"];
    assert_eq!(tools[0]["target"]["kind"], "sketch_entity", "{split}");
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureSplitToolFaceUnresolved.kind()));
}

#[test]
fn a_line_on_the_face_divides_it() {
    assert_curve_tool(
        include_bytes!("../../../../corpus/f3d/split_face_line_on_face.f3d"),
        "intersect",
    );
}

#[test]
fn a_circle_above_the_face_is_projected_onto_it() {
    assert_curve_tool(
        include_bytes!("../../../../corpus/f3d/split_face_closest_point.f3d"),
        "project",
    );
}
