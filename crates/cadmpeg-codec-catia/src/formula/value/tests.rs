// SPDX-License-Identifier: Apache-2.0
//! Literals of stored values.

use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::expr;
use cadmpeg_ir::design::parameter::ParameterValue;

use super::ValueType;
use crate::native::named_value::StoredValue;

#[test]
fn a_literal_is_in_the_stored_unit_and_its_value_is_canonical() {
    for (name, stored, text, canonical) in [
        ("LENGTH", 12.5, "12.5[mm]", 12.5),
        ("LENGTH", -12.5, "-12.5[mm]", -12.5),
        ("ANGLE", 90.0, "90[deg]", std::f64::consts::FRAC_PI_2),
        ("Real", 0.25, "0.25", 0.25),
        ("AREA", 0.5, "0.5[m^2]", 5e5),
        ("VOLUME", 0.002, "0.002[m^3]", 2e6),
        ("MASS", 3.0, "3[kg]", 3.0),
        ("DENSITY", 7860.0, "7860[kg/m^3]", 7.86e-6),
    ] {
        let (node, value) = ValueType::of_name(name)
            .expect("a value type")
            .literal(StoredValue::Real(stored))
            .expect("a literal");
        assert_eq!(
            Ok(node),
            expr::parse::<ParameterRef>(text, &[], &[]),
            "{name}"
        );
        let ParameterValue::Number(value) = value else {
            panic!("a number");
        };
        assert!(
            (value.get() - canonical).abs() <= 1e-12 * canonical.abs(),
            "{name}: {}",
            value.get()
        );
    }
}

#[test]
fn a_type_holds_only_its_stored_forms() {
    for (value_type, stored, value) in [
        (
            ValueType::Integer,
            StoredValue::Integer(-7),
            Some(ParameterValue::Integer(-7)),
        ),
        (
            ValueType::Integer,
            StoredValue::Real(1.0),
            Some(ParameterValue::Integer(1)),
        ),
        (ValueType::Integer, StoredValue::Real(3.5), None),
        (
            ValueType::Boolean,
            StoredValue::Boolean(true),
            Some(ParameterValue::Boolean(true)),
        ),
        (ValueType::Boolean, StoredValue::Real(1.0), None),
        (
            ValueType::Text,
            StoredValue::Text("dish"),
            Some(ParameterValue::Text("dish".to_owned())),
        ),
        (ValueType::Text, StoredValue::Integer(1), None),
        (ValueType::Length, StoredValue::Text("dish"), None),
        (ValueType::Length, StoredValue::Unread, None),
        (ValueType::Length, StoredValue::Real(f64::NAN), None),
        (ValueType::Angle, StoredValue::Real(f64::INFINITY), None),
    ] {
        assert_eq!(
            value_type.literal(stored).map(|(_, value)| value),
            value,
            "{value_type:?} {stored:?}"
        );
    }
}
