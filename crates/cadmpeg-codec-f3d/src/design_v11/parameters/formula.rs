// SPDX-License-Identifier: Apache-2.0
//! Fusion and CADIR share arithmetic precedence. Translate only Fusion
//! lexemes, then let the bounded CADIR parser build the chains and powers.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::parameter_expression_matches;
use cadmpeg_ir::design::expr::{
    format_number, parse, AddOp, BinaryOp, Constant, Expression, ExpressionDialect,
    ExpressionToken, Function, MulOp, Neutral, Node, UnaryOp, WriterExpression,
};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::units::Unit;
use cadmpeg_ir::ids::ProductDefinitionId;

use crate::design::parameters::lex::{function, lex, Kind};
use crate::design::parameters::{design_angle_unit, design_length_unit};
use crate::ids::native_stream;

// resource-cap: MAX_LEXEMES = N
const MAX_LEXEMES: usize = 4096;

fn stream(parameter: &DesignParameter) -> Option<&str> {
    native_stream(parameter.native_ref.as_ref()?.as_str())
}

fn reference(id: &ParameterId) -> ParameterRef {
    ParameterRef {
        target: RefTarget::Parameter(id.clone()),
        through: None,
    }
}

type Key<'a> = (&'a ProductDefinitionId, Option<&'a str>, &'a str);

#[derive(Default)]
pub(crate) struct Vocabulary<'a> {
    names: HashMap<Key<'a>, Option<&'a ParameterId>>,
    records: HashMap<&'a ParameterId, &'a DesignParameter>,
}

impl<'a> Vocabulary<'a> {
    pub(crate) fn new(parameters: impl IntoIterator<Item = &'a DesignParameter>) -> Self {
        let mut vocabulary = Self::default();
        for parameter in parameters {
            if let Some(name) = &parameter.name {
                vocabulary.insert(name.as_str(), parameter);
            }
        }
        vocabulary
    }

    pub(crate) fn insert(&mut self, name: &'a str, parameter: &'a DesignParameter) {
        self.records.insert(&parameter.id, parameter);
        self.names
            .entry((&parameter.scope, stream(parameter), name))
            .and_modify(|id| {
                if *id != Some(&parameter.id) {
                    *id = None;
                }
            })
            .or_insert(Some(&parameter.id));
    }

    pub(crate) fn resolve(
        &self,
        parameter: &DesignParameter,
        name: &str,
    ) -> Option<&'a ParameterId> {
        self.names
            .get(&(&parameter.scope, stream(parameter), name))
            .copied()
            .flatten()
            .filter(|id| **id != parameter.id)
    }

    pub(crate) fn expression(&self, text: &str, parameter: &DesignParameter) -> Expression {
        self.bound(text, parameter, &[])
    }

    pub(super) fn bound(
        &self,
        text: &str,
        parameter: &DesignParameter,
        dependencies: &[ParameterId],
    ) -> Expression {
        let mut placed = HashSet::new();
        let tokens = tokens(text, |word| {
            let id = self.resolve(parameter, word)?;
            placed.insert(id);
            Some(id)
        });
        let mut unplaced = dependencies
            .iter()
            .filter(|id| self.records.contains_key(*id) && placed.insert(*id))
            .map(reference)
            .collect::<Vec<_>>();
        if unplaced.is_empty() {
            if let Some(node) = self.neutral(text, parameter, &tokens) {
                return Expression::Neutral(Neutral(node));
            }
        }
        let tokens = if let [ExpressionToken::Reference(target)] = tokens.as_slice() {
            unplaced.push(target.clone());
            vec![ExpressionToken::Text(text.to_owned())]
        } else {
            tokens
        };
        Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens,
            unplaced,
        }
    }

    fn neutral(
        &self,
        text: &str,
        parameter: &DesignParameter,
        tokens: &[ExpressionToken<ParameterRef>],
    ) -> Option<Node<ParameterRef>> {
        let kind = parameter.kind.as_ref()?;
        if tokens.len() > MAX_LEXEMES || lex(text).take(MAX_LEXEMES + 1).count() > MAX_LEXEMES {
            return None;
        }
        if let [ExpressionToken::Text(_)] = tokens {
            if let Some(node) = super::literal(text, Some(kind)) {
                return Some(node);
            }
        }
        let node = arithmetic(tokens)?;
        parameter_expression_matches(&node, kind, &|reference| {
            let RefTarget::Parameter(id) = &reference.target else {
                return None;
            };
            self.records.get(id)?.kind.as_ref()
        })
        .then_some(node)
    }
}

fn tokens<'a>(
    text: &str,
    mut resolve: impl FnMut(&str) -> Option<&'a ParameterId>,
) -> Vec<ExpressionToken<ParameterRef>> {
    let mut tokens = Vec::new();
    let mut start = 0;
    for (at, word, kind) in lex(text) {
        if kind != Kind::Name {
            continue;
        }
        if let Some(id) = resolve(word) {
            if at > start {
                tokens.push(ExpressionToken::Text(text[start..at].to_owned()));
            }
            tokens.push(ExpressionToken::Reference(reference(id)));
            start = at + word.len();
        }
    }
    if start < text.len() {
        tokens.push(ExpressionToken::Text(text[start..].to_owned()));
    }
    tokens
}

enum Paren {
    Group,
    Call {
        function: Function,
        offset: usize,
        multiple: bool,
    },
}

