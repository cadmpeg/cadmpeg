// SPDX-License-Identifier: Apache-2.0
//! The values of a scope's parameters under the overrides of a row.

use std::collections::HashMap;

use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides, ParameterOverride};
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    AddOp, Expression, ExpressionDialect, ExpressionToken, Neutral, Node,
};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::scalar::FiniteReal;

use super::{parameter_values, resolved, ParameterValueSource};

fn id(name: &str) -> ParameterId {
    ParameterId::mint(format!("test:values:parameter#{name}")).unwrap()
}

fn number(value: f64) -> ParameterValue {
    ParameterValue::Number(FiniteReal::new(value).unwrap())
}

fn literal(value: f64) -> Expression {
    Expression::Neutral(Neutral(
        Node::literal(value, UnitSymbol::Mm.into()).unwrap(),
    ))
}

/// `name` and 1 mm.
fn next_to(name: &str) -> Expression {
    let reference = Node::Reference(ParameterRef::new(RefTarget::Parameter(id(name))));
    let step = Node::literal(1.0, UnitSymbol::Mm.into()).unwrap();
    Expression::Neutral(Neutral(Node::add(reference, AddOp::Add, step)))
}

/// A text that the decoder does not read.
fn text(text: &str) -> Expression {
    Expression::Source {
        dialect: ExpressionDialect::Fusion,
        tokens: vec![ExpressionToken::Text(text.to_owned())],
        unplaced: Vec::new(),
    }
}

fn parameter(name: &str, expression: Expression, value: f64) -> DesignParameter {
    let value = FiniteReal::new(value);
    let owner = FeatureId::mint("test:values:feature#1").unwrap();
    DesignParameter {
        definition: ParameterDefinition::Expression(expression),
        ..DesignParameter::driven(id(name), scope(), owner, Quantity::LENGTH, value)
    }
}

fn scope() -> ProductDefinitionId {
    ProductDefinitionId::mint("test:values:definition#1").unwrap()
}

fn overriding(name: &str, expression: Option<Expression>, value: Option<f64>) -> Overrides {
    let mut overrides = Overrides::default();
    let value = value.map(number);
    overrides.parameters.insert(
        id(name),
        ParameterOverride {
            expression,
            value,
            ..ParameterOverride::new()
        },
    );
    overrides
}

/// The value of the expression of `name` where `overrides` apply.
fn evaluated(
    parameters: &[DesignParameter],
    overrides: &Overrides,
    name: &str,
) -> Option<ParameterValue> {
    let scoped: HashMap<_, _> = parameters
        .iter()
        .map(|parameter| (&parameter.id, parameter))
        .collect();
    parameter_values(
        overrides,
        &scoped,
        parameters,
        &[],
        ParameterValueSource::EvaluatedOnly,
    )
    .get(&id(name))
    .cloned()
}

#[test]
fn an_expression_reads_the_overridden_values() {
    let parameters = [
        parameter("a", literal(5.0), 5.0),
        parameter("b", next_to("a"), 6.0),
        parameter("c", next_to("b"), 7.0),
    ];
    let overrides = overriding("a", Some(literal(10.0)), None);
    assert_eq!(evaluated(&parameters, &overrides, "c"), Some(number(12.0)));
}

/// The middle parameter doubles the overridden one in a text that no one
/// reads, so its own value holds in the base only.
#[test]
fn an_expression_over_an_unread_one_has_a_value_in_the_base_only() {
    let parameters = [
        parameter("a", literal(5.0), 5.0),
        parameter("b", text("a * 2"), 10.0),
        parameter("c", next_to("b"), 11.0),
    ];
    let base = Overrides::default();
    assert_eq!(evaluated(&parameters, &base, "c"), Some(number(11.0)));
    let overrides = overriding("a", Some(literal(10.0)), None);
    assert_eq!(evaluated(&parameters, &overrides, "c"), None);
}

#[test]
fn an_override_with_an_unread_expression_and_no_value_is_unknown() {
    let parameters = [
        parameter("a", literal(5.0), 5.0),
        parameter("b", next_to("a"), 6.0),
    ];
    let unknown = overriding("a", Some(text("lookup()")), None);
    assert_eq!(evaluated(&parameters, &unknown, "b"), None);
    let stored = overriding("a", Some(text("lookup()")), Some(8.0));
    assert_eq!(evaluated(&parameters, &stored, "b"), Some(number(9.0)));
}

#[test]
fn an_override_with_a_value_alone_keeps_the_inherited_expression() {
    let configuration = |name: &str, overrides| {
        DesignConfiguration::new(
            ConfigurationId::mint(format!("test:values:configuration#{name}")).unwrap(),
            scope(),
            overrides,
        )
    };
    let child = configuration("child", overriding("a", None, Some(8.0)));
    let parent = configuration("parent", overriding("a", Some(next_to("b")), Some(7.0)));
    assert_eq!(
        resolved(&[&child, &parent]),
        overriding("a", Some(next_to("b")), Some(8.0))
    );
}

#[test]
fn spelled_converts_non_fusion_units() {
    let names = HashMap::new();
    let yd = Expression::Neutral(Neutral(Node::literal(1.0, UnitSymbol::Yd.into()).unwrap()));
    assert_eq!(super::spelled(&yd, &names).as_deref(), Some("914.4 mm"));
    let rev = Expression::Neutral(Neutral(Node::literal(0.5, UnitSymbol::Rev.into()).unwrap()));
    let printed = super::spelled(&rev, &names).expect("0.5 rev should convert to rad");
    assert!(
        printed.ends_with(" rad"),
        "expected radians for 0.5 rev, got {printed:?}"
    );
}
