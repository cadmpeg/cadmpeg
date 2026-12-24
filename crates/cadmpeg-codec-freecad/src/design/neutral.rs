// SPDX-License-Identifier: Apache-2.0
//! The expression of a parameter that a `FreeCAD` formula sets.

use std::collections::BTreeMap;
use std::num::NonZeroI8;
use std::ops::Range;

use cadmpeg_ir::design::edit::parameter_expression_matches;
use cadmpeg_ir::design::expr::{
    self, format_number, format_unit, shortest_decimal, Expression, ExpressionDialect, Node,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};

use super::cell_content::formula::{self, Kind, Path};

/// The unit in which `FreeCAD` stores a quantity.
pub(crate) fn stored_unit(quantity: Quantity) -> Unit {
    let factors = [
        (UnitSymbol::Mm, quantity.length),
        (UnitSymbol::Kg, quantity.mass),
        (UnitSymbol::Deg, quantity.angle),
        (UnitSymbol::S, quantity.time),
    ];
    Unit(
        factors
            .into_iter()
            .filter_map(|(symbol, power)| {
                Some(UnitFactor {
                    symbol,
                    power: NonZeroI8::new(power)?,
                })
            })
            .collect(),
    )
}

/// A number that `FreeCAD` stores in `unit` as a literal in that unit.
pub(crate) fn literal<R>(number: f64, unit: Unit) -> Option<Node<R>> {
    let (factor, _) = unit.canonical()?;
    let number = shortest_decimal(number, number * factor, |number| number * factor);
    Node::literal(number, unit)
}

/// The parameter that a path of a formula names.
pub(crate) struct Operand<R> {
    reference: R,
    /// The kind of the parameter, where the source states one.
    parameter: Option<ValueKind>,
    /// The unit of the number that `FreeCAD` reads, where the parameter holds a
    /// quantity and `FreeCAD` reads a plain number.
    number: Option<Unit>,
}

impl<R> Operand<R> {
    pub(crate) const fn new(reference: R, parameter: Option<ValueKind>) -> Self {
        Self {
            reference,
            parameter,
            number: None,
        }
    }

    /// The operand where `FreeCAD` reads a plain number in `unit` for the
    /// quantity that the parameter holds.
    pub(crate) fn in_unit(self, unit: Unit) -> Self {
        Self {
            number: Some(unit),
            ..self
        }
    }

    /// The operand where the path goes on to the parameter's `Value`, which
    /// only a quantity has.
    pub(crate) fn value(self) -> Option<Self> {
        let unit = match &self.parameter {
            Some(ValueKind::Quantity(Quantity::REAL)) | None => return Some(self),
            Some(ValueKind::Quantity(quantity)) => stored_unit(*quantity),
            Some(_) => return None,
        };
        Some(self.in_unit(unit))
    }

    /// The kind of the value that `FreeCAD` reads.
    pub(crate) fn kind(&self) -> Kind {
        match &self.parameter {
            _ if self.number.is_some() => Kind::Quantity(Quantity::REAL),
            Some(ValueKind::Quantity(quantity)) => Kind::Quantity(*quantity),
            Some(ValueKind::Integer) => Kind::Quantity(Quantity::REAL),
            Some(ValueKind::Boolean) => Kind::Boolean,
            Some(ValueKind::Text) => Kind::Text,
            Some(ValueKind::Native(_)) | None => Kind::Unknown,
        }
    }
}

/// The property that a formula sets.
pub(crate) struct Assigned<'a> {
    pub(crate) kind: &'a ValueKind,
    /// The unit in which `FreeCAD` takes a plain number.
    pub(crate) unit: Unit,
    /// The items of an enumeration.
    pub(crate) options: &'a [&'a str],
}

/// The parameters that the paths of one formula name, each with the byte range
/// of its path, by where the path starts.
pub(crate) struct Operands<R>(BTreeMap<usize, (Range<usize>, Operand<R>)>);

impl<R> Default for Operands<R> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<R: Clone + PartialEq> Operands<R> {
    pub(crate) fn insert(&mut self, span: Range<usize>, operand: Operand<R>) {
        self.0.insert(span.start, (span, operand));
    }

    /// The source text `text` of the formula.
    pub(crate) fn source(self, text: &str) -> Expression<R> {
        let placed = self
            .0
            .into_values()
            .map(|(span, operand)| (span, operand.reference));
        Expression::source(ExpressionDialect::FreeCad, text, placed, [])
    }

