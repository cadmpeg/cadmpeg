// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API save of a plate converted to sheet metal.

use std::io::Cursor;

use cadmpeg_ir::report::Severity;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{feature, operation, picks, rows, scalar, wire};
use crate::F3dCodec;

#[test]
fn a_converted_plate_passes_the_check_and_states_its_rule_and_fixed_face() {
    let bytes = include_bytes!("../../../../corpus/f3d/convert_to_sheet_metal.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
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
    // The conversion keeps the top face of the plate in place.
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
}
