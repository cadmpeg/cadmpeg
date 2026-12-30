// SPDX-License-Identifier: Apache-2.0
//! The text of a quantity expression.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::Range;

use cadmpeg_core::text::number_length;
use cadmpeg_ir::design::expr::{CanonicalText, Node};
use cadmpeg_ir::design::expr_eval;
use cadmpeg_ir::design::expr_eval::EvalError;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
use cadmpeg_ir::scalar::FiniteReal;
use serde_json::Value;

use super::history::History;
use super::number;
use super::parameter::Parameter;
use super::refusal::{Reading, Refusal};

fn refused() -> Refusal {
    Refusal::form("this variable expression is not supported yet")
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Dimension {
    Scalar,
    Count,
    Length,
    Angle,
}

impl Dimension {
    pub(super) const fn quantity(self) -> Quantity {
        match self {
            Self::Scalar | Self::Count => Quantity::REAL,
            Self::Length => Quantity::LENGTH,
            Self::Angle => Quantity::ANGLE,
        }
    }

    pub(super) fn kind(self) -> ValueKind {
        match self {
            Self::Count => ValueKind::Integer,
            _ => ValueKind::Quantity(self.quantity()),
        }
    }
}

pub(crate) struct Evaluated {
    pub value: f64,
    pub dependencies: Vec<ParameterId>,
    pub display_unit: Option<String>,
    /// The value follows from an operator.
    pub computed: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Definition {
    pub expression: String,
    pub dependencies: Vec<ParameterId>,
    /// The value follows from an operator that the reader evaluates.
    pub computed: bool,
}

impl Definition {
    pub(super) const fn stated(expression: String) -> Self {
        Self {
            expression,
            dependencies: Vec::new(),
            computed: false,
        }
    }
}

pub(super) fn definition(
    parameter: &Value,
    dimension: Dimension,
    history: &History,
) -> Reading<Definition> {
    if let Some(source) = parameter.get("expression") {
        let source = source
            .as_str()
            .ok_or("quantity expression must be a string")?;
        return Ok(match evaluate(source, dimension, history) {
            Ok(evaluated) => Definition {
                expression: source.to_owned(),
                dependencies: evaluated.dependencies,
                computed: evaluated.computed,
            },
            Err(_) => Definition::stated(source.to_owned()),
        });
    }
    let unit = if matches!(dimension, Dimension::Scalar | Dimension::Count) {
        ""
    } else {
        unit(super::text(parameter, "units")?)
            .filter(|(_, actual, _)| *actual == dimension)
            .ok_or_else(|| Refusal::form("quantity units are not supported yet"))?
            .2
            .name()
    };
    Ok(Definition::stated(
        format!("{} {unit}", number(parameter, "value")?)
            .trim_end()
            .to_owned(),
    ))
}

pub(super) fn unit(word: &str) -> Option<(f64, Dimension, UnitSymbol)> {
    let (dimension, symbol) = match word {
        "um" | "micron" | "micrometer" => (Dimension::Length, UnitSymbol::Um),
        "mm" | "millimeter" => (Dimension::Length, UnitSymbol::Mm),
        "cm" | "centimeter" => (Dimension::Length, UnitSymbol::Cm),
        "m" | "meter" => (Dimension::Length, UnitSymbol::M),
        "in" | "inch" => (Dimension::Length, UnitSymbol::In),
        "ft" | "foot" => (Dimension::Length, UnitSymbol::Ft),
        "yd" | "yard" => (Dimension::Length, UnitSymbol::Yd),
        "rad" | "radian" => (Dimension::Angle, UnitSymbol::Rad),
        "deg" | "degree" => (Dimension::Angle, UnitSymbol::Deg),
        "rev" | "revolution" => (Dimension::Angle, UnitSymbol::Rev),
        _ => return None,
    };
    Some((symbol.canonical().0, dimension, symbol))
}

pub(super) fn stored(parameter: &Value, dimension: Dimension) -> Option<f64> {
    let factor = if matches!(dimension, Dimension::Scalar | Dimension::Count) {
        1.0
    } else {
        let (factor, actual, _) = unit(super::text(parameter, "units").ok()?)?;
        if actual != dimension {
            return None;
        }
        factor
    };
    let value = number(parameter, "value").ok()?;
    let expressed = parameter
        .get("expression")
        .and_then(Value::as_str)
        .is_some_and(|expression| !expression.trim().is_empty());
    if expressed && value == 0.0 {
        return None;
    }
    let value = value * factor;
    value.is_finite().then_some(value)
}

/// The resolved value of `parameter` in the unit of `dimension`, accepting a scalar expression
/// followed by a unit suffix, or else its stored number.
pub(super) fn quantity(parameter: &Value, dimension: Dimension, history: &History) -> Reading<f64> {
    let evaluated = parameter.get("expression").map(|source| {
        let text = source
            .as_str()
            .ok_or("quantity expression must be a string")?;
        evaluate(text, dimension, history)
            .map(|value| value.value)
            .or_else(|reason| {
                let Some((scalar, unit_word)) = text.trim().rsplit_once(char::is_whitespace) else {
                    return Err(reason);
                };
                let Some((factor, actual, _)) = unit(unit_word) else {
                    return Err(reason);
                };
                if actual != dimension {
                    return Err(reason);
                }
                let value = evaluate(scalar, Dimension::Scalar, history)?.value * factor;
                value.is_finite().then_some(value).ok_or(reason)
            })
    });
    if let Some(Ok(value)) = evaluated {
        return Ok(value);
    }
    stored(parameter, dimension).ok_or_else(|| match evaluated {
        Some(Err(reason)) => reason,
        _ => "quantity has no finite value in supported units".into(),
    })
}

/// The value that the expression of `parameter` gives with `history`, or else its stored number.
pub(super) fn value(parameter: &Value, dimension: Dimension, history: &History) -> Option<f64> {
    quantity(parameter, dimension, history).ok()
}

pub(super) fn literal(source: &str) -> bool {
    let mut words = source.split_whitespace();
    match (words.next(), words.next(), words.next()) {
        (Some(number), None, None) => number.parse::<f64>().is_ok(),
        (Some(number), Some(suffix), None) => {
            number.parse::<f64>().is_ok() && unit(suffix).is_some()
        }
        _ => false,
    }
}

pub(super) fn variables(source: &str) -> impl Iterator<Item = (Range<usize>, &str)> {
    source.match_indices('#').filter_map(|(at, _)| {
        let rest = source.get(at.checked_add(1)?..)?.trim_start();
        let name = variable_name(rest)?;
        let end = source
            .len()
            .checked_sub(rest.len())?
            .checked_add(name.len())?;
        Some((at..end, name))
    })
}

fn variable_name(text: &str) -> Option<&str> {
    let first = word(text);
    if first.is_empty() {
        return None;
    }
    let second = text[first.len()..].strip_prefix('.').map_or("", word);
    let dot = usize::from(!second.is_empty());
    let len = first.len().checked_add(dot)?.checked_add(second.len())?;
    text.get(..len)
}

fn word(text: &str) -> &str {
    if text.starts_with(|c: char| c.is_ascii_digit()) {
        return "";
    }
    let end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
    &text[..end.unwrap_or(text.len())]
}

pub(super) fn parse<R: Clone>(
    source: &str,
    mut variable: impl FnMut(&str) -> Reading<R>,
) -> Reading<Node<R>> {
    if source.len() > 65_536 {
        return Err("the variable expression exceeds the size limit".into());
    }
    let mut text = CanonicalText::default();
    let mut operands = 0_usize;
    let mut rest = source.trim_start();
    while let Some(first) = rest.chars().next() {
        if matches!(first, '+' | '-' | '*' | '/' | '(' | ')') {
            rest = rest[1..].trim_start();
            text.mark(first);
            continue;
        }
        operands = operands.checked_add(1).ok_or_else(refused)?;
        if operands > crate::archive::ROWS {
            return Err("the variable expression exceeds the row limit".into());
        }
        if first == '#' {
            rest = rest[1..].trim_start();
            let name = variable_name(rest).ok_or_else(refused)?;
            rest = rest[name.len()..].trim_start();
            text.reference(variable(name)?);
            continue;
        }
        let mut number = 1.0;
        if let Some(length) = number_length(rest.as_bytes()) {
            number = rest[..length].parse::<f64>().map_err(|_| refused())?;
            if !number.is_finite() {
                return Err("the variable expression exceeds the finite range".into());
            }
            rest = rest[length..].trim_start();
        } else if !first.is_ascii_alphabetic() {
            return Err(refused());
        }
        let mut symbol = None;
        if rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            let word = word(rest);
            symbol = Some(unit(word).ok_or_else(refused)?.2);
            rest = rest[word.len()..].trim_start();
        }
        text.number(number, symbol).map_err(|_| refused())?;
    }
    text.tree().map_err(|_| refused())
}

fn valued<'a>(name: &str, history: &'a History) -> Reading<&'a Parameter> {
    if history.unresolved.contains(name) {
        return Err(format!("variable #{name} has an unresolved latest binding").into());
    }
    let parameter = history
        .variables()
        .find(|parameter| parameter.name == name)
        .ok_or_else(|| Refusal::form("the variable is not defined before this feature; forward references are not supported yet"))?;
    parameter.value.map(|_| parameter).ok_or_else(refused)
}

