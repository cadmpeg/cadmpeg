// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of path patterns of one cut Extrude.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, picks, scalar, wire};
use crate::F3dCodec;

/// The IR of a corpus file whose path pattern has the second Extrude as its
/// seed and the Adjust method, with a settled step. `placed` tells whether the
/// layout places the instances.
fn path_pattern(bytes: &[u8], placed: bool) -> serde_json::Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let losses = &result.report().losses;
    let charged = |code: F3dLossCode| losses.iter().any(|loss| loss.code == code.kind());
    assert!(charged(F3dLossCode::FeaturePathPatternFeatureSeedAssumed));
    assert!(!charged(
        F3dLossCode::FeaturePathPatternReorderedSettingsAssumed
    ));
    assert!(!charged(
        F3dLossCode::FeaturePathPatternSettingsFrameAssumed
    ));
    let unplaced = losses.iter().any(|loss| {
        loss.code == F3dLossCode::FeatureDesignOperandOmitted.kind()
            && loss.message.contains("a start point that is not the start")
    });
    assert_eq!(unplaced, !placed);
    assert!(!charged(
        F3dLossCode::FeaturePathPatternStartPlacementAssumed
    ));
    let ir = wire(result.ir());
    let pattern = operation(feature(&ir, "PathPattern1"), "pattern");
    assert_eq!(pattern["seeds"]["kind"], "features", "{pattern}");
    let [seed] = picks(&pattern["seeds"]["features"]) else {
        panic!("one seed: {pattern}");
    };
    assert_eq!(seed["target"]["kind"], "feature_result", "{seed}");
    assert_eq!(seed["target"]["value"], feature(&ir, "Extrude2")["id"]);
    assert_eq!(pattern["seeds"]["method"]["kind"], "adjust", "{pattern}");
    assert_eq!(pattern["layout"]["kind"], "path", "{pattern}");
    ir
}

#[test]
fn a_path_pattern_of_four_instances_follows_its_path() {
    let ir = path_pattern(
        include_bytes!("../../../../corpus/f3d/path_pattern_oriented.f3d"),
        true,
    );
    let layout = &operation(feature(&ir, "PathPattern1"), "pattern")["layout"]["value"];
    let spacing = &layout["run"]["spacing"];
    assert_eq!(spacing["kind"], "pitch", "{layout}");
    assert_eq!(scalar(&ir, &spacing["value"]["count"]), 4.0);
    assert_eq!(scalar(&ir, &spacing["value"]["pitch"]), 15.0);
    assert_eq!(layout["run"]["sides"]["kind"], "one", "{layout}");
    assert_eq!(layout["orientation"]["kind"], "follow", "{layout}");
    assert_eq!(picks(&layout["path"]).len(), 2);
}

/// The built body has its holes 5 mm from the seed on each side: the distance
/// of 10 mm less the 15 mm from the start of the path to the start point.
#[test]
fn a_symmetric_path_pattern_from_a_start_point_steps_by_its_first_distance() {
    let ir = path_pattern(
        include_bytes!("../../../../corpus/f3d/path_pattern_symmetric.f3d"),
        true,
    );
    let pattern = operation(feature(&ir, "PathPattern1"), "pattern");
    let layout = &pattern["layout"]["value"];
    let run = &layout["run"];
    let spacing = &run["spacing"];
    assert_eq!(spacing["kind"], "pitch", "{layout}");
    assert_eq!(scalar(&ir, &spacing["value"]["count"]), 3.0);
    assert!((scalar(&ir, &spacing["value"]["pitch"]) - 5.0).abs() < 1e-9);
    assert_eq!(run["sides"]["kind"], "symmetric", "{layout}");
    assert_eq!(run["sides"]["value"]["count"], "total", "{layout}");
    assert_eq!(layout["orientation"]["kind"], "fixed", "{layout}");
    assert_eq!(picks(&layout["path"]).len(), 1);
    let option = |name: &str| scalar(&ir, &pattern["native_options"][name]["value"]);
    assert_eq!(option("f3d:path_distance"), 10.0);
    assert_eq!(option("f3d:path_start_fraction"), 0.5);
}

/// The built body has its holes 13.125 mm apart: the extent of 60 mm less the
/// 7.5 mm from the start of the path to the start point, over four steps.
#[test]
fn an_extent_path_pattern_from_a_start_point_divides_the_rest_of_its_extent() {
    let ir = path_pattern(
        include_bytes!("../../../../corpus/f3d/path_pattern_start_extent.f3d"),
        true,
    );
    let pattern = operation(feature(&ir, "PathPattern1"), "pattern");
    let run = &pattern["layout"]["value"]["run"];
    let spacing = &run["spacing"];
    assert_eq!(spacing["kind"], "pitch", "{pattern}");
    assert_eq!(scalar(&ir, &spacing["value"]["count"]), 5.0);
    assert!((scalar(&ir, &spacing["value"]["pitch"]) - 13.125).abs() < 1e-9);
    assert_eq!(run["sides"]["kind"], "one", "{pattern}");
    let option = |name: &str| scalar(&ir, &pattern["native_options"][name]["value"]);
    assert_eq!(option("f3d:path_distance"), 60.0);
    assert_eq!(option("f3d:path_start_fraction"), 0.25);
}

/// The step is the spacing of 26 mm less a quarter of the length of the line
/// and the quarter circle of radius 20 mm.
#[test]
fn a_path_pattern_from_a_start_point_of_a_chain_steps_by_arc_length() {
    let ir = path_pattern(
        include_bytes!("../../../../corpus/f3d/path_pattern_start_chain.f3d"),
        false,
    );
    let pattern = operation(feature(&ir, "PathPattern1"), "pattern");
    let layout = &pattern["layout"]["value"];
    let spacing = &layout["run"]["spacing"];
    assert_eq!(spacing["kind"], "pitch", "{layout}");
    assert_eq!(scalar(&ir, &spacing["value"]["count"]), 5.0);
    let step = 26.0 - 0.25 * (30.0 + 10.0 * std::f64::consts::PI);
    assert!((scalar(&ir, &spacing["value"]["pitch"]) - step).abs() < 1e-6);
    assert_eq!(layout["run"]["sides"]["kind"], "one", "{layout}");
    assert_eq!(picks(&layout["path"]).len(), 2);
}