fn arithmetic(tokens: &[ExpressionToken<ParameterRef>]) -> Option<Node<ParameterRef>> {
    let mut text = String::new();
    let mut refs = Vec::new();
    let mut stack = Vec::new();
    let mut operand = false;
    for token in tokens {
        let part = match token {
            ExpressionToken::Reference(reference) => {
                if operand {
                    text.push('*');
                }
                write!(text, "${}", refs.len()).ok()?;
                refs.push(reference.clone());
                operand = true;
                continue;
            }
            ExpressionToken::Text(part) => part,
        };
        let mut input = lex(part).peekable();
        while let Some((_, word, kind)) = input.next() {
            if operand && (matches!(kind, Kind::Number | Kind::Word) || word == "(") {
                text.push('*');
            }
            match (kind, word) {
                (Kind::Number, _) => {
                    if word.contains(',') && matches!(stack.last(), Some(Paren::Call { .. })) {
                        return None;
                    }
                    let number = word.replace(',', ".").parse::<f64>().ok()?;
                    text.push_str(&format_number(number).ok()?);
                    if let Some((_, unit, Kind::Word)) = input.peek().copied() {
                        if design_length_unit(unit) || design_angle_unit(unit) {
                            write!(text, "[{unit}]").ok()?;
                            input.next();
                        }
                    }
                    operand = true;
                }
                (Kind::Word, "PI" | "pi") => {
                    text.push_str("pi");
                    operand = true;
                }
                (Kind::Word, _) => {
                    let function = function(word)?;
                    if input.next()?.1 != "(" {
                        return None;
                    }
                    stack.push(Paren::Call {
                        function,
                        offset: text.len(),
                        multiple: false,
                    });
                    text.push_str(word);
                    text.push('(');
                    operand = false;
                }
                (Kind::Mark, "(") => {
                    stack.push(Paren::Group);
                    text.push('(');
                    operand = false;
                }
                (Kind::Mark, ")") if operand => {
                    if let Paren::Call {
                        function: Function::Min | Function::Max,
                        offset,
                        multiple: false,
                    } = stack.pop()?
                    {
                        // Fusion's one-argument min and max are identities.
                        text.replace_range(offset..offset + 3, "   ");
                    }
                    text.push(')');
                }
                (Kind::Mark, ",") if operand => {
                    let Paren::Call {
                        function: Function::Min | Function::Max,
                        multiple,
                        ..
                    } = stack.last_mut()?
                    else {
                        return None;
                    };
                    *multiple = true;
                    text.push(',');
                    operand = false;
                }
                (Kind::Mark, "+") if !operand => {}
                (Kind::Mark, "+" | "-" | "/" | "*" | "^") => {
                    text.push_str(word);
                    operand = false;
                }
                _ => return None,
            }
        }
    }
    parse(&text, &refs, &[]).ok()
}

/// Parameter records and configuration cells use the same Fusion grammar.
pub(crate) fn print<'a>(
    expression: &Expression,
    name: &impl Fn(&ParameterId) -> Option<&'a str>,
    literal: fn(f64, &Unit) -> Option<String>,
) -> Option<String> {
    match expression.for_design_writer("f3d") {
        WriterExpression::Neutral(node) => print_node(node, name, literal),
        WriterExpression::Own {
            tokens,
            unplaced: [],
        } => {
            let mut text = String::new();
            for token in tokens {
                match token {
                    ExpressionToken::Text(part) => text.push_str(part),
                    ExpressionToken::Reference(ParameterRef {
                        target: RefTarget::Parameter(id),
                        through: None,
                    }) => text.push_str(name(id)?),
                    ExpressionToken::Reference(_) => return None,
                }
            }
            (!text.trim().is_empty()).then_some(text)
        }
        WriterExpression::Own { .. } | WriterExpression::Opaque => None,
    }
}

fn print_node<'a>(
    node: &Node<ParameterRef>,
    name: &impl Fn(&ParameterId) -> Option<&'a str>,
    literal: fn(f64, &Unit) -> Option<String>,
) -> Option<String> {
    let child = |node| print_node(node, name, literal);
    match node {
        Node::Number { value, unit } => literal(value.get(), unit),
        Node::Constant(Constant::Pi) => Some("PI".into()),
        Node::Reference(ParameterRef {
            target: RefTarget::Parameter(id),
            through: None,
        }) => name(id).map(str::to_owned),
        Node::Unary {
            op: UnaryOp::Negate,
            operand,
        } => Some(format!("-({})", child(operand)?)),
        Node::Binary {
            op: BinaryOp::Power,
            left,
            right,
        } => Some(format!("(({}) ^ ({}))", child(left)?, child(right)?)),
        Node::Sum { first, rest } => {
            let mut text = format!("({}", child(first)?);
            for (op, term) in rest {
                text.push_str(match op {
                    AddOp::Add => " + ",
                    AddOp::Subtract => " - ",
                });
                text.push_str(&child(term)?);
            }
            text.push(')');
            Some(text)
        }
        Node::Product { first, rest } => {
            let mut text = format!("({}", child(first)?);
            for (op, term) in rest {
                text.push_str(match op {
                    MulOp::Multiply => " * ",
                    MulOp::Divide => " / ",
                });
                text.push_str(&child(term)?);
            }
            text.push(')');
            Some(text)
        }
        Node::Call { function: op, args } if function(op.name()).is_some() => {
            let arguments = args.iter().map(child).collect::<Option<Vec<_>>>()?;
            Some(format!("{}({})", op.name(), arguments.join(", ")))
        }
        _ => None,
    }
}
