// SPDX-License-Identifier: Apache-2.0
//! Readings of a decoded part's design parameters.

use cadmpeg_ir::design::dimension::RefTarget;
use cadmpeg_ir::design::expr::{self, Expression, ExpressionToken, Neutral};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

/// A stored value in the kind its parameter states.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    /// Length in millimetres.
    Length(Length),
    /// Angle in radians.
    Angle(Angle),
    Real(FiniteReal),
    Integer(i64),
    Boolean(bool),
    String(String),
}

/// The parameter's name.
pub(crate) fn name(parameter: &DesignParameter) -> &str {
    parameter
        .name
        .as_ref()
        .map_or("", cadmpeg_core::text::NonBlankString::as_str)
}

/// The stored value in the kind the parameter states.
pub(crate) fn stored(parameter: &DesignParameter) -> Option<Value> {
    let kind = parameter.kind.as_ref();
    Some(match parameter.value.as_ref()? {
        ParameterValue::Number(value) => match kind {
            Some(ValueKind::Quantity(Quantity::LENGTH)) => {
                Value::Length(Length::new(value.get()).unwrap())
            }
            Some(ValueKind::Quantity(Quantity::ANGLE)) => {
                Value::Angle(Angle::new(value.get()).unwrap())
            }
            Some(ValueKind::Quantity(Quantity::REAL)) => Value::Real(*value),
            kind => panic!("a number of kind {kind:?}"),
        },
        ParameterValue::Integer(value) => Value::Integer(*value),
        ParameterValue::Boolean(value) => Value::Boolean(*value),
        ParameterValue::Text(value) => Value::String(value.clone()),
    })
}

/// The expression's text, with `$n` for its nth input.
pub(crate) fn text(parameter: &DesignParameter) -> String {
    read(parameter).0
}

/// The parameters the expression holds, in order of first use.
pub(crate) fn inputs(parameter: &DesignParameter) -> Vec<ParameterId> {
    read(parameter).1
}

fn read(parameter: &DesignParameter) -> (String, Vec<ParameterId>) {
    let ParameterDefinition::Expression(expression) = &parameter.definition else {
        panic!("an expression: {:?}", parameter.definition);
    };
    let mut inputs: Vec<ParameterId> = Vec::new();
    let mut place = |target: &RefTarget| {
        let RefTarget::Parameter(id) = target else {
            panic!("a parameter reference: {target:?}");
        };
        inputs
            .iter()
            .position(|input| input == id)
            .unwrap_or_else(|| {
                inputs.push(id.clone());
                inputs.len() - 1
            })
    };
    let text = match expression {
        Expression::Neutral(Neutral(tree)) => {
            let wire = expr::print(tree).unwrap();
            for reference in &wire.refs {
                place(&reference.target);
            }
            wire.text
        }
        Expression::Source { tokens, .. } => tokens
            .iter()
            .map(|token| match token {
                ExpressionToken::Text(text) => text.clone(),
                ExpressionToken::Reference(reference) => format!("${}", place(&reference.target)),
            })
            .collect(),
    };
    (text, inputs)
}
