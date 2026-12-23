// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of path patterns of one cut Extrude.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, picks, scalar, wire};
use crate::F3dCodec;

/// The run of the path pattern of a corpus file, its orientation, and the
/// number of picks of its path. The seed is the second Extrude.
fn path_run(bytes: &[u8], count: f64, pitch: f64) -> (serde_json::Value, String, usize) {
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
    let ir = wire(result.ir());
    let pattern = operation(feature(&ir, "PathPattern1"), "pattern");
    assert_eq!(pattern["seeds"]["kind"], "features", "{pattern}");
    let [seed] = picks(&pattern["seeds"]["features"]) else {
        panic!("one seed: {pattern}");
    };
    assert_eq!(seed["target"]["kind"], "feature_result", "{seed}");
    assert_eq!(seed["target"]["value"], feature(&ir, "Extrude2")["id"]);
    let layout = &pattern["layout"];
    assert_eq!(layout["kind"], "path", "{pattern}");
    let layout = &layout["value"];
    let spacing = &layout["run"]["spacing"];
    assert_eq!(spacing["kind"], "pitch", "{layout}");
    assert_eq!(scalar(&ir, &spacing["value"]["count"]), count);
    assert_eq!(scalar(&ir, &spacing["value"]["pitch"]), pitch);
    (
        layout["run"]["sides"].clone(),
        layout["orientation"]["kind"]
            .as_str()
            .expect("an orientation")
            .to_owned(),
        picks(&layout["path"]).len(),
    )
}

#[test]
fn a_path_pattern_of_four_instances_follows_its_path() {
    let (sides, orientation, path) = path_run(
        include_bytes!("../../../../corpus/f3d/path_pattern_oriented.f3d"),
        4.0,
        15.0,
    );
    assert_eq!(sides["kind"], "one");
    assert_eq!((orientation.as_str(), path), ("follow", 2));
}

#[test]
fn a_symmetric_path_pattern_counts_the_instances_of_both_sides() {
    let (sides, orientation, path) = path_run(
        include_bytes!("../../../../corpus/f3d/path_pattern_symmetric.f3d"),
        3.0,
        10.0,
    );
    assert_eq!(sides["kind"], "symmetric");
    assert_eq!(sides["value"]["count"], "total", "{sides}");
    assert_eq!((orientation.as_str(), path), ("fixed", 1));
}
