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
