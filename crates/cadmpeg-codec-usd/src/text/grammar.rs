// SPDX-License-Identifier: Apache-2.0
//! Recursive-descent parser for the USDA grammar (spec §2 to §7).
//!
//! Each method consumes one grammar rule and no padding outside it, except
//! the separator rules, which consume their own padding. Padding classes
//! follow §2.1: inline, single-line, and multiline.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::hex_value;
use cadmpeg_core::CodecError;

use super::syntax::{
    AttributeField, AttributeSpec, AttributeValue, Dictionary, DictionaryEntry, DictionaryValue,
    Layer, ListOp, MetaItem, MetaValue, Number, Packing, PathList, PrimBody, PrimSpec,
    PropertySpec, Reference, RelationshipField, RelationshipSpec, Specifier, SubLayer, TimeSample,
    Value, Variability, Variant, VariantSet,
};

/// The keywords of §2.5.
const KEYWORDS: &[&str] = &[
    "add",
    "AnimationBlock",
    "append",
    "bezier",
    "class",
    "config",
    "connect",
    "curve",
    "custom",
    "customData",
    "default",
    "def",
    "delete",
    "dictionary",
    "displayUnit",
    "doc",
    "held",
    "hermite",
    "inherits",
    "kind",
    "linear",
    "loop",
    "nameChildren",
    "None",
    "none",
    "offset",
    "oscillate",
    "over",
    "payload",
    "permission",
    "post",
    "pre",
    "prefixSubstitutions",
    "prepend",
    "properties",
    "references",
    "relocates",
    "rel",
    "reorder",
    "rootPrims",
    "repeat",
    "reset",
    "scale",
    "sloped",
    "subLayers",
    "suffixSubstitutions",
    "specializes",
    "spline",
    "symmetryArguments",
    "symmetryFunction",
    "timeSamples",
    "uniform",
    "variantSet",
    "variantSets",
    "variants",
    "varying",
];

/// Metadata key that a bare documentation string sets (§4.1).
pub(crate) const DOCUMENTATION_KEY: &str = "documentation";

fn is_keyword(word: &str) -> bool {
    KEYWORDS.contains(&word)
}

pub(crate) const STORED: char = '\u{3}';

/// The syntax error that ends the reading of a layer, and the offset of the
/// first byte that no prim of the layer holds.
pub(crate) struct Cut {
    pub(crate) offset: usize,
    pub(crate) error: CodecError,
}

fn encoding_error(error: std::str::Utf8Error) -> CodecError {
    CodecError::malformed(format_args!(
        "usda: byte {} is not valid UTF-8",
        error.valid_up_to()
    ))
}

const SPECIFIERS: &[(&str, Specifier)] = &[
    ("def", Specifier::Def),
    ("over", Specifier::Over),
    ("class", Specifier::Class),
];

/// The byte offset of the closing quote of a string starting at `start`
/// (pointing at the opening quote), or the reason it fails to close.
fn scan_quoted_end(text: &str, start: usize, triple: bool) -> Result<usize, &'static str> {
    let bytes = text.as_bytes();
    let quote = *bytes.get(start).ok_or("a closing quote")?;
    let width = if triple { 3 } else { 1 };
    let mut pos = start.checked_add(width).ok_or("a closing quote")?;
    while let Some(&byte) = bytes.get(pos) {
        if byte == b'\\' {
            let next = pos.checked_add(1).ok_or("a closing quote")?;
            let step = if matches!(bytes.get(next), Some(b'\\')) || bytes.get(next) == Some(&quote)
            {
                2
            } else {
                1
            };
            pos = pos.checked_add(step).ok_or("a closing quote")?;
        } else if byte == quote {
            let close = if triple {
                let first = pos.checked_add(1).and_then(|at| bytes.get(at));
                let second = pos.checked_add(2).and_then(|at| bytes.get(at));
                first == Some(&quote) && second == Some(&quote)
            } else {
                true
            };
            if close {
                return Ok(pos);
            }
            pos = pos.checked_add(1).ok_or("a closing quote")?;
        } else if !triple && matches!(byte, b'\n' | b'\r') {
            return Err("a closing quote on the same line");
        } else {
            let step = text
                .get(pos..)
                .and_then(|tail| tail.chars().next())
                .map_or(1, char::len_utf8);
            pos = pos.checked_add(step).ok_or("a closing quote")?;
        }
    }
    Err("a closing quote")
}

/// The byte offset right after an asset path (`@...@` or `@@@...@@@`) starting
/// at `start`.
fn scan_asset_end(text: &str, start: usize) -> Result<(usize, usize), &'static str> {
    let rest = text.get(start..).ok_or("an asset path")?;
    if let Some(after) = rest.strip_prefix("@@@") {
        let mut pos = 0_usize;
        while let Some(tail) = after.get(pos..) {
            if tail.starts_with("\\@@@") {
                pos = pos.checked_add(4).ok_or("`@@@` to close the asset path")?;
            } else if tail.starts_with("@@@") {
                let run = tail.bytes().take_while(|byte| *byte == b'@').count();
                let kept = run
                    .min(5)
                    .checked_sub(3)
                    .ok_or("`@@@` to close the asset path")?;
                let end = start
                    .checked_add(3)
                    .and_then(|base| base.checked_add(pos))
                    .and_then(|base| base.checked_add(kept))
                    .ok_or("`@@@` to close the asset path")?;
                let next = end.checked_add(3).ok_or("`@@@` to close the asset path")?;
                return Ok((end, next));
            } else if tail.starts_with(['\n', '\r']) {
                return Err("`@@@` on the same line");
            } else {
                let step = tail.chars().next().map_or(1, char::len_utf8);
                pos = pos
                    .checked_add(step)
                    .ok_or("`@@@` to close the asset path")?;
            }
        }
        return Err("`@@@` to close the asset path");
    }
    let after = rest.strip_prefix('@').ok_or("an asset path")?;
    let mut pos = 0_usize;
    while let Some(byte) = after.as_bytes().get(pos) {
        match byte {
            b'@' => {
                let end = start
                    .checked_add(1)
                    .and_then(|base| base.checked_add(pos))
                    .ok_or("`@` to close the asset path")?;
                let next = end.checked_add(1).ok_or("`@` to close the asset path")?;
                return Ok((end, next));
            }
            b'\n' | b'\r' => return Err("`@` to close the asset path"),
            _ => {
                let step = after
                    .get(pos..)
                    .and_then(|tail| tail.chars().next())
                    .map_or(1, char::len_utf8);
                pos = pos.checked_add(step).ok_or("`@` to close the asset path")?;
            }
        }
    }
    Err("`@` to close the asset path")
}

/// Reads the `(type_name, name)` of a trimmed prim header line using the
/// grammar's specifier and string rules.
pub(crate) fn scan_prim_head(line: &str) -> Option<(&str, &str)> {
    let end = line.find([' ', '\t'])?;
    let (keyword, rest) = line.split_at(end);
    SPECIFIERS.iter().find(|(word, _)| *word == keyword)?;
    let rest = rest.trim_start_matches([' ', '\t']);
    let quote_offset = rest.find(['"', '\''])?;
    let kind = rest.get(..quote_offset)?.trim();
    let end = scan_quoted_end(rest, quote_offset, false).ok()?;
    Some((kind, rest.get(quote_offset.checked_add(1)?..end)?))
}

