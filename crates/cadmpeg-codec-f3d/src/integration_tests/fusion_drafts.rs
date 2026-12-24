// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of Drafts with a parting line on the drafted face.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, picks, scalar, wire};
use crate::F3dCodec;

const ANGLE_TOLERANCE: f64 = 1.0e-9;

/// The IR of a corpus file as JSON, after checking that its Draft takes the
/// bottom face as its pull plane and one Sketch curve as its parting line.
fn parting_draft(bytes: &[u8]) -> serde_json::Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::DraftPartingControlsPartial.kind()));
    let ir = wire(result.ir());
    let draft = operation(feature(&ir, "Draft1"), "draft");
    assert!(draft["neutral"].is_null(), "{draft}");
    let [plane] = picks(&draft["pull"]["inputs"][0]["reference"]["value"]) else {
        panic!("one pull plane: {draft}");
    };
    let surface = &plane["witness"]["surface"];
    assert_eq!(surface["kind"], "plane", "{plane}");
    assert_eq!(surface["origin"]["z"], 0.0, "{plane}");
    let [line] = picks(&draft["parting"]) else {
        panic!("one parting line: {draft}");
    };
    assert_eq!(line["target"]["kind"], "sketch_entity", "{line}");
    ir
}

#[test]
fn a_fixed_parting_line_has_an_angle_on_each_side() {
    let ir = parting_draft(include_bytes!(
        "../../../../corpus/f3d/draft_fixed_parting_line.f3d"
    ));
    let draft = operation(feature(&ir, "Draft1"), "draft");
    let angle = &draft["sets"][0]["angle"];
    assert_eq!(angle["kind"], "two", "{draft}");
    for (side, degrees) in [("first", 5.0_f64), ("second", 8.0)] {
        let stated = scalar(&ir, &angle["value"][side]);
        assert!(
            (stated - degrees.to_radians()).abs() < ANGLE_TOLERANCE,
            "{side}: {stated}"
        );
    }
}

#[test]
fn a_moving_parting_line_keeps_its_direction() {
    let ir = parting_draft(include_bytes!(
        "../../../../corpus/f3d/draft_moving_parting_line.f3d"
    ));
    let draft = operation(feature(&ir, "Draft1"), "draft");
    let angle = &draft["sets"][0]["angle"];
    assert_eq!(angle["kind"], "one", "{draft}");
    let stated = scalar(&ir, &angle["value"]);
    assert!((stated - 5.0_f64.to_radians()).abs() < ANGLE_TOLERANCE);
    let option = |name: &str| scalar(&ir, &draft["native_options"][name]["value"]);
    assert_eq!(option("f3d:draft_anchor"), 3.0);
    assert_eq!(option("f3d:draft_moving_direction"), 1.0);
}
