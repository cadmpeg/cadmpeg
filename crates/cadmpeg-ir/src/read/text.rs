// SPDX-License-Identifier: Apache-2.0
//! The JSON text of a document, read for its framing.
//!
//! [`Scanner`] finds where each member of an object and each element of an
//! array starts and ends without reading its content, so a reader can read
//! each part on its own and keep every part that closes before the point
//! where the text stops being JSON. [`value`] reads one part's text into a
//! `serde_json::Value` for the reader's repairs: it keeps every copy of a
//! restated key, and replaces an invalid UTF-8 sequence in a string by
//! U+FFFD, reporting both.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use serde_json::{Map, Number, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) closed: bool,
    /// The value's JSON depth (§2.5), as far as it was read.
    pub(super) depth: usize,
}

#[derive(Debug, Clone)]
pub(super) struct Member {
    pub(super) key: String,
    pub(super) key_invalid: bool,
    pub(super) at: usize,
    pub(super) value: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stop {
    pub(super) at: usize,
    pub(super) expected: &'static str,
}

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the text stops being JSON at offset {}: expected {}",
            self.at, self.expected
        )
    }
}

pub(super) struct Scanner<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Scanner<'a> {
    pub(super) const fn new(bytes: &'a [u8], at: usize) -> Self {
        Self { bytes, at }
    }

    pub(super) const fn at(&self) -> usize {
        self.at
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn stop(&self, expected: &'static str) -> Stop {
        Stop {
            at: self.at,
            expected,
        }
    }

    fn step(&mut self) {
        if let Some(next) = self.at.checked_add(1_usize) {
            self.at = next;
        } else {
            debug_assert!(false, "scanner offset overflow");
        }
    }

    fn advance(&mut self, count: usize) -> Result<(), Stop> {
        self.at = self
            .at
            .checked_add(count)
            .ok_or_else(|| self.stop("a JSON offset within usize"))?;
        Ok(())
    }

    pub(super) fn whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.step();
        }
    }

    fn eat(&mut self, byte: u8, expected: &'static str) -> Result<(), Stop> {
        self.whitespace();
        if self.peek() == Some(byte) {
            self.advance(1_usize)?;
            Ok(())
        } else {
            Err(self.stop(expected))
        }
    }

    pub(super) fn next_is(&mut self, byte: u8) -> bool {
        self.whitespace();
        self.peek() == Some(byte)
    }

    pub(super) fn string(&mut self) -> Result<(String, bool), Stop> {
        self.eat(b'"', "a string")?;
        let mut raw = Vec::new();
        let mut invalid = false;
        loop {
            let Some(byte) = self.peek() else {
                return Err(self.stop("the end of a string"));
            };
            match byte {
                b'"' => {
                    self.advance(1_usize)?;
                    break;
                }
                b'\\' => {
                    self.advance(1_usize)?;
                    let escaped = match self.peek() {
                        Some(b'"') => b'"',
                        Some(b'\\') => b'\\',
                        Some(b'/') => b'/',
                        Some(b'b') => 0x08,
                        Some(b'f') => 0x0c,
                        Some(b'n') => b'\n',
                        Some(b'r') => b'\r',
                        Some(b't') => b'\t',
                        Some(b'u') => {
                            self.advance(1_usize)?;
                            let unit = self.hex4()?;
                            let scalar = self.surrogate_pair(unit)?;
                            let character = scalar.unwrap_or_else(|| {
                                invalid = true;
                                char::REPLACEMENT_CHARACTER
                            });
                            let mut buffer = [0_u8; 4];
                            raw.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
                            continue;
                        }
                        _ => return Err(self.stop("an escape")),
                    };
                    self.advance(1_usize)?;
                    raw.push(escaped);
                }
                0x00..=0x1f => return Err(self.stop("a string character")),
                _ => {
                    self.advance(1_usize)?;
                    raw.push(byte);
                }
            }
        }
        match String::from_utf8(raw) {
            Ok(text) => Ok((text, invalid)),
            Err(error) => Ok((String::from_utf8_lossy(error.as_bytes()).into_owned(), true)),
        }
    }

    fn hex4(&mut self) -> Result<u32, Stop> {
        let end = self
            .at
            .checked_add(4_usize)
            .ok_or_else(|| self.stop("four hex digits"))?;
        let digits = self
            .bytes
            .get(self.at..end)
            .ok_or_else(|| self.stop("four hex digits"))?;
        let mut unit = 0_u32;
        for digit in digits {
            let value = char::from(*digit)
                .to_digit(16)
                .ok_or_else(|| self.stop("four hex digits"))?;
            unit = unit
                .checked_mul(16_u32)
                .and_then(|shifted| shifted.checked_add(value))
                .ok_or_else(|| self.stop("four hex digits"))?;
        }
        self.at = end;
        Ok(unit)
    }

    fn surrogate_pair(&mut self, unit: u32) -> Result<Option<char>, Stop> {
        if !(0xd800..0xdc00).contains(&unit) {
            return Ok(char::from_u32(unit));
        }
        let Some(escape_end) = self.at.checked_add(2_usize) else {
            return Ok(None);
        };
        if self.bytes.get(self.at..escape_end) != Some(b"\\u") {
            return Ok(None);
        }
        let resume = self.at;
        self.at = escape_end;
        let low = self.hex4()?;
        if !(0xdc00..0xe000).contains(&low) {
            self.at = resume;
            return Ok(None);
        }
        let scalar = unit
            .checked_sub(0xd800_u32)
            .and_then(|high| high.checked_shl(10_u32))
            .and_then(|high| 0x10000_u32.checked_add(high))
            .and_then(|base| base.checked_add(low.checked_sub(0xdc00_u32)?))
            .and_then(char::from_u32);
        Ok(scalar)
    }

    fn literal(&mut self, text: &'static [u8]) -> Result<(), Stop> {
        let Some(end) = self.at.checked_add(text.len()) else {
            return Err(self.stop("a JSON value"));
        };
        if self.bytes.get(self.at..end) == Some(text) {
            self.at = end;
            Ok(())
        } else {
            Err(self.stop("a JSON value"))
        }
    }

    fn number(&mut self) -> Result<&'a str, Stop> {
        let start = self.at;
        if self.peek() == Some(b'-') {
            self.advance(1_usize)?;
        }
        match self.peek() {
            Some(b'0') => self.advance(1_usize)?,
            Some(b'1'..=b'9') => self.digits(),
            _ => return Err(self.stop("a digit")),
        }
        if self.peek() == Some(b'.') {
            self.advance(1_usize)?;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.stop("a digit"));
            }
            self.digits();
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.advance(1_usize)?;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.advance(1_usize)?;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.stop("a digit"));
            }
            self.digits();
        }
        Ok(std::str::from_utf8(&self.bytes[start..self.at]).unwrap_or_default())
    }

    fn digits(&mut self) {
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.step();
        }
    }

    fn scalar(&mut self) -> Result<(), Stop> {
        match self.peek() {
            Some(b'"') => self.string().map(drop),
            Some(b't') => self.literal(b"true"),
            Some(b'f') => self.literal(b"false"),
            Some(b'n') => self.literal(b"null"),
            Some(b'-' | b'0'..=b'9') => self.number().map(drop),
            _ => Err(self.stop("a JSON value")),
        }
    }

    pub(super) fn value(&mut self) -> Span {
        self.whitespace();
        let start = self.at;
        let mut open: Vec<u8> = Vec::new();
        let mut depth = 0;
        let closed = self.walk(&mut open, &mut depth).is_ok();
        Span {
            start,
            end: self.at,
            closed,
            depth,
        }
    }

    fn walk(&mut self, open: &mut Vec<u8>, depth: &mut usize) -> Result<(), Stop> {
        loop {
            self.whitespace();
            match self.peek() {
                Some(byte @ (b'{' | b'[')) => {
                    self.advance(1_usize)?;
                    open.push(if byte == b'{' { b'}' } else { b']' });
                    *depth = (*depth).max(open.len());
                    self.whitespace();
                    if self.peek() == open.last().copied() {
                        self.advance(1_usize)?;
                        open.pop();
                    } else {
                        if byte == b'{' {
                            self.string()?;
                            self.eat(b':', "`:`")?;
                        }
                        continue;
                    }
                }
                _ => self.scalar()?,
            }
            loop {
                let Some(&close) = open.last() else {
                    return Ok(());
                };
                self.whitespace();
                match self.peek() {
                    Some(b',') => {
                        self.advance(1_usize)?;
                        if close == b'}' {
                            self.string()?;
                            self.eat(b':', "`:`")?;
                        }
                        break;
                    }
                    Some(byte) if byte == close => {
                        self.advance(1_usize)?;
                        open.pop();
                    }
                    _ => return Err(self.stop("`,` or the end of a container")),
                }
            }
        }
    }

    pub(super) fn members(&mut self) -> (Vec<Member>, Option<Stop>) {
        let mut members = Vec::new();
        let stop = self.members_into(&mut members).err();
        (members, stop)
    }

    fn members_into(&mut self, members: &mut Vec<Member>) -> Result<(), Stop> {
        self.delimited((b'{', "an object"), (b'}', "`,` or `}`"), |scanner| {
            scanner.whitespace();
            let at = scanner.at;
            let (key, key_invalid) = scanner.string()?;
            scanner.eat(b':', "`:`")?;
            let value = scanner.value();
            let closed = value.closed;
            members.push(Member {
                key,
                key_invalid,
                at,
                value,
            });
            Ok(closed)
        })
    }

    pub(super) fn elements(&mut self) -> (Vec<Span>, Option<Stop>) {
        let mut elements = Vec::new();
        let stop = self.elements_into(&mut elements).err();
        (elements, stop)
    }

    fn elements_into(&mut self, elements: &mut Vec<Span>) -> Result<(), Stop> {
        self.delimited((b'[', "an array"), (b']', "`,` or `]`"), |scanner| {
            let element = scanner.value();
            let closed = element.closed;
            elements.push(element);
            Ok(closed)
        })
    }

    fn delimited(
        &mut self,
        (open, opening): (u8, &'static str),
        (close, separator): (u8, &'static str),
        mut item: impl FnMut(&mut Self) -> Result<bool, Stop>,
    ) -> Result<(), Stop> {
        self.eat(open, opening)?;
        if self.next_is(close) {
            self.advance(1_usize)?;
            return Ok(());
        }
        loop {
            if !item(self)? {
                return Err(self.stop("a JSON value"));
            }
            self.whitespace();
            match self.peek() {
                Some(b',') => self.advance(1_usize)?,
                Some(byte) if byte == close => {
                    self.advance(1_usize)?;
                    return Ok(());
                }
                _ => return Err(self.stop(separator)),
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Found {
    Replaced(usize),
    Restated(String),
    Conflicting {
        key: String,
        copies: Vec<(usize, usize)>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Unreadable {
    Text(Stop),
    Key(usize),
    Id(usize),
    Number(usize),
}

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(stop) => stop.fmt(f),
            Self::Key(at) => write!(f, "the key at offset {at} holds an invalid UTF-8 sequence"),
            Self::Id(at) => write!(f, "the id at offset {at} holds an invalid UTF-8 sequence"),
            Self::Number(at) => {
                write!(
                    f,
                    "the number at offset {at} is past the range of a 64-bit float"
                )
            }
        }
    }
}

/// Reads the value that `span` frames. The span's depth is within §2.5's
/// bound, which bounds the recursion.
pub(super) fn value(bytes: &[u8], span: Span, found: &mut Vec<Found>) -> Result<Value, Unreadable> {
    let mut scanner = Scanner::new(bytes, span.start);
    scanner.read(found, None)
}

impl Scanner<'_> {
    fn read(&mut self, found: &mut Vec<Found>, member: Option<&str>) -> Result<Value, Unreadable> {
        self.whitespace();
        let at = self.at;
        match self.peek() {
            Some(b'{') => self.read_object(found),
            Some(b'[') => {
                self.advance(1_usize).map_err(Unreadable::Text)?;
                let mut values = Vec::new();
                if self.next_is(b']') {
                    self.advance(1_usize).map_err(Unreadable::Text)?;
                    return Ok(Value::Array(values));
                }
                loop {
                    values.push(self.read(found, None)?);
                    self.whitespace();
                    match self.peek() {
                        Some(b',') => self.advance(1_usize).map_err(Unreadable::Text)?,
                        Some(b']') => {
                            self.advance(1_usize).map_err(Unreadable::Text)?;
                            return Ok(Value::Array(values));
                        }
                        _ => return Err(Unreadable::Text(self.stop("`,` or `]`"))),
                    }
                }
            }
            Some(b'"') => {
                let (text, invalid) = self.string().map_err(Unreadable::Text)?;
                if invalid {
                    if member == Some("id") || crate::ids::is_valid_identity(&text) {
                        return Err(Unreadable::Id(at));
                    }
                    found.push(Found::Replaced(at));
                }
                Ok(Value::String(text))
            }
            Some(b'-' | b'0'..=b'9') => {
                let text = self.number().map_err(Unreadable::Text)?;
                number(text).ok_or(Unreadable::Number(at))
            }
            _ => {
                self.scalar().map_err(Unreadable::Text)?;
                Ok(match self.bytes[at] {
                    b't' => Value::Bool(true),
                    b'f' => Value::Bool(false),
                    _ => Value::Null,
                })
            }
        }
    }

    fn read_object(&mut self, found: &mut Vec<Found>) -> Result<Value, Unreadable> {
        self.advance(1_usize).map_err(Unreadable::Text)?;
        let mut copies: Vec<(String, (usize, usize), Value)> = Vec::new();
        if self.next_is(b'}') {
            self.advance(1_usize).map_err(Unreadable::Text)?;
        } else {
            loop {
                self.whitespace();
                let at = self.at;
                let (key, invalid) = self.string().map_err(Unreadable::Text)?;
                if invalid {
                    return Err(Unreadable::Key(at));
                }
                self.eat(b':', "`:`").map_err(Unreadable::Text)?;
                let value = self.read(found, Some(&key))?;
                copies.push((key, (at, self.at), value));
                self.whitespace();
                match self.peek() {
                    Some(b',') => self.advance(1_usize).map_err(Unreadable::Text)?,
                    Some(b'}') => {
                        self.advance(1_usize).map_err(Unreadable::Text)?;
                        break;
                    }
                    _ => return Err(Unreadable::Text(self.stop("`,` or `}`"))),
                }
            }
        }
        let mut object = Map::new();
        let mut extents: std::collections::BTreeMap<String, Vec<(usize, usize)>> =
            std::collections::BTreeMap::new();
        let mut conflicting = std::collections::BTreeSet::new();
        for (key, extent, value) in copies {
            extents.entry(key.clone()).or_default().push(extent);
            match object.get(&key) {
                Some(held) if *held == value => found.push(Found::Restated(key)),
                Some(_) => {
                    conflicting.insert(key);
                }
                None => {
                    object.insert(key, value);
                }
            }
        }
        for key in conflicting {
            object.remove(&key);
            found.push(Found::Conflicting {
                copies: extents.remove(&key).unwrap_or_default(),
                key,
            });
        }
        Ok(Value::Object(object))
    }
}

fn number(text: &str) -> Option<Value> {
    if text != "-0" && !text.contains(['.', 'e', 'E']) {
        if let Ok(value) = text.parse::<u64>() {
            return Some(Value::Number(value.into()));
        }
        if let Ok(value) = text.parse::<i64>() {
            return Some(Value::Number(value.into()));
        }
    }
    let value = text.parse::<f64>().ok()?;
    Number::from_f64(value).map(Value::Number)
}

#[cfg(test)]
mod tests;
