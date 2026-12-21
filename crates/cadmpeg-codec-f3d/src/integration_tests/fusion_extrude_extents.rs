// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of Extrudes with an offset target, an offset inclined
//! start, and two tapered through-all sides.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{rows, scalar, wire};
use crate::F3dCodec;

/// The document and its last Extrude. The decode charges no assumed start
/// offset direction.
fn last_extrude(bytes: &[u8]) -> (Value, Value) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let losses = &result.report().losses;
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed.kind()),
        "{losses:#?}"
    );
    let ir = wire(result.ir());
    let extrude = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .rfind(|operation| operation["kind"] == "extrude")
        .expect("an Extrude")["value"]
        .clone();
    (ir, extrude)
}

/// A positive offset runs along the target normal, which points against the
/// travel in both saves, so each limit ends 2 mm before its target.
#[test]
fn a_target_offset_runs_along_the_target_normal() {
    for bytes in [
        &include_bytes!("../../../../corpus/f3d/extrude_to_plane_below_plus2.f3d")[..],
        &include_bytes!("../../../../corpus/f3d/extrude_to_face_plus2.f3d")[..],
    ] {
        let (ir, extrude) = last_extrude(bytes);
        let end = &extrude["span"]["value"]["end"];
        assert_eq!(end["kind"], "to_geometry", "{extrude}");
        let offset = &end["value"]["offset"];
        assert_eq!(offset["kind"], "distance", "{extrude}");
        assert!(
            (scalar(&ir, &offset["value"]) + 2.0).abs() < 1e-9,
            "{extrude}"
        );
    }
}

#[test]
fn an_inclined_start_face_offsets_along_its_normal() {
    let (ir, extrude) = last_extrude(include_bytes!(
        "../../../../corpus/f3d/extrude_from_inclined_face_plus2.f3d"
    ));
    let origin = &extrude["origin"];
    assert_eq!(origin["kind"], "faces", "{extrude}");
    let offset = scalar(&ir, &origin["value"]["offset"]);
    assert!((offset - 2.0 * 2f64.sqrt()).abs() < 1e-6, "{extrude}");
}

#[test]
fn a_tapered_through_all_cut_keeps_no_control_word() {
    let (_, extrude) = last_extrude(include_bytes!(
        "../../../../corpus/f3d/extrude_through_all_both_tapers.f3d"
    ));
    let span = &extrude["span"]["value"];
    for side in ["start", "end"] {
        assert_eq!(span[side]["kind"], "through_all", "{extrude}");
    }
    assert!(!extrude.to_string().contains("target_option"), "{extrude}");
}
