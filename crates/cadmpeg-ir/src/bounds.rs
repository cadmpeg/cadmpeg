// SPDX-License-Identifier: Apache-2.0
//! The two depth bounds of a CADIR document (§2.5).
//!
//! A document nests at most [`MAX_DOCUMENT_DEPTH`] levels of JSON, the root
//! object included: a scalar is no level, and an array or object is one more
//! than its deepest member. An expression's tree is at most
//! [`MAX_EXPRESSION_DEPTH`] levels deep: a leaf is one level, and a node is
//! one more than its deepest operand. Neither bound is a setting (§2.8).
//!
//! Reading refuses text that passes the document bound before a parser
//! recurses into it ([`admit_text`]), and refuses an expression past its
//! bound where it parses one. `crate::past_bounds` finds the records of a
//! document past a bound.

use std::cell::Cell;

/// The deepest JSON a CADIR document holds, the root object included.
// resource-cap: MAX_DOCUMENT_DEPTH = 1
pub const MAX_DOCUMENT_DEPTH: usize = 128;

/// The deepest expression tree a CADIR document holds, a leaf being one level.
// resource-cap: MAX_EXPRESSION_DEPTH = 1
pub const MAX_EXPRESSION_DEPTH: usize = 64;

pub(crate) const DIGEST_WALK_DEPTH: u64 = 256;

pub(crate) fn read_json<'a, T: serde::Deserialize<'a>>(
    text: &'a str,
) -> Result<T, serde_json::Error> {
    let mut deserializer = deserializer(text)?;
    let value = T::deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(value)
}

/// A parser of `text`. Text that nests deeper than [`MAX_DOCUMENT_DEPTH`] is
/// refused before a parser recurses into it, and the parser keeps no
/// recursion limit of its own, so a document at the bound reads. The caller
/// checks for trailing text with [`serde_json::Deserializer::end`].
///
/// # Errors
///
/// Refuses text past the bound.
pub(crate) fn deserializer(
    text: &str,
) -> Result<serde_json::Deserializer<serde_json::de::StrRead<'_>>, serde_json::Error> {
    admit_text(text).map_err(serde::de::Error::custom)?;
    Ok(cadmpeg_core::serde_erase::str_deserializer(text))
}

fn admit_text(text: &str) -> Result<(), String> {
    if text_depth(text) > MAX_DOCUMENT_DEPTH {
        return Err(format!(
            "the document nests deeper than the {MAX_DOCUMENT_DEPTH} levels of a CADIR document"
        ));
    }
    Ok(())
}

pub(crate) const fn build_delim_table(comma: bool, line: bool) -> [bool; 256] {
    let mut table = [false; 256];
    let mut i = 0;
    while i < 256 {
        table[i] = matches!(i, 0x22 | 0x7b | 0x5b | 0x7d | 0x5d)
            || (comma && i == 0x2c)
            || (line && i == 0x0a);
        i += 1;
    }
    table
}

pub(crate) const DEEP_DELIM: [bool; 256] = build_delim_table(false, false);

/// Incremental JSON nesting scanner tracking string/escape state and depth
/// across arbitrary byte chunks.
#[derive(Debug, Default)]
pub(crate) struct Scan {
    pub(crate) depth: usize,
    pub(crate) deepest: usize,
    pub(crate) string: bool,
    pub(crate) escaped: bool,
}

impl Scan {
    pub(crate) fn byte(&mut self, byte: u8) {
        if self.string {
            if self.escaped {
                self.escaped = false;
            } else if byte == b'\\' {
                self.escaped = true;
            } else if byte == b'"' {
                self.string = false;
            }
            return;
        }
        match byte {
            b'"' => self.string = true,
            b'{' | b'[' => {
                self.depth += 1;
                self.deepest = self.deepest.max(self.depth);
            }
            b'}' | b']' => {
                if let Some(next) = self.depth.checked_sub(1) {
                    self.depth = next;
                }
            }
            _ => {}
        }
    }

