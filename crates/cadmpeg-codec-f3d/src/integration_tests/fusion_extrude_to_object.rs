// SPDX-License-Identifier: Apache-2.0
//! The direction of a Fusion Extrude to an object.

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, scalar, wire};
use crate::test_support::native_fixture::decode_full;

/// The Cut starts at the sketch on the top face (z 10, normal +Z) of the block
/// and ends at its bottom face (z 0). It stores direction reversal 0.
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

/// The named Extrude of a design that charges no assumed direction.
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

/// The height of the plane that a limit ends at.
fn plane_height(limit: &serde_json::Value) -> f64 {
    assert_eq!(limit["kind"], "to_plane", "{limit}");
    limit["value"]["resolved"]["origin"]["z"].as_f64().unwrap()
}

/// The Extrude stores direction reversal 1, and its target plane at z 12 lies
/// ahead of its sketch at z 0 with the normal +Z.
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

/// The first side ends at the plane at z -7 and the second at the plane at z 12.
/// The Extrude stores direction reversal 0.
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

/// The direction of the Extrude `Ext` along the +Z normal of its sketch, and the
/// height of its start, `plane` mm moved by the start offset along the direction.
/// The start offset is charged with no assumed direction.
fn start_from_plane(bytes: &[u8], plane: f64) -> (serde_json::Value, f64, f64) {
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
    assert_eq!(extrude["origin"]["kind"], "faces", "{extrude}");
    let offset = scalar(&ir, &extrude["origin"]["value"]["offset"]);
    (extrude, sense, plane + sense * offset)
}

/// The start plane at z 5 has the normal +Z and the offset 2 mm, and the target
/// plane at z -10 lies behind it.
#[test]
fn a_target_behind_a_start_plane_does_not_move_the_start() {
    let (extrude, sense, start) = start_from_plane(
        include_bytes!("../../../../corpus/f3d/extrude_from_plane_to_plane_below.f3d"),
        5.0,
    );
    assert!(sense < 0.0, "{extrude}");
    assert!((start - 7.0).abs() < 1e-9, "{extrude}");
    assert!((plane_height(&extrude["span"]["end"]) + 10.0).abs() < 1e-9);
}

/// The start plane at z 5 has the normal -Z and the offset 2 mm, and the distance
/// is -6 mm.
#[test]
fn a_start_offset_runs_along_the_normal_of_a_flipped_plane() {
    let (extrude, sense, start) = start_from_plane(
        include_bytes!("../../../../corpus/f3d/extrude_from_flipped_plane_reversed.f3d"),
        5.0,
    );
    assert!(sense < 0.0, "{extrude}");
    assert!((start - 3.0).abs() < 1e-9, "{extrude}");
}
