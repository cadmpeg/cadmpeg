// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of a Coil on a construction plane and on a body face.
//!
//! The expected frames come from the end caps of the stored coil bodies: each
//! cap centre lies one radius from the axis along the start direction.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{feature, operation, wire};
use crate::F3dCodec;

const TOLERANCE_MM: f64 = 1e-3;

fn coil(bytes: &[u8]) -> Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    operation(
        feature(&wire(result.ir()), "CoilPrimitive1"),
        "helical_sweep",
    )
    .clone()
}

/// The origin, start direction, and axis of the coil frame, and its hand.
fn assert_frame(coil: &Value, origin: [f64; 3], start: [f64; 3], hand: &str) {
    let frame = &coil["helix"]["placement"]["resolved"];
    for (name, expected) in [
        ("origin", origin),
        ("x_axis", start),
        ("z_axis", [0.0, 0.0, 1.0]),
    ] {
        for (component, value) in ["x", "y", "z"].into_iter().zip(expected) {
            let actual = frame[name][component].as_f64().expect("frame component");
            assert!((actual - value).abs() < TOLERANCE_MM, "{name}: {coil}");
        }
    }
    assert_eq!(coil["helix"]["hand"]["value"], hand, "{coil}");
}

#[test]
fn a_coil_on_a_construction_plane_starts_at_its_centre() {
    let coil = coil(include_bytes!(
        "../../../../corpus/f3d/coil_newbody_plane.f3d"
    ));
    assert_frame(&coil, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], "right");
    assert_eq!(coil["output"]["boolean"]["kind"], "new_body", "{coil}");
}

#[test]
fn a_coil_off_the_origin_of_its_plane_keeps_its_centre() {
    let coil = coil(include_bytes!(
        "../../../../corpus/f3d/coil_plane_offset.f3d"
    ));
    assert_frame(&coil, [14.772, 9.861, 0.0], [1.0, 0.0, 0.0], "right");
    assert_eq!(coil["output"]["boolean"]["kind"], "new_body", "{coil}");
}

#[test]
fn a_coil_on_a_face_lies_in_the_frame_of_its_placement() {
    let coil = coil(include_bytes!("../../../../corpus/f3d/coil_join_face.f3d"));
    assert_frame(&coil, [18.777, 16.100, 10.0], [-1.0, 0.0, 0.0], "right");
    assert_eq!(coil["output"]["boolean"]["op"]["kind"], "join", "{coil}");
    assert_eq!(coil["section"]["placement"], "center", "{coil}");
}

#[test]
fn the_rotation_toggle_turns_a_face_coil_left_handed() {
    for (bytes, hand) in [
        (
            &include_bytes!("../../../../corpus/f3d/coil_face_rot_default.f3d")[..],
            "right",
        ),
        (
            &include_bytes!("../../../../corpus/f3d/coil_face_rot_toggled.f3d")[..],
            "left",
        ),
    ] {
        let coil = coil(bytes);
        assert_frame(&coil, [19.943, 15.016, 10.0], [1.0, 0.0, 0.0], hand);
        assert_eq!(coil["output"]["boolean"]["op"]["kind"], "join", "{coil}");
    }
}

#[test]
fn a_face_coil_cuts_its_target_body() {
    let coil = coil(include_bytes!("../../../../corpus/f3d/coil_face_cut.f3d"));
    assert_frame(&coil, [19.943, 15.016, 10.0], [1.0, 0.0, 0.0], "right");
    let boolean = &coil["output"]["boolean"];
    assert_eq!(boolean["op"]["kind"], "cut", "{coil}");
    assert_eq!(boolean["targets"]["kind"], "selected", "{coil}");
    assert_ne!(boolean["targets"]["picks"]["kind"], "unread", "{coil}");
}

#[test]
fn a_face_coil_makes_a_new_body() {
    let coil = coil(include_bytes!(
        "../../../../corpus/f3d/coil_face_newbody.f3d"
    ));
    assert_frame(&coil, [19.943, 15.016, 10.0], [1.0, 0.0, 0.0], "right");
    assert_eq!(coil["output"]["boolean"]["kind"], "new_body", "{coil}");
}
