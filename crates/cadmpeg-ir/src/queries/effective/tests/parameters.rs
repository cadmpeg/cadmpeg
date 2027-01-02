// SPDX-License-Identifier: Apache-2.0
//! Parameter values read through the configurations of a path.

use cadmpeg_core::text::NonBlankString;

use super::{
    arrangement, assembly, configuration, configuration_of, configured, definition, occurrence,
    path, replace_in, scope, with_replacement,
};
use crate::design::configuration::{
    Arrangement, ArrangementRef, NestedArrangement, OccurrenceOverride, Overrides,
    ParameterOverride,
};
use crate::design::dimension::{ParameterRef, RefTarget};
use crate::design::ids::ParameterId;
use crate::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use crate::design::refs::ConfigurationRef;
use crate::design::scope::OccurrenceDesign;
use crate::design::units::{Quantity, ValueKind};
use crate::queries::EditError;
use crate::scalar::FiniteReal;
use crate::test_support::changes::neutral;
use crate::topology::Unstated;
use crate::CadIr;

fn stated_width(
    document: &CadIr,
    scope: u32,
    configured_widths: &[(u32, f64)],
    keys: &[u32],
) -> Result<Option<f64>, EditError> {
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
    Ok(match document.through_cache(&width, &path(keys))? {
        Some(ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    })
}

fn width_through(
    document: &CadIr,
    scope: u32,
    configured_widths: &[(u32, f64)],
    keys: &[u32],
) -> Option<f64> {
    stated_width(document, scope, configured_widths, keys).unwrap()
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

/// A marked arrangement can state the parameter, unless the occurrence uses
/// another one of its kind (§5.11).
#[test]
fn a_parameter_through_a_marked_arrangement_is_unknown() {
    let uses = |document: &mut CadIr, used: &Arrangement| {
        let design = document.design.scopes[0].occurrences.entry(occurrence(1));
        design.or_default().arrangements = vec![ArrangementRef::Local(used.id.clone())];
    };
    let marked = Arrangement {
        unstated: Some(Unstated::Members),
        ..arrangement(1, 2, Overrides::default())
    };
    let plain = arrangement(2, 2, Overrides::default());
    let above = Arrangement {
        nested: vec![NestedArrangement {
            path: path(&[1]),
            arrangement: ArrangementRef::Local(marked.id.clone()),
        }],
        ..arrangement(3, 1, Overrides::default())
    };
    let mut document = assembly();
    document.design.arrangements = vec![marked.clone(), plain.clone(), above.clone()];
    let width = |document: &CadIr| stated_width(document, 2, &[(21, 1.0)], &[1]);
    assert_eq!(width(&document), Ok(Some(1.0)));

    let unknown = Err(EditError::Unstated(marked.id.as_str().to_owned()));
    let mut used = document.clone();
    uses(&mut used, &marked);
    assert_eq!(width(&used), unknown);
    let mut nested = document.clone();
    nested.design.scopes[0].active_arrangements = [above.id].into();
    assert_eq!(width(&nested), unknown);
    let mut active = document;
    active.design.scopes[1].active_arrangements = [marked.id].into();
    assert_eq!(width(&active), unknown);
    uses(&mut active, &plain);
    assert_eq!(width(&active), Ok(Some(1.0)));
}

/// A length parameter of the scope `scope` with the given expression.
fn length(
    document: &mut CadIr,
    name: &str,
    scope: u32,
    text: &str,
    reads: &[ParameterId],
) -> ParameterId {
    let reads: Vec<_> = reads
        .iter()
        .map(|id| ParameterRef::new(RefTarget::Parameter(id.clone())))
        .collect();
    let record = DesignParameter {
        scope: definition(scope),
        definition: ParameterDefinition::Expression(neutral(text, &reads, &[])),
        ..crate::test_support::design::parameter(name, ValueKind::Quantity(Quantity::LENGTH))
    };
    let id = record.id.clone();
    document.design.parameters.push(record);
    id
}

fn held(value: f64) -> ParameterValue {
    ParameterValue::Number(FiniteReal::new(value).unwrap())
}

/// The value that the first occurrence holds for `width` after an edit of
/// `extra`, where the occurrence overrides `width` with `read + extra` and
/// `read` is 1 in the base and 2 in the configuration `of`.
fn recomputed(document: &mut CadIr, read_scope: u32, of: u32) -> Option<ParameterValue> {
    let read = length(document, "read", read_scope, "1[mm]", &[]);
    let extra = length(document, "extra", 2, "1[mm]", &[]);
    let width = length(document, "width", 2, "1[mm]", &[]);
    let two = ParameterOverride {
        value: Some(held(2.0)),
        ..ParameterOverride::new()
    };
    configured(document, of)
        .parameters
        .insert(read.clone(), two);
    let reads: Vec<_> = [read, extra.clone()]
        .iter()
        .map(|id| ParameterRef::new(RefTarget::Parameter(id.clone())))
        .collect();
    let own = ParameterOverride {
        expression: Some(neutral("$0 + $1", &reads, &[])),
        ..ParameterOverride::new()
    };
    document.design.scopes[0]
        .occurrences
        .entry(occurrence(1))
        .or_default()
        .parameters
        .insert(width.clone(), own);
    document
        .set_parameter_expression(&extra, neutral("0[mm]", &[], &[]))
        .unwrap();
    document.design.scopes[0].occurrences[&occurrence(1)].parameters[&width]
        .value
        .clone()
}

#[test]
fn an_edit_reads_a_parameter_of_another_scope_in_that_scopes_configuration() {
    assert_eq!(recomputed(&mut assembly(), 1, 11), Some(held(2.0)));
}

#[test]
fn an_edit_reads_a_replaced_parts_parameter_in_that_parts_configuration() {
    let mut document = assembly();
    configured(&mut document, 11).occurrences.insert(
        occurrence(1),
        OccurrenceOverride {
            prototype: Some(definition(3)),
            ..OccurrenceOverride::default()
        },
    );
    assert_eq!(recomputed(&mut document, 2, 21), Some(held(2.0)));
}
