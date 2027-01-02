// SPDX-License-Identifier: Apache-2.0
//! Bounded ASCII and binary `AutoCAD` `.dxf` detection and group-pair reader.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{View, WorkBudget};
use cadmpeg_ir::codec::Confidence;

use crate::dialect::DxfEncoding;

/// Fixed 22-byte sentinel opening every binary DXF file.
pub(crate) const BINARY_SENTINEL: &[u8; 22] = b"AutoCAD Binary DXF\r\n\x1a\x00";

/// Standardized DXF top-level section names.
pub(crate) const KNOWN_SECTIONS: &[&str] = &[
    "HEADER",
    "CLASSES",
    "TABLES",
    "BLOCKS",
    "ENTITIES",
    "OBJECTS",
    "THUMBNAILIMAGE",
    "ACDSDATA",
];

/// Maximum number of leading `999` comment pairs skipped during detection.
// resource-cap: MAX_DETECT_COMMENTS = 1
const MAX_DETECT_COMMENTS: usize = 32;
/// Maximum byte length inspected for a single header line during detection.
// resource-cap: MAX_DETECT_LINE_BYTES = 1
const MAX_DETECT_LINE_BYTES: usize = 2048;
/// Maximum byte length scanned for a single ASCII line or binary string.
// resource-cap: MAX_STRING_BYTES = 2
const MAX_STRING_BYTES: usize = 1024 * 1024;
/// UTF-8 byte-order mark allowed before the first ASCII DXF pair.
const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Decoded value of one DXF group-code pair.
#[derive(Debug, Clone, Copy)]
pub(crate) enum GroupValue<'a> {
    /// Raw text bytes (ASCII line or NUL-terminated binary string), decoded
    /// with the drawing's resolved `$DWGCODEPAGE` once `HEADER` is parsed.
    RawStr(&'a [u8]),
    /// Raw binary chunk (`310..=319`, `1004` in binary DXF).
    Bytes(&'a [u8]),
    /// Integer value from binary DXF.
    Int(i64),
    /// Floating-point value from binary DXF.
    Float(f64),
}

impl<'a> GroupValue<'a> {
    /// Returns trimmed UTF-8 text if the raw bytes are valid UTF-8.
    pub(crate) fn as_trimmed_str(&self) -> Option<&'a str> {
        match self {
            Self::RawStr(raw) => std::str::from_utf8(raw).ok().map(str::trim),
            Self::Bytes(_) | Self::Int(_) | Self::Float(_) => None,
        }
    }

    /// Returns untrimmed UTF-8 text if the raw bytes are valid UTF-8.
    pub(crate) fn as_raw_str(&self) -> Option<&'a str> {
        match self {
            Self::RawStr(raw) => std::str::from_utf8(raw).ok(),
            Self::Bytes(_) | Self::Int(_) | Self::Float(_) => None,
        }
    }

    /// Returns the raw byte slice when this pair carries text bytes.
    pub(crate) fn as_raw_bytes(&self) -> Option<&'a [u8]> {
        match self {
            Self::RawStr(raw) => Some(raw),
            Self::Bytes(_) | Self::Int(_) | Self::Float(_) => None,
        }
    }

    pub(crate) fn parse_i64(&self) -> Option<i64> {
        match self {
            Self::Int(v) => Some(*v),
            Self::RawStr(raw) => std::str::from_utf8(raw).ok()?.trim().parse::<i64>().ok(),
            Self::Float(_) | Self::Bytes(_) => None,
        }
    }

    pub(crate) fn parse_f64(&self) -> Option<f64> {
        match self {
            Self::Float(v) => v.is_finite().then_some(*v),
            Self::RawStr(raw) => std::str::from_utf8(raw)
                .ok()?
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite()),
            Self::Int(_) | Self::Bytes(_) => None,
        }
    }
}

/// Errors emitted when reading the next group-code pair fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PairError {
    /// Stream work budget was exhausted before reaching `EOF`.
    BudgetExhausted,
    /// Input ended inside a group code or value payload.
    Truncated,
    /// Group code line in an ASCII stream was not a valid decimal integer.
    InvalidGroupCode,
}

/// Detects whether `prefix` opens with a structurally valid ASCII or binary
/// `AutoCAD` DXF header.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    if detect_encoding(prefix.window()).is_some() {
        Confidence::High
    } else {
        Confidence::No
    }
}

