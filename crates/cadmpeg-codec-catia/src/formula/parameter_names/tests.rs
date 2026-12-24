// SPDX-License-Identifier: Apache-2.0
//! Document parameter name collision guards.
use super::super::record::Parameter;
use super::normalize;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::units::{Quantity, ValueKind};

fn parameter(id: &str, native_ref: &str) -> Parameter {
    Parameter {
        id: ParameterId::mint(format!("synthetic:test:id#{id}")).expect("identity grammar"),
        ordinal: 99,
        name: id.to_string(),
        kind: ValueKind::Quantity(Quantity::LENGTH),
        value: None,
        definition: ParameterDefinition::Unset,
        user: false,
        options: std::collections::BTreeMap::new(),
        tolerance: None,
        native_ref: Some(native_ref.to_string()),
        feature: None,
    }
}

#[test]
fn disambiguates_parameter_names_without_hiding_a_later_source_name() {
    let mut first = parameter("first", "first-native");
    first.name = "Angle".to_string();
    let mut second = parameter("second", "second-native");
    second.name = "Angle".to_string();
    let mut later_source_name = parameter("later", "later-native");
    later_source_name.name = "Angle#1".to_string();
    let mut parameters = vec![first, second, later_source_name];

    crate::test_support::with_service_context(|_ctx| normalize(&mut parameters)).unwrap();

    assert_eq!(
        parameters
            .iter()
            .map(|parameter| parameter.name.as_str())
            .collect::<Vec<_>>(),
        ["Angle", "Angle#2", "Angle#1"]
    );
}
#[test]
fn normalizes_unnamed_document_parameters() {
    let mut parameters = Vec::new();
    for id in ["first", "second"] {
        let mut value = parameter(id, "native");
        value.name.clear();
        parameters.push(value);
    }
    crate::test_support::with_service_context(|_ctx| normalize(&mut parameters)).unwrap();
    assert_eq!(
        parameters
            .iter()
            .map(|value| value.name.as_str())
            .collect::<Vec<_>>(),
        ["Parameter#1", "Parameter#2"]
    );
}
