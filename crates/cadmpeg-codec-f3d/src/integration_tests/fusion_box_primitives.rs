// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of Box primitives: a negative height, a join onto a face,
//! a join of two blocks, and a box whose sizes changed after it was placed.

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{
    bodies_after, feature, operation, picks, resolved_bodies, rows, scalar, wire,
};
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

/// The box feature and the model-space extents of the box that it states.
fn box_extents(wire: &Value) -> (Value, [[f64; 3]; 2]) {
    let primitive = operation(feature(wire, "BoxPrimitive1"), "primitive").clone();
    let frame = &primitive["placement"]["resolved"];
    let vector = |name: &str| ["x", "y", "z"].map(|axis| frame[name][axis].as_f64().unwrap());
    let origin = vector("origin");
    let axes = [vector("x_axis"), vector("y_axis"), vector("z_axis")];
    let sizes: Vec<f64> = rows(&primitive["shape"]["value"]["size"])
        .iter()
        .map(|size| scalar(wire, size))
        .collect();
    let mut extents = [origin, origin];
    for corner in 0..8 {
        let point: [f64; 3] = std::array::from_fn(|axis| {
            origin[axis]
                + (0..3)
                    .filter(|edge| corner & (1 << edge) != 0)
                    .map(|edge| sizes[edge] * axes[edge][axis])
                    .sum::<f64>()
        });
        for axis in 0..3 {
            extents[0][axis] = extents[0][axis].min(point[axis]);
            extents[1][axis] = extents[1][axis].max(point[axis]);
        }
    }
    (primitive, extents)
}

fn assert_extents(actual: [[f64; 3]; 2], expected: [[f64; 3]; 2]) {
    for (actual, expected) in actual.iter().flatten().zip(expected.iter().flatten()) {
        assert!(
            (actual - expected).abs() < TOLERANCE_MM,
            "{actual:?} {expected:?}"
        );
    }
}

#[test]
fn a_box_of_negative_height_extends_below_its_plane() {
    let (primitive, extents) = box_extents(&decoded(include_bytes!(
        "../../../../corpus/f3d/box_neg.f3d"
    )));
    assert_eq!(
        primitive["output"]["boolean"]["kind"], "new_body",
        "{primitive}"
    );
    assert_extents(extents, [[0.0, 0.0, -10.0], [30.0, 20.0, 0.0]]);
}

#[test]
fn a_box_joined_onto_a_face_stands_on_that_face() {
    let (primitive, extents) = box_extents(&decoded(include_bytes!(
        "../../../../corpus/f3d/join_box.f3d"
    )));
    assert_eq!(
        primitive["output"]["boolean"]["op"]["kind"], "join",
        "{primitive}"
    );
    let targets = &primitive["output"]["boolean"]["targets"];
    assert_eq!(targets["kind"], "selected", "{primitive}");
    assert_eq!(picks(targets).len(), 1, "{primitive}");
    assert_extents(extents, [[0.0, 0.0, 10.0], [10.0, 8.0, 15.0]]);
}

/// The box joins both blocks, and the join leaves one body.
#[test]
fn a_box_that_bridges_two_blocks_targets_both_and_consumes_one() {
    let wire = decoded(include_bytes!("../../../../corpus/f3d/box_join_two.f3d"));
    let (primitive, extents) = box_extents(&wire);
    assert_extents(extents, [[15.0, 5.0, 0.0], [35.0, 25.0, 10.0]]);
    let boolean = &primitive["output"]["boolean"];
    assert_eq!(boolean["op"]["kind"], "join", "{primitive}");
    let targets: BTreeSet<_> = resolved_bodies(&boolean["targets"]).into_iter().collect();
    assert_eq!(targets, bodies_after(&wire, feature(&wire, "Extrude2")));
    assert_eq!(targets.len(), 2, "{primitive}");
    assert_eq!(
        bodies_after(&wire, feature(&wire, "BoxPrimitive1")).len(),
        1
    );
    assert_eq!(rows(&wire["geometry"]["bodies"]).len(), 1);
}

#[test]
fn an_edited_box_grows_from_the_corner_of_its_frame() {
    let (_, extents) = box_extents(&decoded(include_bytes!(
        "../../../../corpus/f3d/box_edited.f3d"
    )));
    assert_extents(extents, [[-6.0, 0.0, 0.0], [30.0, 24.0, 12.0]]);
}
