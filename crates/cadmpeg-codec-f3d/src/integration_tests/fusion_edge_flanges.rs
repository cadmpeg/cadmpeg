// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of an edge flange up to a plane and of a flipped one.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{feature, picks, scalar, wire};
use crate::F3dCodec;

const TO_PLANE: &[u8] = include_bytes!("../../../../corpus/f3d/edge_flange_to_plane.f3d");
const FLIPPED: &[u8] = include_bytes!("../../../../corpus/f3d/edge_flange_flipped.f3d");

/// The design of `bytes` and the operation of its edge flange.
fn flange(bytes: &[u8]) -> (Value, Value) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let operation = feature(&ir, "EdgeFlange1")["definition"]["operation"]["value"].clone();
    assert_eq!(operation["kind"]["kind"], "flange", "{operation}");
    (ir, operation)
}

fn assert_common(ir: &Value, operation: &Value) {
    let flange = &operation["kind"]["value"];
    assert_eq!(picks(&flange["edges"]).len(), 1, "{flange}");
    let angle = scalar(ir, &flange["angle"]);
    assert!(
        (angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9,
        "{angle}"
    );
    assert_eq!(flange["position"], "at_edge", "{flange}");
}

#[test]
fn a_flange_up_to_a_plane_states_the_plane_and_its_offset() {
    let (ir, operation) = flange(TO_PLANE);
    assert_common(&ir, &operation);
    let height = &operation["kind"]["value"]["height"];
    assert_eq!(height["kind"], "up_to", "{height}");
    assert_eq!(scalar(&ir, &height["value"]["offset"]), 3.0);
    let target = picks(&height["value"]["target"]);
    assert_eq!(target.len(), 1, "{height}");
    assert_eq!(
        target[0]["target"]["value"],
        feature(&ir, "Plane1")["id"],
        "{height}"
    );
}

#[test]
fn a_flipped_flange_states_its_height_and_keeps_the_flip() {
    let (ir, operation) = flange(FLIPPED);
    assert_common(&ir, &operation);
    let height = &operation["kind"]["value"]["height"];
    assert_eq!(height["kind"], "distance", "{height}");
    assert_eq!(scalar(&ir, &height["value"]), 20.0);
    let flipped = &operation["native_options"]["f3d:flange_flipped"];
    assert_eq!(flipped["value"]["value"], true, "{flipped}");
}
