// SPDX-License-Identifier: Apache-2.0
//! Parameter expressions: `2 * width + 5 mm`, `angle / 2`, `atan2(h; w)`.
//!
//! A value carries its dimension: unitless, a length (millimetres), or an
//! angle (radians). A unitless operand of `+` or `-` takes the other
//! operand's unit, in millimetres or degrees; a unitless final result takes
//! the expected unit. Trigonometric functions read a unitless argument as
//! degrees. A parameter's value is its own expression, evaluated in its
//! unit; a reference cycle has no value.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::f64::consts::PI;

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{AddOp, BinaryOp, Constant, Function, MulOp, Node, UnaryOp};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::scalar::NonNegativeReal;

use super::make;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Unitless,
    Length,
    Angle,
}

const DEGREE: f64 = UnitSymbol::Deg.canonical().0;
// resource-cap: MAX_DEPTH = 2
const MAX_DEPTH: usize = 64;
// resource-cap: MAX_REFERENCES = 2
const MAX_REFERENCES: usize = 64;

const FUNCTION_NAMES: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "sqrt", "abs", "sign", "floor", "ceil",
    "round", "trunc", "min", "max", "hypot", "pow", "mod", "exp", "ln", "log", "log10", "sinh",
    "cosh", "tanh", "asinh", "acosh", "atanh",
];

pub(super) fn is_reserved_name(name: &str) -> bool {
    matches!(name, "pi" | "PI" | "mil") || symbol(name).is_some() || FUNCTION_NAMES.contains(&name)
}

pub(super) fn symbol(name: &str) -> Option<UnitSymbol> {
    Some(match name {
        "mm" => UnitSymbol::Mm,
        "cm" => UnitSymbol::Cm,
        "m" => UnitSymbol::M,
        "um" | "µm" => UnitSymbol::Um,
        "in" | "inch" => UnitSymbol::In,
        "ft" => UnitSymbol::Ft,
        "yd" => UnitSymbol::Yd,
        "km" => UnitSymbol::Km,
        "nm" => UnitSymbol::Nm,
        "deg" => UnitSymbol::Deg,
        "rad" => UnitSymbol::Rad,
        _ => return None,
    })
}

