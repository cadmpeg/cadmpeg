// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal thickness in the part length unit.

use super::*;

#[test]
fn sheet_metal_thickness_uses_the_part_length_unit() {
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

    let (_, parameters, _) = parameters_with_readings(
        br#"<Keywords><Feature Name="Sheet-Metal" Type="SheetMetal" id="7">
            <Dimension Name="Thickness">0.08</Dimension>
        </Feature></Keywords>"#,
        &[],
        &[],
        Some(UnitSymbol::In),
    );
    let thickness = parameters
        .iter()
        .find(|p| p.name.as_ref().is_some_and(|n| n.as_str() == "Thickness"))
        .unwrap();
    assert_eq!(thickness.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(expression_json(thickness)["value"]["text"], "0.08[in]");
    let Some(ParameterValue::Number(value)) = thickness.value else {
        panic!("thickness has no length value");
    };
    assert!((value.get() - 2.032).abs() < 1e-12);
}
