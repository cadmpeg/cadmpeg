// SPDX-License-Identifier: Apache-2.0
//! Parameter values read through the configurations of a path.

use cadmpeg_core::text::NonBlankString;

use super::{
    arrangement, assembly, configuration, configuration_of, configured, definition, occurrence,
    path, replace_in, scope, with_replacement,
};
use crate::design::configuration::{
    ArrangementRef, OccurrenceOverride, Overrides, ParameterOverride,
};
use crate::design::parameter::{DesignParameter, ParameterValue};
use crate::design::refs::ConfigurationRef;
use crate::design::scope::OccurrenceDesign;
use crate::design::units::{Quantity, ValueKind};
use crate::scalar::FiniteReal;
use crate::CadIr;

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
        ..crate::test_support::design::parameter("width", ValueKind::Quantity(Quantity::LENGTH))
    });
    let width = document.design.parameters[0].id.clone();
    for (key, value) in configured_widths {
        configured(&mut document, *key).parameters.insert(
            width.clone(),
            ParameterOverride {
                value: number(*value),
                ..ParameterOverride::new()
            },
        );
    }
    match document.through_cache(&width, &path(keys)).unwrap() {
        Some(ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    }
}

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

#[test]
fn a_parameter_reads_the_arrangement_that_the_occurrence_names() {
    let mut document = with_third_scope();
    let width =
        crate::test_support::design::parameter("width", ValueKind::Quantity(Quantity::LENGTH)).id;
    let value = ParameterOverride {
        value: Some(ParameterValue::Number(FiniteReal::new(3.0).unwrap())),
        ..ParameterOverride::new()
    };
    let overrides = Overrides {
        parameters: [(width, value)].into(),
        ..Overrides::default()
    };
    let arrangement = arrangement(1, 2, overrides);
    document.design.arrangements.push(arrangement);
    document.design.scopes[0]
        .occurrences
        .entry(occurrence(1))
        .or_default()
        .arrangements
        .push(ArrangementRef::Local(
            document.design.arrangements[0].id.clone(),
        ));
    assert_eq!(width_through(&document, 2, &[(21, 1.0)], &[1]), Some(3.0));
}
