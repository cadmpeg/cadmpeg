// SPDX-License-Identifier: Apache-2.0
//! Bounded ISO 32000 PDF lexer, object parser, and PDF text string decoder.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{View, WorkBudget};
use cadmpeg_core::CodecError;

use crate::object::{PdfDict, PdfObj, PdfObjId, PdfStreamRef};

/// Maximum nesting depth for arrays and dictionaries during parsing.
// resource-cap: MAX_PDF_PARSE_DEPTH = 2
pub(crate) const MAX_PDF_PARSE_DEPTH: usize = 64;

/// Maximum elements allowed in a single PDF array.
// resource-cap: MAX_PDF_ARRAY_ITEMS = 2
pub(crate) const MAX_PDF_ARRAY_ITEMS: usize = 65_536;

/// Maximum entries allowed in a single PDF dictionary.
// resource-cap: MAX_PDF_DICT_ENTRIES = 2
pub(crate) const MAX_PDF_DICT_ENTRIES: usize = 16_384;

/// Maximum byte length allowed for a single PDF string literal or hex string.
// resource-cap: MAX_PDF_STRING_BYTES = 2
pub(crate) const MAX_PDF_STRING_BYTES: usize = 16 * 1024 * 1024;

/// Input bytes one unit of the work budget pays for.
pub(crate) const SCANNED_BYTES_PER_UNIT: usize = 16;

/// Returns true for ISO 32000-1 §7.2.2 white-space bytes.
pub(crate) const fn is_ws(byte: u8) -> bool {
    matches!(byte, 0x00 | 0x09 | 0x0a | 0x0c | 0x0d | 0x20)
}

/// Returns true for ISO 32000-1 §7.2.2 delimiter bytes.
pub(crate) const fn is_delim(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

/// Returns the numeric value of an ASCII hexadecimal digit.
pub(crate) const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => byte.checked_sub(b'0'),
        b'a'..=b'f' => match byte.checked_sub(b'a') {
            Some(v) => v.checked_add(10),
            None => None,
        },
        b'A'..=b'F' => match byte.checked_sub(b'A') {
            Some(v) => v.checked_add(10),
            None => None,
        },
        _ => None,
    }
}

