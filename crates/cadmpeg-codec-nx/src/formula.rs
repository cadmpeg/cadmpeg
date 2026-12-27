// SPDX-License-Identifier: Apache-2.0
//! The text of an NX formula (`siemens_nx.md` §3.3, §9.4): its tokens, and the value
//! of its arithmetic in the declared unit of its expression.

use cadmpeg_core::text::number_length;
use cadmpeg_ir::design::expr::{AddOp, BinaryOp, CanonicalText, MulOp, Node, UnaryOp};
use cadmpeg_ir::design::expr_eval;
use cadmpeg_ir::design::expr_eval::Value;
use cadmpeg_ir::design::units::{Quantity, Unit};
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Token<'a> {
    Number(&'a str),
    Name(&'a str),
    Mark(char),
}

pub(crate) fn tokens(text: &str) -> Option<Vec<(usize, Token<'_>)>> {
    let bytes = text.as_bytes();
    let end = |mut at: usize, part: fn(&u8) -> bool| {
        while bytes.get(at).is_some_and(part) {
            at += 1;
        }
        at
    };
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        let start = at;
        let token = if byte.is_ascii_whitespace() {
            at += 1;
            continue;
        } else if byte.is_ascii_digit() || *byte == b'.' {
            // A point without a digit is a number without a value.
            at += number_length(&bytes[at..]).unwrap_or(1);
            Token::Number(&text[start..at])
        } else if byte.is_ascii_alphabetic() || *byte == b'_' {
            at = end(at, |byte| byte.is_ascii_alphanumeric() || *byte == b'_');
            Token::Name(&text[start..at])
        } else if matches!(byte, b'+' | b'-' | b'*' | b'/' | b'^' | b'(' | b')' | b',') {
            at += 1;
            Token::Mark(char::from(*byte))
        } else {
            return None;
        };
        out.push((start, token));
    }
    Some(out)
}

/// Builds a neutral tree from tokenized arithmetic, returning `Ok(None)` only
/// when the expression is syntactically valid but deeper than the document
/// bound (64 levels), and `Err(())` for invalid syntax.
pub(crate) fn arithmetic_from_tokens<'a>(
    toks: &[(usize, Token<'a>)],
) -> Result<Option<Node<&'a str>>, ()> {
    let mut canonical = CanonicalText::default();
    for (_, token) in toks {
        match *token {
            Token::Mark(mark) => canonical.mark(mark),
            Token::Number(digits) => canonical
                .number(digits.parse().map_err(|_| ())?, None)
                .map_err(|_| ())?,
            Token::Name(name) => canonical.reference(name),
        }
    }
    canonical.bounded_tree().map_err(|_| ())
}

pub(crate) fn evaluate(
    formula: &Node<&str>,
    value_of: impl Fn(&str) -> Option<FiniteReal>,
) -> Option<FiniteReal> {
    let mut number = |name: &&str| {
        Some(Value::Number {
            value: value_of(name)?,
            quantity: Quantity::REAL,
        })
    };
    match expr_eval::evaluate(formula, &mut number).ok()? {
        Value::Number { value, .. } => Some(value),
        _ => None,
    }
}

fn value_node(value: FiniteReal) -> Option<Node<&'static str>> {
    let raw = value.get();
    let mag = Node::Number {
        value: NonNegativeReal::new(raw.abs())?,
        unit: Unit(Vec::new()),
    };
    Some(if raw.is_sign_negative() {
        Node::Unary {
            op: UnaryOp::Negate,
            operand: Box::new(mag),
        }
    } else {
        mag
    })
}

fn eval_neg(value: FiniteReal) -> Option<FiniteReal> {
    let node = Node::Unary {
        op: UnaryOp::Negate,
        operand: Box::new(value_node(value)?),
    };
    evaluate(&node, |_| None)
}

fn eval_pair(op: char, left: FiniteReal, right: FiniteReal) -> Option<FiniteReal> {
    let (l, r) = (value_node(left)?, value_node(right)?);
    let node = match op {
        '+' => Node::Sum {
            first: Box::new(l),
            rest: vec![(AddOp::Add, r)],
        },
        '-' => Node::Sum {
            first: Box::new(l),
            rest: vec![(AddOp::Subtract, r)],
        },
        '*' => Node::Product {
            first: Box::new(l),
            rest: vec![(MulOp::Multiply, r)],
        },
        '/' => Node::Product {
            first: Box::new(l),
            rest: vec![(MulOp::Divide, r)],
        },
        '^' => Node::Binary {
            op: BinaryOp::Power,
            left: Box::new(l),
            right: Box::new(r),
        },
        _ => return None,
    };
    evaluate(&node, |_| None)
}

