// SPDX-License-Identifier: Apache-2.0
//! An equation's expression as a neutral tree (§5.13). A trigonometric call
//! has no tree here: the angular mode that gives its unit is not read.
//!
//! The `SolidWorks` dialect is unit-blind. A bare number, `pi`, or a global
//! variable, that is an operand of `+`, `-` or a comparison beside a
//! quantity, a branch of `iif` beside a quantity, or the whole expression of
//! a quantity parameter, has that quantity: a length in the definition's
//! length unit, an angle in degrees. A global variable and `pi` so used
//! become `$i * 1[u]`. Every other bare number is dimensionless.
//! A non-blind operand's quantity follows from its own operands alone.
//!
//! The manager rounds a count's result to the nearest whole number, ties
//! away from zero: an integer parameter's tree is `round` of the real tree,
//! unless it is one reference to an integer parameter.

use cadmpeg_core::text::number_length;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    BinaryOp, Constant, ExpressionToken, Function, MulOp, Node, UnaryOp,
};
use cadmpeg_ir::design::expr_eval::power_quantity;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use std::collections::HashMap;

use super::Names;
use crate::design_v11::parameters::LITERAL_UNITS;
use crate::equation::{self, Token, Tree};

pub(super) struct Typing<'a> {
    pub(super) parameters: &'a [DesignParameter],
    pub(super) target: Option<&'a ValueKind>,
    pub(super) length_unit: Option<UnitSymbol>,
}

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