/// Stateful cursor over a PDF byte slice.
pub(crate) struct Lexer<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    /// Creates a lexer positioned at `offset` within `bytes`.
    pub(crate) fn new(bytes: &'a [u8], offset: usize) -> Self {
        Self {
            bytes,
            pos: offset.min(bytes.len()),
        }
    }

    /// Remaining unread bytes.
    pub(crate) fn remaining(&self) -> &'a [u8] {
        self.bytes.get(self.pos..).unwrap_or(&[])
    }

    /// Advances past whitespace and `%` comments.
    pub(crate) fn skip_ws_and_comments(&mut self) {
        while let Some(&byte) = self.bytes.get(self.pos) {
            if is_ws(byte) {
                match self.pos.checked_add(1) {
                    Some(next) => self.pos = next,
                    None => break,
                }
            } else if byte == b'%' {
                while let Some(&c) = self.bytes.get(self.pos) {
                    match self.pos.checked_add(1) {
                        Some(next) => self.pos = next,
                        None => return,
                    }
                    if c == b'\n' || c == b'\r' {
                        break;
                    }
                }
            } else {
                break;
            }
        }
    }

    /// Reads an ASCII regular token (bounded by whitespace or delimiters).
    pub(crate) fn read_token(&mut self) -> Option<&'a [u8]> {
        self.skip_ws_and_comments();
        let start = self.pos;
        while let Some(&byte) = self.bytes.get(self.pos) {
            if is_ws(byte) || is_delim(byte) {
                break;
            }
            self.pos = self.pos.checked_add(1)?;
        }
        (self.pos > start)
            .then(|| self.bytes.get(start..self.pos))
            .flatten()
    }

    /// Consumes `keyword` if it sits at the current position (after whitespace/comments)
    /// and is followed by whitespace, a delimiter, or EOF.
    pub(crate) fn eat_keyword(&mut self, keyword: &[u8]) -> bool {
        let saved = self.pos;
        self.skip_ws_and_comments();
        let rest = self.remaining();
        if let Some(after) = rest.strip_prefix(keyword) {
            if after.first().is_none_or(|&b| is_ws(b) || is_delim(b)) {
                if let Some(next) = self.pos.checked_add(keyword.len()) {
                    self.pos = next;
                    return true;
                }
            }
        }
        self.pos = saved;
        false
    }

    /// Parses an indirect object header `obj_num gen_num obj` followed by its value
    /// (including stream framing when the value is a dictionary followed by `stream`).
    ///
    /// The bytes read are charged to `budget`, also when the object does not
    /// parse: a scan may start an object at every header in the file.
    pub(crate) fn parse_indirect_object(
        &mut self,
        budget: &WorkBudget,
    ) -> Result<(PdfObjId, PdfObj), CodecError> {
        let start = self.pos;
        let parsed = self.indirect_object(budget);
        let Some(read) = self.pos.checked_sub(start) else {
            return Err(CodecError::Malformed("PDF lexer moved backward".into()));
        };
        if !budget.charge_by(read / SCANNED_BYTES_PER_UNIT) {
            return Err(CodecError::Malformed(
                "PDF parse work budget exceeded".into(),
            ));
        }
        parsed
    }

    fn indirect_object(&mut self, budget: &WorkBudget) -> Result<(PdfObjId, PdfObj), CodecError> {
        let obj_num = self
            .read_token()
            .and_then(parse_u32_ascii)
            .ok_or_else(|| CodecError::Malformed("expected indirect object number".into()))?;
        let gen_num = self
            .read_token()
            .and_then(parse_u32_ascii)
            .ok_or_else(|| CodecError::Malformed("expected indirect generation number".into()))?;
        if !self.eat_keyword(b"obj") {
            return Err(CodecError::Malformed("expected `obj` keyword".into()));
        }
        let obj_id = (obj_num, gen_num);
        let value = self.parse_object_inner(budget, 0, Some(obj_id), true)?;
        Ok((obj_id, value))
    }

    /// Parses one PDF object (without checking for a following `stream` keyword).
    pub(crate) fn parse_object(&mut self, budget: &WorkBudget) -> Result<PdfObj, CodecError> {
        self.parse_object_inner(budget, 0, None, false)
    }

    /// Parses one PDF object and collapses `N G R` indirect references.
    fn parse_object_inner(
        &mut self,
        budget: &WorkBudget,
        depth: usize,
        owner_id: Option<PdfObjId>,
        allow_stream: bool,
    ) -> Result<PdfObj, CodecError> {
        if !budget.charge() {
            return Err(CodecError::Malformed(
                "PDF parse work budget exceeded".into(),
            ));
        }
        let Some(inner) = depth
            .checked_add(1)
            .filter(|inner| *inner <= MAX_PDF_PARSE_DEPTH)
        else {
            return Err(CodecError::Malformed(
                "PDF nesting depth limit exceeded".into(),
            ));
        };

        self.skip_ws_and_comments();
        let Some(&first) = self.bytes.get(self.pos) else {
            return Err(CodecError::Malformed("unexpected end of PDF object".into()));
        };

        match first {
            b'/' => Ok(PdfObj::Name(self.parse_name()?)),
            b'(' => Ok(PdfObj::Str(self.parse_literal_string()?)),
            b'<' => {
                let next_pos = self.pos.checked_add(1);
                if next_pos.and_then(|i| self.bytes.get(i)) == Some(&b'<') {
                    let dict = self.parse_dict(budget, inner)?;
                    if allow_stream {
                        if let Some(stream_ref) = self.try_parse_stream(dict.clone(), owner_id) {
                            return Ok(PdfObj::Stream(stream_ref));
                        }
                    }
                    Ok(PdfObj::Dict(dict))
                } else {
                    Ok(PdfObj::Str(self.parse_hex_string()?))
                }
            }
            b'[' => Ok(PdfObj::Array(self.parse_array(budget, inner)?)),
            b'>' | b']' | b')' => Err(CodecError::malformed(format_args!(
                "unexpected PDF delimiter `{}`",
                char::from(first)
            ))),
            _ => {
                let tok = self
                    .read_token()
                    .ok_or_else(|| CodecError::Malformed("expected PDF token".into()))?;
                match tok {
                    b"true" => Ok(PdfObj::Bool(true)),
                    b"false" => Ok(PdfObj::Bool(false)),
                    b"null" => Ok(PdfObj::Null),
                    _ => {
                        if let Some(int_val) = parse_i64_ascii(tok) {
                            // Check for indirect reference `N G R` when `int_val >= 0`.
                            if let Ok(obj_num) = u32::try_from(int_val) {
                                let saved = self.pos;
                                if let Some(gen_tok) = self.read_token() {
                                    if let Some(gen_num) = parse_u32_ascii(gen_tok) {
                                        if self.eat_keyword(b"R") {
                                            return Ok(PdfObj::Ref((obj_num, gen_num)));
                                        }
                                    }
                                }
                                self.pos = saved;
                            }
                            Ok(PdfObj::Int(int_val))
                        } else if let Some(real_val) = parse_f64_ascii(tok) {
                            Ok(PdfObj::Real(real_val))
                        } else {
                            Err(CodecError::malformed(format_args!(
                                "unrecognized PDF token `{}`",
                                String::from_utf8_lossy(tok)
                            )))
                        }
                    }
                }
            }
        }
    }

    fn parse_name(&mut self) -> Result<Vec<u8>, CodecError> {
        // Consume leading `/`.
        self.pos = self
            .pos
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("PDF name offset overflow".into()))?;
        let mut out = Vec::new();
        while let Some(&byte) = self.bytes.get(self.pos) {
            if is_ws(byte) || is_delim(byte) {
                break;
            }
            if byte == b'#' {
                let hi_pos = self.pos.checked_add(1);
                let lo_pos = self.pos.checked_add(2);
                if let (Some(hi_b), Some(lo_b)) = (
                    hi_pos.and_then(|i| self.bytes.get(i)),
                    lo_pos.and_then(|i| self.bytes.get(i)),
                ) {
                    if let (Some(hi), Some(lo)) = (hex_nibble(*hi_b), hex_nibble(*lo_b)) {
                        out.push((hi << 4) | lo);
                        self.pos = self.pos.checked_add(3).ok_or_else(|| {
                            CodecError::Malformed("PDF name offset overflow".into())
                        })?;
                        continue;
                    }
                }
            }
            out.push(byte);
            if out.len() > MAX_PDF_STRING_BYTES {
                return Err(CodecError::Malformed("PDF name exceeds size limit".into()));
            }
            self.pos = self
                .pos
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("PDF name offset overflow".into()))?;
        }
        Ok(out)
    }

    fn parse_literal_string(&mut self) -> Result<Vec<u8>, CodecError> {
        // Consume opening `(`.
        self.pos = self
            .pos
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("PDF string offset overflow".into()))?;
        let mut out = Vec::new();
        let mut depth: usize = 0;

        while let Some(&byte) = self.bytes.get(self.pos) {
            self.pos = self
                .pos
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("PDF string offset overflow".into()))?;
            match byte {
                b'(' => {
                    depth = depth.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("PDF string paren depth overflow".into())
                    })?;
                    out.push(b'(');
                }
                b')' => {
                    if depth == 0 {
                        return Ok(out);
                    }
                    depth = depth.checked_sub(1).ok_or_else(|| {
                        CodecError::Malformed("PDF string paren depth underflow".into())
                    })?;
                    out.push(b')');
                }
                b'\r' => {
                    if self.bytes.get(self.pos) == Some(&b'\n') {
                        self.pos = self.pos.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("PDF string offset overflow".into())
                        })?;
                    }
                    out.push(b'\n');
                }
                b'\\' => {
                    let Some(&esc) = self.bytes.get(self.pos) else {
                        break;
                    };
                    self.pos = self.pos.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("PDF string offset overflow".into())
                    })?;
                    match esc {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'(' => out.push(b'('),
                        b')' => out.push(b')'),
                        b'\\' => out.push(b'\\'),
                        b'\n' => {}
                        b'\r' => {
                            if self.bytes.get(self.pos) == Some(&b'\n') {
                                self.pos = self.pos.checked_add(1).ok_or_else(|| {
                                    CodecError::Malformed("PDF string offset overflow".into())
                                })?;
                            }
                        }
                        d if (b'0'..=b'7').contains(&d) => {
                            let mut val = u16::from(d.abs_diff(b'0'));
                            for _ in 0..2 {
                                let Some(&next) = self.bytes.get(self.pos) else {
                                    break;
                                };
                                if !(b'0'..=b'7').contains(&next) {
                                    break;
                                }
                                val = val
                                    .checked_mul(8)
                                    .and_then(|v| v.checked_add(u16::from(next.abs_diff(b'0'))))
                                    .ok_or_else(|| {
                                        CodecError::Malformed("PDF octal escape overflow".into())
                                    })?;
                                self.pos = self.pos.checked_add(1).ok_or_else(|| {
                                    CodecError::Malformed("PDF string offset overflow".into())
                                })?;
                            }
                            out.push(u8::try_from(val & 0xff).unwrap_or(0));
                        }
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
            if out.len() > MAX_PDF_STRING_BYTES {
                return Err(CodecError::Malformed(
                    "PDF string exceeds size limit".into(),
                ));
            }
        }
        Err(CodecError::Malformed(
            "unterminated PDF literal string".into(),
        ))
    }

    fn parse_hex_string(&mut self) -> Result<Vec<u8>, CodecError> {
        // Consume opening `<`.
        self.pos = self
            .pos
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("PDF hex string offset overflow".into()))?;
        let mut out = Vec::new();
        let mut high: Option<u8> = None;

        while let Some(&byte) = self.bytes.get(self.pos) {
            self.pos = self
                .pos
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("PDF hex string offset overflow".into()))?;
            if is_ws(byte) {
                continue;
            }
            if byte == b'>' {
                if let Some(hi) = high {
                    out.push(hi << 4);
                }
                return Ok(out);
            }
            let nibble = hex_nibble(byte)
                .ok_or_else(|| CodecError::Malformed("invalid hex digit in PDF string".into()))?;
            match high {
                None => high = Some(nibble),
                Some(hi) => {
                    out.push((hi << 4) | nibble);
                    high = None;
                    if out.len() > MAX_PDF_STRING_BYTES {
                        return Err(CodecError::Malformed(
                            "PDF hex string exceeds size limit".into(),
                        ));
                    }
                }
            }
        }
        Err(CodecError::Malformed("unterminated PDF hex string".into()))
    }

    fn parse_array(
        &mut self,
        budget: &WorkBudget,
        depth: usize,
    ) -> Result<Vec<PdfObj>, CodecError> {
        // Consume `[`.
        self.pos = self
            .pos
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("PDF array offset overflow".into()))?;
        let mut items = Vec::new();
        loop {
            self.skip_ws_and_comments();
            let Some(&ch) = self.bytes.get(self.pos) else {
                return Err(CodecError::Malformed("unterminated PDF array".into()));
            };
            if ch == b']' {
                self.pos = self
                    .pos
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("PDF array offset overflow".into()))?;
                return Ok(items);
            }
            if items.len() >= MAX_PDF_ARRAY_ITEMS {
                return Err(CodecError::Malformed("PDF array exceeds item limit".into()));
            }
            let item = self.parse_object_inner(budget, depth, None, false)?;
            items.push(item);
        }
    }

    fn parse_dict(&mut self, budget: &WorkBudget, depth: usize) -> Result<PdfDict, CodecError> {
        // Consume `<<`.
        self.pos = self
            .pos
            .checked_add(2)
            .ok_or_else(|| CodecError::Malformed("PDF dict offset overflow".into()))?;
        let mut dict = PdfDict::new();
        loop {
            self.skip_ws_and_comments();
            let Some(rest) = self.bytes.get(self.pos..) else {
                return Err(CodecError::Malformed("unterminated PDF dictionary".into()));
            };
            if rest.starts_with(b">>") {
                self.pos = self
                    .pos
                    .checked_add(2)
                    .ok_or_else(|| CodecError::Malformed("PDF dict offset overflow".into()))?;
                return Ok(dict);
            }
            if !rest.starts_with(b"/") {
                return Err(CodecError::Malformed(
                    "expected `/Name` key in PDF dictionary".into(),
                ));
            }
            if dict.len() >= MAX_PDF_DICT_ENTRIES {
                return Err(CodecError::Malformed(
                    "PDF dictionary exceeds entry limit".into(),
                ));
            }
            let key = self.parse_name()?;
            let val = self.parse_object_inner(budget, depth, None, false)?;
            dict.insert(key, val);
        }
    }

    fn try_parse_stream(
        &mut self,
        dict: PdfDict,
        object_id: Option<PdfObjId>,
    ) -> Option<PdfStreamRef> {
        let saved = self.pos;
        self.skip_ws_and_comments();
        let after_kw = self.remaining().strip_prefix(b"stream")?;
        let after_kw_pos = self.pos.checked_add(6)?;
        let body_rel = if after_kw.starts_with(b"\r\n") {
            2_usize
        } else if after_kw.starts_with(b"\n") || after_kw.starts_with(b"\r") {
            1_usize
        } else {
            self.pos = saved;
            return None;
        };
        let body_offset = after_kw_pos.checked_add(body_rel)?;
        let (body_len, truncated, truncation_reason) = match dict.get(b"Length".as_slice()) {
            Some(PdfObj::Int(n)) => match usize::try_from(*n) {
                Ok(len) => match body_offset.checked_add(len) {
                    Some(end) if end <= self.bytes.len() => (Some(len), false, None),
                    Some(_) => {
                        let available = self.bytes.get(body_offset..).map_or(0, <[u8]>::len);
                        (
                            None,
                            true,
                            Some(format!(
                                "declared /Length {len} exceeds remaining {available} bytes"
                            )),
                        )
                    }
                    None => (
                        None,
                        true,
                        Some(format!("declared /Length {len} overflows input")),
                    ),
                },
                Err(_) => (
                    None,
                    true,
                    Some("negative or overflowing /Length".to_owned()),
                ),
            },
            // Indirect `/Length` is resolved lazily by the document loader.
            Some(PdfObj::Ref(_)) | None => (None, false, None),
            _ => (None, false, None),
        };
        self.pos = body_offset;
        Some(PdfStreamRef {
            dict,
            body_offset,
            body_len,
            truncated,
            truncation_reason,
            object_id,
        })
    }
}

