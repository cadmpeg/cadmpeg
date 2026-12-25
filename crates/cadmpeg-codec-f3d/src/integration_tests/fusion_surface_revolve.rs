// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of Revolves that store two angles: symmetric surface
//! Revolves and one of two sides with a negative angle about the Z origin axis,
//! and a symmetric cut about a side of its profile.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{picks, rows, scalar, sole_operation, wire};
use crate::F3dCodec;

/// The document and its one Revolve, after checking that the neutral model
/// validates and that the Revolve has the fields that both saves share: the Z
/// origin axis, a symmetric 90-degree angle, and a new surface body.
fn symmetric_surface_revolve(bytes: &[u8]) -> Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let revolve = sole_operation(&ir, "revolve", &result.report().losses).clone();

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

/// Fusion: a rectangle on XZ at positive x revolved about Z, two sides of 90
/// and -30 deg. The body lies between 30 and 90 deg from +x toward +y, so the
/// turn runs about +z.
#[test]
fn a_two_sided_revolve_with_a_negative_angle_starts_on_side_one() {
    let bytes = include_bytes!("../../../../corpus/f3d/revolve_two_sides_negative.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let revolve = sole_operation(&ir, "revolve", &result.report().losses);
    assert_eq!(
        revolve["axis"]["resolved"]["direction"],
        json!({"x": 0.0, "y": 0.0, "z": 1.0})
    );
    assert_eq!(revolve["span"]["kind"], "between");
    for (limit, degrees) in [("start", -30.0_f64), ("end", 90.0)] {
        let limit = &revolve["span"][limit];
        assert_eq!(limit["kind"], "amount", "{limit}");
        assert_eq!(limit["value"]["kind"], "parameter", "{limit}");
        let angle = scalar(&ir, &limit["value"]);
        assert!((angle - degrees.to_radians()).abs() < 1e-12, "{angle}");
    }
    assert_eq!(revolve["output"]["body"]["kind"], "solid");
    assert_eq!(revolve["output"]["boolean"]["kind"], "new_body");
}

/// Fusion: a rectangle revolved about its side, Symmetric 180 deg, cuts a full
/// disc from the box of the component.
#[test]
fn a_symmetric_cut_of_180_degrees_states_the_angle_of_each_side() {
    let bytes = include_bytes!("../../../../corpus/f3d/revolve_root_sketch_moved.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let losses = &result.report().losses;
    let ir = wire(result.ir());
    let revolve = sole_operation(&ir, "revolve", losses);
    assert_eq!(revolve["span"]["kind"], "symmetric");
    assert_eq!(revolve["span"]["measure"], "per_side");
    let angle = scalar(&ir, &revolve["span"]["amount"]);
    assert!((angle - std::f64::consts::PI).abs() < 1e-12, "{angle}");
    assert_eq!(revolve["output"]["body"]["kind"], "solid");
    assert_eq!(revolve["output"]["boolean"]["op"]["kind"], "cut");
    let assumed = crate::loss::F3dLossCode::FeatureRevolveLayoutAssumed.kind();
    assert!(losses.iter().all(|loss| loss.code != assumed), "{losses:?}");
}
