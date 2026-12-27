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
    canonical.tree_of_any_depth().ok()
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

pub(crate) fn constant(text: &str) -> Option<FiniteReal> {
    evaluate(&arithmetic(text)?, |_| None)
}
