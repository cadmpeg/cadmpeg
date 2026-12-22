// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::ids::ParameterId;
use serde_json::Value;

use super::history::History;
use super::number;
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
    pub(super) fn expression_dimension(self) -> Self {
        match self {
            Self::Count => Self::Scalar,
            dimension => dimension,
        }
    }
}

pub(crate) struct Evaluated {
    pub value: f64,
    pub expression: String,
    pub dependencies: Vec<ParameterId>,
    pub display_unit: Option<String>,
}

/// The definition of a stored quantity: its text and the variables it reads.
#[derive(Debug, Clone)]
pub(crate) struct Definition {
    pub expression: String,
    pub dependencies: Vec<ParameterId>,
}

/// The definition of the stored quantity `parameter` of `dimension`. An
/// expression the reader evaluates is its rendering. An expression with no
/// variable that the reader does not evaluate is its source text. A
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
                expression: evaluated.expression,
                dependencies: evaluated.dependencies,
            },
            Err(_) => Definition {
                expression: source.to_owned(),
                dependencies: Vec::new(),
            },
        });
    }
    let unit = if matches!(dimension, Dimension::Scalar | Dimension::Count) {
        ""
    } else {
        unit(super::text(parameter, "units")?)
            .filter(|(_, actual, _)| *actual == dimension)
            .ok_or_else(|| Refusal::form("quantity units are not supported yet"))?
            .2
    };
    Ok(Definition {
        expression: format!("{} {unit}", number(parameter, "value")?)
            .trim_end()
            .to_owned(),
        dependencies: Vec::new(),
    })
}

pub(super) fn unit(unit: &str) -> Option<(f64, Dimension, &'static str)> {
    Some(match unit {
        "mm" | "millimeter" => (1.0, Dimension::Length, "mm"),
        "cm" | "centimeter" => (10.0, Dimension::Length, "cm"),
        "m" | "meter" => (1000.0, Dimension::Length, "m"),
        "in" | "inch" => (25.4, Dimension::Length, "in"),
        "ft" | "foot" => (304.8, Dimension::Length, "ft"),
        "rad" | "radian" => (1.0, Dimension::Angle, "rad"),
        "deg" | "degree" => (std::f64::consts::PI / 180.0, Dimension::Angle, "deg"),
        _ => return None,
    })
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

/// The `#var` / `#ns.var` variable names that `source` reads.
pub(super) fn referenced(source: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = source;
    while let Some(at) = rest.find('#') {
        rest = &rest[at + 1..];
        rest = rest.trim_start();
        if let Some((name, after)) = parse_variable_name(rest) {
            if !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
            rest = after;
        }
    }
    names
}

fn parse_variable_name(rest: &str) -> Option<(&str, &str)> {
    let segment = |text: &str| -> Option<usize> {
        let first = text.chars().next()?;
        if !(first.is_ascii_alphabetic() || first == '_') {
            return None;
        }
        text.char_indices()
            .take_while(|(_, c)| c.is_ascii_alphanumeric() || *c == '_')
            .last()
            .map(|(i, c)| i + c.len_utf8())
    };
    let first_len = segment(rest)?;
    let mut total = first_len;
    if let Some(after_dot) = rest[total..].strip_prefix('.') {
        if let Some(second_len) = segment(after_dot) {
            total += 1 + second_len;
        }
    }
    Some((&rest[..total], &rest[total..]))
}

pub(super) fn evaluate(
    source: &str,
    dimension: Dimension,
    history: &History,
) -> Reading<Evaluated> {
    if source.len() > 65_536 {
        return Err("the variable expression exceeds the size limit".into());
    }
    let mut parser = Parser {
        rest: source,
        history,
        dependencies: Vec::new(),
        nodes: 0,
        display_unit: None,
    };
    let (value, actual, expression) = parser.sum(0)?;
    if !parser.rest.trim().is_empty()
        || actual != dimension.expression_dimension()
        || !value.is_finite()
    {
        return Err(Refusal::form("the variable expression has unresolved or mismatched units; this expression is not supported yet"));
    }
    Ok(Evaluated {
        value,
        expression,
        dependencies: parser.dependencies,
        display_unit: parser.display_unit,
    })
}

struct Parser<'a> {
    rest: &'a str,
    history: &'a History,
    dependencies: Vec<ParameterId>,
    nodes: usize,
    display_unit: Option<String>,
}

