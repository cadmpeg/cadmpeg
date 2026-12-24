// SPDX-License-Identifier: Apache-2.0
//! Parameter equations: the text of attribute 1 of a parameter record as an
//! expression over the parameters of the part (`alibre.md` §4.4.1).

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::bounds::MAX_EXPRESSION_DEPTH;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{cache_value, evaluate, kind_value, EvalError};
use cadmpeg_ir::design::expr::{
    AddOp, Expression, ExpressionDialect, ExpressionToken, MulOp, Neutral, Node, UnaryOp,
};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::{Quantity, Unit, ValueKind};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};

use crate::history::{Parameter, ParameterKind};
use crate::loss::AlibreLossCode;

/// How far the value of an equation may differ from the stored value:
/// absolute below a magnitude of 1 and relative above it, in millimetres,
/// radians, or the unitless value.
const VALUE_TOLERANCE: f64 = 1e-9;

/// What the decoder reads of one equation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Equation {
    /// The tree gives the stored value.
    Translated {
        expression: Expression,
        /// Whether the text holds more than a name, or a name divided by a
        /// number.
        assumed: bool,
    },
    /// The text, with the parameters it names.
    Kept {
        expression: Expression,
        reason: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Token<'a> {
    Name(&'a str),
    Number(f64),
    Mark(char),
}

/// A token and the bytes of the text it takes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lexeme<'a> {
    token: Token<'a>,
    start: usize,
    end: usize,
}

fn run(text: &str, from: usize, member: impl Fn(char) -> bool) -> usize {
    text.get(from..).map_or(from, |rest| {
        from + rest
            .find(|character| !member(character))
            .unwrap_or(rest.len())
    })
}

/// The end of the number at `start`: digits, a fraction, and an exponent that
/// holds a digit.
fn number_end(text: &str, start: usize) -> usize {
    let digits = |from| run(text, from, |character| character.is_ascii_digit());
    let mut end = digits(start);
    if text[end..].starts_with('.') {
        end = digits(end + 1);
    }
    if text[end..].starts_with(['e', 'E']) {
        let sign = end + 1;
        let first = if text[sign..].starts_with(['+', '-']) {
            sign + 1
        } else {
            sign
        };
        let last = digits(first);
        if last > first {
            end = last;
        }
    }
    end
}

/// The tokens of the text. A character that starts no name and no number is a
/// mark.
fn lexemes(text: &str) -> Vec<Lexeme<'_>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(character) = text.get(at..).and_then(|rest| rest.chars().next()) {
        if character.is_whitespace() {
            at += character.len_utf8();
            continue;
        }
        let (token, end) = if character.is_alphabetic() || character == '_' {
            let end = run(text, at, |c| c.is_alphanumeric() || c == '_');
            (Token::Name(&text[at..end]), end)
        } else if character.is_ascii_digit() || character == '.' {
            let end = number_end(text, at);
            match text[at..end].parse::<f64>() {
                Ok(number) => (Token::Number(number), end),
                Err(_) => (Token::Mark(character), at + character.len_utf8()),
            }
        } else {
            (Token::Mark(character), at + character.len_utf8())
        };
        found.push(Lexeme {
            token,
            start: at,
            end,
        });
        at = end;
    }
    found
}

/// The name at `at` where it stands as an operand. The name of a function
/// call, and a name joined to a number or to a mark that is no operator,
/// parenthesis, or comma, name no parameter: `2mm`, `Part.A`, `"A"`.
fn operand_name<'a>(lexemes: &[Lexeme<'a>], at: usize) -> Option<&'a str> {
    let lexeme = lexemes.get(at)?;
    let Token::Name(name) = lexeme.token else {
        return None;
    };
    let joins = |other: &Lexeme<'_>| match other.token {
        Token::Name(_) | Token::Number(_) => true,
        Token::Mark(mark) => !"+-*/^(),;=<>".contains(mark),
    };
    let before = at.checked_sub(1).and_then(|before| lexemes.get(before));
    let after = lexemes.get(at + 1);
    let called = after.is_some_and(|after| after.token == Token::Mark('('));
    let joined = before.is_some_and(|before| before.end == lexeme.start && joins(before))
        || after.is_some_and(|after| after.start == lexeme.end && joins(after));
    (!called && !joined).then_some(name)
}