/// Parses an unsigned decimal ASCII `u32`.
pub(crate) fn parse_u32_ascii(bytes: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(bytes).ok()?;
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u32>().ok()
}

/// Parses a signed decimal ASCII `i64`.
pub(crate) fn parse_i64_ascii(bytes: &[u8]) -> Option<i64> {
    let text = std::str::from_utf8(bytes).ok()?;
    if text.is_empty() {
        return None;
    }
    let digits = text
        .strip_prefix('+')
        .or_else(|| text.strip_prefix('-'))
        .unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<i64>().ok()
}

/// Parses a finite PDF real number (allowing leading/trailing decimal point).
pub(crate) fn parse_f64_ascii(bytes: &[u8]) -> Option<f64> {
    let text = std::str::from_utf8(bytes).ok()?;
    if text.is_empty() {
        return None;
    }
    let body = text
        .strip_prefix('+')
        .or_else(|| text.strip_prefix('-'))
        .unwrap_or(text);
    let mut saw_dot = false;
    let mut saw_digit = false;
    for b in body.bytes() {
        if b.is_ascii_digit() {
            saw_digit = true;
        } else if b == b'.' && !saw_dot {
            saw_dot = true;
        } else {
            return None;
        }
    }
    if !saw_digit {
        return None;
    }
    let val = text.parse::<f64>().ok()?;
    val.is_finite().then_some(val)
}

