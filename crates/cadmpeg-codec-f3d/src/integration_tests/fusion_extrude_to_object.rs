// SPDX-License-Identifier: Apache-2.0
//! The direction of a Fusion Extrude to an object.

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, wire};
use crate::test_support::native_fixture::decode_full;

#[test]
fn a_cut_to_a_face_behind_its_sketch_runs_against_the_profile_normal() {
    let result = decode_full(include_bytes!(
        "../../../../corpus/f3d/extrude_cut_to_bottom_face.f3d"
    ));
    let losses = &result.report().losses;
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureExtrudeTargetDirectionAssumed.kind()),
        "{losses:#?}"
    );
    let ir = wire(result.ir());
    let cut = operation(feature(&ir, "Extrude2"), "extrude");
    assert_eq!(cut["output"]["boolean"]["op"]["kind"], "cut", "{cut}");
    assert_eq!(cut["origin"]["kind"], "profile_plane", "{cut}");
    assert_eq!(cut["direction"]["kind"], "profile_normal", "{cut}");
    assert_eq!(cut["direction"]["reversed"]["value"], true, "{cut}");
    assert_eq!(cut["span"]["start"]["kind"], "at_origin", "{cut}");
    assert_eq!(cut["span"]["end"]["kind"], "to_geometry", "{cut}");
}

#[test]
fn an_extrude_to_a_vertex_behind_its_sketch_ends_at_the_vertex() {
    let result = decode_full(include_bytes!(
        "../../../../corpus/f3d/extrude_to_vertex_behind_start.f3d"
    ));
    let losses = &result.report().losses;
    for code in [
        F3dLossCode::FeatureExtrudeTargetDirectionAssumed,
        F3dLossCode::FeatureExtrudeTargetWordAssumed,
        F3dLossCode::FeatureExtrudeLimitFaceUnresolved,
    ] {
        assert!(
            losses.iter().all(|loss| loss.code != code.kind()),
            "{losses:#?}"
        );
    }
    let ir = wire(result.ir());
    let extrude = operation(feature(&ir, "Extrude2"), "extrude");
    assert_eq!(extrude["direction"]["reversed"]["value"], true, "{extrude}");
    let end = &extrude["span"]["end"];
    assert_eq!(end["kind"], "to_point", "{extrude}");
    let position = &end["value"]["resolved"];
    for (axis, expected) in [("x", 0.0), ("y", 0.0), ("z", 10.0)] {
        let stated = position[axis].as_f64().unwrap();
        assert!((stated - expected).abs() < 1e-9, "{extrude}");
    }
    let pick = &end["value"]["inputs"][0]["reference"]["value"]["picks"]["value"][0];
    assert_eq!(pick["resolved"][0]["kind"], "vertex", "{pick}");
    assert!(extrude["native_options"]["f3d:extent_word"].is_null());
}

fn extrude(bytes: &[u8], name: &str) -> serde_json::Value {
    let result = decode_full(bytes);
    let losses = &result.report().losses;
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureExtrudeTargetDirectionAssumed.kind()),
        "{losses:#?}"
    );
    operation(feature(&wire(result.ir()), name), "extrude").clone()
}

fn plane_height(limit: &serde_json::Value) -> f64 {
    assert_eq!(limit["kind"], "to_plane", "{limit}");
    limit["value"]["resolved"]["origin"]["z"].as_f64().unwrap()
}

#[test]
fn a_stored_reversal_does_not_turn_the_travel_to_a_plane_ahead() {
    let extrude = extrude(
        include_bytes!("../../../../corpus/f3d/extrude_to_plane_above_reversed.f3d"),
        "EXT",
    );
    assert_eq!(
        extrude["direction"]["reversed"]["value"], false,
        "{extrude}"
    );
    assert!((plane_height(&extrude["span"]["end"]) - 12.0).abs() < 1e-9);
}

#[test]
fn two_target_planes_end_the_sides_that_name_them() {
    let extrude = extrude(
        include_bytes!("../../../../corpus/f3d/extrude_two_targets_swapped.f3d"),
        "EXT",
    );
    assert_eq!(extrude["direction"]["reversed"]["value"], true, "{extrude}");
    assert!((plane_height(&extrude["span"]["start"]) - 12.0).abs() < 1e-9);
    assert!((plane_height(&extrude["span"]["end"]) + 7.0).abs() < 1e-9);
}

fn start_from_plane(bytes: &[u8]) -> (serde_json::Value, f64, f64) {
    let result = decode_full(bytes);
    let losses = &result.report().losses;
    for code in [
        F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed,
        F3dLossCode::FeatureExtrudeTargetDirectionAssumed,
    ] {
        assert!(
            !losses.iter().any(|loss| loss.code == code.kind()),
            "{losses:#?}"
        );
    }
    let ir = wire(result.ir());
    let extrude = operation(feature(&ir, "Ext"), "extrude").clone();
    let sense = if extrude["direction"]["reversed"]["value"] == true {
        -1.0
    } else {
        1.0
    };
    assert_eq!(extrude["origin"]["kind"], "plane", "{extrude}");
    let start = extrude["origin"]["value"]["resolved"]["origin"]["z"]
        .as_f64()
        .unwrap();
    (extrude, sense, start)
}

#[test]
fn a_target_behind_a_start_plane_does_not_move_the_start() {
    let (extrude, sense, start) = start_from_plane(include_bytes!(
        "../../../../corpus/f3d/extrude_from_plane_to_plane_below.f3d"
    ));
    assert!(sense < 0.0, "{extrude}");
    assert!((start - 7.0).abs() < 1e-9, "{extrude}");
    assert!((plane_height(&extrude["span"]["end"]) + 10.0).abs() < 1e-9);
}

#[test]
fn a_start_offset_runs_along_the_normal_of_a_flipped_plane() {
    let (extrude, sense, start) = start_from_plane(include_bytes!(
        "../../../../corpus/f3d/extrude_from_flipped_plane_reversed.f3d"
    ));
    assert!(sense < 0.0, "{extrude}");
    assert!((start - 3.0).abs() < 1e-9, "{extrude}");
}
