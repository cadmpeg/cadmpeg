// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a rip and of a corner closure.

use serde_json::Value;

use crate::test_support::design_facts::{feature, operation, picks, rows, scalar, wire};

/// The design of `bytes`, which passes the neutral check, and the sheet-metal
/// operation of its feature `name`.
fn sheet(bytes: &'static [u8], name: &str) -> (Value, Value) {
    let result = super::corpus_decode(bytes);
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, result.ir()).expect("validate the native namespace")
    });
    let refused = findings
        .iter()
        .any(|finding| finding.severity == cadmpeg_ir::report::Severity::Error);
    assert!(!refused, "{findings:#?}");
    let ir = wire(result.ir());
    let sheet = operation(feature(&ir, name), "sheet_metal").clone();
    (ir, sheet)
}

#[test]
fn a_rip_between_two_edges_states_the_line_that_fusion_cuts() {
    let bytes = include_bytes!("../../../../corpus/f3d/rip_between_points.f3d");
    let (ir, sheet) = sheet(bytes, "Rip1");
    assert_eq!(sheet["kind"]["kind"], "rip", "{sheet}");
    let rip = &sheet["kind"]["value"];
    assert!((scalar(&ir, &rip["width"]["gap"]) - 1.0).abs() < 1e-9);
    assert_eq!(rip["width"]["side"], "centered", "{sheet}");
    let path = &rip["path"];
    assert_eq!(picks(&path["face"]).len(), 1, "{sheet}");
    // The offset of 5 mm runs from the end of the left edge at y = 40 mm.
    for (end, at, offset) in [
        ("from", [0.0, 35.0, 2.0], 5.0),
        ("to", [60.0, 0.0, 2.0], 0.0),
    ] {
        let point = &path[end];
        for (axis, expected) in ["x", "y", "z"].into_iter().zip(at) {
            let stated = point["resolved"][axis].as_f64().expect("a coordinate");
            assert!((stated - expected).abs() < 1e-9, "{point}");
        }
        let input = &point["inputs"][0];
        assert_eq!(input["role"]["relation"]["kind"], "at_parameter", "{point}");
        assert!((scalar(&ir, &input["value"]["value"]) - offset).abs() < 1e-9);
    }
}

#[test]
fn a_corner_closure_states_its_edges_and_its_square_relief() {
    let bytes = include_bytes!("../../../../corpus/f3d/corner_closure_square_relief.f3d");
    let (ir, sheet) = sheet(bytes, "Corner Closure1");
    assert_eq!(sheet["kind"]["kind"], "corner_seam", "{sheet}");
    let seam = &sheet["kind"]["value"];
    let corners = rows(&seam["corners"]);
    assert_eq!(corners.len(), 1, "{sheet}");
    let [dominant, submissive] = [0, 1].map(|edge| picks(&corners[0][edge]));
    assert_eq!((dominant.len(), submissive.len()), (1, 1), "{sheet}");
    assert_ne!(dominant[0], submissive[0]);
    assert_eq!(seam["relief"]["kind"], "square", "{sheet}");
    assert!((scalar(&ir, &seam["relief"]["value"]["width"]) - 6.0).abs() < 1e-9);
    let rule = rows(&ir["design"]["sheet_metal_rules"])
        .iter()
        .find(|rule| rule["id"] == seam["rule"])
        .unwrap_or_else(|| panic!("the rule of {sheet}"));
    assert_eq!(rule["name"], "Steel (mm) (Convert)", "{rule}");
}