/// Decodes a PDF text string (UTF-16BE BOM, UTF-16LE BOM, UTF-8 BOM, valid
/// UTF-8, or ISO 32000-1 Annex D `PDFDocEncoding`) into a Rust `String`, and
/// reports whether a UTF-16 string contained an odd trailing byte or unpaired
/// surrogate that was replaced.
pub(crate) fn decode_pdf_text_string_checked(raw: &[u8]) -> (String, bool) {
    let mut bad_utf16 = false;
    let decoded = if let Some(rest) = raw.strip_prefix(&[0xfe, 0xff]) {
        if rest.len() % 2 != 0 {
            bad_utf16 = true;
        }
        let mut view = View::over_retained(rest);
        let units = std::iter::from_fn(move || view.u16_be());
        let mut out = String::new();
        for ch in char::decode_utf16(units) {
            match ch {
                Ok(c) => out.push(c),
                Err(_) => {
                    bad_utf16 = true;
                    out.push(char::REPLACEMENT_CHARACTER);
                }
            }
        }
        out
    } else if let Some(rest) = raw.strip_prefix(&[0xff, 0xfe]) {
        let (text, replaced) = cadmpeg_core::decode::utf16le_checked(rest);
        bad_utf16 = replaced;
        text
    } else if let Some(rest) = raw.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        String::from_utf8_lossy(rest).into_owned()
    } else if let Ok(text) = std::str::from_utf8(raw) {
        text.to_owned()
    } else {
        let mut out = String::with_capacity(raw.len());
        for &byte in raw {
            out.push(pdf_doc_encoding_char(byte));
        }
        out
    };
    (decoded.trim_end_matches('\0').to_owned(), bad_utf16)
}