impl Parser<'_> {
    fn take(&mut self, ch: char) -> bool {
        self.rest = self.rest.trim_start();
        if let Some(rest) = self.rest.strip_prefix(ch) {
            self.rest = rest;
            true
        } else {
            false
        }
    }
    fn sum(&mut self, depth: usize) -> Reading<(f64, Dimension, String)> {
        let (mut a, dim, mut expression) = self.product(depth + 1)?;
        loop {
            let op = if self.take('+') {
                '+'
            } else if self.take('-') {
                '-'
            } else {
                break;
            };
            let (b, other, right) = self.product(depth + 1)?;
            if dim != other {
                return Err(refused());
            }
            a = if op == '+' { a + b } else { a - b };
            if !a.is_finite() {
                return Err("the variable expression exceeds the finite range".into());
            }
            expression = format!("({expression} {op} {right})");
        }
        Ok((a, dim, expression))
    }
    fn product(&mut self, depth: usize) -> Reading<(f64, Dimension, String)> {
        let (mut a, mut dim, mut expression) = self.atom(depth + 1)?;
        loop {
            let op = if self.take('*') {
                '*'
            } else if self.take('/') {
                '/'
            } else {
                break;
            };
            let (b, other, right) = self.atom(depth + 1)?;
            dim = match (op, dim, other) {
                ('*', Dimension::Scalar, d) | ('*' | '/', d, Dimension::Scalar) => d,
                ('/', a, b) if a == b => Dimension::Scalar,
                _ => return Err(refused()),
            };
            a = if op == '*' { a * b } else { a / b };
            if !a.is_finite() {
                return Err(
                    "the variable expression divides by zero or exceeds the finite range".into(),
                );
            }
            expression = format!("({expression} {op} {right})");
        }
        Ok((a, dim, expression))
    }
    fn atom(&mut self, depth: usize) -> Reading<(f64, Dimension, String)> {
        self.nodes += 1;
        if depth > 64 || self.nodes > super::ROWS {
            return Err("the variable expression exceeds the nesting or row limit".into());
        }
        if self.take('+') {
            return self.atom(depth + 1);
        }
        if self.take('-') {
            let (v, d, e) = self.atom(depth + 1)?;
            return Ok((-v, d, format!("(-{e})")));
        }
        if self.take('(') {
            let value = self.sum(depth + 1)?;
            if !self.take(')') {
                return Err(refused());
            }
            return Ok(value);
        }
        if self.take('#') {
            let name = self.variable_name()?;
            if self.history.unresolved.contains(&name) {
                return Err(format!("variable #{name} has an unresolved latest binding").into());
            }
            let mut found = self
                .history
                .variables()
                .filter(|parameter| parameter.name == name);
            let param = found.next().ok_or_else(|| Refusal::form("the variable is not defined before this feature; forward references are not supported yet"))?;
            if found.next().is_some() {
                return Err(Refusal::form("variable reassignment is not supported yet"));
            }
            let value = param.value.ok_or_else(refused)?;
            if self.display_unit.is_none() {
                self.display_unit = History::display_unit(param).map(str::to_owned);
            }
            if !self.dependencies.contains(&param.id) {
                self.dependencies.push(param.id.clone());
            }
            return Ok((
                value,
                param.dimension.expression_dimension(),
                param.name.clone(),
            ));
        }
        self.rest = self.rest.trim_start();
        if self.rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            let word = self.word()?;
            let (factor, dimension, canonical) = unit(&word).ok_or_else(refused)?;
            if self.display_unit.is_none() {
                self.display_unit = Some(canonical.to_owned());
            }
            return Ok((factor, dimension, format!("1 {canonical}")));
        }
        let end = self
            .rest
            .char_indices()
            .take_while(|(_, c)| c.is_ascii_digit() || *c == '.')
            .last()
            .map(|(i, c)| i + c.len_utf8())
            .ok_or_else(refused)?;
        let (digits, rest) = self.rest.split_at(end);
        let mut numeric = digits.to_owned();
        self.rest = rest;
        if self.rest.starts_with(['e', 'E']) {
            let mut chars = self.rest.char_indices();
            chars.next();
            let mut size = 1;
            if let Some((_, sign)) = chars.clone().next().filter(|(_, c)| matches!(c, '+' | '-')) {
                size += sign.len_utf8();
                chars.next();
            }
            let mut count = 0;
            for (i, c) in chars {
                if !c.is_ascii_digit() {
                    break;
                }
                size = i + c.len_utf8();
                count += 1;
            }
            if count == 0 {
                return Err(refused());
            }
            numeric.push_str(self.rest.get(..size).ok_or_else(refused)?);
            self.rest = self.rest.get(size..).ok_or_else(refused)?;
        }
        let value = numeric.parse::<f64>().map_err(|_| refused())?;
        if !value.is_finite() {
            return Err("the variable expression exceeds the finite range".into());
        }
        self.rest = self.rest.trim_start();
        if self
            .rest
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        {
            let unit = self.word()?;
            let (factor, dim, canonical) = self::unit(&unit).ok_or_else(refused)?;
            let value = value * factor;
            if !value.is_finite() {
                return Err("the variable expression exceeds the finite range".into());
            }
            if self.display_unit.is_none() {
                self.display_unit = Some(canonical.to_owned());
            }
            return Ok((value, dim, format!("{numeric} {canonical}")));
        }
        Ok((value, Dimension::Scalar, numeric))
    }
    fn variable_name(&mut self) -> Reading<String> {
        let trimmed = self.rest.trim_start();
        let (name, after) = parse_variable_name(trimmed).ok_or_else(refused)?;
        self.rest = after;
        Ok(name.to_owned())
    }

    fn word(&mut self) -> Reading<String> {
        let first = self.rest.chars().next().ok_or_else(refused)?;
        if !(first.is_ascii_alphabetic() || first == '_') {
            return Err(refused());
        }
        let size = self
            .rest
            .char_indices()
            .take_while(|(_, c)| c.is_ascii_alphanumeric() || *c == '_')
            .last()
            .map(|(i, c)| i + c.len_utf8())
            .ok_or_else(refused)?;
        let word = self.rest.get(..size).ok_or_else(refused)?.to_owned();
        self.rest = self.rest.get(size..).ok_or_else(refused)?;
        Ok(word)
    }
}

#[cfg(test)]
mod tests;
