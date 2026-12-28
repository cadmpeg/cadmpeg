// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of two-sided Cuts that go through all on side one and end
//! at a distance on side two, where both ends lie on one side of the Sketch.
//!
//! Each Cut takes a 10 x 10 mm square out of a block that spans z 0..10. The
//! Sketch is at z 5 with normal +Z.

use cadmpeg_test_support::losses::charged_kind;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, scalar, wire};
use crate::test_support::native_fixture::decode_full;

const SKETCH_HEIGHT: f64 = 5.0;
const EPS_MM: f64 = 1.0e-9;
const EPS_VOLUME: f64 = 1.0e-3;

fn assert_cut(bytes: &[u8], reversed: bool, second_end: f64) {
    let result = decode_full(bytes);
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let losses = &result.report().losses;
    for (code, count) in [
        (F3dLossCode::FeatureExtrudePrologueUnparsed, 0),
        (F3dLossCode::FeatureExtrudeSideControlAssumed, 0),
        (F3dLossCode::FeatureExtrudeShapeTargetOrdinalAssumed, 1),
    ] {
        assert_eq!(
            charged_kind(losses, &code.kind()).len(),
            count,
            "{losses:#?}"
        );
    }

    let ir = wire(result.ir());
    let cut = operation(feature(&ir, "Extrude2"), "extrude");
    assert_eq!(cut["output"]["boolean"]["op"]["kind"], "cut", "{cut}");
    assert_eq!(cut["origin"]["kind"], "profile_plane", "{cut}");
    assert_eq!(cut["direction"]["kind"], "profile_normal", "{cut}");
    assert_eq!(cut["direction"]["reversed"]["value"], reversed, "{cut}");
    let span = &cut["span"];
    assert_eq!(span["kind"], "between", "{cut}");
    assert_eq!(span["end"]["kind"], "through_all", "{cut}");
    assert_eq!(span["start"]["kind"], "amount", "{cut}");
    let sense = if reversed { -1.0 } else { 1.0 };
    let start = SKETCH_HEIGHT - sense * scalar(&ir, &span["start"]["value"]);
    assert!(
        (start - second_end).abs() < EPS_MM,
        "z {start}, expected {second_end}: {cut}"
    );

    let report = cadmpeg_measure::test_support::round_trip::measured("extrude", result.ir())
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
    assert!((volume - 11700.0).abs() < EPS_VOLUME, "{volume}");
}

#[test]
fn a_negative_second_distance_starts_the_cut_along_the_normal() {
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_cut_all_then_distance_neg.f3d"),
        false,
        7.0,
    );
}

#[test]
fn a_positive_second_distance_starts_a_reversed_cut_against_the_normal() {
    assert_cut(
        include_bytes!("../../../../corpus/f3d/extrude_cut_all_then_distance_reversed.f3d"),
        true,
        3.0,
    );
}
