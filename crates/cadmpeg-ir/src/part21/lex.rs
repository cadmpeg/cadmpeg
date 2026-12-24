// SPDX-License-Identifier: Apache-2.0
//! Byte-oriented ISO 10303-21 lexical analysis.

use std::ops::Range;

use crate::scalar::FiniteReal;
use crate::unknown::part::Cause;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

/// The entity or value occurrence class.
#[derive(Debug, Clone, Copy)]
enum OccurrencePrefix {
    Entity,
    Value,
}

/// A lexical token with its exact source-byte extent.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    /// Parsed token category.
    pub kind: TokenKind,
    /// Half-open byte range in the exchange structure.
    pub span: Range<usize>,
}

/// Part 21 token categories.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    /// A lexical defect deferred to its containing statement's recovery,
    /// with the cause of its give-up.
    InvalidSource(Cause, String),
    /// Standard keyword or entity name.
    Name(String),
    /// User-defined `!`-prefixed keyword.
    UserName(String),
    /// Numeric `#`-prefixed entity-instance name.
    Instance(u64),
    /// Numeric `@`-prefixed value-instance name.
    ValueInstance(u64),
    /// `#`-prefixed EXPRESS entity constant name.
    ConstantEntity(String),
    /// `@`-prefixed EXPRESS value constant name.
    ConstantValue(String),
    /// Signed decimal integer.
    Integer(i64),
    /// Decimal real, including an optional exponent.
    Real(FiniteReal),
    /// A bounded metadata literal that cannot enter its typed domain, with
    /// the cause of its lexical defect.
    UninterpretedLiteral(Cause),
    /// Dot-delimited enumeration or logical literal.
    Enumeration(String),
    /// Bytes between apostrophe delimiters, before escape decoding.
    String(Vec<u8>),
    /// Decoded quoted hexadecimal binary literal.
    Binary(BinaryValue),
    /// Edition-3 resource token.
    Resource(String),
    /// Opening parenthesis.
    LParen,
    /// Closing parenthesis.
    RParen,
    /// Parameter separator.
    Comma,
    /// Statement terminator.
    Semicolon,
    /// Assignment operator.
    Equals,
    /// Omitted-value marker `$`.
    Omitted,
    /// Derived-value marker `*`.
    Derived,
    /// Anchor-tag name, preserving source case.
    TagName(String),
    /// Opening anchor-tag delimiter.
    LBrace,
    /// Closing anchor-tag delimiter.
    RBrace,
    /// Anchor-tag name/value separator.
    Colon,
}

/// Binary literal payload packed most-significant nibble first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinaryValue {
    /// Unused low-order bits in the final byte, including nibble padding.
    unused_bits: u8,
    data: Box<[u8]>,
}

impl BinaryValue {
    /// The packed payload octets.
    pub fn data(&self) -> &[u8] {
        &self.data
    }
}

/// Lexical failure with a stable byte position.
#[derive(Debug, thiserror::Error)]
#[error("{message} at byte {offset}")]
pub struct LexError {
    /// Byte offset at which tokenization failed.
    offset: usize,
    /// Violated lexical invariant.
    pub message: String,
    /// [`Cause::Undecoded`] for a token that the grammar admits and whose
    /// value the reader holds no form for.
    cause: Cause,
    resource: Option<CodecError>,
}

impl LexError {
    /// The byte offset at which tokenization failed.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Why the token has no value.
    pub fn cause(&self) -> Cause {
        self.cause
    }

    /// The error as a refusal of the whole text.
    pub fn into_codec_error(self) -> CodecError {
        match self.resource {
            Some(error) => error,
            None => CodecError::malformed(format_args!("{} at byte {}", self.message, self.offset)),
        }
    }

    /// The resource refusal behind the error, when it is one.
    pub fn into_resource_error(self) -> Option<CodecError> {
        self.resource
    }
}

/// What a literal without an admitted value does to the text.
#[derive(Debug, Clone, Copy)]
pub enum LiteralAdmission {
    /// The literal is a lexical error.
    Required,
    /// The literal reads as [`TokenKind::UninterpretedLiteral`].
    Metadata,
}

#[derive(Clone, Copy)]
enum ExchangeSyntax {
    Standard,
    Draft,
}