fn display_unit<'a>(tree: &Node<&'a Parameter>) -> Option<&'a str> {
    match tree {
        Node::Number { unit, .. } => unit.symbol().map(UnitSymbol::name),
        Node::Reference(parameter) => History::display_unit(parameter),
        _ => tree.operands().find_map(display_unit),
    }
}

pub(super) fn evaluate(
    source: &str,
    dimension: Dimension,
    history: &History,
) -> Reading<Evaluated> {
    let tree = parse(source, |name| valued(name, history))?;
    let value = expr_eval::evaluate(&tree, &mut |parameter: &&Parameter| {
        Some(expr_eval::Value::Number {
            value: FiniteReal::new(parameter.value?)?,
            quantity: parameter.dimension.quantity(),
        })
    })
    .map_err(|error| match error {
        EvalError::Domain(_) => {
            "the variable expression divides by zero or exceeds the finite range".into()
        }
        _ => refused(),
    })?;
    let value = match value {
        expr_eval::Value::Number { value, quantity } if quantity == dimension.quantity() => value.get(),
        _ => return Err(Refusal::form("the variable expression has unresolved or mismatched units; this expression is not supported yet")),
    };
    let mut dependencies = Vec::new();
    for parameter in tree.references() {
        if !dependencies.contains(&parameter.id) {
            dependencies.push(parameter.id.clone());
        }
    }
    Ok(Evaluated {
        value,
        dependencies,
        display_unit: display_unit(&tree).map(str::to_owned),
        computed: !matches!(tree, Node::Number { .. } | Node::Reference(_)),
    })
}

#[cfg(test)]
mod tests;