pub(super) fn unit(name: &str) -> Option<(Kind, f64)> {
    if name == "mil" {
        return Some((
            Kind::Length,
            cadmpeg_ir::design::units::UnitSymbol::In.canonical().0 / 1_000.0,
        ));
    }
    let (size, quantity) = symbol(name)?.canonical();
    match quantity {
        Quantity::LENGTH => Some((Kind::Length, size)),
        Quantity::ANGLE => Some((Kind::Angle, size)),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
struct Value {
    v: f64,
    kind: Kind,
}

impl Value {
    const fn num(v: f64) -> Self {
        Self {
            v,
            kind: Kind::Unitless,
        }
    }

    fn as_kind(self, kind: Kind) -> f64 {
        match (self.kind, kind) {
            (Kind::Unitless, Kind::Angle) => self.v * DEGREE,
            _ => self.v,
        }
    }
}

struct Parsed {
    value: Value,
    node: Option<Box<Node<ParameterRef>>>,
}

impl Parsed {
    fn in_kind(self, kind: Kind) -> Option<Node<ParameterRef>> {
        let node = *self.node?;
        if self.value.kind == kind {
            return Some(node);
        }
        let symbol = match (self.value.kind, kind) {
            (Kind::Unitless, Kind::Length) => UnitSymbol::Mm,
            (Kind::Unitless, Kind::Angle) => UnitSymbol::Deg,
            _ => return None,
        };
        with_unit(node, symbol)
    }

    fn sum(self, op: char, right: Self) -> Option<Self> {
        let (a, b, kind) = combine(self.value, right.value)?;
        let (v, op) = if op == '+' {
            (a + b, AddOp::Add)
        } else {
            (a - b, AddOp::Subtract)
        };
        let node = self
            .in_kind(kind)
            .zip(right.in_kind(kind))
            .map(|(a, b)| Box::new(Node::add(a, op, b)));
        Some(Self {
            value: Value { v, kind },
            node,
        })
    }

    fn product(self, op: char, right: Self) -> Self {
        let a = self.value;
        let b = right.value;
        let (v, operator) = if op == '*' {
            (a.v * b.v, MulOp::Multiply)
        } else {
            (a.v / b.v, MulOp::Divide)
        };
        let kind = match (a.kind, b.kind, op) {
            (kind, Kind::Unitless, _) | (Kind::Unitless, kind, '*') => kind,
            (left, right, '/') if left == right => Kind::Unitless,
            // SolidCraft keeps the left dimension instead of composing powers.
            _ => {
                return Self {
                    value: Value { v, kind: a.kind },
                    node: None,
                }
            }
        };
        let node = self
            .node
            .zip(right.node)
            .map(|(a, b)| Box::new(Node::mul(*a, operator, *b)));
        Self {
            value: Value { v, kind },
            node,
        }
    }
}

fn with_unit(mut node: Node<ParameterRef>, symbol: UnitSymbol) -> Option<Node<ParameterRef>> {
    let unit = Unit::from(symbol);
    if let Node::Number { unit: literal, .. } = &mut node {
        *literal = unit;
        return Some(node);
    }
    Some(Node::mul(
        node,
        MulOp::Multiply,
        Node::Number {
            value: NonNegativeReal::new(1.0)?,
            unit,
        },
    ))
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Name(String),
    Operator(char),
    Open,
    Close,
    Separator,
}

pub(super) fn expression_text(text: &str) -> &str {
    let trimmed = text.trim_start();
    if let Some(formula) = trimmed.strip_prefix('=') {
        return formula;
    }
    if let Some((name, rhs)) = text.split_once('=') {
        let name = name.trim();
        let name = name.strip_prefix('#').unwrap_or(name);
        let mut chars = name.chars();
        let named = chars
            .next()
            .is_some_and(|first| first.is_alphabetic() || first == '_')
            && chars.all(|c| c.is_alphanumeric() || c == '_');
        if named && !rhs.trim_start().starts_with('=') {
            return rhs;
        }
    }
    text
}

fn tokens(text: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = expression_text(text).chars().collect();
    let mut out = Vec::new();
    let mut depth = 0_usize;
    let mut at = 0_usize;
    while let Some(&c) = chars.get(at) {
        if c.is_whitespace() {
            at = at.checked_add(1)?;
        } else if c.is_ascii_digit()
            || (c == '.'
                && at
                    .checked_add(1)
                    .and_then(|next| chars.get(next))
                    .is_some_and(char::is_ascii_digit))
        {
            let start = at;
            while chars
                .get(at)
                .is_some_and(|c| c.is_ascii_digit() || *c == '.')
                || (chars.get(at) == Some(&',')
                    && depth == 0
                    && at
                        .checked_add(1)
                        .and_then(|next| chars.get(next))
                        .is_some_and(char::is_ascii_digit))
            {
                at = at.checked_add(1)?;
            }
            if matches!(chars.get(at), Some('e' | 'E'))
                && at
                    .checked_add(1)
                    .and_then(|next| chars.get(next))
                    .is_some_and(|c| c.is_ascii_digit() || *c == '-' || *c == '+')
            {
                at = at.checked_add(2)?;
                while chars.get(at).is_some_and(char::is_ascii_digit) {
                    at = at.checked_add(1)?;
                }
            }
            let literal: String = chars.get(start..at)?.iter().collect();
            out.push(Token::Number(literal.replace(',', ".").parse().ok()?));
        } else if c.is_alphabetic() || c == '_' {
            let start = at;
            while chars
                .get(at)
                .is_some_and(|c| c.is_alphanumeric() || *c == '_')
            {
                at = at.checked_add(1)?;
            }
            out.push(Token::Name(chars.get(start..at)?.iter().collect()));
        } else {
            at = at.checked_add(1)?;
            out.push(match c {
                '°' => Token::Name("deg".to_owned()),
                '"' | '″' => Token::Name("in".to_owned()),
                '\'' | '′' => Token::Name("ft".to_owned()),
                '+' | '-' | '*' | '/' | '^' | '%' => Token::Operator(c),
                '×' | '·' => Token::Operator('*'),
                '÷' => Token::Operator('/'),
                '−' => Token::Operator('-'),
                '(' => {
                    depth = depth.checked_add(1)?;
                    Token::Open
                }
                ')' => {
                    depth = depth.checked_sub(1)?;
                    Token::Close
                }
                ';' | ',' => Token::Separator,
                _ => return None,
            });
        }
    }
    Some(out)
}

#[derive(Debug, Clone)]
pub(super) struct Parameter {
    pub(super) expression: String,
    pub(super) kind: Kind,
    pub(super) scale: f64,
    unit: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct Scope {
    parameters: BTreeMap<String, Parameter>,
    feature: RefCell<String>,
    values: RefCell<BTreeMap<String, Known>>,
    /// The parameters that the compound expressions of one feature need.
    formulas: RefCell<BTreeMap<ParameterId, Formula>>,
    rounded_counts: Cell<usize>,
    unit_param_assumed: Cell<bool>,
    power_sign_assumed: Cell<bool>,
}

/// The key of a feature, with the parameters that it needs.
pub(super) type Owned = (String, BTreeMap<ParameterId, Formula>);

/// A parameter that the document does not store: a compound expression of a
/// feature, to which its dimensions bind.
#[derive(Debug)]
pub(super) struct Formula {
    pub(super) text: String,
    pub(super) kind: Kind,
    pub(super) value: f64,
    pub(super) node: Option<Node<ParameterRef>>,
    /// Whether the dimensions that bind it are counts.
    pub(super) count: bool,
}

impl Formula {
    /// The name that no other parameter of the feature has.
    pub(super) fn name(&self) -> String {
        let kind = match (self.count, self.kind) {
            (true, _) => "count",
            (_, Kind::Unitless) => "number",
            (_, Kind::Length) => "length",
            (_, Kind::Angle) => "angle",
        };
        format!("{kind} {}", self.text)
    }
}

#[derive(Debug, Clone, Copy)]
struct Known {
    value: Value,
    chain: usize,
}

impl Scope {
    pub(super) fn of(params: &[serde_json::Value]) -> Self {
        let mut parameters = BTreeMap::new();
        for record in params {
            let (Some(name), Some(expression)) = (
                record.get("name").and_then(serde_json::Value::as_str),
                record.get("expr").and_then(serde_json::Value::as_str),
            ) else {
                continue;
            };
            let declared = record
                .get("unit")
                .and_then(serde_json::Value::as_str)
                .filter(|name| !name.is_empty());
            let (kind, scale) = declared.and_then(unit).unwrap_or((Kind::Unitless, 1.0));
            parameters.insert(
                name.to_owned(),
                Parameter {
                    expression: expression.to_owned(),
                    kind,
                    scale,
                    unit: declared.map(str::to_owned),
                },
            );
        }
        Self {
            parameters,
            feature: RefCell::default(),
            values: RefCell::default(),
            formulas: RefCell::default(),
            rounded_counts: Cell::default(),
            unit_param_assumed: Cell::default(),
            power_sign_assumed: Cell::default(),
        }
    }

    pub(super) fn note_rounded_count(&self) {
        if let Some(next) = self.rounded_counts.get().checked_add(1) {
            self.rounded_counts.set(next);
        }
    }

    pub(super) fn take_assumptions(&self) -> (usize, bool, bool) {
        (
            self.rounded_counts.take(),
            self.unit_param_assumed.take(),
            self.power_sign_assumed.take(),
        )
    }

    fn unit_if_not_param(&self, name: &str) -> Option<(Kind, f64)> {
        let found = unit(name)?;
        if self.parameters.contains_key(name) {
            self.unit_param_assumed.set(true);
            return None;
        }
        Some(found)
    }

    pub(super) fn eval(&self, text: &str, kind: Kind) -> Option<f64> {
        let value = self.parse(text, 0, false)?.0.value;
        let result = value.as_kind(kind);
        result.is_finite().then_some(result)
    }

    pub(super) fn eval_json(&self, value: &serde_json::Value, kind: Kind) -> Option<f64> {
        match value {
            serde_json::Value::Number(number) => {
                number.as_f64().map(|v| Value::num(v).as_kind(kind))
            }
            serde_json::Value::String(text) => self.eval(text, kind),
            _ => None,
        }
    }

    /// The value of `text` in `kind` and its formula. `None` where the value
    /// is of another kind or is not finite.
    pub(super) fn formula(&self, text: &str, kind: Kind) -> Option<Formula> {
        let parsed = self.parse(text, 0, true)?.0;
        let value = parsed.value.as_kind(kind);
        ([Kind::Unitless, kind].contains(&parsed.value.kind) && value.is_finite()).then(|| {
            Formula {
                text: text.to_owned(),
                kind,
                value,
                node: parsed.in_kind(kind),
                count: false,
            }
        })
    }

    /// The parameter that holds `formula` for the feature that is read.
    pub(super) fn mint(&self, formula: Formula) -> ParameterId {
        let id = make::parameter_id(&format!("{}:{}", self.feature.borrow(), formula.name()));
        self.formulas.borrow_mut().insert(id.clone(), formula);
        id
    }

    /// Starts the feature whose key is `feature`.
    pub(super) fn enter(&self, feature: String) {
        self.feature.replace(feature);
    }

    /// The parameters that the feature that is read needs.
    pub(super) fn take_formulas(&self) -> BTreeMap<ParameterId, Formula> {
        self.formulas.take()
    }

    /// The expression `text` where it states a value of `kind` in terms that
    /// are neutral.
    pub(super) fn neutral(&self, text: &str, kind: Kind) -> Option<Node<ParameterRef>> {
        self.parse(text, 0, true)?.0.in_kind(kind)
    }

    pub(super) fn knows(&self, name: &str) -> bool {
        self.parameters.contains_key(name)
    }

    pub(super) fn parameter_value(&self, name: &str) -> Option<(f64, Kind)> {
        let kind = self.parameters.get(name)?.kind;
        let value = self.reference(name, 0)?.value.as_kind(kind);
        value.is_finite().then_some((value, kind))
    }

    pub(super) fn definition(&self, name: &str) -> Option<(f64, Kind, Option<Node<ParameterRef>>)> {
        let kind = self.parameters.get(name)?.kind;
        let (parsed, _) = self.parameter(name, 0, true)?;
        let value = parsed.value.as_kind(kind);
        value
            .is_finite()
            .then(|| (value, kind, parsed.node.map(|node| *node)))
    }

    pub(super) fn references(&self, text: &str) -> Vec<String> {
        let tokens = tokens(text).unwrap_or_default();
        let mut names: Vec<String> = Vec::new();
        for (at, token) in tokens.iter().enumerate() {
            if let Token::Name(name) = token {
                if self.parameters.contains_key(name)
                    && at.checked_add(1).and_then(|next| tokens.get(next)) != Some(&Token::Open)
                    && !names.contains(name)
                {
                    names.push(name.clone());
                }
            }
        }
        names
    }

    fn reference(&self, name: &str, references: usize) -> Option<Known> {
        let known = self.values.borrow().get(name).copied();
        if let Some(known) = known {
            return references
                .checked_add(known.chain)
                .is_some_and(|total| total <= MAX_REFERENCES)
                .then_some(known);
        }
        let (parsed, chain) = self.parameter(name, references, false)?;
        let known = Known {
            value: parsed.value,
            chain,
        };
        self.values.borrow_mut().insert(name.to_owned(), known);
        Some(known)
    }

    fn parse(&self, text: &str, references: usize, project: bool) -> Option<(Parsed, usize)> {
        let tokens = tokens(text)?;
        let mut parser = Parser {
            scope: self,
            tokens: &tokens,
            at: 0,
            references,
            chain: 0,
            project,
        };
        let value = parser.sum(0)?;
        (parser.at == tokens.len()).then_some((value, parser.chain))
    }

    fn parameter(&self, name: &str, references: usize, project: bool) -> Option<(Parsed, usize)> {
        if references >= MAX_REFERENCES {
            return None;
        }
        let parameter = self.parameters.get(name)?;
        let next_refs = references.checked_add(1)?;
        let (mut parsed, chain) = self.parse(&parameter.expression, next_refs, project)?;
        if parsed.value.kind == Kind::Unitless && parameter.kind != Kind::Unitless {
            parsed.value.v *= parameter.scale;
            parsed.value.kind = parameter.kind;
            parsed.node = parsed.node.and_then(|node| {
                if matches!(*node, Node::Reference(_)) {
                    return None;
                }
                with_unit(*node, symbol(parameter.unit.as_deref()?)?).map(Box::new)
            });
        }
        if !parameter.matches(parsed.value.kind) {
            parsed.node = None;
        }
        Some((parsed, chain.checked_add(1)?))
    }
}

impl Parameter {
    fn matches(&self, kind: Kind) -> bool {
        self.kind == kind
            && self
                .unit
                .as_deref()
                .is_none_or(|name| symbol(name).is_some())
    }
}

struct Parser<'p> {
    scope: &'p Scope,
    tokens: &'p [Token],
    at: usize,
    references: usize,
    chain: usize,
    project: bool,
}

fn combine(a: Value, b: Value) -> Option<(f64, f64, Kind)> {
    Some(match (a.kind, b.kind) {
        (Kind::Unitless, other) => (a.as_kind(other), b.v, other),
        (kind, Kind::Unitless) => (a.v, b.as_kind(kind), kind),
        (left, right) if left == right => (a.v, b.v, left),
        _ => return None,
    })
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn sum(&mut self, depth: usize) -> Option<Parsed> {
        if depth > MAX_DEPTH {
            return None;
        }
        let next_depth = depth.checked_add(1)?;
        let mut left = self.product(next_depth)?;
        while let Some(Token::Operator(op @ ('+' | '-'))) = self.peek().cloned() {
            self.at = self.at.checked_add(1)?;
            left = left.sum(op, self.product(next_depth)?)?;
        }
        Some(left)
    }

    fn product(&mut self, depth: usize) -> Option<Parsed> {
        let next_depth = depth.checked_add(1)?;
        let mut left = self.power(next_depth)?;
        loop {
            let op = match self.peek() {
                Some(Token::Operator(op @ ('*' | '/' | '%'))) => {
                    let op = *op;
                    self.at = self.at.checked_add(1)?;
                    op
                }
                Some(Token::Name(_) | Token::Number(_) | Token::Open) => '*',
                _ => break,
            };
            let right = self.power(next_depth)?;
            if op == '%' {
                let (a, b, kind) = combine(left.value, right.value)?;
                left = Parsed {
                    value: Value { v: a % b, kind },
                    node: None,
                };
                continue;
            }
            left = left.product(op, right);
        }
        Some(left)
    }

    fn power(&mut self, depth: usize) -> Option<Parsed> {
        let next_depth = depth.checked_add(1)?;
        let starts_with_minus = self.peek() == Some(&Token::Operator('-'));
        let base = self.unary(next_depth)?;
        if self.peek() == Some(&Token::Operator('^')) {
            if starts_with_minus {
                self.scope.power_sign_assumed.set(true);
            }
            self.at = self.at.checked_add(1)?;
            let exponent = self.power(next_depth)?;
            let value = Value {
                v: base.value.v.powf(exponent.value.v),
                kind: base.value.kind,
            };
            let node = base
                .in_kind(Kind::Unitless)
                .zip(exponent.in_kind(Kind::Unitless))
                .map(|(a, b)| Box::new(Node::binary(BinaryOp::Power, a, b)));
            return Some(Parsed { value, node });
        }
        Some(base)
    }

    fn unary(&mut self, depth: usize) -> Option<Parsed> {
        if depth > MAX_DEPTH {
            return None;
        }
        let next_depth = depth.checked_add(1)?;
        match self.peek() {
            Some(Token::Operator('-')) => {
                self.at = self.at.checked_add(1)?;
                let mut parsed = self.unary(next_depth)?;
                parsed.value.v = -parsed.value.v;
                parsed.node = parsed.node.map(|operand| {
                    Box::new(Node::Unary {
                        op: UnaryOp::Negate,
                        operand,
                    })
                });
                Some(parsed)
            }
            Some(Token::Operator('+')) => {
                self.at = self.at.checked_add(1)?;
                self.unary(next_depth)
            }
            _ => self.postfix(next_depth),
        }
    }

    fn postfix(&mut self, depth: usize) -> Option<Parsed> {
        let next_depth = depth.checked_add(1)?;
        let mut parsed = self.primary(next_depth)?;
        while let Some(Token::Name(name)) = self.peek() {
            if parsed.value.kind != Kind::Unitless {
                break;
            }
            let Some((kind, size)) = self.scope.unit_if_not_param(name) else {
                break;
            };
            parsed.node = parsed
                .node
                .and_then(|node| with_unit(*node, symbol(name)?).map(Box::new));
            self.at = self.at.checked_add(1)?;
            parsed.value = Value {
                v: parsed.value.v * size,
                kind,
            };
        }
        Some(parsed)
    }

    fn primary(&mut self, depth: usize) -> Option<Parsed> {
        match self.peek()?.clone() {
            Token::Number(v) => {
                self.at = self.at.checked_add(1)?;
                Some(Parsed {
                    value: Value::num(v),
                    node: NonNegativeReal::new(v)
                        .filter(|_| self.project)
                        .map(|value| {
                            Box::new(Node::Number {
                                value,
                                unit: Unit::default(),
                            })
                        }),
                })
            }
            Token::Open => {
                self.at = self.at.checked_add(1)?;
                let value = self.sum(depth.checked_add(1)?)?;
                if self.peek() != Some(&Token::Close) {
                    return None;
                }
                self.at = self.at.checked_add(1)?;
                Some(value)
            }
            Token::Name(name) => {
                self.at = self.at.checked_add(1)?;
                if self.peek() == Some(&Token::Open) {
                    self.at = self.at.checked_add(1)?;
                    let mut arguments = Vec::new();
                    if self.peek() != Some(&Token::Close) {
                        let next_depth = depth.checked_add(1)?;
                        loop {
                            arguments.push(self.sum(next_depth)?);
                            match self.peek()? {
                                Token::Separator => self.at = self.at.checked_add(1)?,
                                Token::Close => break,
                                _ => return None,
                            }
                        }
                    }
                    self.at = self.at.checked_add(1)?;
                    let values: Vec<_> = arguments.iter().map(|arg| arg.value).collect();
                    let value = function(&name, &values)?;
                    let node = if self.project {
                        project_call(&name, arguments, value.kind).map(Box::new)
                    } else {
                        None
                    };
                    return Some(Parsed { value, node });
                }
                match name.as_str() {
                    "pi" | "PI" => Some(Parsed {
                        value: Value::num(PI),
                        node: self.project.then(|| Box::new(Node::Constant(Constant::Pi))),
                    }),
                    _ => match self.scope.unit_if_not_param(&name) {
                        Some((kind, size)) => Some(Parsed {
                            value: Value { v: size, kind },
                            node: symbol(&name).filter(|_| self.project).and_then(|symbol| {
                                Some(Box::new(Node::Number {
                                    value: NonNegativeReal::new(1.0)?,
                                    unit: Unit::from(symbol),
                                }))
                            }),
                        }),
                        None => {
                            let Known { value, chain } =
                                self.scope.reference(&name, self.references)?;
                            self.chain = self.chain.max(chain);
                            let parameter = self.scope.parameters.get(&name)?;
                            let node = (self.project
                                && parameter.matches(value.kind)
                                && value.v.is_finite())
                            .then(|| {
                                Box::new(Node::Reference(ParameterRef::new(RefTarget::Parameter(
                                    make::parameter_id(&name),
                                ))))
                            });
                            Some(Parsed { value, node })
                        }
                    },
                }
            }
            _ => None,
        }
    }
}

fn project_call(name: &str, arguments: Vec<Parsed>, result: Kind) -> Option<Node<ParameterRef>> {
    if arguments.iter().any(|arg| !arg.value.v.is_finite()) {
        return None;
    }
    if name == "pow" {
        let [base, exponent]: [_; 2] = arguments.try_into().ok()?;
        return Some(Node::binary(
            BinaryOp::Power,
            base.in_kind(Kind::Unitless)?,
            exponent.in_kind(Kind::Unitless)?,
        ));
    }
    let name = if name == "log" { "log10" } else { name };
    let function = Function::ALL.iter().copied().find(|f| f.name() == name)?;
    let first = arguments.first()?.value.kind;
    let kind = match function {
        Function::Sin | Function::Cos | Function::Tan if first != Kind::Length => Kind::Angle,
        Function::Abs | Function::Sign => first,
        Function::Atan2 if arguments[1].value.kind == first => first,
        Function::Min | Function::Max if arguments.len() >= 2 => result,
        Function::Asin
        | Function::Acos
        | Function::Atan
        | Function::Sqrt
        | Function::Exp
        | Function::Ln
        | Function::Log10
        | Function::Floor
        | Function::Ceil
        | Function::Round
        | Function::Trunc => Kind::Unitless,
        _ => return None,
    };
    let args = arguments
        .into_iter()
        .map(|arg| arg.in_kind(kind))
        .collect::<Option<_>>()?;
    Some(Node::Call { function, args })
}

fn function(name: &str, arguments: &[Value]) -> Option<Value> {
    let one = || match arguments {
        [value] => Some(*value),
        _ => None,
    };
    let radians = |value: Value| value.as_kind(Kind::Angle);
    let number = Value::num;
    let angle = |v: f64| Value {
        v,
        kind: Kind::Angle,
    };
    Some(match name {
        "sin" => number(radians(one()?).portable_sin()),
        "cos" => number(radians(one()?).portable_cos()),
        "tan" => number(radians(one()?).portable_tan()),
        "asin" => angle(one()?.v.portable_asin()),
        "acos" => angle(one()?.v.portable_acos()),
        "atan" => angle(one()?.v.portable_atan()),
        "atan2" => match arguments {
            [y, x] => angle(y.v.portable_atan2(x.v)),
            _ => return None,
        },
        "sqrt" => {
            let value = one()?;
            Value {
                v: value.v.sqrt(),
                ..value
            }
        }
        "abs" => {
            let value = one()?;
            Value {
                v: value.v.abs(),
                ..value
            }
        }
        "sign" => {
            let value = one()?.v;
            number(if value == 0.0 { 0.0 } else { value.signum() })
        }
        "floor" | "ceil" | "round" | "trunc" => {
            let value = one()?;
            let v = match name {
                "floor" => value.v.floor(),
                "ceil" => value.v.ceil(),
                "round" => value.v.round(),
                _ => value.v.trunc(),
            };
            Value { v, ..value }
        }
        "min" | "max" => {
            let mut values = arguments.iter().copied();
            let first = values.next()?;
            values.try_fold(first, |best, next| {
                let (a, b, kind) = combine(best, next)?;
                let pick = if (name == "min") == (b < a) { b } else { a };
                Some(Value { v: pick, kind })
            })?
        }
        "hypot" => match arguments {
            [a, b] => {
                let (a, b, kind) = combine(*a, *b)?;
                Value {
                    v: a.hypot(b),
                    kind,
                }
            }
            _ => return None,
        },
        "pow" => match arguments {
            [x, n] => Value {
                v: x.v.powf(n.v),
                kind: x.kind,
            },
            _ => return None,
        },
        "mod" => match arguments {
            [a, b] => {
                let (a, b, kind) = combine(*a, *b)?;
                Value { v: a % b, kind }
            }
            _ => return None,
        },
        "exp" => number(one()?.v.portable_exp()),
        "ln" => number(one()?.v.portable_ln()),
        "log" | "log10" => number(one()?.v.portable_ln() / 10.0_f64.portable_ln()),
        "sinh" => number(one()?.v.portable_sinh()),
        "cosh" => number(one()?.v.portable_cosh()),
        "tanh" => number(one()?.v.portable_tanh()),
        "asinh" => number(one()?.v.portable_asinh()),
        "acosh" => number(one()?.v.portable_acosh()),
        "atanh" => number(one()?.v.portable_atanh()),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::json;
    use cadmpeg_ir::design::expr::parse;

    fn scope() -> Scope {
        Scope::of(&[
            json!({"name": "width", "expr": "40 mm", "unit": "mm"}),
            json!({"name": "half", "expr": "width / 2", "unit": "mm"}),
            json!({"name": "inches", "expr": "2", "unit": "in"}),
            json!({"name": "turn", "expr": "90", "unit": "deg"}),
            json!({"name": "loop", "expr": "loop + 1", "unit": "mm"}),
        ])
    }

    #[test]
    fn lengths_and_angles_take_their_units() {
        let scope = scope();
        assert_eq!(scope.eval("width / 2", Kind::Length), Some(20.0));
        assert_eq!(scope.eval("half + 5", Kind::Length), Some(25.0));
        assert_eq!(scope.eval("inches", Kind::Length), Some(50.8));
        assert_eq!(scope.eval("(4) / 2", Kind::Length), Some(2.0));
        assert_eq!(scope.eval("2 cm + 1", Kind::Length), Some(21.0));
        assert!((scope.eval("180 deg", Kind::Angle).unwrap() - PI).abs() < 1e-15);
        assert!((scope.eval("180", Kind::Angle).unwrap() - PI).abs() < 1e-15);
        assert!((scope.eval("turn / 2", Kind::Angle).unwrap() - PI / 4.0).abs() < 1e-15);
        assert!((scope.eval("atan2(1; 1)", Kind::Angle).unwrap() - PI / 4.0).abs() < 1e-15);
        assert_eq!(scope.eval("max(1; 2; 3) mm", Kind::Length), Some(3.0));
        assert_eq!(scope.eval("2 ^ 3", Kind::Length), Some(8.0));
        assert_eq!(scope.eval("1,5", Kind::Length), Some(1.5));
        assert_eq!(scope.eval("=half", Kind::Length), Some(20.0));
        assert_eq!(scope.eval("depth = half + 1", Kind::Length), Some(21.0));
        assert_eq!(scope.eval("2 half", Kind::Length), Some(40.0));
        assert_eq!(scope.eval("7 % 4", Kind::Length), Some(3.0));
        assert_eq!(scope.eval("sign(0) mm", Kind::Length), Some(0.0));
    }

    #[test]
    fn cycles_unknown_names_and_bad_text_have_no_value() {
        let scope = scope();
        assert_eq!(scope.eval("loop", Kind::Length), None);
        assert_eq!(scope.eval("missing * 2", Kind::Length), None);
        assert_eq!(scope.eval("(1 + 2", Kind::Length), None);
        assert_eq!(scope.eval("5 mm + 1 deg", Kind::Length), None);
        assert_eq!(scope.eval("1 $ 2", Kind::Length), None);
    }

    #[test]
    fn diamond_reuses_values_without_bypassing_depth_or_losing_projection() {
        let mut params = vec![json!({"name":"p0","expr":"1","unit":"mm"})];
        for i in 1..MAX_REFERENCES {
            let prev = i - 1;
            params.push(
                json!({"name":format!("p{i}"),"expr":format!("p{prev} + p{prev}"),"unit":"mm"}),
            );
        }
        let last = format!("p{}", MAX_REFERENCES - 1);
        params.push(json!({"name":"deep","expr":format!("p0 + {last}"),"unit":"mm"}));
        let scope = Scope::of(&params);
        let (value, kind, node) = scope.definition(&last).unwrap();
        assert_eq!((value, kind), (2.0_f64.powi(63), Kind::Length));
        assert!(node.is_some());
        assert_eq!(scope.parameter_value("deep"), None);
    }

    #[test]
    fn a_known_value_keeps_the_reference_limit() {
        let mut params = vec![json!({"name":"p0","expr":"1","unit":"mm"})];
        for i in 1..=MAX_REFERENCES {
            params.push(json!({"name":format!("p{i}"),"expr":format!("p{}", i - 1),"unit":"mm"}));
        }
        let scope = Scope::of(&params);
        let last = format!("p{}", MAX_REFERENCES - 1);
        let past = format!("p{MAX_REFERENCES}");
        assert_eq!(scope.eval(&past, Kind::Length), None);
        assert_eq!(scope.eval(&last, Kind::Length), Some(1.0));
        assert_eq!(scope.eval(&past, Kind::Length), None);
        assert_eq!(scope.parameter_value(&past), None);
        assert_eq!(scope.eval(&last, Kind::Length), Some(1.0));
    }

    #[test]
    fn neutral_formulas_keep_authored_units_and_operand_kinds() {
        for (text, unit, expected) in [
            ("10 mm", "mm", "10[mm]"),
            ("-1,5 cm", "mm", "-1.5[cm]"),
            ("2", "in", "2[in]"),
            ("90° + 1", "rad", "90[deg] + 1[deg]"),
            ("=2 (5 mm + 1) / 3", "mm", "2 * (5[mm] + 1[mm]) / 3"),
            ("atan2(2 mm; 3 mm)", "deg", "atan2(2[mm], 3[mm])"),
            ("sin(30)", "", "sin(30[deg])"),
            ("5 cm / 2 mm", "", "5[cm] / 2[mm]"),
            ("2 ^ 3", "", "2 ^ 3"),
        ] {
            let scope = Scope::of(&[json!({"name":"x", "expr":text, "unit":unit})]);
            let (_, _, node) = scope.definition("x").unwrap();
            assert_eq!(node, Some(parse(expected, &[], &[]).unwrap()), "{text}");
        }
    }

    #[test]
    fn a_numeric_result_does_not_prove_a_neutral_formula() {
        for (text, unit) in [
            ("10", "unknown"),
            ("10 deg", "mm"),
            ("2 mm * 3 mm", "mm"),
            ("2 / 3 mm", ""),
            ("sqrt(4 mm)", "mm"),
            ("atan2(90 deg; 1)", "rad"),
            ("2 mil", "mm"),
        ] {
            let scope = Scope::of(&[json!({"name":"x", "expr":text, "unit":unit})]);
            let (_, _, node) = scope.definition("x").unwrap();
            assert!(node.is_none(), "{text}");
        }
    }
}