/// Classifies the wire encoding of `bytes`, returning `None` if the prefix does
/// not satisfy DXF opening framing invariants.
pub(crate) fn detect_encoding(bytes: &[u8]) -> Option<DxfEncoding> {
    if bytes.starts_with(BINARY_SENTINEL) {
        return detect_binary_encoding(bytes);
    }
    detect_ascii_encoding(bytes).then_some(DxfEncoding::Ascii)
}

fn detect_binary_encoding(bytes: &[u8]) -> Option<DxfEncoding> {
    let rest = bytes.get(BINARY_SENTINEL.len()..)?;
    if rest.len() < 3 {
        return None;
    }
    let encoding = if rest.starts_with(&[0x00, 0x00]) || View::i16_le_at(rest, 0) == Some(999) {
        DxfEncoding::Binary2Byte
    } else if (rest.first() == Some(&0x00) && rest.get(1).is_some_and(u8::is_ascii_uppercase))
        || (rest.len() >= 4 && rest.first() == Some(&0xFF) && View::i16_le_at(rest, 1) == Some(999))
    {
        DxfEncoding::Binary1Byte
    } else {
        return None;
    };

    let mut pos = BINARY_SENTINEL.len();
    for _ in 0..=MAX_DETECT_COMMENTS {
        let code = read_binary_code_slice(bytes, &mut pos, encoding)?;
        if code == 999 {
            let comment = read_cstr_slice(bytes, &mut pos, MAX_DETECT_LINE_BYTES)?;
            if comment.len() > MAX_DETECT_LINE_BYTES {
                return None;
            }
            continue;
        }
        if code != 0 {
            return None;
        }
        let first_val = read_cstr_slice(bytes, &mut pos, 32)?;
        if first_val != b"SECTION" {
            return None;
        }
        if pos >= bytes.len() {
            // Prefix ended right after `(0, "SECTION")`.
            return Some(encoding);
        }
        let next_code = read_binary_code_slice(bytes, &mut pos, encoding)?;
        if next_code != 2 {
            return None;
        }
        let sec_name = read_cstr_slice(bytes, &mut pos, 64)?;
        let sec_str = std::str::from_utf8(sec_name).ok()?;
        return is_known_section(sec_str).then_some(encoding);
    }
    None
}

fn read_binary_code_slice(bytes: &[u8], pos: &mut usize, encoding: DxfEncoding) -> Option<i32> {
    match encoding {
        DxfEncoding::Binary2Byte => {
            let raw = cadmpeg_core::bytes::take_at(bytes, pos, 2)?;
            Some(i32::from(
                cadmpeg_core::bytes::assemble_u16_le(raw.try_into().ok()?).cast_signed(),
            ))
        }
        DxfEncoding::Binary1Byte => {
            let &[b0] = cadmpeg_core::bytes::take_at(bytes, pos, 1)? else {
                return None;
            };
            if b0 == 0xFF {
                let raw = cadmpeg_core::bytes::take_at(bytes, pos, 2)?;
                Some(i32::from(
                    cadmpeg_core::bytes::assemble_u16_le(raw.try_into().ok()?).cast_signed(),
                ))
            } else {
                Some(i32::from(b0))
            }
        }
        DxfEncoding::Ascii => None,
    }
}

fn read_cstr_slice<'a>(bytes: &'a [u8], pos: &mut usize, max_len: usize) -> Option<&'a [u8]> {
    let start = *pos;
    let end_limit = bytes
        .len()
        .min(start.checked_add(max_len).unwrap_or(bytes.len()));
    let slice = bytes.get(start..end_limit)?;
    let nul = slice.iter().position(|&b| b == 0)?;
    *pos = start.checked_add(nul)?.checked_add(1)?;
    slice.get(..nul)
}

