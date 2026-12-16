// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of a Coil on a construction plane and on a body face.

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

fn assert_frame(coil: &Value, origin: [f64; 3], axis: [f64; 3]) {
    let frame = &coil["helix"]["placement"]["resolved"];
    // Both saves turn counterclockwise viewed from above their axis, the
    // sense of a right-hand helix.
    assert_eq!(coil["helix"]["hand"]["value"], "right", "{coil}");
    for (name, expected) in [("origin", origin), ("z_axis", axis)] {
        for (component, value) in ["x", "y", "z"].into_iter().zip(expected) {
            let actual = frame[name][component].as_f64().expect("frame component");
            assert!((actual - value).abs() < TOLERANCE_MM, "{name}: {coil}");
        }
    }
}

#[test]
fn a_coil_on_a_construction_plane_starts_at_its_centre() {
    let coil = coil(include_bytes!(
        "../../../../corpus/f3d/coil_newbody_plane.f3d"
    ));
    assert_frame(&coil, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    assert_eq!(coil["output"]["boolean"]["kind"], "new_body", "{coil}");
}

#[test]
fn a_coil_on_a_face_lies_in_the_frame_of_its_placement() {
    // Fusion reads back the coil centre at (18.777, 16.100) mm on the top
    // face of the block, at z = 10 mm.
    let coil = coil(include_bytes!("../../../../corpus/f3d/coil_join_face.f3d"));
    assert_frame(&coil, [18.777, 16.100, 10.0], [0.0, 0.0, 1.0]);
    assert_eq!(coil["output"]["boolean"]["op"]["kind"], "join", "{coil}");
    assert_eq!(coil["section"]["placement"], "center", "{coil}");
}
