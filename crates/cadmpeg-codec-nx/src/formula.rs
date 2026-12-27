// SPDX-License-Identifier: Apache-2.0
//! The text of an NX formula (`siemens_nx.md` §3.3, §9.4): its tokens, and the value
//! of its arithmetic in the declared unit of its expression.

use cadmpeg_core::text::number_length;
use cadmpeg_ir::design::expr::{CanonicalText, Node};
use cadmpeg_ir::design::expr_eval;
use cadmpeg_ir::design::expr_eval::Value;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::FiniteReal;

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

pub(crate) fn arithmetic(text: &str) -> Option<Node<&str>> {
    let mut canonical = CanonicalText::default();
    for (_, token) in tokens(text)? {
        match token {
            Token::Mark(mark) => canonical.mark(mark),
            Token::Number(digits) => canonical.number(digits.parse().ok()?, None).ok()?,
            Token::Name(name) => canonical.reference(name),
        }
    }
    canonical.tree().ok()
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

pub(crate) fn references(text: &str) -> Option<Vec<&str>> {
    Some(
        tokens(text)?
            .into_iter()
            .filter_map(|(_, token)| match token {
                Token::Name(name) => Some(name),
                _ => None,
            })
            .collect(),
    )
}

/// Evaluates an arithmetic formula directly on a heap stack so expressions
/// deeper than the neutral document tree bound (64 levels) still evaluate.
pub(crate) fn evaluate_tokens(
    text: &str,
    value_of: impl Fn(&str) -> Option<FiniteReal>,
) -> Option<FiniteReal> {
    #[derive(Clone, Copy)]
    enum Op {
        Open,
        Add,
        Sub,
        Mul,
        Div,
        Pow,
        Neg,
        Pos,
    }
    impl Op {
        fn prec(self) -> u8 {
            match self {
                Op::Open => 0,
                Op::Add | Op::Sub => 1,
                Op::Mul | Op::Div => 2,
                Op::Neg | Op::Pos => 3,
                Op::Pow => 4,
            }
        }
    }
    let apply = |op: Op, v: &mut Vec<f64>| -> Option<()> {
        let out = match op {
            Op::Open => return None,
            Op::Neg => -v.pop()?,
            Op::Pos => v.pop()?,
            Op::Add => {
                let r = v.pop()?;
                v.pop()? + r
            }
            Op::Sub => {
                let r = v.pop()?;
                v.pop()? - r
            }
            Op::Mul => {
                let r = v.pop()?;
                v.pop()? * r
            }
            Op::Div => {
                let r = v.pop()?;
                (r != 0.0).then_some(())?;
                v.pop()? / r
            }
            Op::Pow => {
                let r = v.pop()?;
                v.pop()?.powf(r)
            }
        };
        out.is_finite().then_some(())?;
        v.push(out);
        Some(())
    };
    let (mut values, mut ops, mut expect_operand) = (Vec::new(), Vec::new(), true);
    for (_, token) in tokens(text)? {
        match token {
            Token::Number(digits) if expect_operand => {
                let n: f64 = digits.parse().ok()?;
                n.is_finite().then_some(())?;
                values.push(n);
                expect_operand = false;
            }
            Token::Name(name) if expect_operand => {
                values.push(value_of(name)?.get());
                expect_operand = false;
            }
            Token::Mark('(') if expect_operand => ops.push(Op::Open),
            Token::Mark('+') if expect_operand => ops.push(Op::Pos),
            Token::Mark('-') if expect_operand => ops.push(Op::Neg),
            Token::Mark(')') if !expect_operand => {
                let mut matched = false;
                while let Some(op) = ops.pop() {
                    if matches!(op, Op::Open) {
                        matched = true;
                        break;
                    }
                    apply(op, &mut values)?;
                }
                matched.then_some(())?;
            }
            Token::Mark(mark @ ('+' | '-' | '*' | '/' | '^')) if !expect_operand => {
                let next = match mark {
                    '+' => Op::Add,
                    '-' => Op::Sub,
                    '*' => Op::Mul,
                    '/' => Op::Div,
                    _ => Op::Pow,
                };
                while let Some(&top) = ops.last() {
                    let pop = !matches!(top, Op::Open)
                        && if matches!(next, Op::Pow) {
                            top.prec() > next.prec()
                        } else {
                            top.prec() >= next.prec()
                        };
                    if !pop {
                        break;
                    }
                    ops.pop();
                    apply(top, &mut values)?;
                }
                ops.push(next);
                expect_operand = true;
            }
            _ => return None,
        }
    }
    (!expect_operand).then_some(())?;
    while let Some(op) = ops.pop() {
        apply(op, &mut values)?;
    }
    match values.as_slice() {
        [v] => FiniteReal::new(*v),
        _ => None,
    }
}

pub(crate) fn constant(text: &str) -> Option<FiniteReal> {
    arithmetic(text)
        .and_then(|tree| evaluate(&tree, |_| None))
        .or_else(|| evaluate_tokens(text, |_| None))
}
