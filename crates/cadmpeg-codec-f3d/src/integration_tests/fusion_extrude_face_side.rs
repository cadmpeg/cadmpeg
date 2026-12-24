// SPDX-License-Identifier: Apache-2.0
//! The profile face of an Extrude where two bodies touch.
//!
//! Each save splits a 20 x 20 x 10 mm box at z 5 and extrudes the face at z 5
//! of one half by 3 mm against its outward normal into a new body.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, picks, rows, scalar, wire};
use crate::F3dCodec;

/// Allowance on a decoded length, in mm, or component of a unit vector.
const TOLERANCE: f64 = 1e-9;

fn record<'a>(list: &'a Value, id: &Value) -> &'a Value {
    rows(list)
        .iter()
        .find(|record| record["id"] == *id)
        .unwrap_or_else(|| panic!("the record {id}"))
}

/// Assert that the last Extrude takes the face at z 5 whose outward normal
/// has the z component `outward`, and travels to `end`.
fn assert_profile_face(bytes: &[u8], outward: f64, end: f64) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let ir = wire(result.ir());
    let extrude = operation(feature(&ir, "Extrude2"), "extrude");
    let [pick] = picks(&extrude["profile"]) else {
        panic!("one profile pick: {extrude}");
    };
    let [face] = rows(&pick["resolved"]) else {
        panic!("one resolved face: {pick}");
    };
    assert_eq!(face["kind"], "face", "{pick}");
    let face = record(&ir["geometry"]["faces"], &face["value"]);
    let plane = &record(&ir["geometry"]["surfaces"], &face["surface"])["geometry"]["value"];
    assert_eq!(plane["kind"], "plane", "{plane}");
    let sense = match face["sense"].as_str() {
        Some("forward") => 1.0,
        Some("reversed") => -1.0,
        _ => panic!("the sense of {face}"),
    };
    let normal = sense * plane["normal"]["z"].as_f64().expect("normal z");
    let base = plane["origin"]["z"].as_f64().expect("origin z");
    assert!((normal - outward).abs() < TOLERANCE, "{face} {plane}");
    assert!((base - 5.0).abs() < TOLERANCE, "{plane}");

    let direction = &extrude["direction"];
    assert_eq!(direction["kind"], "profile_normal", "{extrude}");
    let travel = match direction["reversed"]["value"].as_bool() {
        Some(true) => -1.0,
        Some(false) => 1.0,
        None => panic!("direction {direction}"),
    } * scalar(&ir, &extrude["span"]["end"]["value"]);
    let reached = base + normal * travel;
    assert!(
        (reached - end).abs() < TOLERANCE,
        "{reached}, expected {end}"
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureExtrudeProfileFaceSideAssumed.kind()));
}

#[test]
fn an_extrude_takes_the_face_of_the_picked_body_where_two_bodies_touch() {
    assert_profile_face(
        include_bytes!("../../../../corpus/f3d/extrude_face_low_neg.f3d"),
        1.0,
        2.0,
    );
    assert_profile_face(
        include_bytes!("../../../../corpus/f3d/extrude_face_up_neg.f3d"),
        -1.0,
        8.0,
    );
}