#[cfg(test)]
pub(crate) fn decode_pdf_text_string(raw: &[u8]) -> String {
    decode_pdf_text_string_checked(raw).0
}

/// Maps one byte in ISO 32000-1 Annex D `PDFDocEncoding` to Unicode.
fn pdf_doc_encoding_char(byte: u8) -> char {
    match byte {
        0x18 => '\u{02d8}',
        0x19 => '\u{02c7}',
        0x1a => '\u{02c6}',
        0x1b => '\u{02d9}',
        0x1c => '\u{02dd}',
        0x1d => '\u{02db}',
        0x1e => '\u{02da}',
        0x1f => '\u{02dc}',
        0x80 => '\u{2022}',
        0x81 => '\u{2020}',
        0x82 => '\u{2021}',
        0x83 => '\u{2026}',
        0x84 => '\u{2014}',
        0x85 => '\u{2013}',
        0x86 => '\u{0192}',
        0x87 => '\u{2044}',
        0x88 => '\u{2039}',
        0x89 => '\u{203a}',
        0x8a => '\u{2212}',
        0x8b => '\u{2030}',
        0x8c => '\u{201e}',
        0x8d => '\u{201c}',
        0x8e => '\u{201d}',
        0x8f => '\u{2018}',
        0x90 => '\u{2019}',
        0x91 => '\u{201a}',
        0x92 => '\u{2122}',
        0x93 => '\u{fb01}',
        0x94 => '\u{fb02}',
        0x95 => '\u{0141}',
        0x96 => '\u{0152}',
        0x97 => '\u{0160}',
        0x98 => '\u{0178}',
        0x99 => '\u{017d}',
        0x9a => '\u{0131}',
        0x9b => '\u{0142}',
        0x9c => '\u{0153}',
        0x9d => '\u{0161}',
        0x9e => '\u{017e}',
        0x9f => '\u{fffd}',
        0xa0 => '\u{20ac}',
        other => char::from(other),
    }
}

