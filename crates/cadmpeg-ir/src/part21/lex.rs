// SPDX-License-Identifier: Apache-2.0
//! Byte-oriented ISO 10303-21 lexical analysis.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::Range;

use crate::scalar::FiniteReal;
use crate::unknown::part::Cause;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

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
    cause: Cause,
    unterminated: bool,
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

    /// Whether statement recovery found an open literal or comment with no
    /// closing boundary before EOF.
    pub fn is_unterminated(&self) -> bool {
        self.unterminated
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

/// If a Part 21 comment (`/* ... */`, or `!* ... *!` when `draft` is true)
/// starts at `at`, returns `Some(Ok(end))` for the byte offset after its
/// closing delimiter inside `..limit`, or `Some(Err(at))` if unterminated.
/// Control octets inside opening and closing delimiters are ignored.
pub fn comment_end(
    input: &[u8],
    at: usize,
    limit: usize,
    draft: bool,
) -> Option<Result<usize, usize>> {
    let slice = input.get(..limit)?;
    let (mut cursor, close) = if let Some(after) = match_exact_ignoring_controls(slice, at, b"/*") {
        (after, b"*/")
    } else if draft {
        let after = match_exact_ignoring_controls(slice, at, b"!*")?;
        (after, b"*!")
    } else {
        return None;
    };
    let mut saw_first = false;
    while let Some(&byte) = slice.get(cursor) {
        cursor = cursor.checked_add(1)?;
        if byte.is_ascii_control() {
            continue;
        }
        if saw_first && byte == close[1] {
            return Some(Ok(cursor));
        }
        saw_first = byte == close[0];
    }
    Some(Err(at))
}

/// Advances past Part 21 signature trivia (ASCII control octets, spaces,
/// print controls, and `/*...*/` comments) starting at `at` within `..end`.
///
/// Returns `Ok((next, saw_separator))` where `saw_separator` is true when a
/// space, print control, or comment was skipped.
///
/// # Errors
///
/// Returns `(offset, message)` when a comment is unterminated or a print
/// control crosses `end`.
pub fn skip_signature_trivia(
    input: &[u8],
    mut at: usize,
    end: usize,
) -> Result<(usize, bool), (usize, &'static str)> {
    let mut saw_separator = false;
    while at < end {
        let Some(&byte) = input.get(at) else {
            break;
        };
        if byte.is_ascii_control() {
            at = at.checked_add(1).ok_or((at, "offset overflow"))?;
            continue;
        }
        if byte == b' ' {
            saw_separator = true;
            at = at.checked_add(1).ok_or((at, "offset overflow"))?;
            continue;
        }
        if let Some(separator_end) = print_control_end(input, at) {
            if separator_end > end {
                return Err((at, "invalid SIGNATURE base64 character"));
            }
            saw_separator = true;
            at = separator_end;
            continue;
        }
        if let Some(comment) = comment_end(input, at, end, false) {
            at = comment.map_err(|start| (start, "unterminated comment"))?;
            saw_separator = true;
            continue;
        }
        break;
    }
    Ok((at, saw_separator))
}

/// Why a Base64 text fails structural validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Base64Error {
    /// A byte outside the standard Base64 alphabet and `=`.
    InvalidCharacter,
    /// Padding appears before the third byte of a quantum or before more bytes.
    InvalidPadding,
    /// No Base64 content byte was seen.
    Empty,
    /// The final quantum has fewer than four bytes.
    IncompleteQuantum,
}

/// Streaming validator for standard Base64 alphabet, 4-byte quanta, and
/// terminal `=` padding.
#[derive(Debug, Default, Clone, Copy)]
pub struct Base64Check {
    quantum_len: usize,
    padding: usize,
    finished: bool,
    saw_content: bool,
}