fn number(word: &str) -> Option<(f64, Option<UnitSymbol>)> {
    let (number, suffix) = word.split_at(number_length(word.as_bytes())?);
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

    fn is_blind(&self, tree: &Tree<'_, usize>) -> bool {
        match tree {
            Tree::Word(word) => is_pi(word) || matches!(number(word), Some((_, None))),
            Tree::Name(index) => self.is_global(*index),
            Tree::Negate(operand) => self.is_blind(operand),
            Tree::Call(equation::Function::Abs, arguments) => {
                arguments.iter().all(|argument| self.is_blind(argument))
            }
            Tree::Call(equation::Function::Iif, arguments) => {
                arguments.iter().skip(1).all(|value| self.is_blind(value))
            }
            Tree::Sum(first, rest) => {
                self.is_blind(first) && rest.iter().all(|(_, operand)| self.is_blind(operand))
            }
            _ => false,
        }
    }

    fn blind(&self, quantity: Quantity) -> Option<Blind> {
        match quantity {
            Quantity::REAL => Some(Blind::Dimensionless),
            Quantity::LENGTH => Some(Blind::Unit(self.length_unit?)),
            Quantity::ANGLE => Some(Blind::Unit(UnitSymbol::Deg)),
            _ => None,
        }
    }

    /// The blind number `node` with the quantity `place`.
    fn placed(
        &self,
        node: Node<ParameterRef>,
        place: Quantity,
    ) -> Option<(Node<ParameterRef>, Quantity)> {
        Some(match self.blind(place)? {
            Blind::Unit(unit) => (
                Node::mul(node, MulOp::Multiply, Node::literal(1.0, unit.into())?),
                place,
            ),
            Blind::Dimensionless => (node, Quantity::REAL),
        })
    }

    /// `operands` with the one quantity that they share, which is `place`
    /// where all of them are blind.
    fn alike<'t, 'e: 't>(
        &self,
        operands: impl IntoIterator<Item = &'t Tree<'e, usize>>,
        place: Quantity,
    ) -> Option<(Vec<Node<ParameterRef>>, Quantity)> {
        let typed = operands
            .into_iter()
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
        let nodes = typed.into_iter().map(|operand| {
            let (node, quantity) = match operand {
                Ok(typed) => typed,
                Err(blind) => self.node(blind, shared)?,
            };
            (quantity == shared).then_some(node)
        });
        Some((nodes.collect::<Option<_>>()?, shared))
    }

    fn condition(&self, tree: &Tree<'_, usize>) -> Option<Node<ParameterRef>> {
        let Tree::Comparison(operands, operator) = tree else {
            return None;
        };
        let op = match *operator {
            "=" => BinaryOp::Equal,
            "<>" => BinaryOp::NotEqual,
            "<" => BinaryOp::Less,
            "<=" => BinaryOp::LessEqual,
            ">" => BinaryOp::Greater,
            ">=" => BinaryOp::GreaterEqual,
            _ => return None,
        };
        let (operands, _) = self.alike(operands.iter(), Quantity::REAL)?;
        let [left, right] = <[_; 2]>::try_from(operands).ok()?;
        Some(binary(op, left, right))
    }

    fn call(
        &self,
        function: equation::Function,
        arguments: &[Tree<'_, usize>],
        place: Quantity,
    ) -> Option<(Node<ParameterRef>, Quantity)> {
        use equation::Function as Native;
        if let (Native::Iif, [condition, values @ ..]) = (function, arguments) {
            let condition = self.condition(condition)?;
            let (values, quantity) = self.alike(values, place)?;
            let [value, otherwise] = <[_; 2]>::try_from(values).ok()?;
            let mut cases = vec![(condition, value)];
            let otherwise = match otherwise {
                Node::If {
                    cases: rest,
                    otherwise,
                } => {
                    cases.extend(rest);
                    otherwise
                }
                otherwise => Box::new(otherwise),
            };
            return Some((Node::If { cases, otherwise }, quantity));
        }
        let [argument] = arguments else {
            return None;
        };
        let inner = if function == Native::Abs {
            place
        } else {
            Quantity::REAL
        };
        let (argument, quantity) = self.node(argument, inner)?;
        let real = (quantity == Quantity::REAL).then_some(Quantity::REAL);
        let (function, quantity) = match function {
            Native::Abs => (Function::Abs, quantity),
            Native::Exp => (Function::Exp, real?),
            Native::Log => (Function::Ln, real?),
            Native::Int => (Function::Trunc, real?),
            Native::Sgn => (Function::Sign, Quantity::REAL),
            Native::Sqr => {
                let half = Node::<ParameterRef>::literal(0.5, Unit::default())?;
                (Function::Sqrt, power_quantity(quantity, &half)?)
            }
            _ => return None,
        };
        let args = vec![argument];
        Some((Node::Call { function, args }, quantity))
    }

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

    fn node(
        &self,
        tree: &Tree<'_, usize>,
        place: Quantity,
    ) -> Option<(Node<ParameterRef>, Quantity)> {
        match tree {
            Tree::Word(word) if is_pi(word) => self.placed(Node::Constant(Constant::Pi), place),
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
                    return self.placed(reference, place);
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
                let (nodes, shared) = self.alike(operands, place)?;
                let mut nodes = nodes.into_iter();
                let mut sum = nodes.next()?;
                for ((operator, _), right) in rest.iter().zip(nodes) {
                    sum = Node::add(sum, *operator, right);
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
            Tree::Power(operands) => {
                let (base, quantity) = self.node(&operands[0], Quantity::REAL)?;
                let (exponent, dimensionless) = self.node(&operands[1], Quantity::REAL)?;
                if dimensionless != Quantity::REAL {
                    return None;
                }
                let quantity = power_quantity(quantity, &exponent)?;
                Some((binary(BinaryOp::Power, base, exponent), quantity))
            }
            Tree::Call(function, arguments) => self.call(*function, arguments, place),
            Tree::Display(_) | Tree::Comparison(..) => None,
        }
    }
}

fn is_pi(word: &str) -> bool {
    word.eq_ignore_ascii_case("pi")
}

fn binary(op: BinaryOp, left: Node<ParameterRef>, right: Node<ParameterRef>) -> Node<ParameterRef> {
    Node::Binary {
        op,
        left: Box::new(left),
        right: Box::new(right),
    }
}

fn kind_quantity(kind: &ValueKind) -> Option<Quantity> {
    match kind {
        ValueKind::Quantity(quantity) => Some(*quantity),
        ValueKind::Integer => Some(Quantity::REAL),
        ValueKind::Boolean | ValueKind::Text | ValueKind::Native(_) => None,
    }
}
