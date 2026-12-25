// SPDX-License-Identifier: Apache-2.0
//! Parameter values read through the configurations of a path.

use cadmpeg_core::text::NonBlankString;

use super::{
    assembly, configuration, configuration_of, configured, definition, occurrence, path,
    replace_in, scope, with_replacement,
};
use crate::design::configuration::{OccurrenceOverride, ParameterOverride};
use crate::design::parameter::{DesignParameter, ParameterValue};
use crate::design::refs::ConfigurationRef;
use crate::design::scope::OccurrenceDesign;
use crate::design::units::{Quantity, ValueKind};
use crate::scalar::FiniteReal;
use crate::CadIr;

/// The number that parameter 1 of definition `scope` states in the base and in
/// each of `configured`, read through `keys`.
fn width_through(
    document: &CadIr,
    scope: u32,
    configured_widths: &[(u32, f64)],
    keys: &[u32],
) -> Option<f64> {
    let number = |value: f64| Some(ParameterValue::Number(FiniteReal::new(value).unwrap()));
    let mut document = document.clone();
    document.design.parameters.push(DesignParameter {
        scope: definition(scope),
        value: number(0.0),
        ..crate::validate::design::fixture::parameter(
            "width",
            ValueKind::Quantity(Quantity::LENGTH),
        )
    });
    let width = document.design.parameters[0].id.clone();
    for (key, value) in configured_widths {
        configured(&mut document, *key).parameters.insert(
            width.clone(),
            ParameterOverride {
                expression: None,
                value: number(*value),
            },
        );
    }
    match document.through_cache(&width, &path(keys)).unwrap() {
        Some(ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    }
}

/// `assembly()` with a scope of definition 3 whose configurations are 31 and
/// 32. Occurrence 2 selects 31 in the base and 32 in configuration 21.
fn with_third_scope() -> CadIr {
    let mut document = assembly();
    document.design.scopes.push(scope(3, None));
    let selects = |key| Some(ConfigurationRef::Local(configuration(key)));
    for key in [31, 32] {
        document
            .design
            .configurations
            .push(configuration_of(key, 3));
    }
    document.design.scopes[1].occurrences.insert(
        occurrence(2),
        OccurrenceDesign {
            configuration: selects(31),
            ..OccurrenceDesign::default()
        },
    );
    configured(&mut document, 21).occurrences.insert(
        occurrence(2),
        OccurrenceOverride {
            configuration: selects(32),
            ..OccurrenceOverride::default()
        },
    );
    document
}

#[test]
fn a_parameter_below_a_configuration_by_name_reads_the_active_configuration() {
    let mut document = with_third_scope();
    document.design.scopes[0].occurrences.insert(
        occurrence(1),
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Named(
                NonBlankString::new("Lost").unwrap(),
            )),
            ..OccurrenceDesign::default()
        },
    );
    let widths = [(31, 1.0), (32, 2.0)];
    assert_eq!(width_through(&document, 3, &widths, &[1, 2]), Some(2.0));
    assert_eq!(width_through(&document, 2, &[(21, 1.0)], &[1]), None);
}

#[test]
fn a_parameter_reads_the_active_configuration_of_the_prototype_in_force() {
    let mut document = with_replacement();
    replace_in(&mut document, 11, None);
    let widths = [(51, 1.0), (52, 2.0)];
    assert_eq!(width_through(&document, 5, &widths, &[1]), Some(1.0));
    replace_in(&mut document, 11, Some(52));
    assert_eq!(width_through(&document, 5, &widths, &[1]), Some(2.0));
    // The base selection names a configuration of the replaced prototype.
    replace_in(&mut document, 11, None);
    document.design.scopes[0].occurrences.insert(
        occurrence(1),
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Local(configuration(22))),
            ..OccurrenceDesign::default()
        },
    );
    assert_eq!(width_through(&document, 5, &widths, &[1]), Some(1.0));
}
