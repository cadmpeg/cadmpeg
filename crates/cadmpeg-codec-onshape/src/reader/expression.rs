// SPDX-License-Identifier: Apache-2.0
//! The text of a quantity expression.

use std::fmt::Write;
use std::ops::Range;

use cadmpeg_ir::design::edit::{self, EvalError};
use cadmpeg_ir::design::expr::{self, format_number, Node};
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

/// The definition of a stored quantity: its text and the variables it reads.
#[derive(Debug, Clone)]
pub(crate) struct Definition {
    pub expression: String,
    pub dependencies: Vec<ParameterId>,
    /// The value follows from an operator that the reader evaluates.
    pub computed: bool,
}

impl Definition {
    /// The definition of a quantity that the source states with its value.
    pub(super) const fn stated(expression: String) -> Self {
        Self {
            expression,
            dependencies: Vec::new(),
            computed: false,
        }
    }
}

/// The definition of the stored quantity `parameter` of `dimension`. A
/// quantity with no expression is its stored value in its stored unit.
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

/// The unit that `word` names: its factor to the canonical unit, its
/// dimension, and its symbol.
pub(super) fn unit(word: &str) -> Option<(f64, Dimension, UnitSymbol)> {
    let (dimension, symbol) = match word {
        "mm" | "millimeter" => (Dimension::Length, UnitSymbol::Mm),
        "cm" | "centimeter" => (Dimension::Length, UnitSymbol::Cm),
        "m" | "meter" => (Dimension::Length, UnitSymbol::M),
        "in" | "inch" => (Dimension::Length, UnitSymbol::In),
        "ft" | "foot" => (Dimension::Length, UnitSymbol::Ft),
        "rad" | "radian" => (Dimension::Angle, UnitSymbol::Rad),
        "deg" | "degree" => (Dimension::Angle, UnitSymbol::Deg),
        _ => return None,
    };
    Some((symbol.canonical().0, dimension, symbol))
}

/// The stored value of a quantity row. A row with an expression stores `0.0`
/// as a placeholder, which is not a value.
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

/// Whether the source states one signed number with an optional unit suffix.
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

/// The `#var` and `#ns.var` variables that `source` reads, each with its byte
/// range from the `#` on, in the order of the text.
pub(super) fn variables(source: &str) -> impl Iterator<Item = (Range<usize>, &str)> {
    source.match_indices('#').filter_map(|(at, _)| {
        let rest = source[at + 1..].trim_start();
        let name = variable_name(rest)?;
        Some((at..source.len() - rest.len() + name.len(), name))
    })
}

/// The variable name that `text` starts with.
fn variable_name(text: &str) -> Option<&str> {
    let first = word(text);
    if first.is_empty() {
        return None;
    }
    let second = text[first.len()..].strip_prefix('.').map_or("", word);
    let dot = usize::from(!second.is_empty());
    Some(&text[..first.len() + dot + second.len()])
}

/// The letters, digits, and `_` that `text` starts with, empty where it starts
/// with a digit.
fn word(text: &str) -> &str {
    if text.starts_with(|c: char| c.is_ascii_digit()) {
        return "";
    }
    let end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
    &text[..end.unwrap_or(text.len())]
}

/// The unsigned number that `text` starts with, and the text after it.
fn split_number(text: &str) -> Reading<(f64, &str)> {
    let digits = |text: &str| {
        text.find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len())
    };
    let mut end = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    if let Some(exponent) = text[end..].strip_prefix(['e', 'E']) {
        let unsigned = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if digits(unsigned) == 0 {
            return Err(refused());
        }
        end = text.len() - unsigned.len() + digits(unsigned);
    }
    let number = text[..end].parse::<f64>().map_err(|_| refused())?;
    if !number.is_finite() {
        return Err("the variable expression exceeds the finite range".into());
    }
    Ok((number, &text[end..]))
}

/// The tree of an expression of numbers with an optional unit, unit words,
/// variables, signs, `+ - * /`, and parentheses. `variable` gives the reference
/// for the name of a variable.
pub(super) fn parse<R: Clone>(
    source: &str,
    mut variable: impl FnMut(&str) -> Reading<R>,
) -> Reading<Node<R>> {
    if source.len() > 65_536 {
        return Err("the variable expression exceeds the size limit".into());
    }
    let mut text = String::with_capacity(source.len());
    let mut references = Vec::new();
    let mut operands = 0;
    let mut at_operand = true;
    let mut rest = source.trim_start();
    while let Some(first) = rest.chars().next() {
        text.push(' ');
        if matches!(first, '+' | '-' | '*' | '/' | '(' | ')') {
            rest = rest[1..].trim_start();
            // Canonical text states no positive sign.
            if first != '+' || !at_operand {
                text.push(first);
                at_operand = first != ')';
            }
            continue;
        }
        at_operand = false;
        operands += 1;
        if operands > super::ROWS {
            return Err("the variable expression exceeds the row limit".into());
        }
        if first == '#' {
            rest = rest[1..].trim_start();
            let name = variable_name(rest).ok_or_else(refused)?;
            rest = rest[name.len()..].trim_start();
            write!(text, "${}", references.len()).map_err(|_| refused())?;
            references.push(variable(name)?);
            continue;
        }
        let mut number = 1.0;
        if first.is_ascii_digit() || first == '.' {
            (number, rest) = split_number(rest)?;
            rest = rest.trim_start();
        } else if !first.is_ascii_alphabetic() {
            return Err(refused());
        }
        text.push_str(&format_number(number).map_err(|_| refused())?);
        if rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            let word = word(rest);
            let (_, _, symbol) = unit(word).ok_or_else(refused)?;
            write!(text, "[{}]", symbol.name()).map_err(|_| refused())?;
            rest = rest[word.len()..].trim_start();
        }
    }
    expr::parse(&text, &references, &[]).map_err(|_| refused())
}

/// The variable `name` in force, whose value the reader has.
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

/// The first unit that the text of `tree` states, or that a variable it reads
/// is displayed in.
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
    let value = edit::evaluate(&tree, &mut |parameter: &&Parameter| {
        Some(edit::Value::Number {
            value: FiniteReal::new(parameter.value?)?,
            quantity: parameter.dimension.quantity(),
        })
    })
    .map_err(|error| match error {
        EvalError::Domain(_) => {
            "the variable expression divides by zero or exceeds the finite range".into()
        }
        EvalError::Type(_) | EvalError::Unbound(_) => refused(),
    })?;
    let value = match value {
        edit::Value::Number { value, quantity } if quantity == dimension.quantity() => value.get(),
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
