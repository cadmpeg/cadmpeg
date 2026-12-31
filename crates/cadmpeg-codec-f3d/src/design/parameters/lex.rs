// SPDX-License-Identifier: Apache-2.0
//! Fusion parameter lexemes shared by name binding and expression projection.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::expr::Function;

pub(crate) fn function(word: &str) -> Option<Function> {
    Some(match word {
        "abs" => Function::Abs,
        "sqrt" => Function::Sqrt,
        "sin" => Function::Sin,
        "cos" => Function::Cos,
        "tan" => Function::Tan,
        "asin" => Function::Asin,
        "acos" => Function::Acos,
        "atan" => Function::Atan,
        "min" => Function::Min,
        "max" => Function::Max,
        "floor" => Function::Floor,
        "ceil" => Function::Ceil,
        "round" => Function::Round,
        _ => return None,
    })
}

pub(crate) fn reserved(word: &str) -> bool {
    matches!(word, "pi" | "PI")
        || super::design_length_unit(word)
        || super::design_angle_unit(word)
        || function(word).is_some()
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Number,
    Word,
    Name,
    Mark,
    Other,
}

fn digits(bytes: &[u8], mut i: usize) -> usize {
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        let Some(next) = i.checked_add(1_usize) else {
            break;
        };
        i = next;
    }
    i
}

fn number(bytes: &[u8]) -> usize {
    let mut i = digits(bytes, 0);
    if let Some(after_dot) = i.checked_add(1_usize).filter(|&after_dot| {
        bytes.get(i) == Some(&b'.')
            || (i != 0
                && bytes.get(i) == Some(&b',')
                && bytes.get(after_dot).is_some_and(u8::is_ascii_digit))
    }) {
        i = digits(bytes, after_dot);
    }
    if let Some(after_exp) = i
        .checked_add(1_usize)
        .filter(|_| matches!(bytes.get(i), Some(b'e' | b'E')))
    {
        i = after_exp;
        if let Some(after_sign) = i
            .checked_add(1_usize)
            .filter(|_| matches!(bytes.get(i), Some(b'+' | b'-')))
        {
            i = after_sign;
        }
        i = digits(bytes, i);
    }
    i
}

pub(crate) fn lex(text: &str) -> impl Iterator<Item = (usize, &str, Kind)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        rest = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        let start = text.len().checked_sub(rest.len())?;
        let first = rest.chars().next()?;
        let (len, kind) = match first {
            '0'..='9' | '.' => (number(rest.as_bytes()), Kind::Number),
            '+' | '-' | '*' | '/' | '^' | '(' | ')' | ',' => (1, Kind::Mark),
            '"' => {
                let mut escaped = false;
                let end = rest[1..].find(|c| {
                    let closes = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    closes
                });
                (
                    end.and_then(|i| i.checked_add(2_usize))
                        .unwrap_or(rest.len()),
                    Kind::Other,
                )
            }
            c if c.is_alphabetic() || matches!(c, '_' | '$' | '°') => {
                let end = rest
                    .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$' | '°')))
                    .unwrap_or(rest.len());
                let word = &rest[..end];
                let kind = if reserved(word) {
                    Kind::Word
                } else if word.contains(['$', '°']) || text[..start].ends_with('.') {
                    Kind::Other
                } else {
                    Kind::Name
                };
                (end, kind)
            }
            _ => (first.len_utf8(), Kind::Other),
        };
        let (part, tail) = rest.split_at(len);
        rest = tail;
        Some((start, part, kind))
    })
}