/// Returns every absolute `<path>` target outside quoted strings and asset
/// paths on `line`.
pub(crate) fn scan_path_targets(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0_usize;
    while let Some(&byte) = bytes.get(pos) {
        match byte {
            b'"' | b'\'' => {
                let first = pos.checked_add(1).and_then(|at| bytes.get(at));
                let second = pos.checked_add(2).and_then(|at| bytes.get(at));
                let triple = first == Some(&byte) && second == Some(&byte);
                let width = if triple { 3 } else { 1 };
                let Some(next) = scan_quoted_end(line, pos, triple)
                    .ok()
                    .and_then(|end| end.checked_add(width))
                else {
                    break;
                };
                pos = next;
            }
            b'@' => {
                let next = match scan_asset_end(line, pos) {
                    Ok((_, next)) => Some(next),
                    Err(_) => pos.checked_add(1),
                };
                let Some(next) = next else {
                    break;
                };
                pos = next;
            }
            b'<' => {
                let Some(body_start) = pos.checked_add(1) else {
                    break;
                };
                let Some(rest) = line.get(body_start..) else {
                    break;
                };
                if let Some(length) = rest.find('>') {
                    let Some(target) = rest.get(..length) else {
                        break;
                    };
                    if target.starts_with('/') {
                        out.push(target);
                    }
                    let Some(next) = length.checked_add(2).and_then(|step| pos.checked_add(step))
                    else {
                        break;
                    };
                    pos = next;
                } else {
                    break;
                }
            }
            _ => {
                let Some(next) = pos.checked_add(1) else {
                    break;
                };
                pos = next;
            }
        }
    }
    out
}

/// Reads a layer up to its first syntax error. An error before the end of
/// the first prim refuses the layer.
pub(crate) fn read_layer(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<(Layer, Option<Cut>), CodecError> {
    let (text, encoding) = match std::str::from_utf8(bytes) {
        Ok(text) => (text, None),
        Err(error) => {
            let valid = bytes.get(..error.valid_up_to()).unwrap_or_default();
            let text = std::str::from_utf8(valid).unwrap_or_default();
            (text, Some(encoding_error(error)))
        }
    };
    let mut parser = Parser::new(ctx, text, Vec::new());
    let read = parser.layer();
    let (mut layer, cut) = match (encoding.filter(|_| parser.at_end()), read) {
        (None, read) => (read?, parser.cut),
        (Some(error), Ok(layer)) if !layer.prims.is_empty() => {
            let offset = parser.cut.map_or(text.len(), |cut| cut.offset);
            (layer, Some(Cut { offset, error }))
        }
        (Some(error), Ok(_) | Err(CodecError::Malformed(_))) | (_, Err(error)) => {
            return Err(error)
        }
    };
    layer.cut = cut.is_some();
    Ok((layer, cut))
}

/// Reads a layer that this crate wrote, whose `stored` values stand outside
/// the text.
pub(crate) fn parse_written_layer(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    stored: Vec<Value>,
) -> Result<Layer, CodecError> {
    let text = std::str::from_utf8(bytes).map_err(encoding_error)?;
    let mut parser = Parser::new(ctx, text, stored);
    let layer = parser.layer()?;
    match parser.cut {
        Some(cut) => Err(cut.error),
        None => Ok(layer),
    }
}

struct Parser<'c, 'a, 't> {
    ctx: &'c DecodeContext<'a>,
    text: &'t str,
    bytes: &'t [u8],
    pos: usize,
    stored: Vec<Option<Value>>,
    cut: Option<Cut>,
}

type Parsed<T> = Result<T, CodecError>;

impl<'c, 'a, 't> Parser<'c, 'a, 't> {
    fn new(ctx: &'c DecodeContext<'a>, text: &'t str, stored: Vec<Value>) -> Self {
        Self {
            ctx,
            text,
            bytes: text.as_bytes(),
            pos: 0,
            stored: stored.into_iter().map(Some).collect(),
            cut: None,
        }
    }

    /// Ends the layer at a syntax error in the bytes from `offset`, where
    /// complete prims before it are `kept`.
    fn end_at(&mut self, offset: usize, error: CodecError, kept: bool) -> Parsed<()> {
        if !kept || !matches!(error, CodecError::Malformed(_)) {
            return Err(error);
        }
        self.cut = Some(Cut { offset, error });
        Ok(())
    }

    fn fail<T>(&self, expected: &str) -> Parsed<T> {
        Err(self.error_at(self.pos, expected))
    }

    fn error_at(&self, offset: usize, expected: &str) -> CodecError {
        let before = self.bytes.get(..offset).unwrap_or(self.bytes);
        let line = before.iter().try_fold(1_usize, |count, byte| {
            if *byte == b'\n' {
                count.checked_add(1)
            } else {
                Some(count)
            }
        });
        let column = before
            .iter()
            .rev()
            .take_while(|byte| **byte != b'\n')
            .count()
            .checked_add(1);
        match (line, column) {
            (Some(line), Some(column)) => CodecError::malformed(format_args!(
                "usda: line {line} column {column}: expected {expected}"
            )),
            _ => CodecError::malformed(format_args!("usda: offset overflow: expected {expected}")),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<u8> {
        self.pos
            .checked_add(ahead)
            .and_then(|index| self.bytes.get(index).copied())
    }

    fn rest(&self) -> &'t str {
        self.text.get(self.pos..).unwrap_or("")
    }

    fn at_end(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    fn advance(&mut self, count: usize) -> Parsed<()> {
        let next = self
            .pos
            .checked_add(count)
            .filter(|next| *next <= self.bytes.len())
            .ok_or_else(|| self.error_at(self.pos, "input offset within bounds"))?;
        self.pos = next;
        Ok(())
    }

    fn eat(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            if let Some(next) = self
                .pos
                .checked_add(1)
                .filter(|next| *next <= self.bytes.len())
            {
                self.pos = next;
                return true;
            }
        }
        false
    }

    fn require(&mut self, byte: u8, expected: &str) -> Parsed<()> {
        if self.eat(byte) {
            Ok(())
        } else {
            self.fail(expected)
        }
    }

    fn is_line_end(byte: u8) -> bool {
        matches!(byte, b'\n' | b'\r')
    }

    fn is_statement_end(byte: u8) -> bool {
        byte == b';' || Self::is_line_end(byte)
    }

    fn block_comment(&mut self) -> Parsed<bool> {
        if !self.starts_with("/*") {
            return Ok(false);
        }
        let start = self.pos;
        self.advance(2)?;
        match self.rest().find("*/") {
            Some(end) => {
                let step = end
                    .checked_add(2)
                    .ok_or_else(|| self.error_at(start, "`*/` to close the block comment"))?;
                self.advance(step)?;
                Ok(true)
            }
            None => Err(self.error_at(start, "`*/` to close the block comment")),
        }
    }

    fn line_comment(&mut self) -> bool {
        if self.peek() == Some(b'#') || self.starts_with("//") {
            while let Some(byte) = self.peek() {
                if Self::is_line_end(byte) {
                    break;
                }
                let Some(next) = self.pos.checked_add(1) else {
                    break;
                };
                self.pos = next;
            }
            true
        } else {
            false
        }
    }

    fn skip(&mut self, padding: Padding) -> Parsed<()> {
        loop {
            match self.peek() {
                Some(b' ' | b'\t') => self.advance(1)?,
                Some(byte) if padding == Padding::Lines && Self::is_line_end(byte) => {
                    self.advance(1)?;
                }
                Some(b'/') if self.block_comment()? => {}
                Some(b'#' | b'/') if padding != Padding::Inline && self.line_comment() => {}
                _ => return Ok(()),
            }
        }
    }

    /// Skips `padding` before a byte that `accept` takes. Consumes nothing
    /// when another byte follows the padding.
    fn skip_to(&mut self, padding: Padding, accept: impl FnOnce(u8) -> bool) -> Parsed<bool> {
        let start = self.pos;
        self.skip(padding)?;
        let found = self.peek().is_some_and(accept);
        if !found {
            self.pos = start;
        }
        Ok(found)
    }

    fn eat_padded(&mut self, byte: u8) -> Parsed<bool> {
        Ok(self.skip_to(Padding::Inline, |next| next == byte)? && self.eat(byte))
    }

    /// A token separator: optional block comments, at least one space or
    /// tab, then inline padding (§2.3).
    fn token_separator(&mut self) -> Parsed<()> {
        while self.block_comment()? {}
        if !matches!(self.peek(), Some(b' ' | b'\t')) {
            return self.fail("a space between tokens");
        }
        self.skip(Padding::Inline)
    }

    fn assignment(&mut self) -> Parsed<()> {
        self.delimiter(b'=', "`=`")
    }

    fn delimiter(&mut self, byte: u8, expected: &str) -> Parsed<()> {
        self.skip(Padding::Inline)?;
        self.require(byte, expected)?;
        self.skip(Padding::Inline)
    }

    /// A separator and its padding (§3.3, §3.4). Returns false, consuming
    /// nothing, when no separator follows.
    fn separator(&mut self, separator: Separator) -> Parsed<bool> {
        let found = match separator {
            Separator::Comma => self.eat_padded(b',')?,
            Separator::Statement => {
                let found = self.skip_to(Padding::LineComments, Self::is_statement_end)?;
                if found {
                    self.advance(1)?;
                }
                found
            }
        };
        if found {
            self.skip(Padding::Lines)?;
        }
        Ok(found)
    }

    fn next_char(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn peek_identifier(&self) -> Option<&'t str> {
        let rest = self.rest();
        let mut chars = rest.char_indices();
        let (_, first) = chars.next()?;
        if first != '_' && !unicode_ident::is_xid_start(first) {
            return None;
        }
        let end = chars
            .find(|(_, character)| !unicode_ident::is_xid_continue(*character))
            .map_or(rest.len(), |(index, _)| index);
        rest.get(..end)
    }

    fn identifier(&mut self, expected: &str) -> Parsed<&'t str> {
        match self.peek_identifier() {
            Some(word) => {
                self.advance(word.len())?;
                Ok(word)
            }
            None => self.fail(expected),
        }
    }