/// The tokens of one exchange text, read in order.
pub struct Lexer<'a, 'ctx, 'arena> {
    input: &'a [u8],
    budget: &'ctx DecodeContext<'arena>,
    literal_admission: LiteralAdmission,
    at: usize,
    allow_print_controls: bool,
    previous_was_signature: bool,
    tag_name_expected: bool,
    syntax: ExchangeSyntax,
}

/// The end of the print control directive `\N\` or `\F\` that starts at `at`.
pub fn print_control_end(input: &[u8], at: usize) -> Option<usize> {
    match_exact_ignoring_controls(input, at, b"\\N\\")
        .or_else(|| match_exact_ignoring_controls(input, at, b"\\F\\"))
}

impl<'a, 'ctx, 'arena> Lexer<'a, 'ctx, 'arena> {
    /// A lexer over `input` in the grammar of the standard.
    pub fn new(input: &'a [u8], ctx: &'ctx DecodeContext<'arena>) -> Self {
        Self {
            input,
            budget: ctx,
            literal_admission: LiteralAdmission::Required,
            at: 0,
            allow_print_controls: true,
            previous_was_signature: false,
            tag_name_expected: false,
            syntax: ExchangeSyntax::Standard,
        }
    }

    /// A lexer over the draft exchange text that starts at `at` in `input`.
    pub fn draft(input: &'a [u8], ctx: &'ctx DecodeContext<'arena>, at: usize) -> Self {
        Self {
            at,
            syntax: ExchangeSyntax::Draft,
            ..Self::new(input, ctx)
        }
    }

    /// Selects what a literal without an admitted value does to the text.
    pub fn set_literal_admission(&mut self, admission: LiteralAdmission) {
        self.literal_admission = admission;
    }

    /// Whether a literal without an admitted value reads as a token.
    pub fn allows_uninterpreted_literals(&self) -> bool {
        matches!(self.literal_admission, LiteralAdmission::Metadata)
    }

    /// Selects whether a print control directive may stand between tokens and in
    /// a literal.
    pub fn set_allow_print_controls(&mut self, allow: bool) {
        self.allow_print_controls = allow;
    }

