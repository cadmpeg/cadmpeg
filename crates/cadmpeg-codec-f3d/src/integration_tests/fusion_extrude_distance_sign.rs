// SPDX-License-Identifier: Apache-2.0
//! The sign of a one-sided Extrude distance.
//!
//! Each save cuts an r 3 mm circle with a one-sided distance Extrude2 from a
//! 20 x 20 x 10 mm box that spans z 0..10. The sketch normal is +Z. The cut
//! travels the signed distance along the sketch normal.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::records::feature::extrude::opposed_normal::DesignExtrudeCapSide;
use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::design_facts::{
    feature, operation, picks, rows, scalar, sole_operation, wire,
};
use crate::test_support::native_fixture::f3d_native;
use crate::F3dCodec;

/// Allowance on a volume that the source states to three decimals, in mm³.
const SOURCE_VOLUME_TOLERANCE: f64 = 1e-3;

/// Allowance on a decoded length, in mm.
const LENGTH_TOLERANCE: f64 = 1e-9;

const CUT_VOLUME: f64 = 3830.354;
const BOX_VOLUME: f64 = 4000.0;

/// The z interval that Extrude2 sweeps, and the measured volume of the one
/// body.
fn cut(bytes: &[u8]) -> ((f64, f64), f64) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let report = cadmpeg_measure::test_support::round_trip::measured("extrude sign", result.ir())
        .expect("measure the bodies");
    let [body] = &report.bodies()[..] else {
        panic!("one body");
    };
    let volume = body
        .volume()
        .as_ref()
        .and_then(|volume| volume.measured())
        .expect("the body volume")
        .value()
        .value
        .get();

    let ir = wire(result.ir());
    let extrude = operation(feature(&ir, "Extrude2"), "extrude");
    assert_eq!(
        extrude["output"]["boolean"]["op"]["kind"], "cut",
        "{extrude}"
    );
    assert_eq!(extrude["origin"]["kind"], "profile_plane", "{extrude}");
    let direction = &extrude["direction"];
    assert_eq!(direction["kind"], "profile_normal", "{extrude}");
    let sense = match direction["reversed"]["value"].as_bool() {
        Some(true) => -1.0,
        Some(false) => 1.0,
        None => panic!("direction {direction}"),
    };
    let span = &extrude["span"];
    assert_eq!(span["kind"], "between", "{extrude}");
    assert_eq!(span["start"]["kind"], "at_origin", "{extrude}");
    assert_eq!(span["end"]["kind"], "amount", "{extrude}");
    let travel = sense * scalar(&ir, &span["end"]["value"]);

    let [pick] = picks(&extrude["profile"]) else {
        panic!("one profile pick");
    };
    let sketch = &pick["target"]["value"]["sketch"];
    let plane = &rows(&ir["design"]["sketches"])
        .iter()
        .find(|record| record["id"] == *sketch)
        .unwrap_or_else(|| panic!("the sketch {sketch}"))["plane"]["resolved"];
    let normal = &plane["z_axis"];
    assert!(
        (normal["z"].as_f64().expect("normal z") - 1.0).abs() < LENGTH_TOLERANCE,
        "{plane}"
    );
    let base = plane["origin"]["z"].as_f64().expect("origin z");
    let end = base + travel;
    ((base.min(end), base.max(end)), volume)
}

fn assert_cut(bytes: &[u8], expected: (f64, f64), expected_volume: f64) {
    let ((low, high), volume) = cut(bytes);
    assert!(
        (low - expected.0).abs() < LENGTH_TOLERANCE && (high - expected.1).abs() < LENGTH_TOLERANCE,
        "z {low}..{high}, expected {expected:?}"
    );
    assert!(
        (volume - expected_volume).abs() < SOURCE_VOLUME_TOLERANCE,
        "volume {volume}, expected {expected_volume}"
    );
}

#[test]
fn a_negative_distance_from_the_top_face_cuts_into_the_box() {
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_sign_top_neg.f3d"),
        (4.0, 10.0),
        CUT_VOLUME,
    );
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_sign_top_pos_reversed.f3d"),
        (4.0, 10.0),
        CUT_VOLUME,
    );
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_sign_user_parameter.f3d"),
        (4.0, 10.0),
        CUT_VOLUME,
    );
}

#[test]
fn a_positive_distance_from_the_top_face_misses_the_box() {
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_sign_top_pos.f3d"),
        (10.0, 16.0),
        BOX_VOLUME,
    );
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_sign_top_neg_reversed.f3d"),
        (10.0, 16.0),
        BOX_VOLUME,
    );
}

#[test]
fn a_positive_distance_from_the_bottom_plane_cuts_into_the_box() {
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_sign_bottom_pos.f3d"),
        (0.0, 6.0),
        CUT_VOLUME,
    );
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_sign_bottom_neg_reversed.f3d"),
        (0.0, 6.0),
        CUT_VOLUME,
    );
}

#[test]
fn a_negative_distance_from_the_bottom_plane_misses_the_box() {
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_sign_bottom_neg.f3d"),
        (-6.0, 0.0),
        BOX_VOLUME,
    );
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_sign_bottom_pos_reversed.f3d"),
        (-6.0, 0.0),
        BOX_VOLUME,
    );
}

/// The Sketch had the normal +Z when its profile was picked, and has -Z since
/// it was redefined. The rod follows the Sketch, and its caps show it.
#[test]
fn a_positive_distance_follows_the_normal_of_a_redefined_sketch() {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_sketch_redefined.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let opposed = f3d_native(result.ir())
        .design_parameter_scopes
        .iter()
        .filter_map(DesignParameterScope::extrude_opposed_normal)
        .map(|opposed| (opposed.normal, opposed.caps))
        .collect::<Vec<_>>();
    let up = cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0);
    assert_eq!(opposed, [(up, Some(DesignExtrudeCapSide::WithSketch))]);
    for code in [
        F3dLossCode::FeatureExtrudeDirectionByCapsAssumed,
        F3dLossCode::FeatureExtrudeOpposedNormalAssumed,
    ] {
        let mut losses = result.report().losses.iter();
        assert!(losses.all(|loss| loss.code != code.kind()));
    }
    let ir = wire(result.ir());
    let extrude = sole_operation(&ir, "extrude", &result.report().losses);
    assert_eq!(extrude["direction"]["kind"], "profile_normal", "{extrude}");
    assert_eq!(extrude["direction"]["reversed"]["value"], false);
    let travel = scalar(&ir, &extrude["span"]["end"]["value"]);
    assert!((travel - 10.0).abs() < LENGTH_TOLERANCE, "{travel}");
    let [pick] = picks(&extrude["profile"]) else {
        panic!("one profile pick");
    };
    let sketch = &pick["target"]["value"]["sketch"];
    let plane = &rows(&ir["design"]["sketches"])
        .iter()
        .find(|record| record["id"] == *sketch)
        .unwrap_or_else(|| panic!("the sketch {sketch}"))["plane"]["resolved"];
    let normal = plane["z_axis"]["z"].as_f64().expect("normal z");
    assert!((normal + 1.0).abs() < LENGTH_TOLERANCE, "{plane}");
}
