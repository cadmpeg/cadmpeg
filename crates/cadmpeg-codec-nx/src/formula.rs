// SPDX-License-Identifier: Apache-2.0
//! The text of an NX formula (`siemens_nx.md` §3.3, §9.4): its tokens, and the value
//! of its arithmetic in the declared unit of its expression.

use cadmpeg_ir::design::edit::{self, Value};
use cadmpeg_ir::design::expr::{format_number, parse, Node};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::FiniteReal;

/// One token of formula text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Token<'a> {
    Number(&'a str),
    Name(&'a str),
    /// An operator, a parenthesis, or a comma.
    Mark(char),
}

/// The tokens of a formula with their byte offsets. White space separates
/// them. `None` where the text holds another character.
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
            at = end(at, |byte| byte.is_ascii_digit() || *byte == b'.');
            let exponent = matches!(bytes.get(at), Some(b'e' | b'E'))
                && bytes
                    .get(at + 1)
                    .is_some_and(|byte| byte.is_ascii_digit() || matches!(byte, b'+' | b'-'));
            if exponent {
                at = end(at + 2, u8::is_ascii_digit);
            }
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

/// The tree of a formula of numbers, names, signs, `+ - * / ^`, and
/// parentheses. Its references are the names, and its numbers have no unit:
/// all are in the declared unit of the formula's expression.
///
/// `None` for another text, such as a function call, and for a tree that is
/// deeper than a document can hold.
pub(crate) fn arithmetic(text: &str) -> Option<Node<&str>> {
    let mut canonical = String::with_capacity(text.len());
    let mut names = Vec::new();
    let mut at_operand = true;
    for (_, token) in tokens(text)? {
        canonical.push(' ');
        at_operand = match token {
            // Canonical text states no positive sign.
            Token::Mark('+') if at_operand => true,
            Token::Mark(mark) => {
                canonical.push(mark);
                mark != ')'
            }
            Token::Number(digits) => {
                canonical.push_str(&format_number(digits.parse().ok()?).ok()?);
                false
            }
            Token::Name(name) => {
                canonical.push('$');
                canonical.push_str(&names.len().to_string());
                names.push(name);
                false
            }
        };
    }
    parse(&canonical, &names, &[]).ok()
}

/// The value of an arithmetic formula in the declared unit of its
/// expression. `value_of` gives the value of a name in the same unit.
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
    match edit::evaluate(formula, &mut number).ok()? {
        Value::Number { value, .. } => Some(value),
        _ => None,
    }
}

/// The value of an arithmetic formula without a name.
pub(crate) fn constant(text: &str) -> Option<FiniteReal> {
    evaluate(&arithmetic(text)?, |_| None)
}
