// SPDX-License-Identifier: Apache-2.0
//! The value of each bound expression against the value its property stores.

use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{cache_value, evaluate, EvalError, Value};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken, Neutral, Node};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::Tolerances;

use crate::design::stored::StoredParameter;
use crate::loss::FreecadLossCode;

/// The tolerance of a value that is neither a length nor an angle: relative
/// for a magnitude above 1, and absolute below it.
const RELATIVE: f64 = 1e-9;

/// The components of a rotation that the decoder computes from the stored
/// axis and angle, where other values can state the same rotation.
const DERIVED: [&str; 3] = [
    "AttachmentOffset.Rotation.Yaw",
    "AttachmentOffset.Rotation.Pitch",
    "AttachmentOffset.Rotation.Roll",
];

/// The component whose value states a rotation modulo whole turns.
const TURN: &str = "AttachmentOffset.Rotation.Angle";

/// Evaluates the neutral expression of each parameter of `stored` that an
/// `ExpressionEngine` binds, and states the source's text where the value is
/// not the one the property stores, with a loss. An expression that reads a
/// value the file does not decide is not tested.
pub(super) fn check(
    parameters: &mut [DesignParameter],
    stored: [&[StoredParameter]; 2],
    tolerances: &Tolerances,
    losses: &mut Vec<LossNote>,
) {
    let bound = stored
        .into_iter()
        .flatten()
        .filter(|parameter| {
            parameter
                .properties
                .keys()
                .any(|key| key.as_str() == "expression_native_ref")
                && !DERIVED.contains(&parameter.name.as_str())
        })
        .map(|parameter| (parameter.id.as_str(), parameter))
        .collect::<HashMap<_, _>>();
    let values = Values::new(parameters);
    let disagreements = parameters
        .iter()
        .enumerate()
        .filter_map(|(index, parameter)| {
            let source = *bound.get(parameter.id.as_str())?;
            let tree = tree(parameter)?;
            let held = held(parameter)?;
            let evaluated = match values.evaluate(tree) {
                Ok(evaluated) if agree(&evaluated, &held, source.name == TURN, tolerances) => {
                    return None;
                }
                Ok(evaluated) => spelling(&evaluated),
                Err(EvalError::Unbound(_)) => return None,
                Err(error) => format!("no value ({error})"),
            };
            losses.push(FreecadLossCode::ParameterExpressionDisagrees.note(format!(
                "FCStd parameter {} stores {}, and its expression {} gives {evaluated}; the \
                 expression is stated as the source's text",
                parameter.id.as_str(),
                spelling(&held),
                source.expression,
            )));
            Some((index, source.expression.clone(), references(tree)))
        })
        .collect::<Vec<_>>();
    for (index, text, unplaced) in disagreements {
        parameters[index].definition = ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::FreeCad,
            tokens: vec![ExpressionToken::Text(text)],
            unplaced,
        });
    }
}

fn tree(parameter: &DesignParameter) -> Option<&Node<ParameterRef>> {
    match &parameter.definition {
        ParameterDefinition::Expression(Expression::Neutral(Neutral(tree))) => Some(tree),
        _ => None,
    }
}

/// The value that `parameter` stores, as an expression's value.
fn held(parameter: &DesignParameter) -> Option<Value> {
    cache_value(parameter.kind.as_ref()?, parameter.value.as_ref()?)
}

/// The distinct references of `tree`, in order of first use.
fn references(tree: &Node<ParameterRef>) -> Vec<ParameterRef> {
    let mut found = Vec::new();
    let mut pending = vec![tree];
    while let Some(node) = pending.pop() {
        if let Node::Reference(reference) = node {
            if !found.contains(reference) {
                found.push(reference.clone());
            }
        }
        let first = pending.len();
        pending.extend(node.operands());
        pending[first..].reverse();
    }
    found
}

/// The parameter of this document that `reference` names.
fn target(reference: &ParameterRef) -> Option<&str> {
    match (&reference.target, &reference.through) {
        (RefTarget::Parameter(id), None) => Some(id.as_str()),
        _ => None,
    }
}