impl Base64Check {
    /// Validates the next Base64 content byte.
    ///
    /// # Errors
    ///
    /// Returns [`Base64Error`] when `byte` violates Base64 syntax or padding.
    pub fn push(&mut self, byte: u8) -> Result<(), Base64Error> {
        self.saw_content = true;
        let is_alphabet = byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/');
        if self.finished || (self.padding != 0 && is_alphabet) {
            return Err(Base64Error::InvalidPadding);
        }
        if is_alphabet {
            self.quantum_len = self
                .quantum_len
                .checked_add(1)
                .ok_or(Base64Error::InvalidPadding)?;
        } else if byte == b'=' {
            if self.quantum_len < 2 || self.padding == 2 {
                return Err(Base64Error::InvalidPadding);
            }
            self.padding = self
                .padding
                .checked_add(1)
                .ok_or(Base64Error::InvalidPadding)?;
            self.quantum_len = self
                .quantum_len
                .checked_add(1)
                .ok_or(Base64Error::InvalidPadding)?;
        } else {
            return Err(Base64Error::InvalidCharacter);
        }
        if self.quantum_len == 4 {
            self.finished = self.padding != 0;
            self.quantum_len = 0;
            self.padding = 0;
        }
        Ok(())
    }

    /// Checks that content was non-empty and ended on a 4-byte boundary.
    ///
    /// # Errors
    ///
    /// Returns [`Base64Error::Empty`] or [`Base64Error::IncompleteQuantum`].
    pub fn finish(self) -> Result<(), Base64Error> {
        if !self.saw_content {
            return Err(Base64Error::Empty);
        }
        if self.quantum_len != 0 {
            return Err(Base64Error::IncompleteQuantum);
        }
        Ok(())
    }
}