    /// The formula `node`, whose result has the kind `kind`, as a neutral tree
    /// of the value that `FreeCAD` gives the property `assigned`, or of the
    /// result where the formula sets no typed property. `None` where a construct
    /// has no neutral form, or where the kinds do not agree.
    pub(crate) fn neutral(
        &self,
        node: &formula::Node<'_>,
        kind: Kind,
        assigned: Option<&Assigned<'_>>,
    ) -> Option<Node<R>> {
        let mut operands = Vec::<&Operand<R>>::new();
        let text = neutral_text(node, &mut |path| {
            let (_, operand) = self.0.get(&path.span.start)?;
            let index = operands
                .iter()
                .position(|known| known.reference == operand.reference)
                .unwrap_or_else(|| {
                    operands.push(operand);
                    operands.len() - 1
                });
            Some(match &operand.number {
                Some(unit) => format!("(${index} / {})", one(unit)),
                None => format!("${index}"),
            })
        })?;
        let (text, kind) = match assigned {
            Some(assigned) => {
                let whole = operands
                    .iter()
                    .all(|operand| operand.parameter == Some(ValueKind::Integer));
                (assigned.fit(text, kind, whole)?, assigned.kind.clone())
            }
            None => (text, kind.stated()?),
        };
        let references = operands
            .iter()
            .map(|operand| operand.reference.clone())
            .collect::<Vec<_>>();
        let tree = expr::parse(&text, &references, &[]).ok()?;
        parameter_expression_matches(&tree, &kind, &|reference| {
            operands
                .iter()
                .find(|operand| operand.reference == *reference)?
                .parameter
                .as_ref()
        })
        .then_some(tree)
    }
}

impl Assigned<'_> {
    /// The neutral text of the value that `FreeCAD` gives the property where its
    /// formula gives `neutral` of kind `kind`. `FreeCAD` takes a plain number in
    /// the property's unit, rounds a number to an integer, reads a number that
    /// it rounds to an integer other than 0 as true, and takes a number as an
    /// index of an enumeration. `whole` states that each operand is an integer.
    fn fit(&self, neutral: String, kind: Kind, whole: bool) -> Option<String> {
        const REAL: Kind = Kind::Quantity(Quantity::REAL);
        let rounded = || {
            if whole && neutral == "$0" {
                neutral.clone()
            } else {
                format!("round({neutral})")
            }
        };
        match (self.kind, kind) {
            (ValueKind::Quantity(to), Kind::Quantity(from)) if *to == from => Some(neutral),
            (ValueKind::Quantity(_), REAL) => Some(format!("({neutral}) * {}", one(&self.unit))),
            (ValueKind::Quantity(Quantity::REAL), Kind::Quantity(from)) => {
                Some(format!("({neutral}) / {}", one(&stored_unit(from))))
            }
            (ValueKind::Integer, REAL) => Some(rounded()),
            (ValueKind::Boolean, Kind::Boolean) | (ValueKind::Text, Kind::Text) => Some(neutral),
            (ValueKind::Boolean, REAL) => Some(format!("{} != 0", rounded())),
            (ValueKind::Text, REAL) => {
                let (last, rest) = self.options.split_last()?;
                let quoted = |option: &str| {
                    let plain = !option.contains(['"', '\\']);
                    plain.then(|| format!("\"{option}\""))
                };
                rest.iter().enumerate().rev().try_fold(
                    quoted(last)?,
                    |otherwise, (index, option)| {
                        Some(format!(
                            "if(trunc({neutral}) == {index}, {}, {otherwise})",
                            quoted(option)?
                        ))
                    },
                )
            }
            _ => None,
        }
    }
}

fn one(unit: &Unit) -> String {
    format!("1[{}]", format_unit(unit))
}

/// The neutral text of a formula of numbers, units, the constants `pi` and
/// `e`, paths whose text `reference` gives, signs, groups, and `+ - * / ^`.
/// Each operation is parenthesized, since the neutral syntax binds `^` tighter
/// than a sign.
fn neutral_text(
    node: &formula::Node<'_>,
    reference: &mut dyn FnMut(&Path) -> Option<String>,
) -> Option<String> {
    use formula::{Node as Formula, Operator};
    Some(match node {
        Formula::Number { text, unit } => {
            let number = format_number(text.replace(',', ".").parse().ok()?).ok()?;
            match unit {
                None => number,
                Some(unit) => format!("{number}[{}]", unit.spelling()?),
            }
        }
        Formula::Constant { name, unit, .. } if matches!(*name, "pi" | "e") => match unit {
            None => (*name).to_owned(),
            Some(unit) => format!("({name} * 1[{}])", unit.spelling()?),
        },
        Formula::Path(path) => reference(path)?,
        Formula::Negate(inner) => format!("(-({}))", neutral_text(inner, reference)?),
        Formula::Plus(inner) | Formula::Group(inner) => {
            format!("({})", neutral_text(inner, reference)?)
        }
        Formula::Binary { op, left, right } => {
            let symbol = match op {
                Operator::Add => "+",
                Operator::Subtract => "-",
                Operator::Multiply => "*",
                Operator::Divide => "/",
                Operator::Power => "^",
                Operator::Remainder | Operator::Equal | Operator::Order => return None,
            };
            let left = neutral_text(left, reference)?;
            let right = match right.as_ref() {
                Formula::Unit(unit) => format!("1[{}]", unit.spelling()?),
                right => neutral_text(right, reference)?,
            };
            format!("({left} {symbol} {right})")
        }
        _ => return None,
    })
}