enum Folded {
    Value(FiniteReal),
    Mark(char),
}

/// Folds a paren-free slice into one value, routing every operator through
/// `cadmpeg_ir::design::expr_eval::evaluate`.
fn eval_flat(items: &[Folded]) -> Option<FiniteReal> {
    let mut terms: Vec<(bool, FiniteReal)> = Vec::new();
    let mut ops: Vec<char> = Vec::new();
    let mut neg = false;
    let mut expect_operand = true;
    for item in items {
        match *item {
            Folded::Value(v) if expect_operand => {
                terms.push((neg, v));
                neg = false;
                expect_operand = false;
            }
            Folded::Mark('+') if expect_operand => {}
            Folded::Mark('-') if expect_operand => neg = !neg,
            Folded::Mark(mark @ ('+' | '-' | '*' | '/' | '^')) if !expect_operand => {
                ops.push(mark);
                expect_operand = true;
            }
            _ => return None,
        }
    }
    if expect_operand {
        return None;
    }

    // Fold right-associative `^` right-to-left: a unary `-` before the base
    // applies outside `^` (`-2^2 = -4`), while a unary `-` after `^` binds to
    // the exponent (`2^-3^2 = 2^(-(3^2))`).
    let (mut cur_neg, mut cur_val) = terms.pop()?;
    let mut rest_terms = Vec::with_capacity(terms.len() + 1);
    let mut rest_ops = Vec::with_capacity(ops.len());
    while let (Some(op), Some((l_neg, l_val))) = (ops.pop(), terms.pop()) {
        if op == '^' {
            let exp = if cur_neg { eval_neg(cur_val)? } else { cur_val };
            cur_val = eval_pair('^', l_val, exp)?;
            cur_neg = l_neg;
        } else {
            rest_terms.push((cur_neg, cur_val));
            rest_ops.push(op);
            cur_neg = l_neg;
            cur_val = l_val;
        }
    }
    rest_terms.push((cur_neg, cur_val));

    let signed = |(neg, val)| if neg { eval_neg(val) } else { Some(val) };
    let mut total: Option<FiniteReal> = None;
    let mut add_op = '+';
    let mut term = signed(rest_terms.pop()?)?;
    while let (Some(op), Some(next)) = (rest_ops.pop(), rest_terms.pop()) {
        let rhs = signed(next)?;
        match op {
            '*' | '/' => term = eval_pair(op, term, rhs)?,
            '+' | '-' => {
                total = Some(match total {
                    Some(acc) => eval_pair(add_op, acc, term)?,
                    None => term,
                });
                add_op = op;
                term = rhs;
            }
            _ => return None,
        }
    }
    match total {
        Some(acc) => eval_pair(add_op, acc, term),
        None => Some(term),
    }
}

/// Evaluates an arithmetic formula that exceeded the document tree depth limit
/// (64 levels) by folding each closed parenthesized group and flat slice with
/// `cadmpeg_ir::design::expr_eval::evaluate`.
pub(crate) fn evaluate_folded(
    toks: &[(usize, Token<'_>)],
    value_of: impl Fn(&str) -> Option<FiniteReal>,
) -> Option<FiniteReal> {
    let mut stack: Vec<Vec<Folded>> = vec![Vec::new()];
    for (_, token) in toks {
        match *token {
            Token::Mark('(') => stack.push(Vec::new()),
            Token::Mark(')') => {
                let frame = stack.pop()?;
                if stack.is_empty() {
                    return None;
                }
                let value = eval_flat(&frame)?;
                stack.last_mut()?.push(Folded::Value(value));
            }
            Token::Number(digits) => {
                let value = FiniteReal::new(digits.parse().ok()?)?;
                stack.last_mut()?.push(Folded::Value(value));
            }
            Token::Name(name) => {
                stack.last_mut()?.push(Folded::Value(value_of(name)?));
            }
            Token::Mark(mark) => stack.last_mut()?.push(Folded::Mark(mark)),
        }
    }
    if stack.len() != 1 {
        return None;
    }
    eval_flat(&stack[0])
}

pub(crate) fn constant(text: &str) -> Option<FiniteReal> {
    let toks = tokens(text)?;
    match arithmetic_from_tokens(&toks).ok()? {
        Some(tree) => evaluate(&tree, |_| None),
        None => evaluate_folded(&toks, |_| None),
    }
}