    /// The whole input, from its first byte.
    pub fn input(&self) -> &'a [u8] {
        self.input
    }

    /// Whether the text is in the draft grammar.
    pub fn is_draft(&self) -> bool {
        matches!(self.syntax, ExchangeSyntax::Draft)
    }

    /// The byte offset after the last token.
    pub fn position(&self) -> usize {
        self.at
    }

    /// Continues at `at`, which starts a token or the space before one.
    pub fn seek(&mut self, at: usize) {
        self.at = at;
        self.tag_name_expected = false;
        self.previous_was_signature = false;
    }

    /// The next token, or `None` at the end of the input.
    ///
    /// # Errors
    ///
    /// The bytes form no token, a token has no value in its type, or a limit of
    /// the decode context refuses its storage.
    pub fn next_token(&mut self) -> Result<Option<Token>, LexError> {
        if !self.skip_trivia()? {
            return Ok(None);
        }
        let token = self.token()?;
        let skip_signature =
            self.previous_was_signature && matches!(&token.kind, TokenKind::Semicolon);
        self.previous_was_signature =
            matches!(&token.kind, TokenKind::Name(name) if name == "SIGNATURE");
        if skip_signature {
            self.skip_signature_payload()?;
        }
        Ok(Some(token))
    }

    /// The end of the statement that starts at `start`, for a reader that leaves
    /// the statement out: after its semicolon, or before the next instance or
    /// the `ENDSEC` when it has none. The end of the input ends it too.
    ///
    /// # Errors
    ///
    /// A literal or comment that is not closed supplies no boundary.
    pub fn statement_end(&self, start: usize) -> Result<usize, LexError> {
        let input = self.input;
        let mut at = start;
        while let Some(&byte) = input.get(at) {
            if at > start && matches!(byte, b'#' | b'@') {
                let mut next = at + 1;
                let mut digits = false;
                while let Some(&byte) = input.get(next) {
                    if !byte.is_ascii_digit() && !byte.is_ascii_control() {
                        break;
                    }
                    digits |= byte.is_ascii_digit();
                    next += 1;
                }
                while input
                    .get(next)
                    .is_some_and(|byte| byte.is_ascii_control() || *byte == b' ')
                {
                    next += 1;
                }
                if digits && input.get(next) == Some(&b'=') {
                    return Ok(at);
                }
            }
            if at > start
                && byte.eq_ignore_ascii_case(&b'E')
                && input[..at]
                    .iter()
                    .rev()
                    .find(|byte| !byte.is_ascii_control())
                    .is_some_and(|byte| {
                        !byte.is_ascii_alphanumeric() && !matches!(byte, b'_' | b'!' | b'-')
                    })
            {
                if let Some(mut end) = match_ignoring_controls(input, at, b"ENDSEC") {
                    while input.get(end).is_some_and(u8::is_ascii_control) {
                        end += 1;
                    }
                    if input
                        .get(end)
                        .is_some_and(|byte| matches!(byte, b' ' | b';'))
                    {
                        return Ok(at);
                    }
                }
            }
            if byte == b';' {
                return Ok(at + 1);
            }
            let close = match input.get(at..at + 2) {
                Some(b"/*") => Some(b"*/"),
                Some(b"!*") if self.is_draft() => Some(b"*!"),
                _ => None,
            };
            if let Some(close) = close {
                at += 2;
                while input.get(at..at + 2) != Some(close) {
                    if at >= input.len() {
                        return Err(Self::error(
                            start,
                            "statement recovery cannot establish a boundary: unterminated comment",
                        ));
                    }
                    at += 1;
                }
                at += 2;
                continue;
            }
            let delimiter = match byte {
                b'\'' | b'"' => Some(byte),
                b'<' => Some(b'>'),
                _ => None,
            };
            if let Some(delimiter) = delimiter {
                at += 1;
                loop {
                    let Some(&byte) = input.get(at) else {
                        return Err(Self::error(
                            start,
                            "statement recovery cannot establish a boundary: unterminated literal",
                        ));
                    };
                    if byte == delimiter {
                        if delimiter == b'\'' {
                            if let Some(end) = match_exact_ignoring_controls(input, at, b"''") {
                                at = end;
                                continue;
                            }
                        }
                        at += 1;
                        break;
                    }
                    at += 1;
                }
            } else {
                at += 1;
            }
        }
        // EOF is a known boundary for an incomplete record without an open literal.
        Ok(at)
    }

    fn skip_signature_payload(&mut self) -> Result<(), LexError> {
        let start = self.at;
        let name_len = b"ENDSEC".len();
        let mut at = start;
        let mut boundary_allowed = true;
        while at + name_len <= self.input.len() {
            if self.input.get(at..at + 2) == Some(b"/*") {
                let comment_start = at;
                at += 2;
                let Some(end) = self.input[at..].windows(2).position(|w| w == b"*/") else {
                    return Err(Self::error(comment_start, "unterminated comment"));
                };
                at += end + 2;
                boundary_allowed = true;
                continue;
            }
            if let Some(end) = self.print_control_end(at) {
                at = end;
                boundary_allowed = true;
                continue;
            }
            if self
                .input
                .get(at)
                .is_some_and(|byte| byte.is_ascii_control() || *byte == b' ')
            {
                at += 1;
                boundary_allowed = true;
                continue;
            }
            let candidate = at;
            let Some(mut after_name) = match_ignoring_controls(self.input, candidate, b"ENDSEC")
            else {
                at += 1;
                boundary_allowed = false;
                continue;
            };
            while self
                .input
                .get(after_name)
                .is_some_and(|byte| byte.is_ascii_control() || *byte == b' ')
            {
                after_name += 1;
            }
            if boundary_allowed && self.input.get(after_name) == Some(&b';') {
                self.validate_signature_payload(start, candidate)?;
                self.at = candidate;
                return Ok(());
            }
            at += 1;
            boundary_allowed = false;
        }
        Err(Self::error(start, "unterminated signature section"))
    }

    fn validate_signature_payload(&self, start: usize, end: usize) -> Result<(), LexError> {
        let mut quantum_len = 0;
        let mut padding = 0;
        let mut finished = false;
        let mut saw_content = false;
        let mut trailing_separator = false;
        let mut relative = 0;
        while relative < end - start {
            let byte = self.input[start + relative];
            if byte.is_ascii_control() {
                relative += 1;
                continue;
            }
            if byte == b' ' {
                trailing_separator |= saw_content;
                relative += 1;
                continue;
            }
            if let Some(separator_end) = self.print_control_end(start + relative) {
                if separator_end > end {
                    return Err(Self::error(
                        start + relative,
                        "invalid SIGNATURE base64 character",
                    ));
                }
                trailing_separator |= saw_content;
                relative = separator_end - start;
                continue;
            }
            if self.input.get(start + relative..start + relative + 2) == Some(b"/*") {
                let comment_start = start + relative;
                let comment_body = comment_start + 2;
                let Some(comment_end) = self.input[comment_body..end]
                    .windows(2)
                    .position(|window| window == b"*/")
                else {
                    return Err(Self::error(comment_start, "unterminated comment"));
                };
                trailing_separator |= saw_content;
                relative = comment_body + comment_end + 2 - start;
                continue;
            }
            if trailing_separator {
                return Err(Self::error(
                    start + relative,
                    "invalid SIGNATURE base64 character",
                ));
            }
            saw_content = true;
            let is_alphabet = byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/');
            if finished || (padding != 0 && is_alphabet) {
                return Err(Self::error(
                    start + relative,
                    "invalid SIGNATURE base64 padding",
                ));
            }
            if is_alphabet {
                quantum_len += 1;
            } else if byte == b'=' {
                if quantum_len < 2 || padding == 2 {
                    return Err(Self::error(
                        start + relative,
                        "invalid SIGNATURE base64 padding",
                    ));
                }
                padding += 1;
                quantum_len += 1;
            } else {
                return Err(Self::error(
                    start + relative,
                    "invalid SIGNATURE base64 character",
                ));
            }
            if quantum_len == 4 {
                finished = padding != 0;
                quantum_len = 0;
                padding = 0;
            }
            relative += 1;
        }
        if !saw_content {
            return Err(Self::error(
                start,
                "SIGNATURE section has empty base64 content",
            ));
        }
        if quantum_len != 0 {
            return Err(Self::error(
                end,
                "SIGNATURE base64 content has incomplete quantum",
            ));
        }
        Ok(())
    }

    fn skip_trivia(&mut self) -> Result<bool, LexError> {
        loop {
            while self.input.get(self.at).is_some_and(u8::is_ascii_control) {
                self.at += 1;
            }
            let byte = self.input.get(self.at).copied();
            if let Some(end) = (byte == Some(b'\\'))
                .then(|| self.print_control_end(self.at))
                .flatten()
            {
                if !self.allow_print_controls {
                    return Err(Self::error(
                        self.at,
                        "print control directive is not allowed in this section",
                    ));
                }
                self.at = end;
                continue;
            }
            if byte == Some(b' ') {
                self.at += 1;
                continue;
            }
            let close = match self.input.get(self.at..self.at + 2) {
                Some(b"/*") => b"*/",
                Some(b"!*") if self.is_draft() => b"*!",
                _ => return Ok(self.at < self.input.len()),
            };
            let start = self.at;
            self.at += 2;
            let Some(end) = self.input[self.at..].windows(2).position(|w| w == close) else {
                return Err(Self::error(start, "unterminated comment"));
            };
            self.at += end + 2;
        }
    }

    fn token(&mut self) -> Result<Token, LexError> {
        let start = self.at;
        if self.tag_name_expected {
            self.tag_name_expected = false;
            let kind = self.tag_name()?;
            return Ok(Token {
                kind,
                span: start..self.at,
            });
        }
        let byte = self.input[self.at];
        let kind = match byte {
            b'(' => self.one(TokenKind::LParen),
            b')' => self.one(TokenKind::RParen),
            b',' => self.one(TokenKind::Comma),
            b';' => self.one(TokenKind::Semicolon),
            b'=' => self.one(TokenKind::Equals),
            b'{' => self.one(TokenKind::LBrace),
            b'}' => self.one(TokenKind::RBrace),
            b':' => self.one(TokenKind::Colon),
            b'$' => self.one(TokenKind::Omitted),
            b'*' => self.one(TokenKind::Derived),
            b'#' => self.occurrence(OccurrencePrefix::Entity)?,
            b'@' => self.occurrence(OccurrencePrefix::Value)?,
            b'\'' => self.string()?,
            b'"' => self.binary()?,
            b'<' => self.resource()?,
            b'.' if self
                .next_non_ignored(self.at + 1)
                .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_') =>
            {
                self.enumeration()?
            }
            b'!' => self.user_name()?,
            b'+' | b'-' | b'0'..=b'9' | b'.' => self.number()?,
            b if b.is_ascii_alphabetic() || b == b'_' => TokenKind::Name(self.name()),
            _ => return Err(Self::error(start, "unexpected byte")),
        };
        Ok(Token {
            kind,
            span: start..self.at,
        })
    }

    fn one(&mut self, kind: TokenKind) -> TokenKind {
        self.at += 1;
        if matches!(kind, TokenKind::LBrace) {
            self.tag_name_expected = true;
        }
        kind
    }

    fn name(&mut self) -> String {
        let start = self.at;
        self.at += 1;
        while self.input.get(self.at).is_some_and(|b| {
            b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-' || b.is_ascii_control()
        }) {
            self.at += 1;
        }
        let mut name = self.normalized(start, self.at);
        name.make_ascii_uppercase();
        name
    }

    fn tag_name(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        if !self
            .input
            .get(self.at)
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
        {
            return Err(Self::error(start, "tag name has no identifier"));
        }
        self.at += 1;
        while self.input.get(self.at).is_some_and(|byte| {
            byte.is_ascii_alphanumeric() || *byte == b'_' || byte.is_ascii_control()
        }) {
            self.at += 1;
        }
        let name = self.normalized(start, self.at);
        Ok(TokenKind::TagName(name))
    }

    fn user_name(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.at += 1;
        self.skip_ignored();
        if !self
            .input
            .get(self.at)
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
        {
            return Err(Self::error(start, "user-defined name has no identifier"));
        }
        Ok(TokenKind::UserName(self.name()))
    }

    fn occurrence(&mut self, prefix: OccurrencePrefix) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.at += 1;
        self.skip_ignored();
        match self.input.get(self.at).copied() {
            Some(byte) if byte.is_ascii_digit() => {
                let digits = self.at;
                while let Some(byte) = self.input.get(self.at).copied() {
                    if byte.is_ascii_digit() || byte.is_ascii_control() {
                        self.at += 1;
                    } else {
                        break;
                    }
                }
                let value = match self.plain(digits, self.at) {
                    Some(text) => text.parse::<u64>().ok(),
                    None => self.normalized(digits, self.at).parse::<u64>().ok(),
                }
                .ok_or_else(|| Self::unrepresentable(start, "instance name is out of range"))?;
                if value == 0 {
                    return Err(Self::error(start, "instance name must not be zero"));
                }
                match prefix {
                    OccurrencePrefix::Entity => Ok(TokenKind::Instance(value)),
                    OccurrencePrefix::Value => Ok(TokenKind::ValueInstance(value)),
                }
            }
            Some(byte) if byte.is_ascii_alphabetic() || byte == b'_' => {
                let name_start = self.at;
                self.at += 1;
                while let Some(byte) = self.input.get(self.at).copied() {
                    if byte.is_ascii_alphanumeric() || byte == b'_' || byte.is_ascii_control() {
                        self.at += 1;
                    } else {
                        break;
                    }
                }
                let mut name = self.normalized(name_start, self.at);
                name.make_ascii_uppercase();
                match prefix {
                    OccurrencePrefix::Entity => Ok(TokenKind::ConstantEntity(name)),
                    OccurrencePrefix::Value => Ok(TokenKind::ConstantValue(name)),
                }
            }
            _ => Err(Self::error(start, "occurrence name has no identifier")),
        }
    }

    fn number(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        if matches!(self.input[self.at], b'+' | b'-') {
            self.at += 1;
            self.skip_ignored();
        }
        let mut dot = false;
        let mut exponent = false;
        while let Some(&b) = self.input.get(self.at) {
            match b {
                byte if byte.is_ascii_control() => self.at += 1,
                b'0'..=b'9' => self.at += 1,
                b'.' if !dot => {
                    dot = true;
                    self.at += 1;
                }
                b'E' | b'e' | b'D' | b'd' if !exponent => {
                    exponent = true;
                    self.at += 1;
                    self.skip_ignored();
                    if self
                        .input
                        .get(self.at)
                        .is_some_and(|b| matches!(b, b'+' | b'-'))
                    {
                        self.at += 1;
                        self.skip_ignored();
                    }
                }
                _ => break,
            }
        }
        let rewritten;
        let raw = match self.plain(start, self.at) {
            // The binary64 reader takes either exponent letter case.
            Some(text)
                if (!exponent || !text.ends_with('.'))
                    && !text.bytes().any(|byte| matches!(byte, b'D' | b'd')) =>
            {
                text
            }
            _ => {
                let mut raw = self.normalized(start, self.at);
                if exponent && raw.ends_with('.') {
                    raw.pop();
                }
                if dot || exponent {
                    raw.make_ascii_uppercase();
                    let mut index = 0;
                    while index < raw.len() {
                        if raw.as_bytes()[index] == b'D' {
                            raw.replace_range(index..=index, "E");
                        }
                        index += 1;
                    }
                }
                rewritten = raw;
                rewritten.as_str()
            }
        };
        let admitted = if dot || exponent {
            raw.parse::<f64>()
                .map_err(|_| Self::error(start, "invalid real"))
                .and_then(|value| {
                    FiniteReal::new(value).map(TokenKind::Real).ok_or_else(|| {
                        Self::unrepresentable(start, "real exceeds finite binary64 range")
                    })
                })
        } else {
            raw.parse().map(TokenKind::Integer).map_err(
                |error: std::num::ParseIntError| match error.kind() {
                    std::num::IntErrorKind::PosOverflow | std::num::IntErrorKind::NegOverflow => {
                        Self::unrepresentable(start, "integer exceeds the signed 64-bit range")
                    }
                    _ => Self::error(start, "invalid integer"),
                },
            )
        };
        match (self.literal_admission, admitted) {
            (LiteralAdmission::Metadata, Err(error)) => {
                Ok(TokenKind::UninterpretedLiteral(error.cause))
            }
            (_, result) => result,
        }
    }

    fn enumeration(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.at += 1;
        self.skip_ignored();
        let name_start = self.at;
        while self
            .input
            .get(self.at)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || b.is_ascii_control())
        {
            self.at += 1;
        }
        self.skip_ignored();
        if self.input.get(self.at) != Some(&b'.') {
            return Err(Self::error(start, "unterminated enumeration"));
        }
        let mut name = self.normalized(name_start, self.at);
        name.make_ascii_uppercase();
        self.at += 1;
        Ok(TokenKind::Enumeration(name))
    }

    fn string(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.at += 1;
        let content = self.at;
        loop {
            match self.input.get(self.at).copied() {
                Some(b'\'') => {
                    if let Some(end) = self.match_exact_ignoring_controls(self.at, b"''") {
                        self.at = end;
                    } else {
                        let mut bytes = self.input[content..self.at].to_vec();
                        bytes.retain(|byte| !byte.is_ascii_control());
                        self.at += 1;
                        return Ok(TokenKind::String(bytes));
                    }
                }
                Some(byte) if byte.is_ascii_control() => {
                    self.at += 1;
                }
                Some(b'\\') => {
                    if let Some(end) = self.print_control_end(self.at) {
                        if !self.allow_print_controls {
                            return Err(Self::error(
                                self.at,
                                "print control directive is not allowed in this section",
                            ));
                        }
                        self.at = end;
                    } else {
                        self.at += 1;
                    }
                }
                Some(_) => self.at += 1,
                None => return Err(Self::error(start, "unterminated string")),
            }
        }
    }

    fn binary(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.binary_value()
            .or_else(|error| self.recover_metadata_literal(start, b'"', error))
    }

    fn recover_metadata_literal(
        &mut self,
        start: usize,
        closing: u8,
        error: LexError,
    ) -> Result<TokenKind, LexError> {
        if error.resource.is_some() || !matches!(self.literal_admission, LiteralAdmission::Metadata)
        {
            return Err(error);
        }
        for end in start + 1..self.input.len() {
            if self.input[end] == closing {
                self.at = end + 1;
                return Ok(TokenKind::UninterpretedLiteral(error.cause));
            }
        }
        Err(error)
    }

    fn binary_value(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.at += 1;
        let content = self.at;
        let mut digit_count = 0usize;
        while let Some(byte) = self.input.get(self.at).copied() {
            if HexDigit::new(byte).is_some() {
                digit_count += 1;
                self.at += 1;
            } else if byte.is_ascii_control() {
                self.at += 1;
            } else if byte == b'\\' {
                let Some(after_print_control) = self.print_control_end(self.at) else {
                    break;
                };
                if !self.allow_print_controls {
                    return Err(Self::error(
                        self.at,
                        "print control directive is not allowed in this section",
                    ));
                }
                self.at = after_print_control;
            } else {
                break;
            }
        }
        if self.input.get(self.at) != Some(&b'"') {
            return Err(Self::error(start, "invalid binary literal"));
        }
        let mut raw = self
            .budget
            .alloc_filled(digit_count, HexDigit(0), "step_binary_hex_digits")
            .map_err(|error| Self::resource_error(start, error))?;
        let mut cursor = content;
        let mut written = 0usize;
        while cursor < self.at {
            let byte = self.input[cursor];
            if let Some(digit) = HexDigit::new(byte) {
                raw[written] = digit;
                written += 1;
                cursor += 1;
            } else if byte.is_ascii_control() {
                cursor += 1;
            } else if byte == b'\\' {
                let Some(end) = self.print_control_end(cursor) else {
                    return Err(Self::error(cursor, "invalid binary literal"));
                };
                cursor = end;
            } else {
                return Err(Self::error(cursor, "invalid binary literal"));
            }
        }
        let Some((&indicator, digits)) = raw.split_first() else {
            return Err(Self::error(
                start,
                "binary literal has no unused-bit indicator",
            ));
        };
        let unused_bits = indicator.nibble();
        if unused_bits > 3 {
            return Err(Self::error(
                start,
                "binary unused-bit indicator exceeds three",
            ));
        }
        if digits.is_empty() && unused_bits != 0 {
            return Err(Self::error(start, "empty binary payload has unused bits"));
        }
        if unused_bits != 0
            && digits
                .last()
                .is_some_and(|digit| digit.nibble() & ((1 << unused_bits) - 1) != 0)
        {
            return Err(Self::error(start, "unused binary bits are not zero"));
        }
        let packed_len = digits.len().div_ceil(2);
        let mut data = self
            .budget
            .alloc_filled(packed_len, 0_u8, "step_binary_packed_bytes")
            .map_err(|error| Self::resource_error(start, error))?;
        let mut output = 0usize;
        let mut pairs = digits.chunks_exact(2);
        for pair in &mut pairs {
            data[output] = (pair[0].nibble() << 4) | pair[1].nibble();
            output += 1;
        }
        if let [last] = pairs.remainder() {
            data[output] = last.nibble() << 4;
        }
        let unused_bits = unused_bits + if digits.len() % 2 == 1 { 4 } else { 0 };
        self.at += 1;
        Ok(TokenKind::Binary(BinaryValue {
            unused_bits,
            data: data.into_boxed_slice(),
        }))
    }

    fn resource(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.resource_value()
            .or_else(|error| self.recover_metadata_literal(start, b'>', error))
    }

    fn resource_value(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.at += 1;
        let content = self.at;
        let mut value_len = 0usize;
        while let Some(byte) = self.input.get(self.at).copied() {
            if byte == b'>' {
                break;
            }
            if self.print_control_end(self.at).is_some() {
                return Err(Self::error(
                    self.at,
                    "print control directive is not allowed in a resource",
                ));
            }
            if !byte.is_ascii_control() {
                value_len += 1;
            }
            self.at += 1;
        }
        if self.input.get(self.at) != Some(&b'>') {
            return Err(Self::error(start, "unterminated resource token"));
        }
        let mut value = self
            .budget
            .alloc_filled(value_len, 0_u8, "step_uri_lexeme_bytes")
            .map_err(|error| Self::resource_error(start, error))?;
        let mut written = 0usize;
        for &byte in &self.input[content..self.at] {
            if !byte.is_ascii_control() {
                value[written] = byte;
                written += 1;
            }
        }
        let value = String::from_utf8(value)
            .map_err(|_| Self::error(content, "resource token is not UTF-8"))?;
        self.at += 1;
        Ok(TokenKind::Resource(value))
    }

    fn skip_ignored(&mut self) {
        while self.input.get(self.at).is_some_and(u8::is_ascii_control) {
            self.at += 1;
        }
    }

    fn next_non_ignored(&self, mut at: usize) -> Option<u8> {
        while self.input.get(at).is_some_and(u8::is_ascii_control) {
            at += 1;
        }
        self.input.get(at).copied()
    }

    /// The text of `start..end` when it is ASCII with no control byte, so
    /// that normalization would return it unchanged.
    fn plain(&self, start: usize, end: usize) -> Option<&'a str> {
        let bytes = &self.input[start..end];
        if !bytes
            .iter()
            .all(|byte| byte.is_ascii() && !byte.is_ascii_control())
        {
            return None;
        }
        std::str::from_utf8(bytes).ok()
    }

    fn normalized(&self, start: usize, end: usize) -> String {
        if let Some(text) = self.plain(start, end) {
            return text.to_owned();
        }
        self.input[start..end]
            .iter()
            .filter(|byte| !byte.is_ascii_control())
            .map(|byte| char::from(*byte))
            .collect()
    }

    fn print_control_end(&self, at: usize) -> Option<usize> {
        print_control_end(self.input, at)
    }

    fn match_exact_ignoring_controls(&self, at: usize, expected: &[u8]) -> Option<usize> {
        match_exact_ignoring_controls(self.input, at, expected)
    }

    fn error(offset: usize, message: &str) -> LexError {
        LexError {
            offset,
            message: message.into(),
            cause: Cause::Unreadable,
            resource: None,
        }
    }

    /// A token that the grammar admits and whose value the reader holds no
    /// form for.
    fn unrepresentable(offset: usize, message: &str) -> LexError {
        LexError {
            cause: Cause::Undecoded,
            ..Self::error(offset, message)
        }
    }

    fn resource_error(offset: usize, error: CodecError) -> LexError {
        LexError {
            offset,
            message: error.to_string(),
            cause: Cause::Undecoded,
            resource: Some(error),
        }
    }
}