    fn at_keyword(&self, keyword: &str) -> bool {
        self.peek_identifier() == Some(keyword)
    }

    fn eat_keyword(&mut self, keyword: &str) -> bool {
        if self.at_keyword(keyword) {
            if let Some(next) = self
                .pos
                .checked_add(keyword.len())
                .filter(|next| *next <= self.bytes.len())
            {
                self.pos = next;
                return true;
            }
        }
        false
    }

    fn require_keyword(&mut self, keyword: &'static str) -> Parsed<()> {
        if self.eat_keyword(keyword) {
            Ok(())
        } else {
            self.fail(keyword)
        }
    }

    /// A type identifier: keywordless identifiers joined by `::` (§2.4).
    fn type_identifier(&mut self, expected: &str) -> Parsed<String> {
        let start = self.pos;
        loop {
            if !self.at_type_identifier() {
                return self.fail(expected);
            }
            self.identifier(expected)?;
            if !self.starts_with("::") {
                return Ok(self.slice(start).to_owned());
            }
            self.advance(2)?;
        }
    }

    fn at_type_identifier(&self) -> bool {
        self.peek_identifier().is_some_and(|word| !is_keyword(word))
    }

    /// A namespaced identifier or a keyword: a property name (§6.1).
    fn property_name(&mut self) -> Parsed<String> {
        let start = self.pos;
        self.identifier("a property name")?;
        while self.peek() == Some(b':') && self.peek_at(1) != Some(b':') {
            let colon = self.pos;
            self.advance(1)?;
            if self.peek_identifier().is_none() {
                self.pos = colon;
                break;
            }
            self.identifier("a property name part")?;
        }
        Ok(self.slice(start).to_owned())
    }