/// The value of each parameter: the stored one, or for a parameter that stores
/// none, such as a formula cell, the one its expression gives.
struct Values {
    known: HashMap<String, Option<Value>>,
}

impl Values {
    fn new(parameters: &[DesignParameter]) -> Self {
        let records = parameters
            .iter()
            .map(|parameter| (parameter.id.as_str(), parameter))
            .collect::<HashMap<_, _>>();
        let mut values = Self {
            known: HashMap::with_capacity(records.len()),
        };
        for parameter in parameters {
            values.settle(parameter.id.as_str(), &records);
        }
        values
    }

    /// Gives the parameter `root` a value, after the parameters its expression
    /// reads. A parameter whose expression reads itself has none.
    fn settle<'p>(&mut self, root: &'p str, records: &HashMap<&'p str, &'p DesignParameter>) {
        let mut open = HashSet::new();
        let mut pending = vec![root];
        while let Some(id) = pending.last().copied() {
            if self.known.contains_key(id) {
                pending.pop();
                continue;
            }
            let record = records.get(id).copied();
            let stored = record.and_then(held);
            let expression = record
                .filter(|record| record.value.is_none())
                .and_then(tree);
            let value = match (stored, expression) {
                (Some(stored), _) => Some(stored),
                (None, None) => None,
                (None, Some(expression)) => {
                    if open.insert(id) {
                        let before = pending.len();
                        pending.extend(reads(expression).filter(|read| {
                            !self.known.contains_key(*read) && !open.contains(read)
                        }));
                        if pending.len() > before {
                            continue;
                        }
                    }
                    self.evaluate(expression).ok()
                }
            };
            self.known.insert(id.to_owned(), value);
        }
    }

    fn evaluate(&self, tree: &Node<ParameterRef>) -> Result<Value, EvalError> {
        evaluate(tree, &mut |reference| {
            self.known.get(target(reference)?)?.clone()
        })
    }
}

/// The parameters that `tree` reads.
fn reads(tree: &Node<ParameterRef>) -> impl Iterator<Item = &str> {
    let mut pending = vec![tree];
    std::iter::from_fn(move || {
        while let Some(node) = pending.pop() {
            pending.extend(node.operands());
            if let Node::Reference(reference) = node {
                if let Some(target) = target(reference) {
                    return Some(target);
                }
            }
        }
        None
    })
}

/// Whether `evaluated` is `held`: a length and an angle within the document's
/// tolerance, the angle modulo whole turns where `turn`, another number within
/// a relative tolerance, and a Boolean or a text exactly.
fn agree(evaluated: &Value, held: &Value, turn: bool, tolerances: &Tolerances) -> bool {
    let (
        Value::Number {
            value: a,
            quantity: left,
        },
        Value::Number {
            value: b,
            quantity: right,
        },
    ) = (evaluated, held)
    else {
        return evaluated == held;
    };
    let (a, b) = (a.get(), b.get());
    let difference = if turn {
        let turned = (a - b).rem_euclid(TAU);
        turned.min(TAU - turned)
    } else {
        (a - b).abs()
    };
    let allowed = match *left {
        Quantity::LENGTH => tolerances.linear.get(),
        Quantity::ANGLE => tolerances.angular.get(),
        _ => RELATIVE * a.abs().max(b.abs()).max(1.0),
    };
    left == right && difference <= allowed
}

/// A value for a loss: a number in the canonical unit of its quantity.
fn spelling(value: &Value) -> String {
    match value {
        Value::Number { value, quantity } => match *quantity {
            Quantity::LENGTH => format!("{} mm", value.get()),
            Quantity::ANGLE => format!("{} rad", value.get()),
            _ => value.get().to_string(),
        },
        Value::Boolean(value) => value.to_string(),
        Value::Text(value) => format!("{value:?}"),
        _ => "a value of another kind".to_owned(),
    }
}

#[cfg(test)]
mod tests;
