// SPDX-License-Identifier: Apache-2.0
//! An equation's expression as a neutral tree (§5.13): numbers with or
//! without a unit, quoted names, `+ - * /`, unary minus, and parentheses.
//! Any other construct has no tree here.
//!
//! The `SolidWorks` dialect is unit-blind. A bare number, or a global
//! variable, that is an operand of `+` or `-` beside a quantity, or that is
//! the whole expression of a quantity parameter, has that quantity: a length
//! in the definition's length unit, an angle in degrees. A global variable so
//! used becomes `$i * 1[u]`. Every other bare number is dimensionless.
//! A non-blind operand's quantity follows from its own operands alone.
//!
//! The manager rounds a count's result to the nearest whole number, ties
//! away from zero: an integer parameter's tree is `round` of the real tree,
//! unless it is one reference to an integer parameter.

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{ExpressionToken, Function, MulOp, Node, UnaryOp};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use std::collections::HashMap;

use super::Names;
use crate::design_v11::parameters::LITERAL_UNITS;
use crate::equation::{self, Token, Tree};

/// What a tree is typed against.
pub(super) struct Typing<'a> {
    pub(super) parameters: &'a [DesignParameter],
    /// The kind of the parameter the expression defines.
    pub(super) target: Option<&'a ValueKind>,
    pub(super) length_unit: Option<UnitSymbol>,
}

/// The neutral tree of `expression`, where every construct translates and the
/// tree's quantity is the target's: dimensionless, rounded at the root, for
/// an integer target.
pub(super) fn tree(
    expression: &str,
    names: &Names,
    typing: &Typing<'_>,
) -> Option<Node<ParameterRef>> {
    let tokens =
        equation::tokens(expression).map(|token| token?.1.resolved(|name| names.resolve(&name)));
    typing.tree(&equation::parse(tokens)?)
}

pub(super) fn source_tree(
    source: &[ExpressionToken<ParameterRef>],
    typing: &Typing<'_>,
    by_id: &HashMap<&ParameterId, usize>,
) -> Option<Node<ParameterRef>> {
    let mut tokens = Vec::new();
    for token in source {
        match token {
            ExpressionToken::Text(text) => {
                tokens.extend(equation::tokens(text).map(|token| token?.1.resolved(|_| None)));
            }
            ExpressionToken::Reference(ParameterRef {
                target: RefTarget::Parameter(id),
                through: None,
            }) => tokens.push(Some(Token::Name(*by_id.get(id)?))),
            ExpressionToken::Reference(_) => return None,
        }
    }
    typing.tree(&equation::parse(tokens)?)
}

/// The tree, quantity, and canonical value of an expression that is one
/// number, negated or not, with or without a unit: a bare number is
/// dimensionless.
pub(super) fn literal(expression: &str) -> Option<(Node<ParameterRef>, Quantity, f64)> {
    let tokens = equation::tokens(expression).map(|token| Some(token?.1));
    let (word, sign) = match equation::parse(tokens)? {
        Tree::Word(word) => (word, 1.0),
        Tree::Negate(operand) => match *operand {
            Tree::Word(word) => (word, -1.0),
            _ => return None,
        },
        _ => return None,
    };
    let (value, unit) = number(word)?;
    let unit = unit.map(Unit::from).unwrap_or_default();
    let (scale, quantity) = unit.canonical()?;
    let signed = sign * value;
    Some((Node::literal(signed, unit)?, quantity, signed * scale))
}

/// The number that `word` is, with the unit its suffix names.
fn number(word: &str) -> Option<(f64, Option<UnitSymbol>)> {
    let bytes = word.as_bytes();
    let mut end = bytes
        .iter()
        .position(|byte| !(byte.is_ascii_digit() || *byte == b'.'))
        .unwrap_or(bytes.len());
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let digits = bytes[end + 1 + sign..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if digits > 0 {
            end += 1 + sign + digits;
        }
    }
    let (number, suffix) = word.split_at(end);
    let value = number
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())?;
    if suffix.is_empty() {
        return Some((value, None));
    }
    let (_, unit) = LITERAL_UNITS.iter().find(|(name, _)| *name == suffix)?;
    Some((value, Some(*unit)))
}

/// How a unit-blind number reads at its place.
#[derive(Debug, Clone, Copy)]
enum Blind {
    Dimensionless,
    Unit(UnitSymbol),
}

