// SPDX-License-Identifier: Apache-2.0
//! Header and value cells of design tables (`catia.md` §7.3.5).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::FiniteReal;

use super::{cell, header_parts};

const LENGTH: ValueKind = ValueKind::Quantity(Quantity::LENGTH);

fn number(value: f64) -> ParameterValue {
    ParameterValue::Number(FiniteReal::new(value).unwrap())
}

fn value(text: &str, unit: Option<&str>, kind: &ValueKind) -> Option<ParameterValue> {
    cell(text, unit, kind).and_then(|cell| cell.value)
}

#[test]
fn a_header_holds_a_name_and_an_optional_unit() {
    assert_eq!(header_parts("Width (mm)"), ("Width", Some("mm")));
    assert_eq!(header_parts("Width"), ("Width", None));
    assert_eq!(
        header_parts("Width (outer) (cm)"),
        ("Width (outer)", Some("cm"))
    );
    assert_eq!(header_parts("Width(mm)"), ("Width(mm)", None));
}

#[test]
fn a_number_takes_its_own_unit_before_that_of_its_column() {
    assert_eq!(value("12,5", None, &LENGTH), Some(number(12.5)));
    assert_eq!(value(" 12.5 ", Some("cm"), &LENGTH), Some(number(125.0)));
    assert_eq!(value("12.5mm", Some("cm"), &LENGTH), Some(number(12.5)));
    assert_eq!(value("-3", Some("mm"), &LENGTH), Some(number(-3.0)));
    let angle = ValueKind::Quantity(Quantity::ANGLE);
    let Some(ParameterValue::Number(half)) = value("180", None, &angle) else {
        panic!("an angle");
    };
    assert!((half.get() - std::f64::consts::PI).abs() < 1e-12);
}

#[test]
fn a_cell_has_the_kind_of_its_parameter() {
    assert_eq!(
        value("4", None, &ValueKind::Integer),
        Some(ParameterValue::Integer(4))
    );
    assert_eq!(value("4,5", None, &ValueKind::Integer), None);
    assert_eq!(
        value("true", None, &ValueKind::Boolean),
        Some(ParameterValue::Boolean(true))
    );
    assert_eq!(
        value("M8", None, &ValueKind::Text),
        Some(ParameterValue::Text("M8".to_owned()))
    );
    for text in ["", "wide", "12kg"] {
        assert_eq!(value(text, None, &LENGTH), None, "{text}");
    }
}

#[test]
fn a_cell_of_a_native_quantity_keeps_its_text() {
    let kind = ValueKind::Native(NonBlankString::new("catia:VOLTAGE".to_owned()).unwrap());
    let cell = cell("2,5", None, &kind).unwrap();
    assert_eq!(cell.value, Some(number(2.5)));
    assert!(matches!(cell.expression, Some(Expression::Source { .. })));
}
