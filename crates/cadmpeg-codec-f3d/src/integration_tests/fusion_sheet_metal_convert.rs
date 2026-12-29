// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API save of a plate converted to sheet metal.

use cadmpeg_ir::report::Severity;

use crate::test_support::design_facts::{feature, operation, picks, rows, scalar, wire};

#[test]
fn a_converted_plate_passes_the_check_and_states_its_rule_body_and_fixed_face() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/convert_to_sheet_metal.f3d"
    ));
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, result.ir()).expect("validate the native namespace")
    });
    let refused = findings
        .iter()
        .any(|finding| finding.severity == Severity::Error);
    assert!(!refused, "{findings:#?}");
    let ir = wire(result.ir());
    let sheet = operation(feature(&ir, "ConvertToSheetMetal1"), "sheet_metal");
    assert_eq!(sheet["kind"]["kind"], "convert", "{sheet}");
    let convert = &sheet["kind"]["value"];
    assert_eq!(convert["from"]["kind"], "thin_solid", "{sheet}");
    let fixed = picks(&convert["fixed"]);
    let second = picks(&sheet["source_settings"]["f3d:convert_second_face"]["value"]);
    assert_eq!((fixed.len(), second.len()), (1, 1), "{sheet}");
    assert_ne!(fixed[0], second[0]);
    let body = &convert["body"];
    assert_eq!(body["at"], convert["fixed"]["at"], "{sheet}");
    let [term] = rows(&body["picks"]["value"]["terms"]) else {
        panic!("one term in {body}")
    };
    assert_eq!(term["rule"]["value"]["kind"], "body", "{body}");
    assert_eq!(rows(&term["seeds"]), fixed, "{sheet}");
    let plane = &fixed[0]["witness"]["surface"];
    assert_eq!(plane["kind"], "plane", "{sheet}");
    let height = plane["origin"]["z"].as_f64().expect("origin z");
    assert!((height - 2.0).abs() < 1e-9, "{plane}");
    let rule = rows(&ir["design"]["sheet_metal_rules"])
        .iter()
        .find(|rule| rule["id"] == convert["rule"])
        .unwrap_or_else(|| panic!("the rule of {sheet}"));
    for stated in [&rule["thickness"], &convert["thickness"]] {
        assert!((scalar(&ir, stated) - 2.0).abs() < 1e-9, "{rule} {sheet}");
    }
    let charged = |code: &str| {
        let losses = &result.report().losses;
        losses
            .iter()
            .any(|loss| loss.code.to_string().ends_with(code))
    };
    assert!(charged("feature.convert-rule-assumed"));
    assert!(!charged("feature.convert-face-order-assumed"));
    let mut losses = result.report().losses.iter();
    assert!(!losses.any(|loss| loss.message.contains("the converted body")));
}
