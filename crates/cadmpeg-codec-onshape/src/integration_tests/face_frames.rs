// SPDX-License-Identifier: Apache-2.0
//! Face sketches keep their attachment native unless the stored frame proves it.
#![allow(clippy::indexing_slicing)]
use cadmpeg_core::json;

use super::projection::{face_sketch_bundle, stored_attachment};
use crate::test_support::review::{decode, design_operation, edit, validate};

#[test]
fn tilted_face_plane_stays_unresolved_for_the_reversed_sense() {
    let result = decode(&face_sketch_bundle([0.6, 0.0, 0.8], false));
    assert_eq!(
        design_operation(result.ir(), "side-sketch")["kind"],
        "unresolved"
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.to_string() == "onshape/history.not-supported"
            && loss
                .message
                .contains("attachment translation and rotation unresolved")
    }));
    validate(result);
}

#[test]
fn contradictory_or_off_plane_stored_frames_refuse_the_attachment() {
    for (datum, reason) in [
        ("contradictory", "not in its plane"),
        ("off-plane", "contradicts its planar face"),
    ] {
        let bytes = edit(&stored_attachment(), |path, response| {
            if !path.ends_with("features.json") {
                return;
            }
            let plane = &mut response["features"][2]["plane"];
            if datum == "contradictory" {
                // The stored x axis lies along the stored normal.
                plane["x"] = json!({"x":0.0,"y":0.0,"z":1.0});
            } else {
                // The stored origin leaves the face plane.
                plane["origin"]["z"] = json!(0.006);
            }
        });
        let result = decode(&bytes);
        let _ = design_operation(result.ir(), "side-sketch");
        assert!(
            result.report().losses.iter().any(|loss| {
                loss.code.to_string() == "onshape/history.not-supported"
                    && loss.message.contains(reason)
            }),
            "{datum}: {:?}",
            result.report().losses
        );
        validate(result);
    }
}