    /// Advances past a JSON string starting at `start` (pointing at `b'"'`),
    /// returning the index after the closing quote or `bytes.len()` if
    /// unterminated.
    pub(crate) fn skip_string(&mut self, bytes: &[u8], start: usize) -> usize {
        let Some(mut pos) = start.checked_add(1) else {
            self.string = true;
            return bytes.len();
        };
        while pos < bytes.len() {
            let Some(hit) = memchr::memchr2(b'"', b'\\', &bytes[pos..]) else {
                self.string = true;
                return bytes.len();
            };
            if bytes[pos + hit] == b'\\' {
                pos = match pos.checked_add(hit).and_then(|at| at.checked_add(2)) {
                    Some(next) if next < bytes.len() => next,
                    Some(next) if next == bytes.len() => {
                        self.string = true;
                        return bytes.len();
                    }
                    _ => {
                        self.string = true;
                        self.escaped = true;
                        return bytes.len();
                    }
                };
            } else {
                self.string = false;
                self.escaped = false;
                return pos + hit + 1;
            }
        }
        self.string = true;
        bytes.len()
    }

    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        let mut pos = 0;
        while pos < bytes.len() {
            if self.string {
                self.byte(bytes[pos]);
                pos += 1;
                continue;
            }
            while pos < bytes.len() && !DEEP_DELIM[usize::from(bytes[pos])] {
                pos += 1;
            }
            if pos >= bytes.len() {
                break;
            }
            if bytes[pos] == b'"' {
                pos = self.skip_string(bytes, pos);
            } else {
                self.byte(bytes[pos]);
                pos += 1;
            }
        }
    }
}

/// The depth of JSON text (§2.5), read without parsing it.
#[doc(hidden)]
pub fn text_depth(text: &str) -> usize {
    let mut scan = Scan::default();
    scan.feed(text.as_bytes());
    scan.deepest
}

thread_local! {
    static EXPRESSION_PAST: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn note_expression_past() {
    EXPRESSION_PAST.with(|past| past.set(true));
}

pub(crate) fn take_expression_past() -> bool {
    EXPRESSION_PAST.with(|past| past.replace(false))
}

#[inline]
pub(crate) fn expression_noted() -> bool {
    EXPRESSION_PAST.with(Cell::get)
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Balanced {
    Value { depth: usize },
    Records { depth: usize, count: usize },
}

thread_local! {
    static BALANCED: Cell<Option<(usize, Balanced)>> = const { Cell::new(None) };
}

pub(crate) fn note_balanced(len: usize, depth: usize) {
    BALANCED.with(|balanced| balanced.set(Some((len, Balanced::Value { depth }))));
}

pub(crate) fn note_records(len: usize, depth: usize, count: usize) {
    BALANCED.with(|balanced| balanced.set(Some((len, Balanced::Records { depth, count }))));
}

pub(crate) fn clear_balanced() {
    BALANCED.with(|balanced| balanced.set(None));
}

#[inline]
pub(crate) fn balanced_noted() -> bool {
    BALANCED.with(|balanced| balanced.get().is_some())
}

pub(crate) fn take_balanced(len: usize) -> Option<Balanced> {
    BALANCED.with(|balanced| match balanced.get() {
        Some((noted, stated)) if noted == len => {
            balanced.set(None);
            Some(stated)
        }
        _ => None,
    })
}

thread_local! {
    static EXPRESSION_REFUSED: Cell<bool> = const { Cell::new(false) };
}

/// Notes that the text of an expression deeper than
/// [`MAX_EXPRESSION_DEPTH`] was refused. The CADIR reader gives up the record
/// that holds it as undecoded (§3.3).
pub(crate) fn note_expression_refused() {
    EXPRESSION_REFUSED.with(|refused| refused.set(true));
}

pub(crate) fn take_expression_refused() -> bool {
    EXPRESSION_REFUSED.with(|refused| refused.replace(false))
}

/// The depth bound of §2.5 that a record or a document passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    /// [`MAX_DOCUMENT_DEPTH`].
    Document,
    /// [`MAX_EXPRESSION_DEPTH`].
    Expression,
}

impl Bound {
    pub(crate) fn describe(self) -> String {
        match self {
            Self::Document => {
                format!("nests deeper than the {MAX_DOCUMENT_DEPTH} levels of a CADIR document")
            }
            Self::Expression => format!(
                "holds an expression deeper than the {MAX_EXPRESSION_DEPTH} levels of an expression"
            ),
        }
    }
}

#[cfg(test)]
mod tests;
