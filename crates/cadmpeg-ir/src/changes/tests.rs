// SPDX-License-Identifier: Apache-2.0
//! The resolvers and edit helpers on small documents.

use super::Literal;
use crate::design::configuration::{
    DesignConfiguration, FeatureStateOverride, Overrides, ParameterOverride,
};
use crate::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use crate::design::dimension::{Dimension, ParameterRef};
use crate::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use crate::design::expr::{parse, Measure, MeasureKind, MeasureTarget, Neutral, Node};
use crate::design::expr_eval::{check_types, ExpressionSite, Type};
use crate::design::expr_eval::{evaluate, EvalError, Value};
use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use crate::design::ids::FeatureId;
use crate::design::names::NameEntry;
use crate::design::options::{NativeOption, NativeOptions};
use crate::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use crate::design::refs::{EntityRef, Evaluated, Member, Position};
use crate::design::scope::{DesignScope, OccurrenceDesign};
use crate::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use crate::design::units::{Quantity, ValueKind};
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::queries::wire::retarget;
use crate::queries::EditError;
use crate::scalar::FinitePoint3;
use crate::scalar::Length;
use crate::test_support::changes::{
    after, arrangement, body, bound, cache, configuration, configured, definition, evaluation,
    feature, grouped, id, length, length_override, measure, mm, neutral, number, operation, owning,
    parameter, parameter_id, real, reference, status, timeline, unresolved, value_of, with_base,
    with_bodies,
};
use crate::topology::{Body, Region};
use crate::CadIr;
use cadmpeg_core::json;
use cadmpeg_core::text::NonBlankString;
use std::collections::{BTreeMap, BTreeSet};

mod configurations;
mod contract;
mod dependencies;
mod installed_states;
mod rollback;
mod symmetric_span;

fn type_of(text: &str) -> Result<Type, String> {
    let node: Node<ParameterRef> = parse(text, &[], &[]).unwrap();
    check_types(&node, ExpressionSite::Parameter, &|_| Ok(Type::Unknown))
}

#[test]
fn literals_convert_to_canonical_units() {
    assert_eq!(number("10[in]"), (254.0, Quantity::LENGTH));
    assert_eq!(number("2 * 3[mm] + 1[cm]"), (16.0, Quantity::LENGTH));
    let (area, quantity) = number("(2[mm])^2");
    assert_eq!((area, quantity), (4.0, Quantity::AREA));
    let (speed, quantity) = number("60[rev/min]");
    assert!((speed - 2.0 * std::f64::consts::PI).abs() < f64::EPSILON * 8.0);
    assert_eq!(
        quantity,
        Quantity {
            length: 0,
            mass: 0,
            angle: 1,
            time: -1
        }
    );
    let (half, quantity) = number("sin(30[deg])");
    assert!((half - 0.5).abs() < f64::EPSILON * 4.0);
    assert_eq!(quantity, Quantity::REAL);
}

#[test]
fn operators_check_their_operands() {
    assert!(matches!(value_of("sin(1)"), Err(EvalError::Type(_))));
    assert!(matches!(
        value_of("1[mm] + 1[deg]"),
        Err(EvalError::Type(_))
    ));
    assert!(matches!(
        value_of("(2[mm])^(1 / 3)"),
        Err(EvalError::Type(_))
    ));
    assert!(matches!(value_of("1 / 0"), Err(EvalError::Domain(_))));
    assert!(matches!(
        value_of("1e308 * 1e308"),
        Err(EvalError::Domain(_))
    ));
    assert!(matches!(value_of("sqrt(-1)"), Err(EvalError::Domain(_))));
    assert!(matches!(value_of("mod(1, 0)"), Err(EvalError::Domain(_))));
    assert!(matches!(value_of("t"), Err(EvalError::Unbound(_))));
    assert_eq!(
        value_of("if(true, 1, 1 / 0)"),
        Ok(Value::Number {
            value: real(1.0),
            quantity: Quantity::REAL
        })
    );
    assert_eq!(number("mod(-7, 3)").0, -1.0);
    assert_eq!(number("-2^2").0, -4.0);
    assert_eq!(number("2^3^2").0, 512.0);
    assert_eq!(number("round(-2.5)").0, -3.0);
    assert_eq!(value_of("\"a\" == \"a\""), Ok(Value::Boolean(true)));
    assert!(matches!(value_of("\"a\" < \"b\""), Err(EvalError::Type(_))));
}