/// The parameters by name. A name that two parameters hold is `None`.
type Names<'a> = BTreeMap<&'a str, Option<usize>>;

fn reference(id: &ParameterId) -> ParameterRef {
    ParameterRef {
        target: RefTarget::Parameter(id.clone()),
        through: None,
    }
}

struct Parser<'a> {
    lexemes: &'a [Lexeme<'a>],
    at: usize,
    names: &'a Names<'a>,
    ids: &'a [ParameterId],
}

type Tree = Node<ParameterRef>;

impl Parser<'_> {
    fn peek(&self) -> Option<Token<'_>> {
        self.lexemes.get(self.at).map(|lexeme| lexeme.token)
    }

    fn takes(&mut self, mark: char) -> bool {
        let found = self.peek() == Some(Token::Mark(mark));
        if found {
            self.at += 1;
        }
        found
    }

    /// A run of `+` and `-`. `depth` counts the parentheses and signs around
    /// it.
    fn sum(&mut self, depth: usize) -> Result<Tree, String> {
        let mut left = self.product(depth)?;
        loop {
            let op = if self.takes('+') {
                AddOp::Add
            } else if self.takes('-') {
                AddOp::Subtract
            } else {
                return Ok(left);
            };
            left = Node::add(left, op, self.product(depth)?);
        }
    }

    fn product(&mut self, depth: usize) -> Result<Tree, String> {
        let mut left = self.operand(depth)?;
        loop {
            let op = if self.takes('*') {
                MulOp::Multiply
            } else if self.takes('/') {
                MulOp::Divide
            } else {
                return Ok(left);
            };
            left = Node::mul(left, op, self.operand(depth)?);
        }
    }

    fn operand(&mut self, depth: usize) -> Result<Tree, String> {
        if depth >= MAX_EXPRESSION_DEPTH {
            return Err(format!(
                "it nests deeper than the {MAX_EXPRESSION_DEPTH} levels of an expression"
            ));
        }
        let Some(lexeme) = self.lexemes.get(self.at).copied() else {
            return Err("it ends where an operand belongs".to_owned());
        };
        self.at += 1;
        match lexeme.token {
            Token::Mark('-') => Ok(Node::Unary {
                op: UnaryOp::Negate,
                operand: Box::new(self.operand(depth + 1)?),
            }),
            Token::Mark('(') => {
                let inner = self.sum(depth + 1)?;
                if self.takes(')') {
                    Ok(inner)
                } else {
                    Err("a parenthesis does not close".to_owned())
                }
            }
            Token::Mark(mark) => Err(format!("the mark {mark:?} is not read")),
            Token::Number(number) => {
                if let Some(Token::Name(name)) = self.peek() {
                    return Err(format!(
                        "the unit or name {name:?} after a number is not read"
                    ));
                }
                Ok(Node::Number {
                    value: NonNegativeReal::new(number)
                        .ok_or_else(|| "a number is not finite".to_owned())?,
                    unit: Unit(Vec::new()),
                })
            }
            Token::Name(name) => {
                if self.peek() == Some(Token::Mark('(')) {
                    return Err(format!("the function {name:?} is not read"));
                }
                match self.names.get(name) {
                    Some(Some(at)) => self
                        .ids
                        .get(*at)
                        .map(|id| Node::Reference(reference(id)))
                        .ok_or_else(|| format!("the parameter {name:?} has no record")),
                    Some(None) => Err(format!("two parameters hold the name {name:?}")),
                    None => Err(format!("no parameter holds the name {name:?}")),
                }
            }
        }
    }

    fn whole(mut self) -> Result<Tree, String> {
        let tree = self.sum(0)?;
        match self.peek() {
            None if tree.depth() > MAX_EXPRESSION_DEPTH => Err(format!(
                "it nests deeper than the {MAX_EXPRESSION_DEPTH} levels of an expression"
            )),
            None => Ok(tree),
            Some(Token::Mark(mark)) => Err(format!("the mark {mark:?} is not read")),
            Some(Token::Name(_) | Token::Number(_)) => {
                Err("two operands stand side by side".to_owned())
            }
        }
    }
}