    fn slice(&self, start: usize) -> &'t str {
        self.text.get(start..self.pos).unwrap_or("")
    }

    fn at_number(&self) -> bool {
        match self.peek() {
            Some(b'0'..=b'9') => true,
            Some(b'.') => matches!(self.peek_at(1), Some(b'0'..=b'9')),
            Some(b'-') => {
                matches!(self.peek_at(1), Some(b'0'..=b'9'))
                    || (self.peek_at(1) == Some(b'.')
                        && matches!(self.peek_at(2), Some(b'0'..=b'9')))
                    || self
                        .pos
                        .checked_add(1)
                        .and_then(|start| self.text.get(start..))
                        .is_some_and(|rest| {
                            rest.starts_with("inf")
                                && !rest
                                    .get(3..)
                                    .and_then(|tail| tail.chars().next())
                                    .is_some_and(unicode_ident::is_xid_continue)
                        })
            }
            _ => self.at_keyword("inf") || self.at_keyword("nan"),
        }
    }

    fn digits(&mut self) -> usize {
        let count = self.bytes.get(self.pos..).map_or(0, |tail| {
            tail.iter().take_while(|byte| byte.is_ascii_digit()).count()
        });
        match self
            .pos
            .checked_add(count)
            .filter(|next| *next <= self.bytes.len())
        {
            Some(next) => {
                self.pos = next;
                count
            }
            None => 0,
        }
    }

    fn number(&mut self) -> Parsed<Number> {
        let start = self.pos;
        if self.eat_keyword("nan") {
            return Ok(Number {
                float: f64::NAN,
                integer: None,
            });
        }
        let negative = self.eat(b'-');
        if self.eat_keyword("inf") {
            let float = if negative {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
            return Ok(Number {
                float,
                integer: None,
            });
        }
        let mut integral = true;
        if self.digits() > 0 {
            if self.eat(b'.') {
                integral = false;
                self.digits();
            }
        } else if self.eat(b'.') {
            integral = false;
            if self.digits() == 0 {
                return self.fail("digits after `.`");
            }
        } else {
            return self.fail("a number");
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            integral = false;
            self.advance(1)?;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.advance(1)?;
            }
            if self.digits() == 0 {
                return self.fail("exponent digits");
            }
        }
        let text = self.slice(start);
        let float = text
            .parse::<f64>()
            .map_err(|_| self.error_at(start, "a number"))?;
        let integer = if integral {
            text.parse::<i128>().ok()
        } else {
            None
        };
        Ok(Number { float, integer })
    }

    fn at_string(&self) -> bool {
        matches!(self.peek(), Some(b'"' | b'\''))
    }

    /// A quoted string with its escapes replaced (§2.7).
    fn string(&mut self) -> Parsed<String> {
        let start = self.pos;
        let Some(quote) = self.peek().filter(|byte| matches!(byte, b'"' | b'\'')) else {
            return self.fail("a quoted string");
        };
        let triple = self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote);
        let width = if triple { 3 } else { 1 };
        let end = scan_quoted_end(self.text, start, triple)
            .map_err(|expected| self.error_at(start, expected))?;
        let raw_start = start
            .checked_add(width)
            .ok_or_else(|| self.error_at(start, "a quoted string"))?;
        let raw = self.text.get(raw_start..end).unwrap_or("");
        self.pos = end
            .checked_add(width)
            .ok_or_else(|| self.error_at(start, "a quoted string"))?;
        unescape(raw).ok_or_else(|| self.error_at(start, "a string that is valid UTF-8"))
    }

    fn at_asset(&self) -> bool {
        self.peek() == Some(b'@')
    }

    /// An asset path (§2.8).
    fn asset_path(&mut self) -> Parsed<String> {
        let start = self.pos;
        let triple = self.starts_with("@@@");
        let (content_end, next) =
            scan_asset_end(self.text, start).map_err(|expected| self.error_at(start, expected))?;
        let raw_start = start
            .checked_add(if triple { 3 } else { 1 })
            .ok_or_else(|| self.error_at(start, "an asset path"))?;
        let raw = self.text.get(raw_start..content_end).unwrap_or("");
        self.pos = next;
        Ok(if triple {
            raw.replace("\\@@@", "@@@")
        } else {
            raw.to_owned()
        })
    }

    fn at_path_ref(&self) -> bool {
        self.peek() == Some(b'<')
    }

    /// A path reference (§2.9), without its angle brackets.
    fn path_ref(&mut self) -> Parsed<String> {
        let start = self.pos;
        self.require(b'<', "a path reference")?;
        let content = self.pos;
        loop {
            match self.peek() {
                Some(b'>') => break,
                None | Some(b'\n' | b'\r') => {
                    return Err(self.error_at(start, "`>` to close the path reference"))
                }
                Some(_) => {
                    let width = self.next_char().map_or(1, char::len_utf8);
                    self.advance(width)?;
                }
            }
        }
        let path = self.slice(content).trim().to_owned();
        self.advance(1)?;
        Ok(path)
    }

    fn typed_value(&mut self) -> Parsed<Value> {
        if self.at_number() {
            return Ok(Value::Number(self.number()?));
        }
        if self.at_string() {
            return Ok(Value::String(self.string()?));
        }
        if self.at_asset() {
            return Ok(Value::Asset(self.asset_path()?));
        }
        if self.at_path_ref() {
            return Ok(Value::Path(self.path_ref()?));
        }
        match self.peek() {
            Some(b'(') => self.tuple(),
            Some(b'[') => self.list(),
            _ if self.at_type_identifier() => {
                Ok(Value::Identifier(self.type_identifier("a value")?))
            }
            Some(byte) if char::from(byte) == STORED && !self.stored.is_empty() => {
                self.stored_value()
            }
            _ => self.fail("a value"),
        }
    }

    fn stored_value(&mut self) -> Parsed<Value> {
        let start = self.pos;
        self.advance(1)?;
        self.digits();
        let index_start = start
            .checked_add(1)
            .ok_or_else(|| self.error_at(start, "a held value"))?;
        let value = self
            .slice(index_start)
            .parse::<usize>()
            .ok()
            .and_then(|index| self.stored.get_mut(index))
            .and_then(Option::take);
        value.ok_or_else(|| self.error_at(start, "a held value"))
    }

    fn item_value(&mut self, lists: bool) -> Parsed<Value> {
        match self.peek() {
            Some(b'(') => self.tuple(),
            Some(b'[') if lists => self.list(),
            _ if self.at_number() => Ok(Value::Number(self.number()?)),
            _ if self.at_string() => Ok(Value::String(self.string()?)),
            _ if self.at_asset() => Ok(Value::Asset(self.asset_path()?)),
            _ if self.at_type_identifier() => {
                Ok(Value::Identifier(self.type_identifier("a value")?))
            }
            _ => self.fail("a value"),
        }
    }

    fn tuple(&mut self) -> Parsed<Value> {
        let _depth = self.ctx.enter_nested("usda_tuple_nesting")?;
        self.require(b'(', "`(`")?;
        self.skip(Padding::Lines)?;
        let mut items = vec![self.item_value(false)?];
        while self.separator(Separator::Comma)? {
            if self.peek() == Some(b')') {
                break;
            }
            items.push(self.item_value(false)?);
        }
        self.skip(Padding::Lines)?;
        self.require(b')', "`,` or `)`")?;
        Ok(Value::Tuple(items))
    }

    fn list(&mut self) -> Parsed<Value> {
        let _depth = self.ctx.enter_nested("usda_list_nesting")?;
        self.require(b'[', "`[`")?;
        if self.eat_padded(b']')? {
            return Ok(Value::List(Vec::new()));
        }
        self.skip(Padding::Lines)?;
        let mut items = Packer::default();
        items.push(self.item_value(true)?);
        while self.separator(Separator::Comma)? {
            if self.peek() == Some(b']') {
                break;
            }
            items.push(self.item_value(true)?);
        }
        self.skip(Padding::Lines)?;
        self.require(b']', "`,` or `]`")?;
        Ok(items.finish())
    }

    /// Items up to `close`, inside an opened bracket (§3.3, §3.4).
    fn separated_items<T>(
        &mut self,
        close: u8,
        separator: Separator,
        mut item: impl FnMut(&mut Self) -> Parsed<T>,
    ) -> Parsed<Vec<T>> {
        self.skip(Padding::Lines)?;
        let mut items = Vec::new();
        if self.eat(close) {
            return Ok(items);
        }
        loop {
            items.push(item(self)?);
            let separated = self.separator(separator)?;
            self.skip(Padding::Lines)?;
            if self.eat(close) {
                return Ok(items);
            }
            if !separated {
                return self.fail(match separator {
                    Separator::Statement => "a line end or `;` between statements",
                    Separator::Comma => "`,` between list items",
                });
            }
        }
    }

    fn dictionary(&mut self) -> Parsed<Dictionary> {
        let _depth = self.ctx.enter_nested("usda_dictionary_nesting")?;
        self.require(b'{', "`{`")?;
        let entries = self.separated_items(b'}', Separator::Statement, Self::dictionary_entry)?;
        Ok(Dictionary { entries })
    }

    fn dictionary_key(&mut self) -> Parsed<String> {
        if self.at_string() {
            self.string()
        } else {
            Ok(self.identifier("a dictionary key")?.to_owned())
        }
    }

    fn dictionary_entry(&mut self) -> Parsed<DictionaryEntry> {
        if self.eat_keyword("dictionary") {
            self.token_separator()?;
            let key = self.dictionary_key()?;
            self.assignment()?;
            let value = DictionaryValue::Dictionary(self.dictionary()?);
            return Ok(DictionaryEntry { key, value });
        }
        let type_name = self.type_identifier("a dictionary entry type")?;
        let array = self.array_marker()?;
        self.token_separator()?;
        let key = self.dictionary_key()?;
        self.assignment()?;
        let value = self.typed_value()?;
        Ok(DictionaryEntry {
            key,
            value: DictionaryValue::Typed {
                type_name,
                array,
                value,
            },
        })
    }

    fn array_marker(&mut self) -> Parsed<bool> {
        let array = self.eat_padded(b'[')?;
        if array {
            self.skip(Padding::Inline)?;
            self.require(b']', "`]`")?;
        }
        Ok(array)
    }

    fn balanced_text(&mut self, open: u8, close: u8) -> Parsed<String> {
        let start = self.pos;
        self.require(open, "an opening bracket")?;
        let mut depth = 1_usize;
        while depth > 0 {
            match self.peek() {
                None => return Err(self.error_at(start, "a closing bracket")),
                Some(b'"' | b'\'') => {
                    self.string()?;
                }
                Some(byte) => {
                    if byte == open {
                        depth = depth
                            .checked_add(1)
                            .ok_or_else(|| self.error_at(start, "a closing bracket"))?;
                    } else if byte == close {
                        depth = depth
                            .checked_sub(1)
                            .ok_or_else(|| self.error_at(start, "a closing bracket"))?;
                    }
                    let width = self.next_char().map_or(1, char::len_utf8);
                    self.advance(width)?;
                }
            }
        }
        Ok(self.slice(start).to_owned())
    }

    fn metadata_block(
        &mut self,
        mut item: impl FnMut(&mut Self) -> Parsed<MetaItem>,
    ) -> Parsed<Vec<MetaItem>> {
        let _depth = self.ctx.enter_nested("usda_metadata_nesting")?;
        self.require(b'(', "`(`")?;
        self.separated_items(b')', Separator::Statement, |parser| item(parser))
    }

    fn doc_item(&mut self) -> Parsed<MetaItem> {
        Ok(MetaItem {
            list_op: None,
            key: DOCUMENTATION_KEY.to_owned(),
            value: MetaValue::Value(Value::String(self.string()?)),
        })
    }

    fn generic_meta_value(&mut self) -> Parsed<MetaValue> {
        if self.eat_keyword("None") {
            Ok(MetaValue::None)
        } else if self.peek() == Some(b'{') {
            Ok(MetaValue::Dictionary(self.dictionary()?))
        } else {
            Ok(MetaValue::Value(self.typed_value()?))
        }
    }

    fn list_op_value(&mut self) -> Parsed<MetaValue> {
        if self.eat_keyword("None") {
            Ok(MetaValue::None)
        } else if self.peek() == Some(b'[') {
            Ok(MetaValue::Value(self.list()?))
        } else {
            self.fail("`None` or a list")
        }
    }

    /// The items of §4.1 shared by every metadata block. `prim` admits the
    /// `customData` and `symmetryArguments` keys.
    fn shared_meta_item(&mut self, prim: bool) -> Parsed<Option<MetaItem>> {
        if self.at_string() {
            return self.doc_item().map(Some);
        }
        if self.eat_keyword("doc") {
            self.assignment()?;
            let value = MetaValue::Value(Value::String(self.string()?));
            return Ok(Some(MetaItem {
                list_op: None,
                key: "doc".to_owned(),
                value,
            }));
        }
        for keyword in ["customData", "symmetryArguments"] {
            if prim && self.at_keyword(keyword) {
                self.advance(keyword.len())?;
                self.assignment()?;
                let value = self.generic_meta_value()?;
                return Ok(Some(MetaItem {
                    list_op: None,
                    key: keyword.to_owned(),
                    value,
                }));
            }
        }
        if let Some(op) = self.peek_identifier().and_then(ListOp::from_keyword) {
            let start = self.pos;
            self.advance(self.peek_identifier().map_or(0, str::len))?;
            self.token_separator()?;
            if !self.at_type_identifier() {
                self.pos = start;
                return Ok(None);
            }
            let key = self.type_identifier("a metadata key")?;
            self.assignment()?;
            let value = self.list_op_value()?;
            return Ok(Some(MetaItem {
                list_op: Some(op),
                key,
                value,
            }));
        }
        if self.at_type_identifier() {
            let key = self.type_identifier("a metadata key")?;
            self.assignment()?;
            let value = self.generic_meta_value()?;
            return Ok(Some(MetaItem {
                list_op: None,
                key,
                value,
            }));
        }
        Ok(None)
    }

    fn identifier_item(&mut self, key: &'static str, optional: bool) -> Parsed<MetaItem> {
        self.assignment()?;
        let value = if optional && !self.at_type_identifier() {
            None
        } else {
            Some(self.type_identifier("an identifier")?)
        };
        Ok(MetaItem {
            list_op: None,
            key: key.to_owned(),
            value: MetaValue::Identifier(value),
        })
    }

    fn layer_meta_item(&mut self) -> Parsed<MetaItem> {
        if self.eat_keyword("subLayers") {
            self.assignment()?;
            self.require(b'[', "`[`")?;
            let layers = self.separated_items(b']', Separator::Comma, Self::sublayer)?;
            return Ok(MetaItem {
                list_op: None,
                key: "subLayers".to_owned(),
                value: MetaValue::SubLayers(layers),
            });
        }
        if self.eat_keyword("relocates") {
            return self.relocates();
        }
        match self.shared_meta_item(false)? {
            Some(item) => Ok(item),
            None => self.fail("a layer metadata item"),
        }
    }

    fn sublayer(&mut self) -> Parsed<SubLayer> {
        let asset = self.asset_path()?;
        let (offset, scale) = self.layer_offsets()?;
        Ok(SubLayer {
            asset,
            offset,
            scale,
        })
    }

    fn layer_offsets(&mut self) -> Parsed<(Option<Number>, Option<Number>)> {
        if !self.eat_padded(b'(')? {
            return Ok((None, None));
        }
        let mut offset = None;
        let mut scale = None;
        self.separated_items(b')', Separator::Statement, |parser| {
            if parser.eat_keyword("offset") {
                parser.assignment()?;
                offset = Some(parser.number()?);
            } else if parser.eat_keyword("scale") {
                parser.assignment()?;
                scale = Some(parser.number()?);
            } else {
                return parser.fail("`offset` or `scale`");
            }
            Ok(())
        })?;
        Ok((offset, scale))
    }

    fn relocates(&mut self) -> Parsed<MetaItem> {
        self.assignment()?;
        self.require(b'{', "`{`")?;
        let pairs = self.separated_items(b'}', Separator::Comma, |parser| {
            let source = parser.path_ref()?;
            parser.delimiter(b':', "`:`")?;
            let target = parser.path_ref()?;
            Ok((source, target))
        })?;
        Ok(MetaItem {
            list_op: None,
            key: "relocates".to_owned(),
            value: MetaValue::Relocates(pairs),
        })
    }

    fn prim_meta_item(&mut self) -> Parsed<MetaItem> {
        let list_op = self.peek_identifier().and_then(ListOp::from_keyword);
        let start = self.pos;
        if list_op.is_some() {
            self.advance(self.peek_identifier().map_or(0, str::len))?;
            self.token_separator()?;
        }
        for (keyword, arc) in [
            ("references", Arc::References),
            ("payload", Arc::Payload),
            ("inherits", Arc::Inherits),
            ("specializes", Arc::Specializes),
            ("variantSets", Arc::VariantSets),
        ] {
            if self.eat_keyword(keyword) {
                self.assignment()?;
                let value = match arc {
                    Arc::References => MetaValue::References(self.reference_list(true)?),
                    Arc::Payload => MetaValue::Payloads(self.reference_list(false)?),
                    Arc::Inherits | Arc::Specializes => MetaValue::Paths(self.path_list_value()?),
                    Arc::VariantSets => MetaValue::Names(self.name_list()?),
                };
                return Ok(MetaItem {
                    list_op,
                    key: keyword.to_owned(),
                    value,
                });
            }
        }
        if list_op.is_some() {
            self.pos = start;
            return match self.shared_meta_item(true)? {
                Some(item) => Ok(item),
                None => self.fail("a list-op metadata item"),
            };
        }
        if self.eat_keyword("kind") {
            self.assignment()?;
            let value = MetaValue::Value(Value::String(self.string()?));
            return Ok(MetaItem {
                list_op: None,
                key: "kind".to_owned(),
                value,
            });
        }
        if self.eat_keyword("variants") {
            self.assignment()?;
            let value = MetaValue::Dictionary(self.dictionary()?);
            return Ok(MetaItem {
                list_op: None,
                key: "variants".to_owned(),
                value,
            });
        }
        if self.eat_keyword("relocates") {
            return self.relocates();
        }
        for keyword in ["prefixSubstitutions", "suffixSubstitutions"] {
            if self.eat_keyword(keyword) {
                self.assignment()?;
                self.require(b'{', "`{`")?;
                let pairs = self.separated_items(b'}', Separator::Comma, |parser| {
                    let from = parser.string()?;
                    parser.delimiter(b':', "`:`")?;
                    Ok((from, parser.string()?))
                })?;
                return Ok(MetaItem {
                    list_op: None,
                    key: keyword.to_owned(),
                    value: MetaValue::StringMap(pairs),
                });
            }
        }
        if let Some(item) = self.permission_or_symmetry()? {
            return Ok(item);
        }
        match self.shared_meta_item(true)? {
            Some(item) => Ok(item),
            None => self.fail("a prim metadata item"),
        }
    }

    fn permission_or_symmetry(&mut self) -> Parsed<Option<MetaItem>> {
        if self.eat_keyword("permission") {
            return self.identifier_item("permission", false).map(Some);
        }
        if self.eat_keyword("symmetryFunction") {
            return self.identifier_item("symmetryFunction", true).map(Some);
        }
        Ok(None)
    }

    fn property_meta_item(&mut self, attribute: bool) -> Parsed<MetaItem> {
        if attribute && self.eat_keyword("displayUnit") {
            return self.identifier_item("displayUnit", false);
        }
        if let Some(item) = self.permission_or_symmetry()? {
            return Ok(item);
        }
        match self.shared_meta_item(true)? {
            Some(item) => Ok(item),
            None => self.fail("a property metadata item"),
        }
    }

    fn reference_list(&mut self, references: bool) -> Parsed<Vec<Reference>> {
        if self.eat_keyword("None") {
            return Ok(Vec::new());
        }
        if self.eat(b'[') {
            return self.separated_items(b']', Separator::Comma, |parser| {
                parser.reference(references)
            });
        }
        Ok(vec![self.reference(references)?])
    }

    fn reference(&mut self, references: bool) -> Parsed<Reference> {
        let (asset, prim_path) = if self.at_path_ref() {
            (None, Some(self.path_ref()?))
        } else {
            let asset = self.asset_path()?;
            let path = if self.skip_to(Padding::Inline, |next| next == b'<')? {
                Some(self.path_ref()?)
            } else {
                None
            };
            (Some(asset), path)
        };
        let mut reference = Reference {
            asset,
            prim_path,
            offset: None,
            scale: None,
            custom_data: None,
        };
        if !self.eat_padded(b'(')? {
            return Ok(reference);
        }
        self.separated_items(b')', Separator::Statement, |parser| {
            if parser.eat_keyword("offset") {
                parser.assignment()?;
                reference.offset = Some(parser.number()?);
            } else if parser.eat_keyword("scale") {
                parser.assignment()?;
                reference.scale = Some(parser.number()?);
            } else if references && parser.eat_keyword("customData") {
                parser.assignment()?;
                reference.custom_data = Some(parser.dictionary()?);
            } else {
                return parser.fail("a reference parameter");
            }
            Ok(())
        })?;
        Ok(reference)
    }

    fn path_list_value(&mut self) -> Parsed<Vec<String>> {
        match self.path_list()? {
            PathList::None => Ok(Vec::new()),
            PathList::Paths(paths) => Ok(paths),
        }
    }

    fn path_list(&mut self) -> Parsed<PathList> {
        if self.eat_keyword("None") {
            return Ok(PathList::None);
        }
        if self.eat(b'[') {
            return Ok(PathList::Paths(self.separated_items(
                b']',
                Separator::Comma,
                Self::path_ref,
            )?));
        }
        Ok(PathList::Paths(vec![self.path_ref()?]))
    }

    /// A string or a bracketed list of strings (§4.4).
    fn name_list(&mut self) -> Parsed<Vec<String>> {
        if self.eat(b'[') {
            let names = self.separated_items(b']', Separator::Comma, Self::string)?;
            if names.is_empty() {
                return self.fail("a name");
            }
            return Ok(names);
        }
        Ok(vec![self.string()?])
    }

    fn layer(&mut self) -> Parsed<Layer> {
        if self.peek() != Some(b'#') {
            return self.fail("the `#usda` header");
        }
        while let Some(byte) = self.peek() {
            self.advance(1)?;
            if Self::is_line_end(byte) {
                break;
            }
        }
        let mut layer = Layer::default();
        self.skip(Padding::Lines)?;
        if self.peek() == Some(b'(') {
            layer.metadata = self.metadata_block(Self::layer_meta_item)?;
        }
        while self.cut.is_none() {
            let mut start = self.pos;
            match self.root_statement(&mut layer, &mut start) {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => self.end_at(start, error, !layer.prims.is_empty())?,
            }
        }
        Ok(layer)
    }

    /// Reads one statement of the layer, or returns false at its end. A prim
    /// that is read moves `start` to its end.
    fn root_statement(&mut self, layer: &mut Layer, start: &mut usize) -> Parsed<bool> {
        self.skip(Padding::Lines)?;
        if self.at_end() {
            return Ok(false);
        }
        if self.eat_keyword("reorder") {
            self.token_separator()?;
            self.require_keyword("rootPrims")?;
            self.assignment()?;
            layer.root_order = Some(self.name_list()?);
            self.skip(Padding::LineComments)?;
            if !self.at_end() && !matches!(self.peek(), Some(b'\n' | b'\r' | b';')) {
                return self.fail("a line end after `reorder rootPrims`");
            }
            return Ok(true);
        }
        layer.prims.push(self.prim_spec()?);
        if self.cut.is_some() {
            return Ok(true);
        }
        *start = self.pos;
        self.skip(Padding::LineComments)?;
        if !self.at_end() && !self.peek().is_some_and(Self::is_line_end) {
            return self.fail("a line end after a root prim");
        }
        Ok(true)
    }

    fn at_prim_spec(&self) -> bool {
        SPECIFIERS.iter().any(|(word, _)| self.at_keyword(word))
    }

    fn prim_spec(&mut self) -> Parsed<PrimSpec> {
        let _depth = self.ctx.enter_nested("usda_prim_nesting")?;
        self.ctx.charge_entities(1, "usda_prim")?;
        let offset = self.pos;
        let Some((_, specifier)) = SPECIFIERS
            .iter()
            .copied()
            .find(|(word, _)| self.eat_keyword(word))
        else {
            return self.fail("`def`, `over`, or `class`");
        };
        self.token_separator()?;
        let type_name = if self.at_string() {
            None
        } else {
            let start = self.pos;
            self.type_identifier("a prim type or name")?;
            while self.eat_padded(b'.')? {
                self.skip(Padding::Inline)?;
                self.type_identifier("a prim type part")?;
            }
            let name: String = self
                .slice(start)
                .chars()
                .filter(|character| !matches!(character, ' ' | '\t'))
                .collect();
            self.token_separator()?;
            Some(name)
        };
        let name = self.string()?;
        self.skip(Padding::Lines)?;
        let metadata = if self.peek() == Some(b'(') {
            let items = self.metadata_block(Self::prim_meta_item)?;
            self.skip(Padding::Lines)?;
            items
        } else {
            Vec::new()
        };
        self.require(b'{', "`{` to open the prim body")?;
        let body = self.prim_body()?;
        Ok(PrimSpec {
            specifier,
            type_name,
            name,
            metadata,
            body,
            offset,
        })
    }

    /// The statements of a prim body and its `}`. A body that a syntax error
    /// ends keeps its complete children.
    fn prim_body(&mut self) -> Parsed<PrimBody> {
        let mut body = PrimBody::default();
        while self.cut.is_none() {
            let mut start = self.pos;
            match self.body_statement(&mut body, &mut start) {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => self.end_at(start, error, !body.children.is_empty())?,
            }
        }
        Ok(body)
    }

    /// Reads one statement of a prim body, or its `}` and returns false. A
    /// child that is read moves `start` to its end.
    fn body_statement(&mut self, body: &mut PrimBody, start: &mut usize) -> Parsed<bool> {
        self.skip(Padding::Lines)?;
        if self.eat(b'}') {
            return Ok(false);
        }
        if self.at_end() {
            return self.fail("`}` to close the prim body");
        }
        if self.at_prim_spec() {
            body.children.push(self.prim_spec()?);
            if self.cut.is_none() {
                *start = self.pos;
                self.end_block()?;
            }
            return Ok(true);
        }
        if self.at_keyword("variantSet") {
            body.variant_sets.push(self.variant_set()?);
            if self.cut.is_none() {
                self.end_block()?;
            }
            return Ok(true);
        }
        if !(self.at_keyword("reorder") && self.order_statement(body)?) {
            self.ctx.charge_entities(1, "usda_property")?;
            body.properties.push(self.property_spec()?);
        }
        self.end_statement(
            Self::is_statement_end,
            "a line end or `;` after the property",
        )?;
        Ok(true)
    }

    /// The end of a statement (§5.2): a byte that `accept` takes.
    fn end_statement(&mut self, accept: fn(u8) -> bool, expected: &str) -> Parsed<()> {
        self.skip(Padding::LineComments)?;
        if self.peek().is_some_and(accept) {
            self.advance(1)?;
            Ok(())
        } else {
            self.fail(expected)
        }
    }

    fn end_block(&mut self) -> Parsed<()> {
        self.end_statement(Self::is_line_end, "a line end after `}`")
    }

    fn order_statement(&mut self, body: &mut PrimBody) -> Parsed<bool> {
        let start = self.pos;
        self.require_keyword("reorder")?;
        self.token_separator()?;
        let children = if self.eat_keyword("nameChildren") {
            true
        } else if self.eat_keyword("properties") {
            false
        } else {
            self.pos = start;
            return Ok(false);
        };
        self.assignment()?;
        let names = self.name_list()?;
        if children {
            body.child_orders.push(names);
        } else {
            body.property_orders.push(names);
        }
        Ok(true)
    }

    fn variant_set(&mut self) -> Parsed<VariantSet> {
        let _depth = self.ctx.enter_nested("usda_variant_set_nesting")?;
        self.require_keyword("variantSet")?;
        self.token_separator()?;
        let name = self.string()?;
        self.skip(Padding::Inline)?;
        self.require(b'=', "`=`")?;
        self.skip(Padding::Lines)?;
        self.require(b'{', "`{` to open the variant set")?;
        let mut variants = Vec::new();
        loop {
            self.skip(Padding::Lines)?;
            if self.eat(b'}') {
                return Ok(VariantSet { name, variants });
            }
            let variant_name = self.string()?;
            self.skip(Padding::Lines)?;
            let metadata = if self.peek() == Some(b'(') {
                let items = self.metadata_block(Self::prim_meta_item)?;
                self.skip(Padding::Lines)?;
                items
            } else {
                Vec::new()
            };
            self.require(b'{', "`{` to open the variant")?;
            let body = self.prim_body()?;
            variants.push(Variant {
                name: variant_name,
                metadata,
                body,
            });
            if self.cut.is_some() {
                return Ok(VariantSet { name, variants });
            }
        }
    }

    fn property_spec(&mut self) -> Parsed<PropertySpec> {
        let offset = self.pos;
        let list_op = self.peek_identifier().and_then(ListOp::from_keyword);
        if list_op.is_some() {
            self.advance(self.peek_identifier().map_or(0, str::len))?;
            self.token_separator()?;
        }
        let after_op = self.pos;
        let custom = self.eat_keyword("custom");
        if custom {
            self.token_separator()?;
        }
        let varying = self.eat_keyword("varying");
        if varying {
            self.token_separator()?;
        }
        if self.eat_keyword("rel") {
            return self
                .relationship(list_op, custom, varying, offset)
                .map(PropertySpec::Relationship);
        }
        if varying {
            return self.fail("`rel` after `varying`");
        }
        self.pos = after_op;
        self.attribute(list_op, offset).map(PropertySpec::Attribute)
    }

    fn attribute(&mut self, list_op: Option<ListOp>, offset: usize) -> Parsed<AttributeSpec> {
        let custom = self.eat_keyword("custom");
        if custom {
            self.token_separator()?;
        }
        let variability = if self.eat_keyword("uniform") {
            self.token_separator()?;
            Variability::Uniform
        } else if self.eat_keyword("config") {
            self.token_separator()?;
            Variability::Config
        } else {
            Variability::Varying
        };
        let type_name = self.type_identifier("an attribute type")?;
        let array = self.array_marker()?;
        self.token_separator()?;
        let name = self.property_name()?;
        let mut attribute = AttributeSpec {
            list_op,
            custom,
            variability,
            type_name,
            array,
            name,
            field: AttributeField::Declared,
            metadata: Vec::new(),
            offset,
        };
        if self.eat_padded(b'.')? {
            self.skip(Padding::Inline)?;
            if self.eat_keyword("timeSamples") {
                self.assignment()?;
                attribute.field = AttributeField::TimeSamples(self.time_samples()?);
            } else if self.eat_keyword("connect") {
                self.assignment()?;
                attribute.field = AttributeField::Connect(self.path_list()?);
            } else if self.eat_keyword("spline") {
                self.assignment()?;
                attribute.field = AttributeField::Spline(self.balanced_text(b'{', b'}')?);
            } else {
                return self.fail("`timeSamples`, `connect`, or `spline`");
            }
            if list_op.is_some() && !matches!(attribute.field, AttributeField::Connect(_)) {
                return self.fail("`connect` after a list-op attribute");
            }
            return Ok(attribute);
        }
        if list_op.is_some() {
            return self.fail("`.connect` after a list-op attribute");
        }
        if self.eat_padded(b'=')? {
            self.skip(Padding::Inline)?;
            attribute.field = AttributeField::Default(self.attribute_value()?);
        }
        if self.skip_to(Padding::Inline, |next| next == b'(')? {
            attribute.metadata = self.metadata_block(|parser| parser.property_meta_item(true))?;
        }
        Ok(attribute)
    }

    fn attribute_value(&mut self) -> Parsed<AttributeValue> {
        if self.eat_keyword("None") {
            return Ok(AttributeValue::None);
        }
        if self.eat_keyword("AnimationBlock") {
            return Ok(AttributeValue::AnimationBlock);
        }
        if self.at_keyword("edit") {
            let start = self.pos;
            self.advance(4)?;
            self.skip(Padding::Inline)?;
            if self.peek() == Some(b'[') {
                let text = self.balanced_text(b'[', b']')?;
                return Ok(AttributeValue::ArrayEdit(format!("edit {text}")));
            }
            self.pos = start;
        }
        Ok(AttributeValue::Value(self.typed_value()?))
    }

    fn time_samples(&mut self) -> Parsed<Vec<TimeSample>> {
        let _depth = self.ctx.enter_nested("usda_time_samples")?;
        self.require(b'{', "`{`")?;
        self.separated_items(b'}', Separator::Comma, |parser| {
            let time = parser.number()?;
            parser.delimiter(b':', "`:`")?;
            let value = parser.attribute_value()?;
            if value == AttributeValue::AnimationBlock {
                return parser.fail("a time-sample value");
            }
            Ok(TimeSample { time, value })
        })
    }

    fn relationship(
        &mut self,
        list_op: Option<ListOp>,
        custom: bool,
        varying: bool,
        offset: usize,
    ) -> Parsed<RelationshipSpec> {
        self.token_separator()?;
        let name = self.property_name()?;
        let mut relationship = RelationshipSpec {
            list_op,
            custom,
            varying,
            name,
            field: RelationshipField::Declared,
            metadata: Vec::new(),
            offset,
        };
        if list_op.is_none() && self.eat_padded(b'.')? {
            self.skip(Padding::Inline)?;
            self.require_keyword("default")?;
            self.assignment()?;
            relationship.field = RelationshipField::DefaultTarget(self.path_ref()?);
            return Ok(relationship);
        }
        if list_op.is_none() && self.eat_padded(b'[')? {
            self.skip(Padding::Inline)?;
            let target = self.path_ref()?;
            self.skip(Padding::Inline)?;
            self.require(b']', "`]`")?;
            relationship.field = RelationshipField::BracketTarget(target);
            return Ok(relationship);
        }
        if self.eat_padded(b'=')? {
            self.skip(Padding::Inline)?;
            relationship.field = RelationshipField::Targets(self.path_list()?);
        }
        if list_op.is_none() && self.skip_to(Padding::Inline, |next| next == b'(')? {
            relationship.metadata =
                self.metadata_block(|parser| parser.property_meta_item(false))?;
        }
        Ok(relationship)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Padding {
    /// Spaces, tabs, and block comments.
    Inline,
    /// `Inline` and line comments.
    LineComments,
    /// `LineComments` and line ends.
    Lines,
}

#[derive(Clone, Copy)]
enum Separator {
    /// A line end or `;`.
    Statement,
    Comma,
}

/// The composition arcs of §4.4 that carry their own value grammar.
#[derive(Clone, Copy)]
enum Arc {
    References,
    Payload,
    Inherits,
    Specializes,
    VariantSets,
}

/// Replaces the escapes of §2.7 in raw string content.
fn unescape(raw: &str) -> Option<String> {
    if !raw.contains('\\') {
        return Some(raw.to_owned());
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0_usize;
    while let Some(&byte) = bytes.get(index) {
        index = index.checked_add(1)?;
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        let Some(&escape) = bytes.get(index) else {
            break;
        };
        index = index.checked_add(1)?;
        match escape {
            b'a' => out.push(0x07),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'v' => out.push(0x0b),
            b'x' => {
                let mut value = 0_u16;
                for _ in 0..2 {
                    match bytes.get(index).and_then(|digit| hex_value(*digit)) {
                        Some(digit) => {
                            value = value.checked_mul(16)?.checked_add(u16::from(digit))?;
                            index = index.checked_add(1)?;
                        }
                        None => break,
                    }
                }
                out.push(u8::try_from(value).ok()?);
            }
            b'0'..=b'7' => {
                let mut value = 0_u16;
                index = index.checked_sub(1)?;
                for _ in 0..3 {
                    match bytes.get(index) {
                        Some(digit @ b'0'..=b'7') => {
                            let digit_val = u16::from(digit.checked_sub(b'0')?);
                            value = value.checked_mul(8)?.checked_add(digit_val)?;
                            index = index.checked_add(1)?;
                        }
                        _ => break,
                    }
                }
                out.push(u8::try_from(value % 256).ok()?);
            }
            other => out.push(other),
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemShape {
    Scalar,
    Tuple(usize),
    Matrix {
        rows: usize,
        columns: usize,
        width: usize,
    },
}

impl ItemShape {
    const fn width(self) -> usize {
        match self {
            Self::Scalar => 1,
            Self::Tuple(count) => count,
            Self::Matrix { width, .. } => width,
        }
    }

    const fn rows(self) -> Option<usize> {
        match self {
            Self::Matrix { rows, .. } => Some(rows),
            _ => None,
        }
    }
}

fn packable(value: &Value) -> Option<(ItemShape, Vec<Number>)> {
    let numbers = |items: &[Value]| -> Option<Vec<Number>> {
        items
            .iter()
            .map(|item| match item {
                Value::Number(number) => Some(*number),
                _ => None,
            })
            .collect()
    };
    match value {
        Value::Number(number) => Some((ItemShape::Scalar, vec![*number])),
        Value::Tuple(items) => {
            if let Some(numbers) = numbers(items) {
                return Some((ItemShape::Tuple(items.len()), numbers));
            }
            let mut out = Vec::new();
            let mut columns = None;
            for row in items {
                let Value::Tuple(row) = row else {
                    return None;
                };
                if *columns.get_or_insert(row.len()) != row.len() {
                    return None;
                }
                out.extend(numbers(row)?);
            }
            let columns = columns?;
            let rows = items.len();
            let width = rows.checked_mul(columns)?;
            Some((
                ItemShape::Matrix {
                    rows,
                    columns,
                    width,
                },
                out,
            ))
        }
        _ => None,
    }
}

#[derive(Default)]
struct Packer {
    shape: Option<ItemShape>,
    numbers: Packing,
    items: Option<Vec<Value>>,
}

impl Packer {
    fn push(&mut self, value: Value) {
        if let Some(items) = &mut self.items {
            items.push(value);
            return;
        }
        let packs =
            packable(&value).filter(|(shape, _)| self.shape.is_none_or(|known| known == *shape));
        let Some((shape, numbers)) = packs else {
            let mut items = self.unpacked();
            items.push(value);
            self.items = Some(items);
            return;
        };
        self.shape = Some(shape);
        for number in numbers {
            self.numbers.push(number);
        }
    }

    fn unpacked(&mut self) -> Vec<Value> {
        let Some(shape) = self.shape else {
            return Vec::new();
        };
        let numbers = std::mem::take(&mut self.numbers).into_numbers();
        let tuple = |numbers: &[Number]| {
            Value::Tuple(
                numbers
                    .iter()
                    .map(|number| Value::Number(*number))
                    .collect(),
            )
        };
        numbers
            .chunks(shape.width().max(1))
            .map(|chunk| match shape {
                ItemShape::Scalar => Value::Number(chunk[0]),
                ItemShape::Tuple(_) => tuple(chunk),
                ItemShape::Matrix { columns, .. } => {
                    Value::Tuple(chunk.chunks(columns.max(1)).map(tuple).collect())
                }
            })
            .collect()
    }

    fn finish(self) -> Value {
        if let Some(items) = self.items {
            return Value::List(items);
        }
        let Some(shape) = self.shape else {
            return Value::List(Vec::new());
        };
        Value::Packed(self.numbers.finish(shape.width(), shape.rows()))
    }
}
