// SPDX-License-Identifier: Apache-2.0
//! Literal parameter text and expression references.

use super::*;

/// A sketch dimension's text that is its value followed by its own name is
/// that value; the name is no reference.
#[test]
fn a_sketch_dimension_text_that_ends_in_its_own_name_is_its_value() {
    let ir = part_with_history(
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature" id="7">
            <Dimension Name="Dia">4Dia</Dimension>
            <Dimension Name="Head Dia">8Head Dia</Dimension>
            <Dimension Name="Four">4</Dimension>
            <Dimension Name="Eight">8</Dimension>
        </Sketch></Keywords>"#,
        &[],
    );
    for (name, plain) in [("Dia", "Four"), ("Head Dia", "Eight")] {
        let parameter = parameter_named(&ir, name);
        let expected = parameter_named(&ir, plain);
        assert_eq!(parameter.kind, expected.kind, "{name}");
        assert_eq!(parameter.value, expected.value, "{name}");
        assert!(
            !expression_json(parameter)
                .to_string()
                .contains("\"target\""),
            "{name}"
        );
    }
    assert_no_design_findings(&ir);
}

/// A global variable's text that is one literal followed by the variable's
/// own name is that literal; the name is no reference to the variable.
#[test]
fn a_global_text_that_ends_in_its_own_name_is_its_literal() {
    use cadmpeg_ir::design::parameter::ParameterValue;

    let ir = part_with_history(
        br#"<Keywords><Feature Name="Equations" Type="EquationDriven" id="7">
            <Dimension Name="Port1 C">0.13Port1 C</Dimension>
            <Dimension Name="Lg (E)">5&quot;Lg (E)&quot;</Dimension>
            <Dimension Name="Port1 H">15&#176;port1 h</Dimension>
            <Dimension Name="Plain">2.5</Dimension>
            <Dimension Name="Other">3*&quot;Port1 C&quot;</Dimension>
        </Feature></Keywords>"#,
        &[],
    );
    let references = |name: &str| {
        expression_json(parameter_named(&ir, name))
            .to_string()
            .matches("\"target\"")
            .count()
    };
    for (name, number) in [
        ("Port1 C", 0.13),
        ("Lg (E)", 5.0),
        ("Plain", 2.5),
        ("Port1 H", 15f64.to_radians()),
    ] {
        let value = parameter_named(&ir, name).value.clone();
        assert!(
            matches!(value, Some(ParameterValue::Number(value)) if (value.get() - number).abs() < 1e-12),
            "{name}: {value:?}"
        );
        assert_eq!(references(name), 0, "{name}");
    }
    assert_eq!(references("Other"), 1);
    assert_no_design_findings(&ir);
}
