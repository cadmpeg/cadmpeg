// SPDX-License-Identifier: Apache-2.0
//! Parameter equations: the text of attribute 1 of a parameter record as an
//! expression over the parameters of the part (`alibre.md` §4.4.1).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::graph::cycles;
use cadmpeg_core::text::{number_length, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::bounds::MAX_EXPRESSION_DEPTH;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{cache_value, evaluate, kind_value, EvalError};
use cadmpeg_ir::design::expr::{
    CanonicalText, Expression, ExpressionDialect, ExpressionToken, Neutral, Node,
};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::Tolerances;

use crate::history::{Parameter, ParameterKind};
use crate::loss::AlibreLossCode;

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
        } else {
            let number = number_length(&text.as_bytes()[at..])
                .and_then(|length| Some((text[at..at + length].parse().ok()?, at + length)));
            match number {
                Some((number, end)) => (Token::Number(number), end),
                None => (Token::Mark(character), at + character.len_utf8()),
            }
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

type Tree = Node<ParameterRef>;

/// The text as ordinary arithmetic over the parameters, or the reason that it
/// is not.
fn arithmetic(
    lexemes: &[Lexeme<'_>],
    names: &Names<'_>,
    ids: &[ParameterId],
) -> Result<Tree, String> {
    let mut text = CanonicalText::default();
    let mut tokens = lexemes.iter().map(|lexeme| lexeme.token).peekable();
    while let Some(token) = tokens.next() {
        match (token, tokens.peek()) {
            (Token::Mark(mark @ ('+' | '-' | '*' | '/' | '(' | ')')), _) => text.mark(mark),
            (Token::Mark(mark), _) => return Err(format!("the mark {mark:?} is not read")),
            (Token::Number(_), Some(Token::Name(name))) => {
                return Err(format!(
                    "the unit or name {name:?} after a number is not read"
                ))
            }
            (Token::Number(number), _) => text
                .number(number, None)
                .map_err(|_| "a number is not finite".to_owned())?,
            (Token::Name(name), Some(Token::Mark('('))) => {
                return Err(format!("the function {name:?} is not read"))
            }
            (Token::Name(name), _) => match names.get(name) {
                Some(Some(at)) => text.reference(reference(
                    ids.get(*at)
                        .ok_or_else(|| format!("the parameter {name:?} has no record"))?,
                )),
                Some(None) => return Err(format!("two parameters hold the name {name:?}")),
                None => return Err(format!("no parameter holds the name {name:?}")),
            },
        }
    }
    text.tree().map_err(|_| {
        format!(
            "it is not one expression of names, numbers, + - * /, and parentheses with at most \
             {MAX_EXPRESSION_DEPTH} levels"
        )
    })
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
    tolerances: &Tolerances,
) -> Option<String> {
    let held =
        |parameter: &Parameter| cache_value(&value_kind(parameter.kind), &stored_value(parameter)?);
    let value = evaluate(tree, &mut |reference| {
        held(parameters.get(*at_id.get(reference.local()?)?)?)
    });
    let value = match value {
        Ok(value) => value,
        Err(EvalError::Type(_)) => {
            return Some(
                "its operands differ in quantity, and the text states no unit for a number"
                    .to_owned(),
            )
        }
        Err(error) => return Some(error.to_string()),
    };
    let Ok(found) = kind_value(&value_kind(parameter.kind), value.clone()) else {
        return Some("its value is not of the kind of the parameter".to_owned());
    };
    if held(parameter).is_some_and(|stored| value.agrees(&stored, tolerances, false)) {
        return None;
    }
    Some(match found {
        ParameterValue::Number(found) => {
            let (found, stored) = (found.get(), parameter.value);
            format!("its value is {found}, and the record stores {stored}")
        }
        _ => "its value is not the stored value".to_owned(),
    })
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

/// Reads the equation of each parameter: `None` where the record states none.
/// `ids` holds the design parameter of each record.
pub(crate) fn read(
    parameters: &[Parameter],
    ids: &[ParameterId],
    tolerances: &Tolerances,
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
    let cyclic: BTreeSet<usize> = cycles(targets.len(), |at| targets[at].iter().copied())
        .members()
        .collect();
    parameters
        .iter()
        .zip(&texts)
        .enumerate()
        .map(|(at, (parameter, text))| {
            let Some((text, lexemes)) = text else {
                return Ok(None);
            };
            if cyclic.contains(&at) {
                return Ok(Some(Equation::Kept {
                    expression: kept(text, &[], &names, ids)?,
                    reason: "it depends on its own parameter through the equations it names"
                        .to_owned(),
                }));
            }
            let read = arithmetic(lexemes, &names, ids).and_then(|tree| {
                match disagreement(&tree, parameter, parameters, &at_id, tolerances) {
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
