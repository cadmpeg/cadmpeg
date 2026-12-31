// SPDX-License-Identifier: Apache-2.0
//! One equation-manager line (`docs/formats/sldprt.md`): a comment that opens
//! with an apostrophe, or a double-quoted name, `=`, and an expression, which
//! an apostrophe outside double quotes ends before a trailing comment.

use crate::equation::quoted_name;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Line {
    pub(super) name: String,
    pub(super) expression: String,
    pub(super) segments: Vec<Segment>,
    pub(super) comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Segment {
    Text(String),
    Name(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Parsed {
    Comment,
    Line(Line),
    Malformed,
}

pub(super) fn parse(text: &str) -> Parsed {
    let text = text.trim_start();
    if text.starts_with('\'') {
        return Parsed::Comment;
    }
    let Some((name, rest)) = quoted_name(text) else {
        return Parsed::Malformed;
    };
    let Some(rest) = rest.trim_start().strip_prefix('=') else {
        return Parsed::Malformed;
    };
    let (expression, comment) = match comment_start(rest) {
        Some(at) => {
            let Some((expr, rest_after)) = rest.split_at_checked(at) else {
                return Parsed::Malformed;
            };
            (expr, rest_after.strip_prefix('\'').map(str::trim))
        }
        None => (rest, None),
    };
    let expression = expression.trim();
    let Some(segments) = segments(expression) else {
        return Parsed::Malformed;
    };
    if expression.is_empty() {
        return Parsed::Malformed;
    }
    Parsed::Line(Line {
        name: name.into_owned(),
        expression: expression.to_owned(),
        segments,
        comment: comment
            .filter(|comment| !comment.is_empty())
            .map(str::to_owned),
    })
}

fn comment_start(text: &str) -> Option<usize> {
    let mut quoted = false;
    for (at, character) in text.char_indices() {
        match character {
            '"' => quoted = !quoted,
            '\'' if !quoted => return Some(at),
            _ => {}
        }
    }
    None
}

fn segments(expression: &str) -> Option<Vec<Segment>> {
    let mut segments = Vec::new();
    let mut rest = expression;
    while let Some(at) = rest.find('"') {
        if at > 0 {
            segments.push(Segment::Text(rest[..at].to_owned()));
        }
        let (name, after) = quoted_name(&rest[at..])?;
        segments.push(Segment::Name(name.into_owned()));
        rest = after;
    }
    if !rest.is_empty() {
        segments.push(Segment::Text(rest.to_owned()));
    }
    Some(segments)
}