/// The value kind that a parameter record states.
pub(crate) const fn value_kind(kind: ParameterKind) -> ValueKind {
    match kind {
        ParameterKind::Length => ValueKind::Quantity(Quantity::LENGTH),
        ParameterKind::Angle => ValueKind::Quantity(Quantity::ANGLE),
        ParameterKind::Real => ValueKind::Quantity(Quantity::REAL),
        ParameterKind::Integer(_) => ValueKind::Integer,
    }
}

/// The stored value of a parameter.
pub(crate) fn stored_value(parameter: &Parameter) -> Option<ParameterValue> {
    match parameter.kind {
        ParameterKind::Integer(number) => Some(ParameterValue::Integer(number)),
        _ => FiniteReal::new(parameter.value).map(ParameterValue::Number),
    }
}

/// The reason that the tree does not give the stored value of `parameter`.
fn disagreement(
    tree: &Tree,
    parameter: &Parameter,
    parameters: &[Parameter],
    at_id: &BTreeMap<&ParameterId, usize>,
) -> Option<String> {
    let mut stored = |reference: &ParameterRef| {
        let RefTarget::Parameter(id) = &reference.target else {
            return None;
        };
        let target = parameters.get(*at_id.get(id)?)?;
        cache_value(&value_kind(target.kind), &stored_value(target)?)
    };
    let value = match evaluate(tree, &mut stored) {
        Ok(value) => value,
        Err(EvalError::Type(_)) => {
            return Some(
                "its operands differ in quantity, and the text states no unit for a number"
                    .to_owned(),
            )
        }
        Err(error) => return Some(error.to_string()),
    };
    let kind = value_kind(parameter.kind);
    match (kind_value(&kind, value), stored_value(parameter)) {
        (Err(_), _) => Some("its value is not of the kind of the parameter".to_owned()),
        (Ok(ParameterValue::Number(found)), Some(ParameterValue::Number(stored))) => {
            let (found, stored) = (found.get(), stored.get());
            let scale = found.abs().max(stored.abs()).max(1.0);
            ((found - stored).abs() > VALUE_TOLERANCE * scale)
                .then(|| format!("its value is {found}, and the record stores {stored}"))
        }
        (Ok(found), Some(stored)) if found == stored => None,
        (Ok(_), _) => Some("its value is not the stored value".to_owned()),
    }
}

