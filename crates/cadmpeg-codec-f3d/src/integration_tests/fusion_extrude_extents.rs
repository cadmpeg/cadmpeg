// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of Extrudes with an offset target, an offset inclined
//! start, and two tapered through-all sides.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{rows, scalar, wire};
use crate::F3dCodec;

/// The offset of a target that is not known to lie ahead of the start, and the
/// direction to it.
const NOT_AHEAD: &[F3dLossCode] = &[
    F3dLossCode::FeatureExtrudeTargetOffsetAssumed,
    F3dLossCode::FeatureExtrudeTargetDirectionAssumed,
];

/// The document and its last Extrude. Of the assumptions for the offsets, the
/// direction to a target and the through-all controls, the decode charges those
/// in `assumed`.
fn last_extrude(bytes: &[u8], assumed: &[F3dLossCode]) -> (Value, Value) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let losses = &result.report().losses;
    for code in [
        F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed,
        F3dLossCode::FeatureExtrudeTargetOffsetAssumed,
        F3dLossCode::FeatureExtrudeTargetDirectionAssumed,
        F3dLossCode::FeatureExtrudeThroughAllControlsAssumed,
    ] {
        assert_eq!(
            losses.iter().any(|loss| loss.code == code.kind()),
            assumed.iter().any(|assumed| assumed.kind() == code.kind()),
            "{losses:#?}"
        );
    }
    let ir = wire(result.ir());
    let extrude = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .rfind(|operation| operation["kind"] == "extrude")
        .expect("an Extrude")["value"]
        .clone();
    (ir, extrude)
}

/// The offset of 2 mm runs along the outward normal of the target face, and the
/// neutral offset counts along the stated direction. The bottom face of the box
/// lies ahead of the start and points against the direction. The 45 degree face
/// lies behind the start, and its offset and the direction are charged (DR-461).
#[test]
fn a_target_face_offset_runs_along_its_outward_normal() {
    for (bytes, distance, assumed) in [
        (
            &include_bytes!("../../../../corpus/f3d/extrude_to_face_plus2.f3d")[..],
            2.0,
            &[][..],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/extrude_to_inclined_face_plus2.f3d")[..],
            2.0,
            NOT_AHEAD,
        ),
    ] {
        let (ir, extrude) = last_extrude(bytes, assumed);
        let end = &extrude["span"]["end"];
        assert_eq!(end["kind"], "to_geometry", "{extrude}");
        let offset = &end["value"]["offset"];
        assert_eq!(offset["kind"], "distance", "{extrude}");
        let stated = scalar(&ir, &offset["value"]);
        assert!((stated.abs() - distance).abs() < 1e-9, "{extrude}");
        if assumed.is_empty() {
            assert_eq!(
                extrude["direction"]["reversed"]["value"], false,
                "{extrude}"
            );
            assert!(stated < 0.0, "{extrude}");
        }
        assert!(
            extrude["native_options"].get("f3d:Side1Offset").is_none(),
            "{extrude}"
        );
    }
}

/// The Extrude ends at a plane at z = -12 mm with the normal +Z, behind its
/// start (DR-461).
#[test]
fn a_target_plane_offset_keeps_its_sense_against_the_travel() {
    let (ir, extrude) = last_extrude(
        include_bytes!("../../../../corpus/f3d/extrude_to_plane_below_plus2.f3d"),
        NOT_AHEAD,
    );
    let end = &extrude["span"]["end"];
    assert_eq!(end["kind"], "to_plane", "{extrude}");
    let input = &end["value"]["inputs"][0];
    assert_eq!(input["role"]["relation"]["kind"], "offset", "{input}");
    let distance = scalar(&ir, &input["value"]["value"]);
    assert!((distance - 2.0).abs() < 1e-9, "{input}");
    let z = end["value"]["resolved"]["origin"]["z"].as_f64().unwrap();
    assert!((z + 10.0).abs() < 1e-9, "{extrude}");
}

#[test]
fn an_inclined_start_face_offsets_along_its_normal() {
    let (ir, extrude) = last_extrude(
        include_bytes!("../../../../corpus/f3d/extrude_from_inclined_face_plus2.f3d"),
        &[],
    );
    let origin = &extrude["origin"];
    assert_eq!(origin["kind"], "faces", "{extrude}");
    let offset = scalar(&ir, &origin["value"]["offset"]);
    assert!((offset - 2.0 * 2f64.sqrt()).abs() < 1e-6, "{extrude}");
}

#[test]
fn a_tapered_through_all_cut_keeps_its_target_option_without_an_assumption() {
    let (_, extrude) = last_extrude(
        include_bytes!("../../../../corpus/f3d/extrude_cut_taper_two_sided.f3d"),
        &[],
    );
    let span = &extrude["span"];
    for side in ["start", "end"] {
        assert_eq!(span[side]["kind"], "through_all", "{extrude}");
    }
    let option = &extrude["native_options"]["f3d:through_all_target_option"];
    assert_eq!(option["value"]["value"], 1, "{extrude}");
}
