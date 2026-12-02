// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of symmetric surface Revolves about the Z origin axis.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{picks, rows, scalar, wire};
use crate::F3dCodec;

/// The document and its one Revolve, after checking that the neutral model
/// validates and that the Revolve has the fields that both saves share: the Z
/// origin axis, a symmetric 90-degree angle, and a new surface body.
fn symmetric_surface_revolve(bytes: &[u8]) -> Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let mut revolves = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .filter(|operation| operation["kind"] == "revolve");
    let revolve = revolves.next().expect("one Revolve")["value"].clone();
    assert!(revolves.next().is_none(), "one Revolve");

    let axis = &revolve["axis"]["resolved"];
    assert_eq!(axis["origin"], json!({"x": 0.0, "y": 0.0, "z": 0.0}));
    let direction = &axis["direction"];
    assert_eq!(
        (&direction["x"], &direction["y"]),
        (&json!(0.0), &json!(0.0))
    );
    assert_eq!(direction["z"].as_f64().map(f64::abs), Some(1.0));
    assert_eq!(revolve["span"]["kind"], "symmetric");
    assert_eq!(revolve["span"]["measure"], "per_side");
    let angle = scalar(&ir, &revolve["span"]["amount"]);
    assert!(
        (angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12,
        "{angle}"
    );
    assert_eq!(revolve["output"]["body"]["kind"], "sheet");
    assert_eq!(revolve["output"]["boolean"]["kind"], "new_body");
    revolve
}

#[test]
fn a_symmetric_surface_revolve_of_a_closed_profile_resolves() {
    // Fusion: a closed rectangle on XZ revolved about Z, isSolid false,
    // Symmetric 90 deg; one surface body of four faces.
    let revolve = symmetric_surface_revolve(include_bytes!(
        "../../../../corpus/f3d/symmetric_surface_revolve.f3d"
    ));
    let [pick] = picks(&revolve["profile"]) else {
        panic!("one profile pick: {revolve}");
    };
    assert_eq!(pick["target"]["kind"], "sketch_region", "{pick}");
    let region = &pick["target"]["value"]["region"];
    assert_eq!(rows(&region["outer"]).len(), 4, "{region}");
    assert_eq!(region["holes"], json!([]));
}

#[test]
fn a_symmetric_surface_revolve_of_an_open_line_resolves_its_curve() {
    // Fusion: one open line on XZ, selected with createOpenProfile, revolved
    // about Z, isSolid false, Symmetric 90 deg; one cylindrical face.
    let revolve = symmetric_surface_revolve(include_bytes!(
        "../../../../corpus/f3d/open_profile_surface_revolve.f3d"
    ));
    let [pick] = picks(&revolve["profile"]) else {
        panic!("one profile pick: {revolve}");
    };
    assert_eq!(pick["target"]["kind"], "sketch_entity", "{pick}");
}
