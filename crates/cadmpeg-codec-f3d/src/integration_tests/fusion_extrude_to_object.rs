// SPDX-License-Identifier: Apache-2.0
//! The direction of a Fusion Extrude to an object.

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, wire};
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
