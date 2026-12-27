// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API save of an edge flange under a rule of its own.

use crate::test_support::design_facts::{feature, operation, rows, scalar, wire};

#[test]
fn a_rule_states_the_name_and_the_values_that_fusion_shows() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/sheet_rule_relief_width.f3d"
    ));
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let sheet = operation(feature(&ir, "EdgeFlange1"), "sheet_metal");
    let rule = rows(&ir["design"]["sheet_metal_rules"])
        .iter()
        .find(|rule| rule["id"] == sheet["kind"]["value"]["rule"])
        .unwrap_or_else(|| panic!("the rule of {sheet}"));
    assert_eq!(rule["name"], "R_ef_width", "{rule}");
    let options = &rule["native_options"];
    for (stated, expected) in [
        (&rule["thickness"], 2.0),
        (&rule["bend"]["radius"], 5.0),
        (&rule["allowance"]["value"], 0.44),
        (&rule["bend"]["relief"]["width"], 1.3),
        (&rule["bend"]["relief"]["depth"], 1.0),
        (&options["f3d:bend_relief_remnant"]["value"], 4.0),
        (&options["f3d:two_bend_relief_size"]["value"], 8.0),
        (&options["f3d:three_bend_relief_radius"]["value"], 2.0),
        (&options["f3d:gap"]["value"], 2.0),
        (&options["f3d:three_bend_relief_shape"]["value"], 3.0),
        (&options["f3d:two_bend_relief_shape"]["value"], 3.0),
        (&options["f3d:two_bend_relief_placement"]["value"], 0.0),
    ] {
        assert!((scalar(&ir, stated) - expected).abs() < 1e-9, "{rule}");
    }
}