fn detect_ascii_encoding(bytes: &[u8]) -> bool {
    let mut pos = if bytes.starts_with(&UTF8_BOM) {
        UTF8_BOM.len()
    } else {
        0
    };
    // Skip leading ASCII whitespace lines/indentation.
    while bytes
        .get(pos)
        .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
    {
        let Some(next) = pos.checked_add(1) else {
            return false;
        };
        pos = next;
    }
    if pos >= bytes.len() {
        return false;
    }
    // Reject obvious binary control bytes in the opening window.
    let probe_end = bytes.len().min(pos.checked_add(64).unwrap_or(bytes.len()));
    if bytes
        .get(pos..probe_end)
        .is_some_and(|s| s.iter().any(|&b| b < 0x09 || (0x0E..=0x1F).contains(&b)))
    {
        return false;
    }

    for _ in 0..=MAX_DETECT_COMMENTS {
        let Some(code_line) = read_ascii_line_slice(bytes, &mut pos, MAX_DETECT_LINE_BYTES) else {
            return false;
        };
        let Ok(code_str) = std::str::from_utf8(code_line) else {
            return false;
        };
        let Ok(code) = code_str.trim().parse::<i32>() else {
            return false;
        };
        if !(-5..=1071).contains(&code) {
            return false;
        }
        let Some(val_line) = read_ascii_line_slice(bytes, &mut pos, MAX_DETECT_LINE_BYTES) else {
            return false;
        };
        if code == 999 {
            continue;
        }
        if code != 0 {
            return false;
        }
        let Ok(val_str) = std::str::from_utf8(val_line) else {
            return false;
        };
        if val_str.trim() != "SECTION" {
            return false;
        }
        let Some(sec_code_line) = read_ascii_line_slice(bytes, &mut pos, MAX_DETECT_LINE_BYTES)
        else {
            return false;
        };
        let Ok(sec_code_str) = std::str::from_utf8(sec_code_line) else {
            return false;
        };
        if sec_code_str.trim() != "2" {
            return false;
        }
        let Some(sec_name_line) = read_ascii_line_slice(bytes, &mut pos, 128) else {
            return false;
        };
        let Ok(sec_name_str) = std::str::from_utf8(sec_name_line) else {
            return false;
        };
        return is_known_section(sec_name_str.trim());
    }
    false
}

fn read_ascii_line_slice<'a>(bytes: &'a [u8], pos: &mut usize, max_len: usize) -> Option<&'a [u8]> {
    if *pos >= bytes.len() {
        return None;
    }
    let start = *pos;
    let limit = bytes
        .len()
        .min(start.checked_add(max_len).unwrap_or(bytes.len()));
    let window = bytes.get(start..limit)?;
    for (idx, &b) in window.iter().enumerate() {
        if b == b'\n' {
            *pos = start.checked_add(idx)?.checked_add(1)?;
            let end = match idx.checked_sub(1) {
                Some(prev) if window.get(prev) == Some(&b'\r') => prev,
                _ => idx,
            };
            return window.get(..end);
        }
        if b == b'\r' {
            let next = start.checked_add(idx)?.checked_add(1)?;
            if bytes.get(next) == Some(&b'\n') {
                *pos = next.checked_add(1)?;
            } else {
                *pos = next;
            }
            return window.get(..idx);
        }
    }
    // Accept final line without trailing newline only when we hit EOF.
    if limit == bytes.len() {
        *pos = bytes.len();
        return Some(window);
    }
    None
}

pub(crate) fn is_known_section(name: &str) -> bool {
    KNOWN_SECTIONS.contains(&name)
}

/// Bounded streaming reader for ASCII or binary DXF group-code pairs.
pub(crate) struct PairReader<'a> {
    bytes: &'a [u8],
    pos: usize,
    encoding: DxfEncoding,
    work: &'a WorkBudget,
    pairs_read: u64,
}

impl<'a> PairReader<'a> {
    pub(crate) fn new(bytes: &'a [u8], encoding: DxfEncoding, work: &'a WorkBudget) -> Self {
        let pos = match encoding {
            DxfEncoding::Ascii => {
                let mut p = if bytes.starts_with(&UTF8_BOM) {
                    UTF8_BOM.len()
                } else {
                    0
                };
                while bytes
                    .get(p)
                    .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
                {
                    let Some(next) = p.checked_add(1) else {
                        break;
                    };
                    p = next;
                }
                p
            }
            DxfEncoding::Binary1Byte | DxfEncoding::Binary2Byte => BINARY_SENTINEL.len(),
        };
        Self {
            bytes,
            pos,
            encoding,
            work,
            pairs_read: 0,
        }
    }

    pub(crate) const fn pairs_read(&self) -> u64 {
        self.pairs_read
    }

    /// Reads the next `(group_code, value)` pair, returning `Ok(None)` at clean
    /// end-of-input.
    pub(crate) fn next_pair(&mut self) -> Result<Option<(i32, GroupValue<'a>)>, PairError> {
        if self.pos >= self.bytes.len() {
            return Ok(None);
        }
        if !self.work.charge() {
            return Err(PairError::BudgetExhausted);
        }
        let pair = match self.encoding {
            DxfEncoding::Ascii => self.next_ascii_pair()?,
            DxfEncoding::Binary1Byte | DxfEncoding::Binary2Byte => self.next_binary_pair()?,
        };
        if pair.is_some() {
            self.pairs_read = self
                .pairs_read
                .checked_add(1)
                .ok_or(PairError::BudgetExhausted)?;
        }
        Ok(pair)
    }