impl Typing<'_> {
    fn is_global(&self, index: usize) -> bool {
        let parameter = &self.parameters[index];
        parameter.owner.is_none() && parameter.kind == Some(ValueKind::Quantity(Quantity::REAL))
    }

    /// Whether `tree` is unit-blind: a bare number, a global variable, or a
    /// negation or sum of such.
    fn is_blind(&self, tree: &Tree<'_, usize>) -> bool {
        match tree {
            Tree::Word(word) => matches!(number(word), Some((_, None))),
            Tree::Name(index) => self.is_global(*index),
            Tree::Negate(operand) => self.is_blind(operand),
            Tree::Sum(first, rest) => {
                self.is_blind(first) && rest.iter().all(|(_, operand)| self.is_blind(operand))
            }
            _ => false,
        }
    }

    /// How a unit-blind number reads as a `quantity`.
    fn blind(&self, quantity: Quantity) -> Option<Blind> {
        match quantity {
            Quantity::REAL => Some(Blind::Dimensionless),
            Quantity::LENGTH => Some(Blind::Unit(self.length_unit?)),
            Quantity::ANGLE => Some(Blind::Unit(UnitSymbol::Deg)),
            _ => None,
        }
    }

    /// The neutral tree of `tree` as the expression of the target.
    fn tree(&self, tree: &Tree<'_, usize>) -> Option<Node<ParameterRef>> {
        let quantity = kind_quantity(self.target?)?;
        let (node, found) = self.node(tree, quantity)?;
        if found != quantity {
            return None;
        }
        let integer_reference = matches!(
            tree,
            Tree::Name(index) if self.parameters[*index].kind == Some(ValueKind::Integer)
        );
        Some(match self.target {
            Some(ValueKind::Integer) if !integer_reference => Node::Call {
                function: Function::Round,
                args: vec![node],
            },
            _ => node,
        })
    }

    /// The neutral tree of `tree` and its quantity. A unit-blind `tree` has
    /// the quantity `place`.
    fn node(
        &self,
        tree: &Tree<'_, usize>,
        place: Quantity,
    ) -> Option<(Node<ParameterRef>, Quantity)> {
        match tree {
            Tree::Word(word) => match number(word)? {
                (value, Some(unit)) => {
                    let (_, quantity) = unit.canonical();
                    Some((Node::literal(value, unit.into())?, quantity))
                }
                (value, None) => {
                    let unit = match self.blind(place)? {
                        Blind::Dimensionless => Unit::default(),
                        Blind::Unit(unit) => unit.into(),
                    };
                    Some((Node::literal(value, unit)?, place))
                }
            },
            Tree::Name(index) => {
                let parameter = &self.parameters[*index];
                let reference = Node::Reference(ParameterRef {
                    target: RefTarget::Parameter(parameter.id.clone()),
                    through: None,
                });
                if self.is_global(*index) {
                    return Some(match self.blind(place)? {
                        Blind::Unit(unit) => (
                            Node::mul(reference, MulOp::Multiply, Node::literal(1.0, unit.into())?),
                            place,
                        ),
                        Blind::Dimensionless => (reference, Quantity::REAL),
                    });
                }
                Some((reference, kind_quantity(parameter.kind.as_ref()?)?))
            }
            Tree::Negate(operand) => {
                let (node, quantity) = self.node(operand, place)?;
                Some((
                    Node::Unary {
                        op: UnaryOp::Negate,
                        operand: Box::new(node),
                    },
                    quantity,
                ))
            }
            Tree::Sum(first, rest) => {
                let operands =
                    std::iter::once(&**first).chain(rest.iter().map(|(_, operand)| operand));
                let typed = operands
                    .map(|operand| {
                        if self.is_blind(operand) {
                            Some(Err(operand))
                        } else {
                            self.node(operand, Quantity::REAL).map(Ok)
                        }
                    })
                    .collect::<Option<Vec<_>>>()?;
                let shared = typed
                    .iter()
                    .flatten()
                    .next()
                    .map_or(place, |(_, quantity)| *quantity);
                let mut nodes = typed.into_iter().map(|operand| {
                    let (node, quantity) = match operand {
                        Ok(typed) => typed,
                        Err(blind) => self.node(blind, shared)?,
                    };
                    (quantity == shared).then_some(node)
                });
                let mut sum = nodes.next()??;
                for ((operator, _), right) in rest.iter().zip(nodes) {
                    sum = Node::add(sum, *operator, right?);
                }
                Some((sum, shared))
            }
            Tree::Product(first, rest) => {
                let (mut product, mut quantity) = self.node(first, Quantity::REAL)?;
                for (operator, operand) in rest {
                    let (operand, found) = self.node(operand, Quantity::REAL)?;
                    let sign = match operator {
                        MulOp::Multiply => 1,
                        MulOp::Divide => -1,
                    };
                    quantity = quantity.combined(found, sign)?;
                    product = Node::mul(product, *operator, operand);
                }
                Some((product, quantity))
            }
            Tree::Display(_) | Tree::Power(_) | Tree::Comparison(..) | Tree::Call(..) => None,
        }
    }
}

/// The quantity of a parameter's value in an expression: its quantity, or
/// dimensionless for an integer.
fn kind_quantity(kind: &ValueKind) -> Option<Quantity> {
    match kind {
        ValueKind::Quantity(quantity) => Some(*quantity),
        ValueKind::Integer => Some(Quantity::REAL),
        ValueKind::Boolean | ValueKind::Text | ValueKind::Native(_) => None,
    }
}
