// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of Torus primitives: a join onto a face, and a torus
//! outside its measured circle.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{feature, operation, picks, rows, scalar, wire};
use crate::F3dCodec;

const TOLERANCE_MM: f64 = 1e-6;

fn decoded(bytes: &[u8]) -> Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    wire(result.ir())
}

/// The torus feature after its diameters, origin, and axis are compared.
fn torus(wire: &Value, diameters: [f64; 2], origin: [f64; 3]) -> Value {
    let primitive = operation(feature(wire, "TorusPrimitive1"), "primitive").clone();
    let shape = &primitive["shape"];
    assert_eq!(shape["kind"], "torus", "{primitive}");
    for (radius, expected) in rows(&shape["value"]["radii"]).iter().zip(diameters) {
        assert_eq!(radius["kind"], "diameter", "{primitive}");
        let actual = scalar(wire, &radius["value"]);
        assert!((actual - expected).abs() < TOLERANCE_MM, "{primitive}");
    }
    let frame = &primitive["placement"]["resolved"];
    for (name, expected) in [("origin", origin), ("z_axis", [0.0, 0.0, 1.0])] {
        for (axis, expected) in ["x", "y", "z"].into_iter().zip(expected) {
            let actual = frame[name][axis].as_f64().unwrap();
            assert!((actual - expected).abs() < TOLERANCE_MM, "{primitive}");
        }
    }
    primitive
}

#[test]
fn a_torus_joined_onto_a_face_lies_on_that_face_and_targets_its_body() {
    let wire = decoded(include_bytes!("../../../../corpus/f3d/torus_join_face.f3d"));
    let primitive = torus(&wire, [20.0, 4.0], [20.0, 15.0, 10.0]);
    let boolean = &primitive["output"]["boolean"];
    assert_eq!(boolean["op"]["kind"], "join", "{primitive}");
    assert_eq!(boolean["targets"]["kind"], "selected", "{primitive}");
    assert_eq!(picks(&boolean["targets"]).len(), 1, "{primitive}");
}

#[test]
fn a_torus_outside_its_circle_has_a_wider_centre_circle() {
    let wire = decoded(include_bytes!("../../../../corpus/f3d/torus_outside.f3d"));
    let primitive = torus(&wire, [24.0, 4.0], [0.0, 0.0, 0.0]);
    assert_eq!(
        primitive["output"]["boolean"]["kind"], "new_body",
        "{primitive}"
    );
}