#[test]
fn two_booleans_compare_only_for_equality() {
    for (text, value) in [
        ("true == false", false),
        ("true != false", true),
        ("(1[mm] < 2[mm]) == true", true),
    ] {
        assert_eq!(value_of(text), Ok(Value::Boolean(value)), "{text}");
        assert_eq!(type_of(text), Ok(Type::Boolean), "{text}");
    }
    for text in ["true < false", "true == 1", "true == \"true\""] {
        assert!(matches!(value_of(text), Err(EvalError::Type(_))), "{text}");
        assert!(type_of(text).is_err(), "{text}");
    }
}

#[test]
fn a_power_takes_each_whole_exponent_and_an_exact_root() {
    for (text, expected) in [
        ("100^0.5", 10.0),
        ("(-3)^(100^0.5)", 59_049.0),
        ("(-1)^4294967296", 1.0),
        ("(-2)^(-3)", -0.125),
        ("0^0", 1.0),
    ] {
        let Ok(Value::Number { value, quantity }) = value_of(text) else {
            panic!("{text} has a value");
        };
        assert_eq!(
            (value.get(), quantity),
            (expected, Quantity::REAL),
            "{text}"
        );
    }
    for text in ["0^(-1)", "(-2)^0.5", "10^400"] {
        assert!(
            matches!(value_of(text), Err(EvalError::Domain(_))),
            "{text}"
        );
    }
}

#[test]
fn a_deep_tree_evaluates_on_a_small_thread() {
    let mut node: Node<ParameterRef> = parse("1[mm]", &[], &[]).unwrap();
    for _ in 0..100_000 {
        node = Node::Unary {
            op: crate::design::expr::UnaryOp::Negate,
            operand: Box::new(node),
        };
    }
    let handle = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let checked = check_types(&node, ExpressionSite::Parameter, &|_| Ok(Type::Unknown));
            let result = evaluate(&node, &mut |_| None);
            drop(node);
            (checked, result)
        })
        .unwrap();
    assert_eq!(
        handle.join().unwrap(),
        (
            Ok(Type::Number(Quantity::LENGTH)),
            Ok(Value::Number {
                value: real(1.0),
                quantity: Quantity::LENGTH
            })
        )
    );
}

#[test]
fn a_dimension_resolves_through_the_active_configuration() {
    let mut document = timeline();
    let literal = Dimension::<Length>::Literal(Length::new(3.0).unwrap());
    assert_eq!(
        document.dimension_value(&literal),
        Ok(Some(Length::new(3.0).unwrap()))
    );
    let bound = Dimension::<Length>::Parameter(parameter_id(2));
    assert_eq!(
        document.dimension_value(&bound),
        Ok(Some(Length::new(20.0).unwrap()))
    );
    let negated = Dimension::<Length>::Negated(parameter_id(2));
    assert_eq!(
        document.dimension_value(&negated),
        Ok(Some(Length::new(-20.0).unwrap()))
    );

    document.design.configurations.push(DesignConfiguration {
        name: NonBlankString::new("Long".to_owned()),
        ..DesignConfiguration::new(
            configuration(1),
            definition(),
            Overrides {
                parameters: BTreeMap::from([(
                    parameter_id(2),
                    ParameterOverride {
                        value: Some(ParameterValue::Number(real(50.0))),
                        ..ParameterOverride::new()
                    },
                )]),
                ..Overrides::default()
            },
        )
    });
    document.design.scopes[0].active_configuration = Some(configuration(1));
    assert_eq!(
        document.dimension_value(&bound),
        Ok(Some(Length::new(50.0).unwrap()))
    );

    document.design.parameters[0].value = None;
    let unbound = Dimension::<Length>::Parameter(parameter_id(1));
    assert_eq!(document.dimension_value(&unbound), Ok(None));
}

