// SPDX-License-Identifier: Apache-2.0
//! The values of expression trees over parameters with other values than
//! their own.

use std::borrow::Cow;

use super::Formulas;
use crate::design::configuration::{Overrides, ParameterOverride};
use crate::design::dimension::{ParameterRef, RefTarget};
use crate::design::expr::{AddOp, Expression, Neutral, Node};
use crate::design::ids::ParameterId;
use crate::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use crate::design::units::{Quantity, UnitSymbol, ValueKind};
use crate::ids::ProductDefinitionId;
use crate::scalar::FiniteReal;
use crate::test_support::driven_parameter;

fn id(name: &str) -> ParameterId {
    ParameterId::try_from(format!("test:formulas:parameter#{name}")).unwrap()
}

fn driven(name: &str, value: f64) -> DesignParameter {
    let scope =
        ProductDefinitionId::try_from("test:formulas:product-definition#1".to_owned()).unwrap();
    DesignParameter {
        kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
        value: Some(number(value)),
        ..driven_parameter(id(name), scope)
    }
}

/// `name` is `read` and 1 mm, with the cache `value`.
fn next_to(name: &str, read: &str, value: f64) -> DesignParameter {
    let reference = Node::Reference(ParameterRef {
        target: RefTarget::Parameter(id(read)),
        through: None,
    });
    let step = Node::literal(1.0, UnitSymbol::Mm.into()).unwrap();
    let tree = Node::add(reference, AddOp::Add, step);
    DesignParameter {
        definition: ParameterDefinition::Expression(Expression::Neutral(Neutral(tree))),
        ..driven(name, value)
    }
}

fn number(value: f64) -> ParameterValue {
    ParameterValue::Number(FiniteReal::new(value).unwrap())
}

fn formulas(parameters: &[DesignParameter]) -> Formulas<'_> {
    Formulas::new(parameters, |parameter, _| {
        match parameter.definition.expression()? {
            Expression::Neutral(Neutral(tree)) => Some(Cow::Borrowed(tree)),
            Expression::Source { .. } => None,
        }
    })
}

#[test]
fn a_tree_reads_the_values_that_the_caller_gave_the_parameters_before_it() {
    let parameters = [
        next_to("c", "b", 0.0),
        next_to("b", "a", 0.0),
        driven("a", 1.0),
    ];
    let mut evaluated = Vec::new();
    let values = formulas(&parameters).settle(|place, value| {
        evaluated.push((place, value.clone()));
        match place {
            2 => Some(number(5.0)),
            1 => Some(number(10.0)),
            _ => value,
        }
    });
    assert_eq!(
        evaluated,
        [(2, None), (1, Some(number(6.0))), (0, Some(number(11.0)))]
    );
    assert_eq!(
        values,
        [Some(number(11.0)), Some(number(10.0)), Some(number(5.0))]
    );
}

#[test]
fn a_tree_that_reads_itself_has_no_value_and_a_reader_of_it_has_one() {
    let parameters = [
        next_to("reader", "a", 0.0),
        next_to("a", "b", 0.0),
        next_to("b", "a", 0.0),
    ];
    let values =
        formulas(&parameters).settle(|place, value| value.or((place == 1).then(|| number(4.0))));
    assert_eq!(values, [Some(number(5.0)), Some(number(4.0)), None]);
}

#[test]
fn a_long_chain_of_references_has_values() {
    let name = |place: usize| format!("p{place}");
    let mut parameters = vec![driven("p0", 0.0)];
    parameters.extend((1..200).map(|place| next_to(&name(place), &name(place - 1), 0.0)));
    let values = formulas(&parameters)
        .settle(|place, value| value.or_else(|| parameters[place].value.clone()));
    assert_eq!(values.last(), Some(&Some(number(199.0))));
}

#[test]
fn an_own_value_is_a_cache_only_where_nothing_it_rests_on_can_differ() {
    let parameters = [
        driven("measured", 3.0),
        next_to("after-measured", "measured", 4.0),
        next_to("after-stated", "stated", 6.0),
        driven("stated", 5.0),
    ];
    let mut overrides = Overrides::default();
    assert_eq!(overrides.parameter_caches(&parameters, &[]).len(), 4);
    overrides.parameters.insert(
        id("stated"),
        ParameterOverride {
            expression: None,
            value: Some(number(8.0)),
        },
    );
    let caches = overrides.parameter_caches(&parameters, &[]);
    assert_eq!(caches.len(), 1);
    assert_eq!(caches[&id("stated")], &number(8.0));
}
