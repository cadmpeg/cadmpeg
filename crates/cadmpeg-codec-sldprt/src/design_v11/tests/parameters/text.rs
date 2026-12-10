// SPDX-License-Identifier: Apache-2.0
//! Literal parameter text and expression references.

use super::*;

#[test]
fn plain_text_containing_a_parameter_name_is_not_a_reference() {
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::ValueKind;

    let ir = part_with_history(
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature" id="7">
            <Dimension Name="Dia">4Dia</Dimension>
            <Dimension Name="Head Dia">8Head Dia</Dimension>
        </Sketch></Keywords>"#,
        &[],
    );
    let parameter = parameter_named(&ir, "Head Dia");
    assert_eq!(parameter.kind, Some(ValueKind::Text));
    assert_eq!(
        parameter.value,
        Some(ParameterValue::Text("8Head Dia".into()))
    );
    let expression = expression_json(parameter);
    assert_eq!(expression["value"]["text"], "\"8Head Dia\"");
    assert_eq!(expression["value"]["refs"], cadmpeg_core::json!([]));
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
