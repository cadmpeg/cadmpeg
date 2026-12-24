// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of two-sided Extrudes: distances with every sign pair,
//! wall-thickness Extrudes, a drafted Extrude, and a distance with a face
//! target.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::records::feature::extrude::DesignExtrudeTargetWords;
use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::design_facts::{feature, operation, picks, scalar, wire};
use crate::test_support::native_fixture::f3d_native;
use crate::F3dCodec;

fn decoded() -> serde_json::Value {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_two_sided_signs.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    wire(result.ir())
}

/// The interval of the solid along the profile normal. The sketch lies on XY,
/// so this is the z range of the body.
fn span(ir: &serde_json::Value, extrude: &serde_json::Value) -> (f64, f64) {
    let direction = &extrude["direction"];
    assert_eq!(direction["kind"], "profile_normal", "{extrude}");
    let sense = match direction["reversed"]["value"].as_bool() {
        Some(true) => -1.0,
        Some(false) => 1.0,
        None => panic!("direction {direction}"),
    };
    assert_eq!(extrude["origin"]["kind"], "profile_plane", "{extrude}");
    let span = &extrude["span"];
    assert_eq!(span["kind"], "between", "{extrude}");
    let amount = |key: &str| {
        assert_eq!(span[key]["kind"], "amount", "{extrude}");
        sense * scalar(ir, &span[key]["value"])
    };
    // The start is measured against the direction.
    let (a, b) = (-amount("start"), amount("end"));
    (a.min(b), a.max(b))
}

#[test]
fn two_sided_distances_of_every_sign_pair_span_the_final_bodies() {
    let ir = decoded();
    // Side one / side two in millimetres, and the z range of the final body.
    for (name, expected) in [
        ("Extrude1", (5.0, 20.0)),   // +20 / -5
        ("Extrude2", (-20.0, -5.0)), // -20 / +5
        ("Extrude3", (-20.0, 5.0)),  // -20 / -5
        ("Extrude4", (-5.0, 20.0)),  // +20 / +5
    ] {
        let extrude = operation(feature(&ir, name), "extrude");
        let (low, high) = span(&ir, extrude);
        assert!(
            (low - expected.0).abs() < 1e-9 && (high - expected.1).abs() < 1e-9,
            "{name}: {low}..{high}, expected {expected:?}: {extrude}"
        );
    }
}

/// Side one is 3 mm along +Z from the top face of a 10 mm block, and side two
/// ends at the bottom face.
#[test]
fn a_distance_and_a_face_target_end_the_two_sides() {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_distance_then_face.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let extrude = operation(feature(&ir, "Extrude2"), "extrude");
    assert_eq!(extrude["direction"]["reversed"]["value"], false);
    let span = &extrude["span"];
    assert_eq!(span["end"]["kind"], "amount", "{extrude}");
    assert!((scalar(&ir, &span["end"]["value"]) - 3.0).abs() < 1e-9);
    assert_eq!(span["start"]["kind"], "to_geometry", "{extrude}");
    let [face] = picks(&span["start"]["value"]["target"]) else {
        panic!("one target face: {extrude}");
    };
    let surface = &face["witness"]["surface"];
    assert_eq!(surface["kind"], "plane", "{face}");
    assert_eq!(surface["origin"]["z"], 0.0, "{face}");
    let word = crate::loss::F3dLossCode::FeatureExtrudeTargetWordAssumed.kind();
    assert!(!result.report().losses.iter().any(|loss| loss.code == word));
    let far = &span["start"]["value"]["far"];
    assert_eq!(far["value"], false, "{extrude}");
    let native = f3d_native(result.ir());
    let words = native
        .design_parameter_scopes
        .iter()
        .filter_map(DesignParameterScope::extrude_target_words)
        .collect::<Vec<_>>();
    let expected = DesignExtrudeTargetWords {
        first: None,
        second: Some(1),
    };
    assert_eq!(words, [expected]);
}

/// Draft and wall thickness are native options of a typed Extrude that does
/// not state all its members.
#[test]
fn drafted_and_wall_thickness_extrudes_keep_their_native_options() {
    let ir = decoded();
    for (name, options) in [
        (
            "Extrude6",
            &["f3d:Side1WallThickness", "f3d:Side2WallThickness"][..],
        ),
        ("Extrude7", &["f3d:TaperAngle"][..]),
    ] {
        let feature = feature(&ir, name);
        let extrude = operation(feature, "extrude");
        for option in options {
            assert!(!extrude["native_options"][*option].is_null(), "{extrude}");
        }
        assert_eq!(feature["unstated"], "members", "{feature}");
    }
}
