// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of edge flanges along complete edges.

use cadmpeg_ir::codec::DecodeResult;
use serde_json::Value;

use crate::test_support::design_facts::{feature, operation, picks, wire};

/// The sheet-metal operation of `EdgeFlange1`, and whether its miter is
/// charged.
fn flange(result: &DecodeResult) -> (Value, bool) {
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let sheet = operation(feature(&ir, "EdgeFlange1"), "sheet_metal").clone();
    assert_eq!(sheet["kind"]["kind"], "flange", "{sheet}");
    let mut losses = result.report().losses.iter();
    let miter = losses.any(|loss| loss.message.contains("the miter between adjacent walls"));
    (sheet, miter)
}

#[test]
fn a_flange_along_one_complete_edge_states_its_full_width() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/sheet_rule_relief_width.f3d"
    ));
    let (sheet, miter) = flange(&result);
    let flange = &sheet["kind"]["value"];
    assert_eq!(flange["width"]["kind"], "full", "{sheet}");
    assert_eq!(picks(&flange["edges"]).len(), 1, "{sheet}");
    assert!(sheet["native_options"]["f3d:mitered_corners"].is_null());
    assert!(!miter);
}

#[test]
fn a_flange_along_two_complete_edges_states_its_full_width_and_its_miter() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/edge_flange_two_mitered.f3d"
    ));
    let (sheet, miter) = flange(&result);
    let flange = &sheet["kind"]["value"];
    assert_eq!(flange["width"]["kind"], "full", "{sheet}");
    assert_eq!(picks(&flange["edges"]).len(), 2, "{sheet}");
    let mitered = &sheet["native_options"]["f3d:mitered_corners"]["value"];
    assert_eq!(mitered["value"], true, "{sheet}");
    assert!(miter);
}