/// An ASCII hexadecimal digit, carrying the four bits it names.
///
/// The type makes the nibble map total: a value of this type exists only
/// because the byte it came from names a hexadecimal digit, so the map from a
/// scanned binary literal to its nibbles has no unreachable arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HexDigit(u8);

impl HexDigit {
    /// The digit an ASCII byte names, or `None` when the byte names none.
    const fn new(byte: u8) -> Option<Self> {
        Some(Self(match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => return None,
        }))
    }

    /// The four bits the digit names, 0 through 15.
    const fn nibble(self) -> u8 {
        self.0
    }
}

/// The end of `expected` at `at`, with control bytes skipped.
fn match_exact_ignoring_controls(input: &[u8], at: usize, expected: &[u8]) -> Option<usize> {
    match_bytes_ignoring_controls(input, at, expected, u8::eq)
}

/// The end of `expected` at `at` in either ASCII case, with control bytes
/// skipped.
fn match_ignoring_controls(input: &[u8], at: usize, expected: &[u8]) -> Option<usize> {
    match_bytes_ignoring_controls(input, at, expected, u8::eq_ignore_ascii_case)
}

/// Matches `expected` at `at`, skipping control bytes. Returns the offset after
/// the match.
fn match_bytes_ignoring_controls(
    input: &[u8],
    mut at: usize,
    expected: &[u8],
    matches: impl Fn(&u8, &u8) -> bool,
) -> Option<usize> {
    for byte in expected {
        while input.get(at).is_some_and(u8::is_ascii_control) {
            at += 1;
        }
        if !input.get(at).is_some_and(|value| matches(value, byte)) {
            return None;
        }
        at += 1;
    }
    Some(at)
}

#[cfg(test)]
mod tests;