#[test]
fn a_dimension_inherits_the_nearest_configured_cache() {
    let mut document = timeline();
    let base = DesignConfiguration {
        name: NonBlankString::new("parent".to_owned()),
        ..DesignConfiguration::new(
            configuration(1),
            definition(),
            Overrides {
                parameters: BTreeMap::from([(
                    parameter_id(2),
                    ParameterOverride {
                        value: Some(ParameterValue::Number(real(35.0))),
                        ..ParameterOverride::new()
                    },
                )]),
                ..Overrides::default()
            },
        )
    };
    let mut child = base.clone();
    child.id = configuration(2);
    child.parent = Some(configuration(1));
    child.overrides = Overrides::default();
    document.design.configurations = vec![base, child];
    document.design.scopes[0].active_configuration = Some(configuration(2));
    let dimension = Dimension::<Length>::Negated(parameter_id(2));
    assert_eq!(
        document.dimension_value(&dimension),
        Ok(Some(Length::new(-35.0).unwrap()))
    );
    document.design.configurations[1].parent = Some(configuration(2));
    assert!(matches!(
        document.dimension_value(&dimension),
        Err(EditError::ConfigurationCycle(_))
    ));
}

#[test]
fn an_option_enum_binds_by_its_wire_name() {
    let mut document = timeline();
    document.design.parameters.push(parameter(
        3,
        ValueKind::Text,
        ParameterDefinition::Expression(neutral("\"maximum\"", &[], &[])),
        Some(ParameterValue::Text("maximum".to_owned())),
    ));
    document.design.parameters.push(parameter(
        4,
        ValueKind::Boolean,
        ParameterDefinition::Expression(neutral("true", &[], &[])),
        Some(ParameterValue::Boolean(true)),
    ));
    let side = Dimension::<crate::design::parameter::LimitSide>::Parameter(parameter_id(3));
    assert_eq!(
        document.dimension_value(&side),
        Ok(Some(crate::design::parameter::LimitSide::Maximum))
    );
    let flag = Dimension::<bool>::Negated(parameter_id(4));
    assert_eq!(document.dimension_value(&flag), Ok(Some(false)));
    let wrong = Dimension::<bool>::Parameter(parameter_id(3));
    assert!(matches!(
        document.dimension_value(&wrong),
        Err(EditError::DimensionValue { .. })
    ));
}

#[test]
fn stateless_features_follow_their_configuration() {
    let mut document = timeline();
    assert_eq!(document.is_stateless(&feature(1), None), Ok(true));
    assert_eq!(document.is_stateless(&feature(3), None), Ok(false));
    document.design.parameters.push(parameter(
        4,
        ValueKind::Boolean,
        ParameterDefinition::Expression(neutral("false", &[], &[])),
        Some(ParameterValue::Boolean(false)),
    ));
    document.design.features[1].suppressed = Some(Dimension::Negated(parameter_id(4)));
    assert_eq!(document.is_stateless(&feature(2), None), Ok(true));
    document.design.configurations.push(DesignConfiguration {
        name: NonBlankString::new("Lean".to_owned()),
        ..DesignConfiguration::new(
            configuration(1),
            definition(),
            Overrides {
                features: BTreeMap::from([(
                    feature(3),
                    FeatureStateOverride {
                        suppressed: Some(true),
                        ..FeatureStateOverride::new()
                    },
                )]),
                ..Overrides::default()
            },
        )
    });
    assert_eq!(
        document.is_stateless(&feature(3), Some(&configuration(1))),
        Ok(true)
    );
    assert_eq!(document.is_stateless(&feature(3), None), Ok(false));
    assert_eq!(
        document.is_stateless(&feature(9), None),
        Err(EditError::UnknownFeature(feature(9)))
    );
}