/// The bytes `start..end` of `parent`, keeping their place in the source.
pub(crate) fn relative_child(parent: View<'_>, start: usize, end: usize) -> Option<View<'_>> {
    let abs_start = parent.start().checked_add(start)?;
    let abs_end = parent.start().checked_add(end)?;
    parent.child(abs_start, abs_end)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::WorkBudget;
    use cadmpeg_core::CodecError;

    use super::{decode_pdf_text_string, Lexer};
    use crate::object::PdfObj;

    #[test]
    fn parses_names_strings_arrays_dicts_and_refs() {
        let src = b"<< /Type /3D#20View /XN (A (nested) \\(esc\\) \\101) /Hex <4869> /Nums [1 -2 .5 3. 10 0 R true false null] >>";
        let mut lex = Lexer::new(src, 0);
        let obj = lex.parse_object(&WorkBudget::new(1024)).unwrap();
        let dict = obj.as_dict().unwrap();
        assert_eq!(
            dict.get(b"Type".as_slice()).unwrap().as_name(),
            Some(b"3D View".as_slice())
        );
        assert_eq!(
            dict.get(b"XN".as_slice()).unwrap().as_str_bytes(),
            Some(b"A (nested) (esc) A".as_slice())
        );
        assert_eq!(
            dict.get(b"Hex".as_slice()).unwrap().as_str_bytes(),
            Some(b"Hi".as_slice())
        );
        let arr = dict.get(b"Nums".as_slice()).unwrap().as_array().unwrap();
        assert_eq!(arr.len(), 8);
        assert_eq!(arr[0], PdfObj::Int(1));
        assert_eq!(arr[1], PdfObj::Int(-2));
        assert_eq!(arr[2], PdfObj::Real(0.5));
        assert_eq!(arr[3], PdfObj::Real(3.0));
        assert_eq!(arr[4], PdfObj::Ref((10, 0)));
        assert_eq!(arr[5], PdfObj::Bool(true));
        assert_eq!(arr[6], PdfObj::Bool(false));
        assert_eq!(arr[7], PdfObj::Null);
    }

    #[test]
    fn decodes_utf16be_utf16le_and_pdfdoc_strings() {
        assert_eq!(
            decode_pdf_text_string(&[0xfe, 0xff, 0x00, b'O', 0x00, b'K']),
            "OK"
        );
        assert_eq!(
            decode_pdf_text_string(&[0xff, 0xfe, b'H', 0x00, b'i', 0x00]),
            "Hi"
        );
        assert_eq!(
            decode_pdf_text_string(&[0x80, 0x20, 0xb0]),
            "\u{2022} \u{00b0}"
        );
    }

    #[test]
    fn flags_malformed_utf16be_and_utf16le_text_strings() {
        let (ok_be, bad_be) = super::decode_pdf_text_string_checked(&[0xfe, 0xff, 0x00, b'A']);
        assert_eq!(ok_be, "A");
        assert!(!bad_be);
        let (_, odd_be) = super::decode_pdf_text_string_checked(&[0xfe, 0xff, 0x00, b'A', 0x00]);
        assert!(odd_be);
        let (_, unpaired_be) = super::decode_pdf_text_string_checked(&[0xfe, 0xff, 0xd8, 0x00]);
        assert!(unpaired_be);
        let (_, odd_le) = super::decode_pdf_text_string_checked(&[0xff, 0xfe, b'A', 0x00, 0x00]);
        assert!(odd_le);
        let (_, unpaired_le) = super::decode_pdf_text_string_checked(&[0xff, 0xfe, 0x00, 0xd8]);
        assert!(unpaired_le);
        assert_eq!(
            super::decode_pdf_text_string_checked(&[0xfe, 0xff]),
            (String::new(), false)
        );
        assert_eq!(
            super::decode_pdf_text_string_checked(&[0xff, 0xfe]),
            (String::new(), false)
        );
    }

    #[test]
    fn refuses_excessive_nesting_depth() {
        let mut deep = vec![b'['; 128];
        deep.extend(vec![b']'; 128]);
        let mut lex = Lexer::new(&deep, 0);
        assert!(matches!(
            lex.parse_object(&WorkBudget::new(10_000)),
            Err(CodecError::Malformed(_))
        ));
    }
}