/// Whether `bytes` is a non-empty standard Base64 string without trivia.
#[must_use]
pub fn valid_base64_text(bytes: &[u8]) -> bool {
    let mut check = Base64Check::default();
    bytes.iter().all(|&byte| check.push(byte).is_ok()) && check.finish().is_ok()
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
                let mut next = Self::add_offset(at, 1_usize)?;
                let mut digits = false;
                while let Some(&byte) = input.get(next) {
                    if !byte.is_ascii_digit() && !byte.is_ascii_control() {
                        break;
                    }
                    digits |= byte.is_ascii_digit();
                    next = Self::add_offset(next, 1_usize)?;
                }
                while input
                    .get(next)
                    .is_some_and(|byte| byte.is_ascii_control() || *byte == b' ')
                {
                    next = Self::add_offset(next, 1_usize)?;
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
                        end = Self::add_offset(end, 1_usize)?;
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
                return Self::add_offset(at, 1_usize);
            }
            if let Some(comment) = comment_end(input, at, input.len(), self.is_draft()) {
                at = comment.map_err(|_| {
                    Self::unterminated(
                        start,
                        "statement recovery cannot establish a boundary: unterminated comment",
                    )
                })?;
                continue;
            }
            let delimiter = match byte {
                b'\'' | b'"' => Some(byte),
                b'<' => Some(b'>'),
                _ => None,
            };
            if let Some(delimiter) = delimiter {
                at = Self::add_offset(at, 1_usize)?;
                loop {
                    let Some(&byte) = input.get(at) else {
                        return Err(Self::unterminated(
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
                        at = Self::add_offset(at, 1_usize)?;
                        break;
                    }
                    at = Self::add_offset(at, 1_usize)?;
                }
            } else {
                at = Self::add_offset(at, 1_usize)?;
            }
        }
        Ok(at)
    }

    fn skip_signature_payload(&mut self) -> Result<(), LexError> {
        let start = self.at;
        let name_len = b"ENDSEC".len();
        let mut at = start;
        let mut boundary_allowed = true;
        while at
            .checked_add(name_len)
            .is_some_and(|end| end <= self.input.len())
        {
            if let Some(comment) = comment_end(self.input, at, self.input.len(), false) {
                at = comment
                    .map_err(|comment_start| Self::error(comment_start, "unterminated comment"))?;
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
                at = Self::add_offset(at, 1_usize)?;
                boundary_allowed = true;
                continue;
            }
            let candidate = at;
            let Some(mut after_name) = match_ignoring_controls(self.input, candidate, b"ENDSEC")
            else {
                at = Self::add_offset(at, 1_usize)?;
                boundary_allowed = false;
                continue;
            };
            while self
                .input
                .get(after_name)
                .is_some_and(|byte| byte.is_ascii_control() || *byte == b' ')
            {
                after_name = Self::add_offset(after_name, 1_usize)?;
            }
            if boundary_allowed && self.input.get(after_name) == Some(&b';') {
                self.validate_signature_payload(start, candidate)?;
                self.at = candidate;
                return Ok(());
            }
            at = Self::add_offset(at, 1_usize)?;
            boundary_allowed = false;
        }
        Err(Self::error(start, "unterminated signature section"))
    }

    fn validate_signature_payload(&self, start: usize, end: usize) -> Result<(), LexError> {
        let mut check = Base64Check::default();
        let mut trailing_separator = false;
        let mut offset = start;
        while offset < end {
            let (next, saw_separator) = skip_signature_trivia(self.input, offset, end)
                .map_err(|(at, message)| Self::error(at, message))?;
            if next > offset {
                trailing_separator |= check.saw_content && saw_separator;
                offset = next;
                continue;
            }
            if trailing_separator {
                return Err(Self::error(offset, "invalid SIGNATURE base64 character"));
            }
            if let Err(error) = check.push(self.input[offset]) {
                return Err(Self::error(
                    offset,
                    match error {
                        Base64Error::InvalidPadding => "invalid SIGNATURE base64 padding",
                        _ => "invalid SIGNATURE base64 character",
                    },
                ));
            }
            offset = Self::add_offset(offset, 1_usize)?;
        }
        check.finish().map_err(|error| match error {
            Base64Error::Empty => Self::error(start, "SIGNATURE section has empty base64 content"),
            _ => Self::error(end, "SIGNATURE base64 content has incomplete quantum"),
        })
    }

    fn skip_trivia(&mut self) -> Result<bool, LexError> {
        loop {
            while self.input.get(self.at).is_some_and(u8::is_ascii_control) {
                self.advance(1_usize)?;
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
                self.advance(1_usize)?;
                continue;
            }
            let Some(comment) = comment_end(self.input, self.at, self.input.len(), self.is_draft())
            else {
                return Ok(self.at < self.input.len());
            };
            self.at = comment.map_err(|start| Self::error(start, "unterminated comment"))?;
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
            b'(' => self.one(TokenKind::LParen)?,
            b')' => self.one(TokenKind::RParen)?,
            b',' => self.one(TokenKind::Comma)?,
            b';' => self.one(TokenKind::Semicolon)?,
            b'=' => self.one(TokenKind::Equals)?,
            b'{' => self.one(TokenKind::LBrace)?,
            b'}' => self.one(TokenKind::RBrace)?,
            b':' => self.one(TokenKind::Colon)?,
            b'$' => self.one(TokenKind::Omitted)?,
            b'*' => self.one(TokenKind::Derived)?,
            b'#' => self.occurrence(OccurrencePrefix::Entity)?,
            b'@' => self.occurrence(OccurrencePrefix::Value)?,
            b'\'' => self.string()?,
            b'"' => self.binary()?,
            b'<' => self.resource()?,
            b'.' if Self::add_offset(self.at, 1_usize)
                .ok()
                .and_then(|next| self.next_non_ignored(next))
                .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_') =>
            {
                self.enumeration()?
            }
            b'!' => self.user_name()?,
            b'+' | b'-' | b'0'..=b'9' | b'.' => self.number()?,
            b if b.is_ascii_alphabetic() || b == b'_' => TokenKind::Name(self.name()?),
            _ => return Err(Self::error(start, "unexpected byte")),
        };
        Ok(Token {
            kind,
            span: start..self.at,
        })
    }

    fn one(&mut self, kind: TokenKind) -> Result<TokenKind, LexError> {
        self.advance(1_usize)?;
        if matches!(kind, TokenKind::LBrace) {
            self.tag_name_expected = true;
        }
        Ok(kind)
    }

    fn name(&mut self) -> Result<String, LexError> {
        let start = self.at;
        self.advance(1_usize)?;
        while self.input.get(self.at).is_some_and(|b| {
            b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-' || b.is_ascii_control()
        }) {
            self.advance(1_usize)?;
        }
        let mut name = self.normalized(start, self.at);
        name.make_ascii_uppercase();
        Ok(name)
    }

    fn tag_name(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        if self
            .input
            .get(self.at)
            .is_none_or(|byte| !byte.is_ascii_alphabetic() && *byte != b'_')
        {
            return Err(Self::error(start, "tag name has no identifier"));
        }
        self.advance(1_usize)?;
        while self.input.get(self.at).is_some_and(|byte| {
            byte.is_ascii_alphanumeric() || *byte == b'_' || byte.is_ascii_control()
        }) {
            self.advance(1_usize)?;
        }
        let name = self.normalized(start, self.at);
        Ok(TokenKind::TagName(name))
    }

    fn user_name(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.advance(1_usize)?;
        self.skip_ignored();
        if self
            .input
            .get(self.at)
            .is_none_or(|byte| !byte.is_ascii_alphabetic() && *byte != b'_')
        {
            return Err(Self::error(start, "user-defined name has no identifier"));
        }
        Ok(TokenKind::UserName(self.name()?))
    }

    fn occurrence(&mut self, prefix: OccurrencePrefix) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.advance(1_usize)?;
        self.skip_ignored();
        match self.input.get(self.at).copied() {
            Some(byte) if byte.is_ascii_digit() => {
                let digits = self.at;
                while let Some(byte) = self.input.get(self.at).copied() {
                    if byte.is_ascii_digit() || byte.is_ascii_control() {
                        self.advance(1_usize)?;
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
                self.advance(1_usize)?;
                while let Some(byte) = self.input.get(self.at).copied() {
                    if byte.is_ascii_alphanumeric() || byte == b'_' || byte.is_ascii_control() {
                        self.advance(1_usize)?;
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
            self.advance(1_usize)?;
            self.skip_ignored();
        }
        let mut dot = false;
        let mut exponent = false;
        while let Some(&b) = self.input.get(self.at) {
            match b {
                byte if byte.is_ascii_control() => self.advance(1_usize)?,
                b'0'..=b'9' => self.advance(1_usize)?,
                b'.' if !dot => {
                    dot = true;
                    self.advance(1_usize)?;
                }
                b'E' | b'e' | b'D' | b'd' if !exponent => {
                    exponent = true;
                    self.advance(1_usize)?;
                    self.skip_ignored();
                    if self
                        .input
                        .get(self.at)
                        .is_some_and(|b| matches!(b, b'+' | b'-'))
                    {
                        self.advance(1_usize)?;
                        self.skip_ignored();
                    }
                }
                _ => break,
            }
        }
        let rewritten;
        let raw = match self.plain(start, self.at) {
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
                    let mut index = 0_usize;
                    while index < raw.len() {
                        if raw.as_bytes()[index] == b'D' {
                            raw.replace_range(index..=index, "E");
                        }
                        index = Self::add_offset(index, 1_usize)?;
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
        self.enumeration_value().or_else(|error| {
            if error.resource.is_some()
                || !matches!(self.literal_admission, LiteralAdmission::Metadata)
            {
                return Err(error);
            }
            let scan_start = Self::add_offset(start, 1_usize)?;
            for (offset, &byte) in self.input[scan_start..].iter().enumerate() {
                let end = Self::add_offset(scan_start, offset)?;
                if byte == b'.' {
                    self.at = Self::add_offset(end, 1_usize)?;
                    return Ok(TokenKind::UninterpretedLiteral(error.cause));
                }
                if matches!(
                    byte,
                    b';' | b'('
                        | b')'
                        | b','
                        | b'\''
                        | b'"'
                        | b'<'
                        | b'>'
                        | b'='
                        | b'{'
                        | b'}'
                        | b':'
                        | b'#'
                        | b'@'
                        | b'!'
                        | b'*'
                        | b'$'
                ) {
                    break;
                }
            }
            Err(error)
        })
    }

    fn enumeration_value(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.advance(1_usize)?;
        self.skip_ignored();
        let name_start = self.at;
        while self
            .input
            .get(self.at)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || b.is_ascii_control())
        {
            self.advance(1_usize)?;
        }
        self.skip_ignored();
        if self.input.get(self.at) != Some(&b'.') {
            return Err(Self::error(start, "unterminated enumeration"));
        }
        let mut name = self.normalized(name_start, self.at);
        name.make_ascii_uppercase();
        self.advance(1_usize)?;
        Ok(TokenKind::Enumeration(name))
    }

    fn string(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.advance(1_usize)?;
        let content = self.at;
        loop {
            match self.input.get(self.at).copied() {
                Some(b'\'') => {
                    if let Some(end) = self.match_exact_ignoring_controls(self.at, b"''") {
                        self.at = end;
                    } else {
                        let mut bytes = self.input[content..self.at].to_vec();
                        bytes.retain(|byte| !byte.is_ascii_control());
                        self.advance(1_usize)?;
                        return Ok(TokenKind::String(bytes));
                    }
                }
                Some(byte) if byte.is_ascii_control() => {
                    self.advance(1_usize)?;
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
                        self.advance(1_usize)?;
                    }
                }
                Some(_) => self.advance(1_usize)?,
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
        let search_start = Self::add_offset(start, 1_usize)?;
        for end in search_start..self.input.len() {
            if self.input[end] == closing {
                self.at = Self::add_offset(end, 1_usize)?;
                return Ok(TokenKind::UninterpretedLiteral(error.cause));
            }
        }
        Err(error)
    }

    fn binary_value(&mut self) -> Result<TokenKind, LexError> {
        let start = self.at;
        self.advance(1_usize)?;
        let content = self.at;
        let mut digit_count = 0_usize;
        while let Some(byte) = self.input.get(self.at).copied() {
            if HexDigit::new(byte).is_some() {
                digit_count = Self::add_offset(digit_count, 1_usize)?;
                self.advance(1_usize)?;
            } else if byte.is_ascii_control() {
                self.advance(1_usize)?;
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
        let mut written = 0_usize;
        while cursor < self.at {
            let byte = self.input[cursor];
            if let Some(digit) = HexDigit::new(byte) {
                raw[written] = digit;
                written = Self::add_offset(written, 1_usize)?;
                cursor = Self::add_offset(cursor, 1_usize)?;
            } else if byte.is_ascii_control() {
                cursor = Self::add_offset(cursor, 1_usize)?;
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
        let mask = 1_u8
            .checked_shl(u32::from(unused_bits))
            .and_then(|bit| bit.checked_sub(1_u8))
            .ok_or_else(|| Self::error(start, "binary unused-bit indicator exceeds three"))?;
        if unused_bits != 0
            && digits
                .last()
                .is_some_and(|digit| digit.nibble() & mask != 0)
        {
            return Err(Self::error(start, "unused binary bits are not zero"));
        }
        let packed_len = digits.len().div_ceil(2);
        let mut data = self
            .budget
            .alloc_filled(packed_len, 0_u8, "step_binary_packed_bytes")
            .map_err(|error| Self::resource_error(start, error))?;
        let mut output = 0_usize;
        let mut pairs = digits.chunks_exact(2);
        for pair in &mut pairs {
            data[output] = (pair[0].nibble() << 4) | pair[1].nibble();
            output = Self::add_offset(output, 1_usize)?;
        }
        if let [last] = pairs.remainder() {
            data[output] = last.nibble() << 4;
        }
        let unused_bits = unused_bits
            .checked_add(if digits.len().is_multiple_of(2) {
                0_u8
            } else {
                4_u8
            })
            .ok_or_else(|| Self::error(start, "binary unused-bit indicator overflow"))?;
        self.advance(1_usize)?;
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
        self.advance(1_usize)?;
        let content = self.at;
        let mut value_len = 0_usize;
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
                value_len = Self::add_offset(value_len, 1_usize)?;
            }
            self.advance(1_usize)?;
        }
        if self.input.get(self.at) != Some(&b'>') {
            return Err(Self::error(start, "unterminated resource token"));
        }
        let mut value = self
            .budget
            .alloc_filled(value_len, 0_u8, "step_uri_lexeme_bytes")
            .map_err(|error| Self::resource_error(start, error))?;
        let mut written = 0_usize;
        for &byte in &self.input[content..self.at] {
            if !byte.is_ascii_control() {
                value[written] = byte;
                written = Self::add_offset(written, 1_usize)?;
            }
        }
        let value = String::from_utf8(value)
            .map_err(|_| Self::error(content, "resource token is not UTF-8"))?;
        self.advance(1_usize)?;
        Ok(TokenKind::Resource(value))
    }

    fn skip_ignored(&mut self) {
        while self.input.get(self.at).is_some_and(u8::is_ascii_control) {
            let Some(next) = self.at.checked_add(1_usize) else {
                break;
            };
            self.at = next;
        }
    }

    fn next_non_ignored(&self, mut at: usize) -> Option<u8> {
        while self.input.get(at).is_some_and(u8::is_ascii_control) {
            at = at.checked_add(1_usize)?;
        }
        self.input.get(at).copied()
    }

    fn add_offset(at: usize, delta: usize) -> Result<usize, LexError> {
        at.checked_add(delta)
            .ok_or_else(|| Self::error(at, "lexer offset overflow"))
    }

    fn advance(&mut self, delta: usize) -> Result<(), LexError> {
        self.at = Self::add_offset(self.at, delta)?;
        Ok(())
    }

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
            unterminated: false,
            resource: None,
        }
    }

    fn unterminated(offset: usize, message: &str) -> LexError {
        LexError {
            unterminated: true,
            ..Self::error(offset, message)
        }
    }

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
            unterminated: false,
            resource: Some(error),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HexDigit(u8);

impl HexDigit {
    const fn new(byte: u8) -> Option<Self> {
        let nibble = match byte {
            b'0'..=b'9' => byte.checked_sub(b'0'),
            b'a'..=b'f' => match byte.checked_sub(b'a') {
                Some(delta) => delta.checked_add(10_u8),
                None => None,
            },
            b'A'..=b'F' => match byte.checked_sub(b'A') {
                Some(delta) => delta.checked_add(10_u8),
                None => None,
            },
            _ => None,
        };
        match nibble {
            Some(value) => Some(Self(value)),
            None => None,
        }
    }

    const fn nibble(self) -> u8 {
        self.0
    }
}

/// Matches `expected` starting at `at` in `input`, ignoring ASCII control
/// octets between bytes.
#[must_use]
pub fn match_exact_ignoring_controls(input: &[u8], at: usize, expected: &[u8]) -> Option<usize> {
    match_bytes_ignoring_controls(input, at, expected, u8::eq)
}

fn match_ignoring_controls(input: &[u8], at: usize, expected: &[u8]) -> Option<usize> {
    match_bytes_ignoring_controls(input, at, expected, u8::eq_ignore_ascii_case)
}

fn match_bytes_ignoring_controls(
    input: &[u8],
    mut at: usize,
    expected: &[u8],
    matches: impl Fn(&u8, &u8) -> bool,
) -> Option<usize> {
    for byte in expected {
        while input.get(at).is_some_and(u8::is_ascii_control) {
            at = at.checked_add(1_usize)?;
        }
        if input.get(at).is_none_or(|value| !matches(value, byte)) {
            return None;
        }
        at = at.checked_add(1_usize)?;
    }
    Some(at)
}

#[cfg(test)]
mod tests;