/// Whether the text is a name, or a name divided by a number.
fn is_plain(lexemes: &[Lexeme<'_>]) -> bool {
    let mut tokens = lexemes.iter().map(|lexeme| lexeme.token);
    matches!(
        (tokens.next(), tokens.next(), tokens.next(), tokens.next()),
        (Some(Token::Name(_)), None, None, None)
            | (
                Some(Token::Name(_)),
                Some(Token::Mark('/')),
                Some(Token::Number(_)),
                None
            )
    )
}

/// The text as source tokens. The operands of `lexemes` that name one
/// parameter are references.
fn kept(
    text: &str,
    lexemes: &[Lexeme<'_>],
    names: &Names<'_>,
    ids: &[ParameterId],
) -> Result<Expression, CodecError> {
    let mut tokens = Vec::new();
    let mut from = 0;
    for (at, lexeme) in lexemes.iter().enumerate() {
        let Some(id) = operand_name(lexemes, at)
            .and_then(|name| names.get(name).copied().flatten())
            .and_then(|at| ids.get(at))
        else {
            continue;
        };
        if lexeme.start > from {
            tokens.push(ExpressionToken::Text(text[from..lexeme.start].to_owned()));
        }
        tokens.push(ExpressionToken::Reference(reference(id)));
        from = lexeme.end;
    }
    if from < text.len() {
        tokens.push(ExpressionToken::Text(text[from..].to_owned()));
    }
    // A source expression holds a text token, so a lone name stays text.
    let mut unplaced = Vec::new();
    if let [ExpressionToken::Reference(only)] = tokens.as_slice() {
        unplaced.push(only.clone());
        tokens = vec![ExpressionToken::Text(text.to_owned())];
    }
    Ok(Expression::Source {
        dialect: ExpressionDialect::Native(NonBlankString::new("alibre").ok_or_else(|| {
            CodecError::malformed(format_args!("the Alibre expression dialect is blank"))
        })?),
        tokens,
        unplaced,
    })
}

/// Whether each parameter lies on a cycle of the graph, or on a path between
/// two cycles. `targets` lists the parameters that each equation names.
fn cyclic(targets: &[Vec<usize>]) -> Vec<bool> {
    let mut sources = vec![Vec::new(); targets.len()];
    for (at, named) in targets.iter().enumerate() {
        for target in named {
            sources[*target].push(at);
        }
    }
    let mut on_cycle = vec![true; targets.len()];
    for (onward, back) in [(targets, sources.as_slice()), (sources.as_slice(), targets)] {
        let mut open: Vec<usize> = onward.iter().map(Vec::len).collect();
        let mut ends: Vec<usize> = (0..open.len()).filter(|at| open[*at] == 0).collect();
        while let Some(at) = ends.pop() {
            on_cycle[at] = false;
            for before in &back[at] {
                open[*before] -= 1;
                if open[*before] == 0 {
                    ends.push(*before);
                }
            }
        }
    }
    on_cycle
}

/// Reads the equation of each parameter: `None` where the record states none.
/// `ids` holds the design parameter of each record.
pub(crate) fn read(
    parameters: &[Parameter],
    ids: &[ParameterId],
) -> Result<Vec<Option<Equation>>, CodecError> {
    let mut names = Names::new();
    for (at, parameter) in parameters.iter().enumerate() {
        names
            .entry(parameter.name.as_str())
            .and_modify(|slot| *slot = None)
            .or_insert(Some(at));
    }
    let at_id: BTreeMap<&ParameterId, usize> =
        ids.iter().enumerate().map(|(at, id)| (id, at)).collect();
    let texts: Vec<Option<(&str, Vec<Lexeme<'_>>)>> = parameters
        .iter()
        .map(|parameter| {
            let text = parameter.equation.as_deref()?;
            Some((text, lexemes(text)))
        })
        .collect();
    let targets: Vec<Vec<usize>> = texts
        .iter()
        .map(|text| {
            let lexemes: &[Lexeme<'_>] = match text {
                Some((_, lexemes)) => lexemes,
                None => &[],
            };
            (0..lexemes.len())
                .filter_map(|at| names.get(operand_name(lexemes, at)?).copied().flatten())
                .collect()
        })
        .collect();
    let cyclic = cyclic(&targets);
    parameters
        .iter()
        .zip(&texts)
        .zip(cyclic)
        .map(|((parameter, text), cyclic)| {
            let Some((text, lexemes)) = text else {
                return Ok(None);
            };
            if cyclic {
                return Ok(Some(Equation::Kept {
                    expression: kept(text, &[], &names, ids)?,
                    reason: "it depends on its own parameter through the equations it names"
                        .to_owned(),
                }));
            }
            let parser = Parser {
                lexemes,
                at: 0,
                names: &names,
                ids,
            };
            let read = parser.whole().and_then(|tree| {
                match disagreement(&tree, parameter, parameters, &at_id) {
                    Some(reason) => Err(reason),
                    None => Ok(tree),
                }
            });
            Ok(Some(match read {
                Ok(tree) => Equation::Translated {
                    expression: Expression::Neutral(Neutral(tree)),
                    assumed: !is_plain(lexemes),
                },
                Err(reason) => Equation::Kept {
                    expression: kept(text, lexemes, &names, ids)?,
                    reason,
                },
            }))
        })
        .collect()
}

/// The expression that `equation` gives `parameter`, with the loss that names
/// what is assumed or not translated. `None` where the record states no
/// equation.
pub(crate) fn expression(
    parameter: &Parameter,
    equation: Option<Equation>,
    losses: &mut Vec<LossNote>,
) -> Option<Expression> {
    let text = parameter.equation.as_deref().unwrap_or_default();
    let name = &parameter.name;
    match equation? {
        Equation::Translated {
            expression,
            assumed,
        } => {
            if assumed {
                losses.push(AlibreLossCode::HistoryParameterEquationAssumed.note(format!(
                    "parameter {name} states the equation {text:?}, which is read as ordinary arithmetic and gives the stored value"
                )));
            }
            Some(expression)
        }
        Equation::Kept { expression, reason } => {
            losses.push(AlibreLossCode::HistoryParameterEquationUnmapped.note(format!(
                "parameter {name} states the equation {text:?}, which is not translated: {reason}; the parameter keeps its text and its value"
            )));
            Some(expression)
        }
    }
}

#[cfg(test)]
mod tests;