    fn next_ascii_pair(&mut self) -> Result<Option<(i32, GroupValue<'a>)>, PairError> {
        if self.pos >= self.bytes.len() {
            return Ok(None);
        }
        let code_raw = read_ascii_line_slice(self.bytes, &mut self.pos, MAX_STRING_BYTES)
            .ok_or(PairError::Truncated)?;
        let code_str = std::str::from_utf8(code_raw).map_err(|_| PairError::InvalidGroupCode)?;
        let code = code_str
            .trim()
            .parse::<i32>()
            .map_err(|_| PairError::InvalidGroupCode)?;
        let val_raw = read_ascii_line_slice(self.bytes, &mut self.pos, MAX_STRING_BYTES)
            .ok_or(PairError::Truncated)?;
        Ok(Some((code, GroupValue::RawStr(val_raw))))
    }

    fn next_binary_pair(&mut self) -> Result<Option<(i32, GroupValue<'a>)>, PairError> {
        let code = read_binary_code_slice(self.bytes, &mut self.pos, self.encoding)
            .ok_or(PairError::Truncated)?;
        let value = match binary_value_kind(code) {
            BinaryValueKind::Str => {
                let raw = read_cstr_slice(self.bytes, &mut self.pos, MAX_STRING_BYTES)
                    .ok_or(PairError::Truncated)?;
                GroupValue::RawStr(raw)
            }
            BinaryValueKind::Bytes => {
                let len = usize::from(*self.bytes.get(self.pos).ok_or(PairError::Truncated)?);
                self.pos = self.pos.checked_add(1).ok_or(PairError::Truncated)?;
                let slice = cadmpeg_core::bytes::take_at(self.bytes, &mut self.pos, len)
                    .ok_or(PairError::Truncated)?;
                GroupValue::Bytes(slice)
            }
            BinaryValueKind::I8 => {
                let b = *self.bytes.get(self.pos).ok_or(PairError::Truncated)?;
                self.pos = self.pos.checked_add(1).ok_or(PairError::Truncated)?;
                GroupValue::Int(i64::from(b))
            }
            BinaryValueKind::I16 => {
                let v = View::i16_le_at(self.bytes, self.pos).ok_or(PairError::Truncated)?;
                self.pos = self.pos.checked_add(2).ok_or(PairError::Truncated)?;
                GroupValue::Int(i64::from(v))
            }
            BinaryValueKind::I32 => {
                let v = View::i32_le_at(self.bytes, self.pos).ok_or(PairError::Truncated)?;
                self.pos = self.pos.checked_add(4).ok_or(PairError::Truncated)?;
                GroupValue::Int(i64::from(v))
            }
            BinaryValueKind::I64 => {
                let v = View::i64_le_at(self.bytes, self.pos).ok_or(PairError::Truncated)?;
                self.pos = self.pos.checked_add(8).ok_or(PairError::Truncated)?;
                GroupValue::Int(v)
            }
            BinaryValueKind::F64 => {
                let v = View::f64_le_at(self.bytes, self.pos).ok_or(PairError::Truncated)?;
                self.pos = self.pos.checked_add(8).ok_or(PairError::Truncated)?;
                GroupValue::Float(v)
            }
        };
        Ok(Some((code, value)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinaryValueKind {
    Str,
    Bytes,
    I8,
    I16,
    I32,
    I64,
    F64,
}

/// Maps a binary DXF group code to its wire value representation.
///
/// Ranges follow the Autodesk DXF specification; notably group codes
/// `280..=289` and `290..=299` are single-byte integers on the wire.
const fn binary_value_kind(code: i32) -> BinaryValueKind {
    match code {
        10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => BinaryValueKind::F64,
        60..=79 | 170..=179 | 270..=279 | 370..=389 | 400..=409 | 1060..=1070 => {
            BinaryValueKind::I16
        }
        90..=99 | 420..=429 | 440..=459 | 1071 => BinaryValueKind::I32,
        160..=169 => BinaryValueKind::I64,
        280..=299 => BinaryValueKind::I8,
        310..=319 | 1004 => BinaryValueKind::Bytes,
        _ => BinaryValueKind::Str,
    }
}