#[test]
fn the_last_state_change_skips_the_features_that_are_stateless() {
    let mut document = timeline();
    let features = [feature(1), feature(2), feature(3)];
    let last = |document: &CadIr, count: usize| {
        document
            .last_state_change(features[..count].iter(), None)
            .unwrap()
            .cloned()
    };
    assert_eq!(last(&document, 3), Some(feature(3)));
    assert_eq!(last(&document, 2), Some(feature(2)));
    assert_eq!(last(&document, 1), None);
    document.design.features[2].suppressed = Some(Dimension::Literal(true));
    assert_eq!(last(&document, 3), Some(feature(2)));
    assert_eq!(
        document.last_state_change([&feature(9)].into_iter(), None),
        Err(EditError::UnknownFeature(feature(9)))
    );
}

#[test]
fn unresolved_stateless_families_do_not_produce_a_state() {
    let mut document = timeline();
    for (family, expected) in [
        (OperationFamily::Sketch, true),
        (OperationFamily::SpatialSketch, true),
        (OperationFamily::Spreadsheet, true),
        (OperationFamily::Datum, true),
        (OperationFamily::TemplateInstance, true),
        (OperationFamily::Decal, true),
        (OperationFamily::Extrude, false),
        (OperationFamily::Pattern, false),
    ] {
        document.design.features[0] = operation(1, FeatureOperation::unresolved(family));
        assert_eq!(document.is_stateless(&feature(1), None), Ok(expected));
    }
}

/// §5.12: an `Unset` parameter has no value, a parameter that reads it has
/// none, and `set_dimension` gives it a literal.
#[test]
fn set_dimension_gives_an_unset_parameter_a_literal() {
    let mut document = timeline();
    document.design.parameters[0].definition = ParameterDefinition::Unset;
    document.design.parameters[0].value = None;
    document.design.parameters[1].value = None;
    document
        .set_dimension(
            &parameter_id(1),
            Literal::Number {
                value: real(5.0),
                unit: mm(),
            },
        )
        .unwrap();
    assert!(matches!(
        document.design.parameters[0].definition,
        ParameterDefinition::Expression(_)
    ));
    assert_eq!(cache(&document, 1), Some(ParameterValue::Number(real(5.0))));
    assert_eq!(
        cache(&document, 2),
        Some(ParameterValue::Number(real(10.0)))
    );
}

#[test]
fn a_value_through_a_marked_record_is_unknown_and_never_the_base_value() {
    let mut document = configured();
    document.design.configurations[0].parent = Some(configuration(2));
    let bound = Dimension::<Length>::Parameter(parameter_id(2));
    let base = Ok(Some(Length::new(20.0).unwrap()));
    assert_eq!(document.dimension_value(&bound), base);
    for marked in [0, 1] {
        let mut document = document.clone();
        let record = &mut document.design.configurations[marked];
        record.unstated = Some(crate::topology::Unstated::Members);
        let unknown = EditError::Unstated(record.id.as_str().to_owned());
        assert_eq!(document.dimension_value(&bound), Err(unknown.clone()));
        assert_eq!(
            document.is_stateless(&feature(3), Some(&configuration(1))),
            Err(unknown)
        );
    }
    document.design.scopes[0].unstated = Some(crate::topology::Unstated::Members);
    assert_eq!(document.dimension_value(&bound), base);
    document.design.scopes[0].active_configuration = None;
    assert_eq!(
        document.dimension_value(&bound),
        Err(EditError::Unstated(definition().as_str().to_owned()))
    );
}

#[test]
fn a_negated_integer_dimension_value_is_negated() {
    let mut document = configured();
    let integer = parameter(
        1,
        ValueKind::Integer,
        ParameterDefinition::Unset,
        Some(ParameterValue::Integer(5)),
    );
    document.design.parameters = vec![integer];
    assert_eq!(
        document.dimension_value(&Dimension::<i64>::Negated(parameter_id(1))),
        Ok(Some(-5))
    );
}

mod feature_overrides;
mod state_delta;
mod stored_values;
mod unproduced;
mod wire_form;
