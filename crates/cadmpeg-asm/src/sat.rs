// SPDX-License-Identifier: Apache-2.0
//! Frame SAT/SMT (ASM text) record streams into the typed [`Token`] model.
//!
//! The text encoding carries the same entity model as the binary SAB encoding
//! ([`crate::sab`]) in a line-oriented ASCII form: three header lines, one
//! record per `#` terminator, and a final `End-of-ASM-data` or
//! `End-of-ACIS-data` line. [`parse`] returns the header and an indexed
//! [`Record`] table whose token stream matches the binary framer's output, so
//! the shared decoders in [`crate::brep`] and [`crate::nurbs`] consume both
//! encodings through one path.
//!
//! The text fields are untyped, so a per-head shape grammar assigns each field
//! its binary token type: `POSITION`/`VECTOR_3D` slots coalesce three bare
//! numbers into one token, boolean words map onto `TRUE`/`FALSE`, enumeration
//! words map onto `ENUM_VALUE`, and integral-looking numbers become `DOUBLE`
//! where the slot is a double. Length-bearing slots are converted from the
//! stream's own unit (the header `scale`, in millimetres per unit) into the
//! centimetre convention of the binary encoding, so the decode path applies
//! its uniform cm→mm rule unchanged. A record whose shape no grammar accepts
//! is typed by lexical form alone: every field stays one token, so record
//! indexing and reference resolution hold for every record.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_core::bytes::take_at;
use std::borrow::Cow;

use crate::kernel_header::{KernelFamily, KernelHeader, FIRST_TERMINATOR_SAVE_FORMAT};
use crate::sab::{Record, Token};
use crate::stream_error::{StreamError, StreamFailure, StreamFormat};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::scalar::{NonNegativeReal, PositiveReal};

/// A recovered stream value or extent that could not be interpreted as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamDiagnostic {
    /// What the recovery omitted or assumed.
    pub kind: StreamDiagnosticKind,
    /// Source location and reason.
    pub error: StreamError,
}

/// Text-stream recovery classes shared by SAT and Fusion SMT callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamDiagnosticKind {
    /// Independently framed descriptive strings or count words were unreadable.
    Metadata,
    /// A tolerance cannot enter the normalized kernel header.
    Tolerance,
    /// The stream declares no usable length unit; lengths are read unscaled as
    /// millimetres.
    Units,
    /// The input ends without a terminator line after its last complete record.
    Terminator,
    /// Bytes after the last framed record were not read as records: an
    /// incomplete final record or data after the terminator line.
    Unread,
    /// A pcurve or `exp_par_cur` block is shared between a planar and a
    /// non-planar face when `scale != 10.0`; its planar use stays unscaled.
    SharedPcurveUnit,
}

/// The length unit of a text stream ([`asm.md` §7.1]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TextUnits {
    /// The units line declares this many millimetres per stream unit.
    Declared(PositiveReal),
    /// The stream declares no usable unit. Save formats below 200 store no
    /// units line, and the units word `-1` declares the unit unset. Lengths
    /// are read unscaled as millimetres.
    Unspecified,
}

impl TextUnits {
    /// Millimetres per stream unit used to read lengths.
    pub const fn millimetres_per_unit(self) -> PositiveReal {
        match self {
            Self::Declared(scale) => scale,
            Self::Unspecified => PositiveReal::ONE,
        }
    }
}

/// The three header lines of a text stream: the four binary header words, the
/// three product strings, and the three kernel doubles.
#[derive(Debug, Clone, PartialEq)]
pub struct TextHeader {
    /// ACIS save-format version word, `major * 100 + minor`.
    pub save_format_version: u32,
    /// Number of native records, or zero when this count is unwritten.
    pub record_count: Option<u64>,
    /// Entity-count word: the `RecordTable` index of the first referenced record.
    pub entity_count: u64,
    /// Flags word: bit 0 marks a history partition, bits 1..=7 the revision.
    pub flags: u64,
    /// Product family string.
    pub product_family: Option<String>,
    /// Product version string.
    pub product_version: Option<String>,
    /// Save date string.
    pub save_date: Option<String>,
    units: TextUnits,
    resabs: Option<NonNegativeReal>,
    resnor: Option<NonNegativeReal>,
    normalized_resabs_cm: Option<NonNegativeReal>,
    /// Header recovery notes; framing and resource failures remain fatal.
    pub diagnostics: Vec<StreamDiagnostic>,
    /// The string of the header extension line (`asm.md` §7.1).
    pub header_extension: Option<String>,
    /// Exact source extent of the independently framed header lines.
    pub source_span: std::ops::Range<usize>,
}

impl TextHeader {
    /// Millimetres per stream unit used to read lengths.
    pub const fn scale(&self) -> PositiveReal {
        self.units.millimetres_per_unit()
    }

    /// The length unit the stream declares, if any.
    pub const fn units(&self) -> TextUnits {
        self.units
    }

    /// Absolute distance tolerance in stream length units.
    pub const fn resabs(&self) -> Option<NonNegativeReal> {
        self.resabs
    }

    /// Absolute distance tolerance normalized to kernel centimetres.
    pub const fn resabs_cm(&self) -> Option<NonNegativeReal> {
        self.normalized_resabs_cm
    }

    /// Normal tolerance.
    pub const fn resnor(&self) -> Option<NonNegativeReal> {
        self.resnor
    }

    /// The branch the save format selects ([`asm.md` §7.3]): ASM save formats
    /// have a major version of 100 or more.
    pub const fn save_format_branch(&self) -> KernelFamily {
        if self.save_format_version >= FIRST_ASM_SAVE_FORMAT {
            KernelFamily::Asm
        } else {
            KernelFamily::Acis
        }
    }

    /// The header as a [`KernelHeader`] for the shared decode path.
    ///
    /// `scale` is reported as `10.0`: [`parse`] converts length-bearing values
    /// into the centimetre convention, including `resabs`, so the decoders see
    /// the same unit a binary stream carries.
    pub fn as_kernel_header(&self) -> KernelHeader {
        KernelHeader {
            save_format_version: Some(self.save_format_version),
            entity_count: Some(self.entity_count),
            flags: Some(self.flags),
            product_family: self.product_family.clone(),
            product_version: self.product_version.clone(),
            save_date: self.save_date.clone(),
            scale: Some(10.0),
            linear: self.resabs_cm().map(NonNegativeReal::get),
            angular: self.resnor.map(NonNegativeReal::get),
        }
    }
}

fn resabs_cm(scale: PositiveReal, resabs: NonNegativeReal) -> f64 {
    let mm_per_cm = cadmpeg_ir::design::units::UnitSymbol::Cm.canonical().0;
    let converted = resabs.get() * (scale.get() / mm_per_cm);
    if converted == 0.0 && resabs.get() > 0.0 {
        (resabs.get() / mm_per_cm) * scale.get()
    } else {
        converted
    }
}

/// A parsed text stream: header, indexed records, and terminator branch.
#[derive(Debug, Clone)]
pub struct TextStream {
    /// The three header lines.
    pub header: TextHeader,
    /// Records in file order. Index 0 is the first record after the header
    /// lines; the stream does not always begin with `asmheader`.
    pub records: Vec<Record>,
    /// Multiple independently headed reference tables were recovered.
    pub concatenated_streams: bool,
    /// A later independently headed stream cannot use the active native layout.
    pub unread_stream_layout: bool,
    /// The terminator line that closed the stream, or the branch the save
    /// format selects when the input ends without one.
    pub terminator: KernelFamily,
    /// Whether a terminator line closed the stream.
    pub has_terminator_line: bool,
    /// Framing recovery notes for bytes after the last framed record.
    pub framing: Vec<StreamDiagnostic>,
    /// Source bytes after the last framed record that were not read as
    /// records: an incomplete final record or data after the terminator line.
    pub unread: Option<std::ops::Range<usize>>,
    /// Count of records where at least one subtype fell back to the untyped
    /// legacy cache-tail reader because its construction tail had no complete
    /// native grammar.
    pub legacy_cache_tail_records: usize,
    /// Extended entity-base integers removed from `save_format` streams in
    /// [`crate::kernel_header::EXTENDED_ACIS_SAVE_FORMATS`].
    pub removed: crate::sab::ExtendedBaseRemoval,
}

/// Start of the SAT header after an optional Sun attachment header block.
/// Each transport line starts with `X-Sun-`; a blank line ends the block.
/// An incomplete or foreign preamble does not select this grammar.
pub fn text_header_start(bytes: &[u8]) -> usize {
    if !bytes.starts_with(b"X-Sun-") {
        return 0;
    }
    let mut offset: usize = 0;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        let trimmed = line.trim_ascii();
        let Some(next) = offset.checked_add(line.len()) else {
            return 0;
        };
        offset = next;
        if trimmed.is_empty() {
            return offset;
        }
        if !trimmed.starts_with(b"X-Sun-") || !trimmed.contains(&b':') {
            return 0;
        }
    }
    0
}

/// Whether `bytes` begins like a text ASM stream: an ASCII digit run (the
/// save-format word) followed by a space.
pub fn has_text_magic(bytes: &[u8]) -> bool {
    let Some(bytes) = bytes.get(text_header_start(bytes)..) else {
        return false;
    };
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    digits >= 3 && bytes.get(digits) == Some(&b' ')
}

mod plane_pcurves;
mod segments;

#[derive(Debug, Clone, PartialEq)]
enum Prim {
    Integer(i64),
    Real(f64),
    Ref(i64),
    Str(String),
    Open,
    Close,
    Word(String),
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

struct FieldReader<'a> {
    bytes: &'a [u8],
    text: Option<(&'a str, usize)>,
    pos: usize,
    invalid_utf8: Option<(usize, usize)>,
}

impl<'a> FieldReader<'a> {
    fn new(bytes: &'a [u8], pos: usize) -> Self {
        let text = bytes
            .get(pos..)
            .and_then(|tail| std::str::from_utf8(tail).ok())
            .map(|valid| (valid, pos));
        Self {
            bytes,
            text,
            pos,
            invalid_utf8: None,
        }
    }

    fn skip_ws(&mut self) {
        let Some(rest) = self.bytes.get(self.pos..) else {
            return;
        };
        let count = rest
            .iter()
            .position(|byte| !is_ws(*byte))
            .unwrap_or(rest.len());
        if let Some(next) = self.pos.checked_add(count) {
            self.pos = next;
        }
    }

    fn next_field(&mut self) -> Option<(usize, Cow<'a, str>)> {
        self.skip_ws();
        let start = self.pos;
        let rest = self.bytes.get(start..)?;
        let &first = rest.first()?;
        let len = if matches!(first, b'#' | b'{' | b'}') {
            1
        } else {
            rest.iter()
                .position(|byte| is_ws(*byte) || matches!(byte, b'#' | b'{' | b'}'))
                .unwrap_or(rest.len())
        };
        self.pos = start.checked_add(len)?;
        Some((start, self.text(start, self.pos)))
    }

    fn text(&mut self, start: usize, end: usize) -> Cow<'a, str> {
        if let Some((valid, base)) = self.text {
            if let (Some(rel_start), Some(rel_end)) =
                (start.checked_sub(base), end.checked_sub(base))
            {
                if let Some(slice) = valid.get(rel_start..rel_end) {
                    return Cow::Borrowed(slice);
                }
            }
        }
        let raw = self.bytes.get(start..end).unwrap_or(&[]);
        match std::str::from_utf8(raw) {
            Ok(text) => Cow::Borrowed(text),
            Err(error) => {
                let offset = match start.checked_add(error.valid_up_to()) {
                    Some(offset) => offset,
                    None => usize::MAX,
                };
                let (_, count) = self.invalid_utf8.get_or_insert((offset, 0));
                if let Some(next) = count.checked_add(1) {
                    *count = next;
                }
                String::from_utf8_lossy(raw)
            }
        }
    }

    fn read_str_payload(&mut self, len: usize, at: usize) -> Result<String, StreamFailure> {
        if !self.bytes.get(self.pos).is_some_and(|byte| is_ws(*byte)) {
            return Err(StreamError {
                format: StreamFormat::Text,
                offset: at,
                reason: "counted string has no whitespace separator".to_string(),
            }
            .into());
        }
        self.pos = self.pos.checked_add(1).ok_or_else(|| StreamError {
            format: StreamFormat::Text,
            offset: self.pos,
            reason: "counted string offset overflow".to_string(),
        })?; // one separator byte after the length field
        let end = self
            .pos
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len());
        let Some(end) = end else {
            return Err(StreamError {
                format: StreamFormat::Text,
                offset: at,
                reason: format!("truncated @{len} string"),
            }
            .into());
        };
        let payload = self.text(self.pos, end).into_owned();
        self.pos = end;
        Ok(payload)
    }
}

fn header_line<'a>(bytes: &'a [u8], pos: &mut usize, what: &str) -> Result<&'a [u8], StreamError> {
    let start = *pos;
    let tail = bytes.get(start..).ok_or_else(|| StreamError {
        format: StreamFormat::Text,
        offset: start,
        reason: format!("missing {what} line"),
    })?;
    let end = tail
        .iter()
        .position(|b| *b == b'\n')
        .and_then(|off| start.checked_add(off))
        .ok_or_else(|| StreamError {
            format: StreamFormat::Text,
            offset: start,
            reason: format!("missing {what} line"),
        })?;
    *pos = end.checked_add(1).ok_or_else(|| StreamError {
        format: StreamFormat::Text,
        offset: end,
        reason: format!("{what} line offset overflow"),
    })?;
    bytes.get(start..end).ok_or_else(|| StreamError {
        format: StreamFormat::Text,
        offset: start,
        reason: format!("missing {what} line"),
    })
}

fn header_int<T: std::str::FromStr>(
    field: Option<&[u8]>,
    at: usize,
    what: &str,
) -> Result<T, StreamError> {
    field
        .and_then(|field| std::str::from_utf8(field).ok())
        .and_then(|field| field.parse().ok())
        .ok_or_else(|| StreamError {
            format: StreamFormat::Text,
            offset: at,
            reason: format!("header line has no {what} field"),
        })
}

fn counted_string<'a>(
    line: &'a [u8],
    pos: &mut usize,
    at: usize,
    what: &str,
) -> Result<&'a [u8], StreamError> {
    while line.get(*pos).is_some_and(|byte| is_ws(*byte)) {
        *pos = pos.checked_add(1).ok_or_else(|| StreamError {
            format: StreamFormat::Text,
            offset: at,
            reason: format!("header {what} offset overflow"),
        })?;
    }
    let start = *pos;
    while line.get(*pos).is_some_and(u8::is_ascii_digit) {
        *pos = pos.checked_add(1).ok_or_else(|| StreamError {
            format: StreamFormat::Text,
            offset: at,
            reason: format!("header {what} offset overflow"),
        })?;
    }
    let len: usize = line
        .get(start..*pos)
        .and_then(|digits| std::str::from_utf8(digits).ok())
        .and_then(|digits| digits.parse().ok())
        .ok_or_else(|| StreamError {
            format: StreamFormat::Text,
            offset: at,
            reason: format!("header line has no {what} count"),
        })?;
    if line.get(*pos).is_none_or(|byte| !is_ws(*byte)) {
        return Err(StreamError {
            format: StreamFormat::Text,
            offset: at,
            reason: format!("header {what} count has no separator"),
        });
    }
    *pos = pos.checked_add(1).ok_or_else(|| StreamError {
        format: StreamFormat::Text,
        offset: at,
        reason: format!("header {what} offset overflow"),
    })?;
    take_at(line, pos, len).ok_or_else(|| StreamError {
        format: StreamFormat::Text,
        offset: at,
        reason: format!("truncated {what} string"),
    })
}

fn header_extension(bytes: &[u8], pos: &mut usize) -> Result<Option<String>, StreamError> {
    let mut at = *pos;
    while bytes.get(at).is_some_and(|byte| is_ws(*byte)) {
        let Some(next) = at.checked_add(1) else {
            break;
        };
        at = next;
    }
    let word_end = bytes
        .get(at..)
        .and_then(|tail| tail.iter().position(|byte| is_ws(*byte)))
        .and_then(|offset| at.checked_add(offset))
        .unwrap_or(bytes.len());
    match bytes.get(at..word_end).unwrap_or(&[]) {
        b"F" => {
            *pos = word_end;
            Ok(None)
        }
        b"T" => {
            let mut cursor = word_end;
            while bytes.get(cursor).is_some_and(|byte| is_ws(*byte)) {
                let Some(next) = cursor.checked_add(1) else {
                    break;
                };
                cursor = next;
            }
            let error = |reason: &str| StreamError {
                format: StreamFormat::Text,
                offset: at,
                reason: format!("header extension line {reason}"),
            };
            if bytes.get(cursor) != Some(&b'@') {
                return Err(error("has no counted string"));
            }
            let mut offset: usize = 0;
            let ext_start = cursor
                .checked_add(1)
                .ok_or_else(|| error("offset overflow"))?;
            let ext_tail = bytes
                .get(ext_start..)
                .ok_or_else(|| error("has a malformed counted string"))?;
            let text = counted_string(ext_tail, &mut offset, at, "header extension")
                .map_err(|_| error("has a malformed counted string"))?;
            let text = std::str::from_utf8(text)
                .map_err(|_| error("string is not valid UTF-8"))?
                .to_owned();
            *pos = ext_start
                .checked_add(offset)
                .ok_or_else(|| error("offset overflow"))?;
            Ok(Some(text))
        }
        _ => Ok(None),
    }
}

const FIRST_UNITS_LINE_SAVE_FORMAT: u32 = 200;

const FIRST_ASM_SAVE_FORMAT: u32 = 10_000;

fn push_diagnostic(
    diagnostics: &mut Vec<StreamDiagnostic>,
    kind: StreamDiagnosticKind,
    offset: usize,
    reason: std::fmt::Arguments<'_>,
) {
    diagnostics.push(StreamDiagnostic {
        kind,
        error: StreamError {
            format: StreamFormat::Text,
            offset,
            reason: reason.to_string(),
        },
    });
}

fn parse_header(bytes: &[u8], pos: &mut usize) -> Result<TextHeader, StreamFailure> {
    let header_start = *pos;
    *pos = pos
        .checked_add(text_header_start(bytes.get(*pos..).unwrap_or(&[])))
        .ok_or_else(|| StreamError {
            format: StreamFormat::Text,
            offset: header_start,
            reason: "header offset overflow".to_string(),
        })?;
    let at = *pos;
    let line1 = header_line(bytes, pos, "save-format")?;
    let mut fields = line1.split(|b| is_ws(*b)).filter(|field| !field.is_empty());
    let line1: [Option<&[u8]>; 4] = std::array::from_fn(|_| fields.next());
    if line1.iter().any(Option::is_none) || fields.next().is_some() {
        return Err(StreamError {
            format: StreamFormat::Text,
            offset: at,
            reason: "save-format header line must contain four fields".to_string(),
        }
        .into());
    }
    let [save_fmt_field, rec_count_field, entity_count_field, flags_field] = line1;
    let save_format_version = header_int(save_fmt_field, at, "save format")?;
    let record_count = header_int::<u32>(rec_count_field, at, "record count")
        .ok()
        .map(u64::from);
    let entity_count = header_int(entity_count_field, at, "entity count")?;
    let flags = header_int(flags_field, at, "flags")?;
    let mut diagnostics = Vec::new();
    if at != header_start {
        push_diagnostic(
            &mut diagnostics,
            StreamDiagnosticKind::Metadata,
            header_start,
            format_args!(
                "Sun attachment headers precede the SAT header; record grammar starts at byte {at}"
            ),
        );
    }
    if let Err(error) = header_int::<u32>(rec_count_field, at, "record count") {
        diagnostics.push(StreamDiagnostic {
            kind: StreamDiagnosticKind::Metadata,
            error,
        });
    }

    if save_format_version < FIRST_UNITS_LINE_SAVE_FORMAT {
        push_diagnostic(
            &mut diagnostics,
            StreamDiagnosticKind::Units,
            at,
            format_args!(
                "save format {save_format_version} stores no product or units line; \
                 lengths are read unscaled as millimetres"
            ),
        );
        return Ok(TextHeader {
            save_format_version,
            record_count,
            entity_count,
            flags,
            product_family: None,
            product_version: None,
            save_date: None,
            units: TextUnits::Unspecified,
            resabs: None,
            resnor: None,
            normalized_resabs_cm: None,
            diagnostics,
            header_extension: None,
            source_span: header_start..*pos,
        });
    }

    let at = *pos;
    let line2_start = *pos;
    let line2_tail = bytes.get(line2_start..).ok_or_else(|| StreamError {
        format: StreamFormat::Text,
        offset: at,
        reason: "missing product line".to_string(),
    })?;
    let line2_end = line2_tail
        .iter()
        .position(|b| *b == b'\n')
        .and_then(|off| line2_start.checked_add(off))
        .ok_or_else(|| StreamError {
            format: StreamFormat::Text,
            offset: at,
            reason: "missing product line".to_string(),
        })?;
    let line2 = bytes
        .get(line2_start..line2_end)
        .ok_or_else(|| StreamError {
            format: StreamFormat::Text,
            offset: at,
            reason: "missing product line".to_string(),
        })?;
    *pos = line2_end.checked_add(1).ok_or_else(|| StreamError {
        format: StreamFormat::Text,
        offset: line2_end,
        reason: "product line offset overflow".to_string(),
    })?;
    let mut cursor = 0usize;
    let mut products = [None, None, None];
    for (slot, what) in products
        .iter_mut()
        .zip(["product family", "product version", "save date"])
    {
        let field = counted_string(line2, &mut cursor, at, what);
        let framed = field.is_ok();
        let text = field.and_then(|bytes| {
            std::str::from_utf8(bytes).map_err(|error| StreamError {
                format: StreamFormat::Text,
                offset: match at
                    .checked_add(cursor)
                    .and_then(|end| end.checked_sub(bytes.len()))
                    .and_then(|start| start.checked_add(error.valid_up_to()))
                {
                    Some(offset) => offset,
                    None => usize::MAX,
                },
                reason: format!("header {what} string is not valid UTF-8"),
            })
        });
        match text {
            Ok(value) => {
                *slot = Some(value.to_owned());
            }
            Err(error) => {
                diagnostics.push(StreamDiagnostic {
                    kind: StreamDiagnosticKind::Metadata,
                    error,
                });
                if !framed {
                    cursor = line2.len();
                    break;
                }
            }
        }
    }
    if line2
        .get(cursor..)
        .is_some_and(|tail| tail.iter().any(|byte| !is_ws(*byte)))
    {
        diagnostics.push(StreamDiagnostic {
            kind: StreamDiagnosticKind::Metadata,
            error: StreamError {
                format: StreamFormat::Text,
                offset: match at.checked_add(cursor) {
                    Some(offset) => offset,
                    None => usize::MAX,
                },
                reason: "product header line has extra fields".to_owned(),
            },
        });
    }
    let [product_family, product_version, save_date] = products;

    let at = *pos;
    let line3 = header_line(bytes, pos, "tolerance")?;
    let mut fields = line3.split(|b| is_ws(*b)).filter(|field| !field.is_empty());
    let line3: [Option<&[u8]>; 3] = std::array::from_fn(|_| fields.next());
    let [units_field, resabs_field, resnor_field] = line3;
    let extra_fields = fields.next().is_some();
    let float = |field: Option<&[u8]>| -> Option<f64> {
        field
            .and_then(|field| std::str::from_utf8(field).ok())
            .and_then(|field| field.parse().ok())
    };
    let units = match float(units_field).and_then(PositiveReal::new) {
        Some(scale) => TextUnits::Declared(scale),
        None => {
            push_diagnostic(
                &mut diagnostics,
                StreamDiagnosticKind::Units,
                at,
                format_args!(
                    "header units word declares no finite positive length unit; \
                     lengths are read unscaled as millimetres"
                ),
            );
            TextUnits::Unspecified
        }
    };
    let scale = units.millimetres_per_unit();
    let mut tolerance = |field, what| -> Result<Option<NonNegativeReal>, StreamFailure> {
        let value = float(field)
            .and_then(NonNegativeReal::new)
            .filter(|value| value.get() > 0.0);
        if value.is_none() {
            diagnostics.push(StreamDiagnostic {
                kind: StreamDiagnosticKind::Tolerance,
                error: StreamError { format: StreamFormat::Text, offset: at,
                    reason: format!("header {what} must be finite and positive for document tolerance; tolerance omitted") },
            });
        }
        Ok(value)
    };
    let resabs = tolerance(resabs_field, "resabs")?;
    let resnor = tolerance(resnor_field, "resnor")?;
    let normalized_resabs_cm = resabs
        .and_then(|value| NonNegativeReal::new(resabs_cm(scale, value)))
        .filter(|value| value.get() > 0.0);
    for reason in [
        extra_fields.then_some("tolerance header line has extra fields"),
        (resabs.is_some() && normalized_resabs_cm.is_none())
            .then_some("header resabs cannot be represented in centimetres; tolerance omitted"),
    ]
    .into_iter()
    .flatten()
    {
        diagnostics.push(StreamDiagnostic {
            kind: StreamDiagnosticKind::Tolerance,
            error: StreamError {
                format: StreamFormat::Text,
                offset: at,
                reason: reason.to_owned(),
            },
        });
    }
    let header_extension = header_extension(bytes, pos)?;
    Ok(TextHeader {
        save_format_version,
        record_count,
        entity_count,
        flags,
        product_family,
        product_version,
        save_date,
        units,
        resabs,
        resnor,
        normalized_resabs_cm,
        diagnostics,
        header_extension,
        source_span: header_start..*pos,
    })
}

fn record_error_reason(name: &str, description: &'static str) -> String {
    format!("record `{name}` {description}")
}

/// Read the header and final branch marker without framing entity records.
pub fn parse_container(bytes: &[u8]) -> Result<(TextHeader, KernelFamily), StreamFailure> {
    let mut position = 0;
    let header = parse_header(bytes, &mut position)?;
    let tail = bytes.trim_ascii_end();
    let branch = tail
        .rsplit(|byte| is_ws(*byte))
        .next()
        .and_then(|marker| std::str::from_utf8(marker).ok())
        .and_then(KernelFamily::of_end_record)
        .unwrap_or_else(|| header.save_format_branch());
    Ok((header, branch))
}

fn is_sequence_number(field: &str) -> bool {
    field
        .strip_prefix('-')
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// Parse a text stream into its header and typed record table. Records end at
/// the terminator line, or at the last complete record when the input ends
/// without one.
pub fn parse(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<TextStream, StreamFailure> {
    let mut pos = 0usize;
    let header = parse_header(bytes, &mut pos)?;
    let mut scale = header.scale().get();
    let mut segment_scales = vec![(0, scale)];
    let mut record_count = header.record_count;
    let mut segment_start = 0;
    let mut record_segments = Vec::new();
    let mut concatenated_streams = false;

    let mut reader = FieldReader::new(bytes, pos);
    let mut records = Vec::new();
    let mut terminator = None;
    let mut framing = Vec::new();
    let mut incomplete = None;
    let mut unread = None;
    let mut unread_stream_layout = false;
    let mut legacy_cache_tail_records = 0usize;
    let mut removed = crate::sab::ExtendedBaseRemoval::default();
    let mut admitted_entities = 0_u64;
    let mut prims: Vec<Prim> = Vec::new();
    let mut tokens: Vec<Token> = Vec::new();
    'stream: loop {
        let table_complete = terminator.is_some()
            || record_count.is_some_and(|count| {
                count > 0
                    && records
                        .len()
                        .checked_sub(segment_start)
                        .is_some_and(|len| cadmpeg_core::decode::u64_from_index(len) >= count)
            });
        if let Some(next) = segments::next_header(bytes, reader.pos, table_complete) {
            let unread_start = bytes
                .get(reader.pos..next)
                .and_then(|gap| gap.iter().position(|byte| !is_ws(*byte)))
                .and_then(|offset| reader.pos.checked_add(offset))
                .unwrap_or(next);
            let mut end = next;
            let mut next_header = match parse_header(bytes, &mut end) {
                Ok(header) => header,
                Err(error) if error.is_refusal() => return Err(error),
                Err(error) => {
                    let layout = bytes
                        .get(next..)
                        .unwrap_or(&[])
                        .split(|byte| is_ws(*byte))
                        .find(|word| !word.is_empty())
                        .and_then(|word| std::str::from_utf8(word).ok())
                        .is_some_and(|word| word.parse::<u32>().is_err());
                    let what = if layout {
                        "cannot select a native layout"
                    } else {
                        "does not parse"
                    };
                    push_diagnostic(&mut framing, StreamDiagnosticKind::Unread, unread_start, format_args!("the next stream header at byte {next} {what}: {error}; the later stream is not read as records"));
                    unread = Some(unread_start..bytes.len());
                    unread_stream_layout = layout;
                    break 'stream;
                }
            };
            if next_header.save_format_version != header.save_format_version {
                push_diagnostic(&mut framing, StreamDiagnosticKind::Unread, unread_start, format_args!("the next stream header at byte {next} declares save format {}; the active native layout uses {}; the later stream is not read as records",
                        next_header.save_format_version, header.save_format_version));
                unread = Some(unread_start..bytes.len());
                unread_stream_layout = true;
                break 'stream;
            }
            record_segments.push(segment_start..records.len());
            push_diagnostic(&mut framing, StreamDiagnosticKind::Metadata, reader.pos, format_args!("a new SAT header at byte {next} starts an independent reference table; tables are rebased separately"));
            framing.append(&mut next_header.diagnostics);
            scale = next_header.scale().get();
            segment_scales.push((records.len(), scale));
            record_count = next_header.record_count;
            segment_start = records.len();
            reader.pos = end;
            terminator = None;
            concatenated_streams = true;
            continue;
        }
        let Some((rec_start, name)) = reader.next_field() else {
            break;
        };
        let mut name = name.into_owned();
        // A stream saved with sequence numbers writes `-N` before each record
        // name. The record table index remains the file-order position.
        if is_sequence_number(&name) {
            let Some((_, record_name)) = reader.next_field() else {
                incomplete = Some((rec_start, name));
                break;
            };
            name = record_name.into_owned();
        }
        if let Some(family) = KernelFamily::of_end_record(&name) {
            terminator = Some(family);
            if segments::next_header(bytes, reader.pos, true).is_some() {
                continue 'stream;
            }
            break 'stream;
        }
        prims.clear();
        let mut subtype_depth = 0usize;
        loop {
            let Some((at, field)) = reader.next_field() else {
                incomplete = Some((rec_start, name));
                break 'stream;
            };
            if field == "#" {
                if subtype_depth != 0 {
                    return Err(StreamError {
                        format: StreamFormat::Text,
                        offset: at,
                        reason: record_error_reason(&name, "terminates inside a subtype scope"),
                    }
                    .into());
                }
                break;
            }
            let prim = lex_prim(&mut reader, at, field)?;
            match prim {
                Prim::Open => {
                    subtype_depth = subtype_depth.checked_add(1).ok_or_else(|| {
                        StreamFailure::Malformed(StreamError {
                            format: StreamFormat::Text,
                            offset: at,
                            reason: record_error_reason(&name, "subtype nesting depth overflow"),
                        })
                    })?;
                }
                Prim::Close => {
                    subtype_depth = subtype_depth.checked_sub(1).ok_or_else(|| {
                        StreamFailure::Malformed(StreamError {
                            format: StreamFormat::Text,
                            offset: at,
                            reason: record_error_reason(&name, "closes an unopened subtype scope"),
                        })
                    })?;
                }
                _ => {}
            }
            prims.push(prim);
        }
        if type_record(
            ctx,
            &name,
            &prims,
            scale,
            header.save_format_version,
            &mut tokens,
            &mut removed,
        )
        .map_err(|failure| match failure {
            TypedRecordFailure::Resource(error) => StreamFailure::from_operation(error),
            TypedRecordFailure::Type(failure) => {
                let error = StreamError {
                    format: StreamFormat::Text,
                    offset: rec_start,
                    reason: failure.reason().to_string(),
                };
                match failure {
                    TypeFailure::UnrepresentableLength => StreamFailure::NotImplemented(error),
                    TypeFailure::InvalidSplineCount => StreamFailure::Malformed(error),
                }
            }
        })? {
            legacy_cache_tail_records =
                legacy_cache_tail_records.checked_add(1).ok_or_else(|| {
                    StreamFailure::Malformed(StreamError {
                        format: StreamFormat::Text,
                        offset: rec_start,
                        reason: "legacy cache-tail record count overflows".to_owned(),
                    })
                })?;
        }
        let next_record_count = records.len().checked_add(1).ok_or_else(|| {
            StreamFailure::from_operation(cadmpeg_core::CodecError::malformed(
                "SAT record count overflow",
            ))
        })?;
        ctx.admit_entities(
            cadmpeg_core::decode::u64_from_index(next_record_count),
            &mut admitted_entities,
            "admit SAT native records",
        )
        .map_err(StreamFailure::from_operation)?;

        let record_tokens: std::sync::Arc<[Token]> = tokens.drain(..).collect();
        if prims.capacity() > 4096 {
            prims = Vec::new();
        }
        if tokens.capacity() > 4096 {
            tokens = Vec::new();
        }
        records.push(Record {
            index: records.len(),
            name,
            tokens: record_tokens.into(),
            offset: rec_start,
            len: reader.pos.checked_sub(rec_start).ok_or_else(|| {
                StreamFailure::Malformed(StreamError {
                    format: StreamFormat::Text,
                    offset: rec_start,
                    reason: "record end precedes start".to_string(),
                })
            })?,
        });
    }
    let has_terminator_line = terminator.is_some();
    let terminator = match terminator {
        Some(terminator) => {
            reader.skip_ws();
            if let Some(remaining) = bytes.len().checked_sub(reader.pos) {
                if unread.is_none() && remaining > 0 {
                    push_diagnostic(
                        &mut framing,
                        StreamDiagnosticKind::Unread,
                        reader.pos,
                        format_args!(
                            "{remaining} bytes after the terminator line are not read as records"
                        ),
                    );
                    unread = Some(reader.pos..bytes.len());
                }
            }
            terminator
        }
        None => {
            let branch = header.save_format_branch();
            if unread.is_none() {
                match incomplete {
                    Some((start, name)) => {
                        push_diagnostic(
                            &mut framing,
                            StreamDiagnosticKind::Unread,
                            start,
                            format_args!(
                                "input ends inside record `{name}` before its `#` terminator; \
                             the incomplete record is not read, and the stream is read on \
                             the {} branch its save format selects",
                                branch.name()
                            ),
                        );
                        unread = Some(start..bytes.len());
                    }
                    None if header.save_format_version < FIRST_TERMINATOR_SAVE_FORMAT => {}
                    None => push_diagnostic(
                        &mut framing,
                        StreamDiagnosticKind::Terminator,
                        reader.pos,
                        format_args!(
                            "input ends without an End-of-ASM-data or End-of-ACIS-data line; \
                         the stream is read on the {} branch its save format selects",
                            branch.name()
                        ),
                    ),
                }
            }
            branch
        }
    };
    if let Some((first, count)) = reader.invalid_utf8 {
        push_diagnostic(
            &mut framing,
            StreamDiagnosticKind::Metadata,
            first,
            format_args!(
                "{count} field(s) are not valid UTF-8; they are read with replacement characters"
            ),
        );
    }
    if concatenated_streams {
        record_segments.push(segment_start..records.len());
        segments::rebase(&mut records, &record_segments).map_err(StreamFailure::from_operation)?;
    }
    let shared_plane_pcurves =
        plane_pcurves::convert(&mut records, &segment_scales).map_err(|index| {
            StreamFailure::NotImplemented(StreamError {
                format: StreamFormat::Text,
                offset: records.get(index).map_or(0, |record| record.offset),
                reason: TypeFailure::UnrepresentableLength.reason().to_string(),
            })
        })?;
    for index in shared_plane_pcurves {
        push_diagnostic(
            &mut framing,
            StreamDiagnosticKind::SharedPcurveUnit,
            records.get(index).map_or(0, |record| record.offset),
            format_args!(
                "pcurve or pole block is shared between a planar and a non-planar face; \
                 its unit is in conflict and the planar use stays unscaled"
            ),
        );
    }
    Ok(TextStream {
        header,
        records,
        concatenated_streams,
        unread_stream_layout,
        terminator,
        has_terminator_line,
        framing,
        unread,
        legacy_cache_tail_records,
        removed,
    })
}

fn lex_prim(
    reader: &mut FieldReader<'_>,
    at: usize,
    field: Cow<'_, str>,
) -> Result<Prim, StreamFailure> {
    if let Some(rest) = field.strip_prefix('$') {
        let index = rest.parse::<i64>().map_err(|_| StreamError {
            format: StreamFormat::Text,
            offset: at,
            reason: "reference field has no valid decimal index".to_string(),
        })?;
        return Ok(Prim::Ref(index));
    }
    if let Some(rest) = field.strip_prefix('@') {
        let len = rest.parse::<usize>().map_err(|_| StreamError {
            format: StreamFormat::Text,
            offset: at,
            reason: "string field has no valid decimal byte count".to_string(),
        })?;
        return Ok(Prim::Str(reader.read_str_payload(len, at)?));
    }
    if field == "{" {
        return Ok(Prim::Open);
    }
    if field == "}" {
        return Ok(Prim::Close);
    }
    let digits = field
        .strip_prefix('+')
        .or_else(|| field.strip_prefix('-'))
        .unwrap_or(&field);
    if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return field.parse::<i64>().map(Prim::Integer).map_err(|_| {
            StreamError {
                format: StreamFormat::Text,
                offset: at,
                reason: "integer field is outside the signed 64-bit range".to_string(),
            }
            .into()
        });
    }
    if let Ok(value) = field.parse::<f64>() {
        return Ok(Prim::Real(value));
    }
    Ok(Prim::Word(field.into_owned()))
}

/// One typed field slot of a fixed-shape record ([`asm.md` §5, §6]).
#[derive(Clone, Copy)]
enum Slot {
    R,
    L,
    D,
    DLen,
    /// `DOUBLE` length whose `-1` value is an unset sentinel and does not
    /// convert (tolerant-vertex tolerance slots).
    DLenSentinel,
    S,
    P,
    VLen,
    VUnit,
    Sense,
    Sides,
    UvSense,
    B,
    OptB,
    Sub,
}

fn logical_word(word: &str) -> Option<Token> {
    match word {
        "T" | "in" | "rotate" | "reflect" | "shear" => Some(Token::True),
        "F" | "out" | "no_rotate" | "no_reflect" | "no_shear" => Some(Token::False),
        _ => None,
    }
}

const CLOSURE: &[(&str, i64)] = &[
    ("open", 0),
    ("closed", 1),
    ("periodic", 2),
    ("OPEN", 0),
    ("CLOSED", 1),
    ("PERIODIC", 2),
];
const SINGULARITY: &[(&str, i64)] = &[
    ("none", 0),
    ("low", 1),
    ("high", 2),
    ("both", 3),
    ("NON_SINGULAR", 0),
    ("SINGULAR_LOW", 1),
    ("SINGULAR_HIGH", 2),
    ("SINGULAR_BOTH", 3),
];
const CACHE_FORM: &[(&str, i64)] = &[
    ("full", 0),
    ("summary", 1),
    ("none", 2),
    ("historical", 3),
    ("optimal", 4),
];
const EXTENSION: &[(&str, i64)] = &[("UNEXTENDED", 0), ("EXTEND_G1", 1), ("EXTEND_213_G2", -1)];
const CURV_DIR: &[(&str, i64)] = &[("left", 0), ("right", 2)];

macro_rules! push_token {
    ($cur:ident, $out:expr, $token:expr) => {{
        let token = $token;
        $cur.push_token($out, token);
    }};
}

struct Cur<'a, 'c, 'p> {
    prims: &'a [Prim],
    pos: usize,
    scale: f64,
    save_format: u32,
    failure: Option<TypeFailure>,
    resource: Option<cadmpeg_core::CodecError>,
    ctx: &'c DecodeContext<'p>,
    used_legacy_cache_tail: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TypeFailure {
    UnrepresentableLength,
    InvalidSplineCount,
}

enum TypedRecordFailure {
    Type(TypeFailure),
    Resource(cadmpeg_core::CodecError),
}

impl From<TypeFailure> for TypedRecordFailure {
    fn from(failure: TypeFailure) -> Self {
        Self::Type(failure)
    }
}

impl TypeFailure {
    fn reason(self) -> &'static str {
        match self {
            Self::UnrepresentableLength => "source length cannot be represented in centimetres",
            Self::InvalidSplineCount => "spline multiplicity or degree is invalid",
        }
    }
}

/// Keep the division after multiplication when a subnormal scale loses its
/// value in `scale / 10`; otherwise the first product avoids an intermediate
/// overflow for large source coordinates.
fn length_cm(value: f64, scale: f64) -> Option<f64> {
    let direct = value * (scale / 10.0);
    let converted = if value != 0.0 && direct == 0.0 {
        (value / 10.0) * scale
    } else {
        direct
    };
    (converted.is_finite() && (value == 0.0 || converted != 0.0)).then_some(converted)
}

impl<'a> Cur<'a, '_, '_> {
    fn push_token(&mut self, out: &mut Vec<Token>, token: Token) {
        if self.resource.is_some() {
            return;
        }
        out.push(token);
    }

    fn push_text_token(&mut self, out: &mut Vec<Token>, value: &str, string: bool) {
        if self.resource.is_some() {
            return;
        }
        self.push_token(
            out,
            if string {
                Token::Str(value.to_owned())
            } else {
                Token::Ident(value.into())
            },
        );
    }

    fn push_lexical_token(&mut self, out: &mut Vec<Token>, prim: &Prim) {
        match prim {
            Prim::Integer(value) => self.push_token(out, Token::Long(*value)),
            Prim::Real(value) => self.push_token(out, Token::Double(*value)),
            Prim::Ref(index) => self.push_token(out, Token::Ref(*index)),
            Prim::Str(value) => self.push_text_token(out, value, true),
            Prim::Open => self.push_token(out, Token::SubtypeOpen),
            Prim::Close => self.push_token(out, Token::SubtypeClose),
            Prim::Word(word) => match word.as_str() {
                "forward" | "single" | "forward_v" | "I" | "F" | "out" => {
                    self.push_token(out, Token::False);
                }
                "reversed" | "double" | "reverse_v" | "T" | "in" => {
                    self.push_token(out, Token::True);
                }
                _ => self.push_text_token(out, word, false),
            },
        }
    }

    fn length(&mut self, value: f64) -> Option<f64> {
        match length_cm(value, self.scale) {
            Some(converted) => Some(converted),
            None => {
                self.failure = Some(TypeFailure::UnrepresentableLength);
                None
            }
        }
    }

    fn invalid_spline_count<T>(&mut self) -> Option<T> {
        self.failure = Some(TypeFailure::InvalidSplineCount);
        None
    }
    fn peek(&self) -> Option<&'a Prim> {
        self.prims.get(self.pos)
    }

    fn bump(&mut self) -> Option<&'a Prim> {
        let prim = self.prims.get(self.pos)?;
        self.pos = self.pos.checked_add(1)?;
        Some(prim)
    }

    fn done(&self) -> bool {
        self.pos == self.prims.len()
    }

    fn num(&mut self) -> Option<f64> {
        match self.peek()? {
            Prim::Real(value) => {
                self.pos = self.pos.checked_add(1)?;
                Some(*value)
            }
            Prim::Integer(value) => {
                self.pos = self.pos.checked_add(1)?;
                cadmpeg_core::convert::f64_from_i64(*value)
            }
            _ => None,
        }
    }

    fn long(&mut self) -> Option<i64> {
        match self.peek()? {
            Prim::Integer(value) => {
                self.pos = self.pos.checked_add(1)?;
                Some(*value)
            }
            _ => None,
        }
    }

    fn word(&mut self) -> Option<&'a str> {
        match self.peek()? {
            Prim::Word(word) => {
                self.pos = self.pos.checked_add(1)?;
                Some(word)
            }
            _ => None,
        }
    }

    fn word_is(&mut self, expected: &str) -> Option<()> {
        match self.peek()? {
            Prim::Word(word) if word == expected => {
                self.pos = self.pos.checked_add(1)?;
                Some(())
            }
            _ => None,
        }
    }

    fn enum_word(&mut self, vocab: &[(&str, i64)], out: &mut Vec<Token>) -> Option<()> {
        if self.save_format < 200 {
            if let Some(Prim::Integer(value)) = self.peek() {
                let value = *value;
                self.bump();
                push_token!(self, out, Token::Enum(value));
                return Some(());
            }
        }
        let word = self.word()?;
        let (_, value) = vocab.iter().find(|(name, _)| *name == word)?;
        push_token!(self, out, Token::Enum(*value));
        Some(())
    }

    fn opt_bound(&mut self, out: &mut Vec<Token>) -> Option<()> {
        if self.save_format < 200 {
            match self.peek() {
                Some(Prim::Integer(0)) => {
                    self.bump();
                    push_token!(self, out, Token::False);
                    return Some(());
                }
                Some(Prim::Integer(1)) => {
                    let mark = self.pos;
                    self.bump();
                    if let Some(value) = self.num() {
                        push_token!(self, out, Token::True);
                        push_token!(self, out, Token::Double(value));
                        return Some(());
                    }
                    self.pos = mark;
                    return None;
                }
                _ => {}
            }
        }
        match self.word()? {
            "I" => {
                push_token!(self, out, Token::False);
                Some(())
            }
            "F" => {
                let value = self.num()?;
                push_token!(self, out, Token::True);
                push_token!(self, out, Token::Double(value));
                Some(())
            }
            _ => None,
        }
    }

    fn triple(&mut self, scale: bool) -> Option<[f64; 3]> {
        let mark = self.pos;
        let mut values = [0.0; 3];
        for value in &mut values {
            let Some(number) = self.num() else {
                self.pos = mark;
                return None;
            };
            *value = if scale { self.length(number)? } else { number };
        }
        Some(values)
    }

    fn float_array(&mut self, out: &mut Vec<Token>) -> Option<()> {
        let mark = self.pos;
        let count = self.long()?;
        let count = usize::try_from(count).ok()?;
        if count > self.prims.len().checked_sub(self.pos)? {
            self.pos = mark;
            return None;
        }
        let mut values = Vec::new();
        for _ in 0..count {
            let Some(value) = self.num() else {
                self.pos = mark;
                return None;
            };
            values.push(value);
        }
        out.push(Token::Long(i64::try_from(count).ok()?));
        out.extend(values.into_iter().map(Token::Double));
        Some(())
    }
}

fn take_slot(cur: &mut Cur<'_, '_, '_>, slot: Slot, out: &mut Vec<Token>) -> Option<()> {
    if cur.save_format < 200 && matches!(slot, Slot::Sense | Slot::Sides | Slot::UvSense | Slot::B)
    {
        if let Some(Prim::Integer(value)) = cur.peek() {
            let token = match value {
                0 => Token::False,
                1 => Token::True,
                _ => return None,
            };
            cur.bump();
            push_token!(cur, out, token);
            return Some(());
        }
    }
    match slot {
        Slot::R => match cur.bump()? {
            Prim::Ref(index) => {
                push_token!(cur, out, Token::Ref(*index));
                Some(())
            }
            Prim::Integer(index) if cur.save_format < 103 => {
                push_token!(cur, out, Token::Ref(*index));
                Some(())
            }
            _ => None,
        },
        Slot::L => {
            let value = cur.long()?;
            push_token!(cur, out, Token::Long(value));
            Some(())
        }
        Slot::D => {
            let value = cur.num()?;
            push_token!(cur, out, Token::Double(value));
            Some(())
        }
        Slot::DLen => {
            let value = cur.num()?;
            push_token!(cur, out, Token::Double(cur.length(value)?));
            Some(())
        }
        Slot::DLenSentinel => {
            let value = cur.num()?;
            let converted = if value == -1.0 {
                value
            } else {
                cur.length(value)?
            };
            push_token!(cur, out, Token::Double(converted));
            Some(())
        }
        Slot::S => match cur.bump()? {
            Prim::Str(value) => {
                cur.push_text_token(out, value, true);
                Some(())
            }
            Prim::Integer(0) if cur.save_format < 700 => {
                cur.push_text_token(out, "", true);
                Some(())
            }
            Prim::Integer(count) if cur.save_format < 700 => {
                let count = usize::try_from(*count).ok()?;
                let value = cur.word()?;
                if value.len() != count {
                    return None;
                }
                cur.push_text_token(out, value, true);
                Some(())
            }
            _ => None,
        },
        Slot::P => {
            let triple = cur.triple(true)?;
            push_token!(cur, out, Token::Position(triple));
            Some(())
        }
        Slot::VLen => {
            let triple = cur.triple(true)?;
            push_token!(cur, out, Token::Vector3(triple));
            Some(())
        }
        Slot::VUnit => {
            let triple = cur.triple(false)?;
            push_token!(cur, out, Token::Vector3(triple));
            Some(())
        }
        Slot::Sense => match cur.word()? {
            "forward" => {
                push_token!(cur, out, Token::False);
                Some(())
            }
            "reversed" => {
                push_token!(cur, out, Token::True);
                Some(())
            }
            _ => None,
        },
        Slot::Sides => match cur.word()? {
            "single" => {
                push_token!(cur, out, Token::False);
                Some(())
            }
            "double" => {
                push_token!(cur, out, Token::True);
                Some(())
            }
            _ => None,
        },
        Slot::UvSense => match cur.word()? {
            "forward_v" => {
                push_token!(cur, out, Token::False);
                Some(())
            }
            "reverse_v" => {
                push_token!(cur, out, Token::True);
                Some(())
            }
            _ => None,
        },
        Slot::B => {
            let token = logical_word(cur.word()?)?;
            push_token!(cur, out, token);
            Some(())
        }
        Slot::OptB => cur.opt_bound(out),
        Slot::Sub => type_subtype(cur, out),
    }
}

fn run_shape(cur: &mut Cur<'_, '_, '_>, slots: &[Slot], out: &mut Vec<Token>) -> Option<()> {
    for slot in slots {
        take_slot(cur, *slot, out)?;
    }
    Some(())
}

fn try_shape(
    ctx: &DecodeContext<'_>,
    prims: &[Prim],
    scale: f64,
    slots: &[Slot],
    save_format: u32,
    out: &mut Vec<Token>,
) -> Result<Option<bool>, TypedRecordFailure> {
    let mut cur = Cur {
        prims,
        pos: 0,
        scale,
        save_format,
        failure: None,
        resource: None,
        ctx,
        used_legacy_cache_tail: false,
    };
    out.clear();
    let matched = run_shape(&mut cur, slots, out).is_some() && cur.done();
    match (cur.resource, cur.failure) {
        (Some(error), _) => Err(TypedRecordFailure::Resource(error)),
        (None, Some(failure)) => Err(TypedRecordFailure::Type(failure)),
        (None, None) => Ok(matched.then_some(cur.used_legacy_cache_tail)),
    }
}

#[derive(Clone, Copy)]
enum BsKind {
    Parameter,
    PlaneLength,
    Model,
}

/// Read one spline knot vector and derive its pole count without signed
/// overflow or an unchecked loop count.
fn spline_poles(
    cur: &mut Cur<'_, '_, '_>,
    knots: i64,
    degree: i64,
    out: &mut Vec<Token>,
) -> Option<usize> {
    let Some(knot_count) = usize::try_from(knots).ok() else {
        return cur.invalid_spline_count();
    };
    if degree < 1
        || knot_count < 2
        || cur
            .prims
            .len()
            .checked_sub(cur.pos)
            .is_none_or(|rem| knot_count > rem / 2)
    {
        return cur.invalid_spline_count();
    }
    let mut sum = 0i64;
    for _ in 0..knot_count {
        let knot = cur.num()?;
        let mult = cur.long()?;
        if mult < 1 {
            return cur.invalid_spline_count();
        }
        sum = match sum.checked_add(mult) {
            Some(value) => value,
            None => return cur.invalid_spline_count(),
        };
        push_token!(cur, out, Token::Double(knot));
        push_token!(cur, out, Token::Long(mult));
    }
    let Some(poles) = degree
        .checked_sub(1)
        .and_then(|endpoint_adjustment| sum.checked_sub(endpoint_adjustment))
        .and_then(|count| usize::try_from(count).ok())
    else {
        return cur.invalid_spline_count();
    };
    if poles < 2 {
        return cur.invalid_spline_count();
    }
    Some(poles)
}

/// A `nubs`/`nurbs` curve block ([`asm.md` §6.5]): marker, degree, closure,
/// unique-knot count, `(knot, multiplicity)` pairs, poles, and for `nurbs`
/// one weight per pole.
fn bs_curve_block(cur: &mut Cur<'_, '_, '_>, kind: BsKind, out: &mut Vec<Token>) -> Option<()> {
    let marker = cur.word()?;
    let rational = match marker {
        "nubs" => false,
        "nurbs" => true,
        _ => return None,
    };
    push_token!(cur, out, Token::Ident(marker.into()));
    let degree = cur.long()?;
    push_token!(cur, out, Token::Long(degree));
    cur.enum_word(CLOSURE, out)?;
    let knots = cur.long()?;
    push_token!(cur, out, Token::Long(knots));
    let poles = spline_poles(cur, knots, degree, out)?;
    let (coords, scaled_coords): (usize, usize) = match kind {
        BsKind::Parameter => (2, 0),
        BsKind::PlaneLength => (2, 2),
        BsKind::Model => (3, 3),
    };
    let per_pole = coords.checked_add(usize::from(rational))?;
    if cur
        .prims
        .len()
        .checked_sub(cur.pos)
        .and_then(|rem| rem.checked_div(per_pole))
        .is_none_or(|cap| poles > cap)
    {
        return cur.invalid_spline_count();
    }
    for _ in 0..poles {
        for coordinate in 0..per_pole {
            let value = cur.num()?;
            let scaled = coordinate < scaled_coords;
            push_token!(
                cur,
                out,
                Token::Double(if scaled { cur.length(value)? } else { value })
            );
        }
    }
    Some(())
}

/// A `nubs`/`nurbs` surface block ([`asm.md` §6.5]): marker, U/V degrees,
/// closures, singularities, unique-knot counts, both knot vectors, and the
/// row-major control grid.
fn bs_surface_block(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    let marker = cur.word()?;
    let rational = match marker {
        "nubs" => false,
        "nurbs" => true,
        _ => return None,
    };
    push_token!(cur, out, Token::Ident(marker.into()));
    let degree_u = cur.long()?;
    let degree_v = cur.long()?;
    push_token!(cur, out, Token::Long(degree_u));
    push_token!(cur, out, Token::Long(degree_v));
    if matches!(cur.peek(), Some(Prim::Word(word)) if matches!(word.as_str(), "u" | "v" | "both")) {
        let scope = cur.word()?;
        cur.push_text_token(out, scope, false);
    }
    cur.enum_word(CLOSURE, out)?;
    cur.enum_word(CLOSURE, out)?;
    cur.enum_word(SINGULARITY, out)?;
    cur.enum_word(SINGULARITY, out)?;
    let knots_u = cur.long()?;
    let knots_v = cur.long()?;
    push_token!(cur, out, Token::Long(knots_u));
    push_token!(cur, out, Token::Long(knots_v));
    let mut poles = [0usize; 2];
    for (slot, (knots, degree)) in poles
        .iter_mut()
        .zip([(knots_u, degree_u), (knots_v, degree_v)])
    {
        *slot = spline_poles(cur, knots, degree, out)?;
    }
    let per_pole = 3_usize.checked_add(usize::from(rational))?;
    let [u_poles, v_poles] = poles;
    let Some(total_poles) = u_poles.checked_mul(v_poles) else {
        return cur.invalid_spline_count();
    };
    if cur
        .prims
        .len()
        .checked_sub(cur.pos)
        .and_then(|rem| rem.checked_div(per_pole))
        .is_none_or(|cap| total_poles > cap)
    {
        return cur.invalid_spline_count();
    }
    for _ in 0..total_poles {
        for coordinate in 0..per_pole {
            let value = cur.num()?;
            push_token!(
                cur,
                out,
                Token::Double(if coordinate < 3 {
                    cur.length(value)?
                } else {
                    value
                })
            );
        }
    }
    Some(())
}

/// Read an optional serializer release stamp (`>= 100`) followed by the
/// approximation-cache form enum.
fn optional_release_stamp_and_cache_form(
    cur: &mut Cur<'_, '_, '_>,
    out: &mut Vec<Token>,
) -> Option<()> {
    if let Some(Prim::Integer(stamp)) = cur.peek() {
        let stamp = *stamp;
        // A serializer stamp is a release x100 word; smaller integers open
        // the legacy layout without a stamp.
        if stamp >= 100 {
            cur.long();
            push_token!(cur, out, Token::Long(stamp));
        }
    }
    cur.enum_word(CACHE_FORM, out)
}

/// `exact_int_cur` / `exactcur` payload after the subtype name
/// ([`asm.md` §6.3]): optional serializer stamp, cache-form enum, the solved
/// curve cache and fit tolerance, two null supports, two null pcurves, two
/// optional interval endpoints, three discontinuity arrays, the extension
/// integer, the unextended-range pair, and two extension enums.
fn exact_int_cur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    optional_release_stamp_and_cache_form(cur, out)?;
    bs_curve_block(cur, BsKind::Model, out)?;
    let tolerance = cur.num()?;
    push_token!(cur, out, Token::Double(cur.length(tolerance)?));
    for _ in 0..2 {
        cur.word_is("null_surface")?;
        push_token!(cur, out, Token::Ident("null_surface".into()));
    }
    for _ in 0..2 {
        cur.word_is("nullbs")?;
        push_token!(cur, out, Token::Ident("nullbs".into()));
    }
    cur.opt_bound(out)?;
    cur.opt_bound(out)?;
    for _ in 0..3 {
        cur.float_array(out)?;
    }
    let extension = cur.long()?;
    push_token!(cur, out, Token::Long(extension));
    cur.opt_bound(out)?;
    cur.opt_bound(out)?;
    // Two extension enums close the modern tail; the legacy tail omits them.
    if matches!(cur.peek(), Some(Prim::Word(word)) if word == "UNEXTENDED") {
        cur.enum_word(EXTENSION, out)?;
        cur.enum_word(EXTENSION, out)?;
    }
    Some(())
}

/// `exp_par_cur` / `exppc` payload after the subtype name ([`asm.md` §6.4]):
/// the inline BS2 block, its parameter-space fit tolerance, and its support
/// surface scope (`spline`, `plane`, `cone`, `sphere`, `torus`, or
/// `null_surface`) with its four optional bounds.
fn exp_par_cur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    bs_curve_block(cur, BsKind::Parameter, out)?;
    let tolerance = cur.num()?;
    push_token!(cur, out, Token::Double(tolerance));
    nullable_surface_flex(cur, out, true)?;
    Some(())
}

/// `exact_spl_sur` / `exactsur` payload after the subtype name
/// ([`asm.md` §6.3]): optional stamp, cache-form enum, the solved surface,
/// fit tolerance, the U and V intervals, and the extension integer.
fn exact_spl_sur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    optional_release_stamp_and_cache_form(cur, out)?;
    bs_surface_block(cur, out)?;
    let tolerance = cur.num()?;
    push_token!(cur, out, Token::Double(cur.length(tolerance)?));
    for _ in 0..4 {
        let value = cur.num()?;
        push_token!(cur, out, Token::Double(value));
    }
    let extension = cur.long()?;
    push_token!(cur, out, Token::Long(extension));
    Some(())
}

fn sense_word(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    take_slot(cur, Slot::Sense, out)
}

/// One nullable support-surface slot: the `null_surface` sentinel, a `spline`
/// reference or inline construction with its boolean and four optional
/// bounds, or an embedded analytic surface ([`asm.md` §6.3]). Returns the
/// coordinate domain of the pcurves on the support.
fn nullable_surface(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<BsKind> {
    nullable_surface_flex(cur, out, false)
}

fn nullable_surface_flex(
    cur: &mut Cur<'_, '_, '_>,
    out: &mut Vec<Token>,
    allow_fallback: bool,
) -> Option<BsKind> {
    let word = match cur.peek()? {
        Prim::Word(word) => word.as_str(),
        _ => return None,
    };
    match word {
        "null_surface" => {
            cur.bump();
            push_token!(cur, out, Token::Ident("null_surface".into()));
            Some(BsKind::Parameter)
        }
        "spline" => {
            cur.bump();
            push_token!(cur, out, Token::Ident("spline".into()));
            sense_word(cur, out)?;
            if allow_fallback {
                type_subtype(cur, out)?;
            } else {
                type_subtype_tabled(cur, out)?;
            }
            for _ in 0..4 {
                cur.opt_bound(out)?;
            }
            Some(BsKind::Parameter)
        }
        "plane" => {
            cur.bump();
            push_token!(cur, out, Token::Ident("plane".into()));
            for slot in [Slot::P, Slot::VUnit, Slot::VUnit, Slot::UvSense] {
                take_slot(cur, slot, out)?;
            }
            for _ in 0..4 {
                cur.opt_bound(out)?;
            }
            Some(BsKind::PlaneLength)
        }
        "cone" => {
            cur.bump();
            push_token!(cur, out, Token::Ident("cone".into()));
            for slot in [Slot::P, Slot::VUnit, Slot::VLen, Slot::D] {
                take_slot(cur, slot, out)?;
            }
            cur.opt_bound(out)?;
            cur.opt_bound(out)?;
            for slot in [Slot::D, Slot::D] {
                take_slot(cur, slot, out)?;
            }
            if cur.save_format < 400 {
                let major = out.iter().rev().find_map(|token| match token {
                    Token::Vector3(vector) => Some(*vector),
                    _ => None,
                })?;
                let [mx, my, mz] = major;
                push_token!(cur, out, Token::Double(mx.hypot(my).hypot(mz)));
            } else {
                take_slot(cur, Slot::DLen, out)?;
            }
            take_slot(cur, Slot::Sense, out)?;
            for _ in 0..4 {
                cur.opt_bound(out)?;
            }
            Some(BsKind::Parameter)
        }
        "sphere" => {
            cur.bump();
            push_token!(cur, out, Token::Ident("sphere".into()));
            for slot in [Slot::P, Slot::DLen, Slot::VUnit, Slot::VUnit, Slot::UvSense] {
                take_slot(cur, slot, out)?;
            }
            for _ in 0..4 {
                cur.opt_bound(out)?;
            }
            Some(BsKind::Parameter)
        }
        "torus" => {
            cur.bump();
            push_token!(cur, out, Token::Ident("torus".into()));
            for slot in [
                Slot::P,
                Slot::VUnit,
                Slot::DLen,
                Slot::DLen,
                Slot::VUnit,
                Slot::UvSense,
            ] {
                take_slot(cur, slot, out)?;
            }
            for _ in 0..4 {
                cur.opt_bound(out)?;
            }
            Some(BsKind::Parameter)
        }
        _ => None,
    }
}

/// One nullable BS2 parameter-curve slot: the `nullbs` sentinel or an inline
/// 2D block in coordinate domain `kind` without a fit-tolerance field.
fn nullable_bs2(cur: &mut Cur<'_, '_, '_>, kind: BsKind, out: &mut Vec<Token>) -> Option<()> {
    if matches!(cur.peek(), Some(Prim::Word(word)) if word == "nullbs") {
        cur.bump();
        push_token!(cur, out, Token::Ident("nullbs".into()));
        return Some(());
    }
    bs_curve_block(cur, kind, out)
}

/// The shared cache-first intcurve context ([`asm.md` §6.3]): serializer
/// stamp, the `full` approximation form with the solved curve cache and fit
/// tolerance, two supports, two parameter curves, two optional interval
/// endpoints, three discontinuity arrays, and the extension integer. The
/// cacheless form selects a different payload and is not typed here.
fn cache_first_curve_context(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    let stamp = cur.long()?;
    push_token!(cur, out, Token::Long(stamp));
    cur.word_is("full")?;
    push_token!(cur, out, Token::Enum(0));
    bs_curve_block(cur, BsKind::Model, out)?;
    let tolerance = cur.num()?;
    push_token!(cur, out, Token::Double(cur.length(tolerance)?));
    let first = nullable_surface(cur, out)?;
    let second = nullable_surface(cur, out)?;
    nullable_bs2(cur, first, out)?;
    nullable_bs2(cur, second, out)?;
    cur.opt_bound(out)?;
    cur.opt_bound(out)?;
    for _ in 0..3 {
        cur.float_array(out)?;
    }
    let extension = cur.long()?;
    push_token!(cur, out, Token::Long(extension));
    Some(())
}

/// Surface approximation payload shared by unstamped ACIS tails and
/// revision-gated surface tails: `full <bs_surface> <tol>`,
/// `summary <u_array> <v_array> <tol> <2 closures> <2 singularities>`, or
/// `none <4 opt_bounds> <2 closures> <2 singularities>`, followed by six
/// discontinuity arrays.
fn surface_approx_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    match cur.word()? {
        "full" => {
            push_token!(cur, out, Token::Enum(0));
            bs_surface_block(cur, out)?;
            let tolerance = cur.num()?;
            push_token!(cur, out, Token::Double(cur.length(tolerance)?));
        }
        "summary" => {
            push_token!(cur, out, Token::Enum(1));
            cur.float_array(out)?;
            cur.float_array(out)?;
            let tolerance = cur.num()?;
            push_token!(cur, out, Token::Double(cur.length(tolerance)?));
            cur.enum_word(CLOSURE, out)?;
            cur.enum_word(CLOSURE, out)?;
            cur.enum_word(SINGULARITY, out)?;
            cur.enum_word(SINGULARITY, out)?;
        }
        "none" => {
            push_token!(cur, out, Token::Enum(2));
            for _ in 0..4 {
                cur.opt_bound(out)?;
            }
            cur.enum_word(CLOSURE, out)?;
            cur.enum_word(CLOSURE, out)?;
            cur.enum_word(SINGULARITY, out)?;
            cur.enum_word(SINGULARITY, out)?;
        }
        _ => return None,
    }
    for _ in 0..6 {
        cur.float_array(out)?;
    }
    Some(())
}

/// The shared revision-gated surface tail ([`asm.md` §6.3]): the
/// approximation form, its payload, six discontinuity arrays, and one
/// boolean. Form `full` stores the solved surface and fit tolerance; form
/// `none` stores the U and V intervals and four closure/singularity enums.
fn revision_surface_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    surface_approx_tail(cur, out)?;
    let flag = logical_word(cur.word()?)?;
    push_token!(cur, out, flag);
    Some(())
}

fn cyl_spl_sur_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    let stamp = cur.long()?;
    push_token!(cur, out, Token::Long(stamp));
    cur.word_is("intcurve")?;
    push_token!(cur, out, Token::Ident("intcurve".into()));
    sense_word(cur, out)?;
    type_subtype_tabled(cur, out)?;
    cur.opt_bound(out)?;
    cur.opt_bound(out)?;
    take_slot(cur, Slot::VLen, out)?;
    take_slot(cur, Slot::P, out)?;
    revision_surface_tail(cur, out)
}

fn exact_spl_sur_revision_tail(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    let stamp = cur.long()?;
    push_token!(cur, out, Token::Long(stamp));
    revision_surface_tail(cur, out)?;
    for _ in 0..4 {
        cur.opt_bound(out)?;
    }
    cur.enum_word(EXTENSION, out)
}

fn type_subtype(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    let scope_start = cur.pos;
    let out_mark = out.len();
    if type_subtype_tabled(cur, out).is_some() {
        return Some(());
    }
    if cur.resource.is_some() {
        return None;
    }
    cur.pos = scope_start;
    out.truncate(out_mark);
    fallback_scope(cur, out)
}

fn type_subtype_tabled(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    if cur.resource.is_some() {
        return None;
    }
    if !matches!(cur.peek(), Some(Prim::Open)) {
        return None;
    }
    let ctx = cur.ctx;
    let _depth = match ctx.enter_nested("SAT subtype typing") {
        Ok(depth) => depth,
        Err(error) => {
            cur.resource = Some(error);
            return None;
        }
    };
    let scope_start = cur.pos;
    let out_mark = out.len();
    cur.bump();
    push_token!(cur, out, Token::SubtypeOpen);
    let Some(name) = cur.word() else {
        cur.pos = scope_start;
        out.truncate(out_mark);
        return None;
    };
    cur.push_text_token(out, name, false);
    let try_alt =
        |cur: &mut Cur<'_, '_, '_>,
         out: &mut Vec<Token>,
         first: fn(&mut Cur<'_, '_, '_>, &mut Vec<Token>) -> Option<()>,
         second: fn(&mut Cur<'_, '_, '_>, &mut Vec<Token>) -> Option<()>| {
            let mark = (cur.pos, out.len());
            first(cur, out)
                .filter(|()| matches!(cur.peek(), Some(Prim::Close)))
                .or_else(|| {
                    if cur.resource.is_some() {
                        return None;
                    }
                    cur.pos = mark.0;
                    out.truncate(mark.1);
                    second(cur, out)
                })
        };
    let matched = match name {
        "ref" => cur
            .long()
            .map(|index| push_token!(cur, out, Token::Long(index))),
        "exp_par_cur" | "exppc" => exp_par_cur_tail(cur, out),
        "exact_int_cur" | "exactcur" => {
            try_alt(cur, out, exact_int_cur_tail, legacy_subtypes::exactcur_tail)
        }
        "exact_spl_sur" | "exactsur" => {
            let mark = (cur.pos, out.len());
            exact_spl_sur_tail(cur, out)
                .filter(|()| matches!(cur.peek(), Some(Prim::Close)))
                .or_else(|| {
                    cur.pos = mark.0;
                    out.truncate(mark.1);
                    exact_spl_sur_revision_tail(cur, out)
                        .filter(|()| matches!(cur.peek(), Some(Prim::Close)))
                })
                .or_else(|| {
                    if cur.resource.is_some() {
                        return None;
                    }
                    cur.pos = mark.0;
                    out.truncate(mark.1);
                    legacy_subtypes::exactsur_tail(cur, out)
                })
        }
        "int_int_cur" | "surfintcur" => try_alt(
            cur,
            out,
            cache_first_curve_context,
            legacy_subtypes::surfintcur_tail,
        ),
        "par_int_cur" | "parcur" => try_alt(
            cur,
            out,
            |cur, out| {
                cache_first_curve_context(cur, out)?;
                for _ in 0..2 {
                    let flag = logical_word(cur.word()?)?;
                    push_token!(cur, out, flag);
                }
                Some(())
            },
            legacy_subtypes::surface_curve_tail,
        ),
        "surf_int_cur" | "surfcur" => try_alt(
            cur,
            out,
            |cur, out| {
                cache_first_curve_context(cur, out)?;
                let flag = logical_word(cur.word()?)?;
                push_token!(cur, out, flag);
                Some(())
            },
            legacy_subtypes::surface_curve_tail,
        ),
        "blend_int_cur" | "bldcur" => try_alt(
            cur,
            out,
            |cur, out| {
                cache_first_curve_context(cur, out)?;
                let flag = logical_word(cur.word()?)?;
                push_token!(cur, out, flag);
                Some(())
            },
            legacy_subtypes::surface_curve_tail,
        ),
        "proj_int_cur" | "projcur" => legacy_subtypes::projcur_tail(cur, out),
        "off_int_cur" | "offintcur" => legacy_subtypes::offintcur_tail(cur, out),
        "offset_int_cur" | "offsetintcur" => legacy_subtypes::offsetintcur_tail(cur, out),
        "spring_int_cur" => {
            cache_first_curve_context(cur, out).and_then(|()| cur.enum_word(CURV_DIR, out))
        }
        "cyl_spl_sur" => cyl_spl_sur_tail(cur, out),
        "sum_spl_sur" | "sumsur" => legacy_subtypes::sumsur_tail(cur, out),
        "rot_spl_sur" | "rotsur" => legacy_subtypes::rotsur_tail(cur, out),
        "net_spl_sur" | "netsur" => legacy_subtypes::netsur_tail(cur, out),
        "sweep_spl_sur" | "sweepsur" => legacy_subtypes::sweepsur_tail(cur, out),
        "skin_spl_sur" | "skinsur" => legacy_subtypes::skinsur_tail(cur, out),
        "pipe_spl_sur" | "pipesur" => legacy_subtypes::pipesur_tail(cur, out),
        "rb_blend_spl_sur" | "rbblnsur" => legacy_subtypes::rbblnsur_tail(cur, out),
        _ => None,
    };
    let legacy_mark = cur.used_legacy_cache_tail;
    let mut fell_back_to_legacy = false;
    let mut matched = matched.filter(|()| matches!(cur.peek(), Some(Prim::Close)));
    if matched.is_none()
        && cur.resource.is_none()
        && cur.save_format < 700
        && matches!(name, "exactcur" | "surfintcur" | "exactsur")
    {
        cur.pos = scope_start.checked_add(2)?;
        out.truncate(out_mark.checked_add(2)?);
        cur.used_legacy_cache_tail = legacy_mark;
        if matches!(cur.peek(), Some(Prim::Word(word)) if matches!(word.as_str(), "nubs" | "nurbs" | "full"))
        {
            matched = legacy::cache_tail(cur, out, name == "exactsur");
            fell_back_to_legacy = matched.is_some();
        }
    }
    let closed = matched.and_then(|()| match cur.peek() {
        Some(Prim::Close) => {
            cur.bump();
            push_token!(cur, out, Token::SubtypeClose);
            Some(())
        }
        _ => None,
    });
    if closed.is_some() {
        cur.used_legacy_cache_tail |= fell_back_to_legacy;
        return Some(());
    }
    cur.pos = scope_start;
    cur.used_legacy_cache_tail = legacy_mark;
    out.truncate(out_mark);
    None
}

fn fallback_scope(cur: &mut Cur<'_, '_, '_>, out: &mut Vec<Token>) -> Option<()> {
    if !matches!(cur.peek(), Some(Prim::Open)) {
        return None;
    }
    let mut depth = 0usize;
    loop {
        let prim = cur.bump()?;
        cur.push_lexical_token(out, prim);
        match prim {
            Prim::Open => depth = depth.checked_add(1)?,
            Prim::Close => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(());
                }
            }
            _ => {}
        }
    }
}

mod legacy;
mod legacy_subtypes;

use Slot::{DLen, DLenSentinel, OptB, Sense, Sides, Sub, UvSense, VLen, VUnit, B, D, L, P, R, S};

// Every entity record opens with the base fields the `shape!` macro
// prepends: the attribute-chain head reference, one integer, and one
// reference ([`asm.md` §5.2]).
macro_rules! shape {
    ($($slot:expr),* $(,)?) => {
        &[R, L, R, $($slot),*]
    };
}

/// Candidate shapes per record head, most specific first ([`asm.md` §5, §6]).
/// A head absent from this table, or a record no candidate matches exactly,
/// is typed lexically.
fn head_shapes(head: &str) -> &'static [&'static [Slot]] {
    match head {
        "asmheader" => &[&[R, L, S]],
        "body" => &[shape![R, R, R]],
        "lump" => &[shape![R, R, R]],
        "shell" | "subshell" => &[shape![R, R, R, R, R]],
        "wire" => &[shape![R, R, R, R, B]],
        // `face` sides selects the trailing containment chunk: single-sided
        // faces end at the sides word, double-sided faces carry one more
        // boolean ([`asm.md` §5.2]).
        "face" => &[
            shape![R, R, R, R, R, Sense, Sides],
            shape![R, R, R, R, R, Sense, Sides, B],
        ],
        "loop" => &[shape![R, R, R]],
        "coedge" => &[
            shape![R, R, R, R, Sense, R, L, R],
            shape![R, R, R, R, Sense, R, R],
        ],
        "tcoedge" => &[
            shape![R, R, R, R, Sense, R, L, R, D, D, R, L, L],
            shape![R, R, R, R, Sense, R, L, R, D, D, R],
            shape![R, R, R, R, Sense, R, L, R, D, D],
            // Save format 700 stores the tolerant coedge without the base
            // reserved integer; the two parameters stay doubles.
            shape![R, R, R, R, Sense, R, R, D, D],
        ],
        "edge" => &[shape![R, D, R, D, R, R, Sense, S]],
        "tedge" => &[
            shape![R, D, R, D, R, R, Sense, S, DLen, L, L],
            shape![R, D, R, D, R, R, Sense, S, DLen, L],
            shape![R, D, R, D, R, R, Sense, S, DLen],
        ],
        // Save format 700 stores the vertex without the endpoint-index
        // integer: owning edge, then point.
        "vertex" => &[shape![R, L, R], shape![R, R]],
        "tvertex" => &[
            shape![R, L, R, DLenSentinel, DLenSentinel, DLenSentinel, L],
            shape![R, L, R, DLenSentinel, DLenSentinel, DLenSentinel],
            // Save format 700 stores one tolerance and no endpoint index.
            shape![R, R, DLenSentinel],
        ],
        "point" => &[shape![P]],
        // A transform has a two-field base: the attribute head and one
        // integer, then the three rotation columns, the translation, the
        // overall scale, and the three classification booleans
        // ([`asm.md` §5.2]).
        "transform" => &[&[R, L, VUnit, VUnit, VUnit, VLen, D, B, B, B]],
        "straight" => &[shape![P, VLen, OptB, OptB]],
        "ellipse" => &[shape![P, VUnit, VLen, D, OptB, OptB]],
        "degenerate_curve" => &[shape![P, OptB, OptB]],
        "intcurve" => &[shape![Sense, Sub, OptB, OptB]],
        "plane" => &[shape![P, VUnit, VUnit, UvSense, OptB, OptB, OptB, OptB]],
        "cone" => &[shape![
            P, VUnit, VLen, D, OptB, OptB, D, D, DLen, Sense, OptB, OptB, OptB, OptB
        ]],
        "sphere" => &[shape![
            P, DLen, VUnit, VUnit, UvSense, OptB, OptB, OptB, OptB
        ]],
        "torus" => &[shape![
            P, VUnit, DLen, DLen, VUnit, UvSense, OptB, OptB, OptB, OptB
        ]],
        "spline" => &[shape![Sense, Sub, OptB, OptB, OptB, OptB]],
        "pcurve" => &[shape![L, R, D, D], shape![L, Sense, Sub, D, D]],
        "rgb_color" => &[shape![R, R, D, D, D, D], shape![R, R, D, D, D]],
        "ATTRIB_CUSTOM" => &[shape![R, R, S, L, D], shape![R, R, S, L, L, L, S]],
        "DXID" => &[shape![R, R, S, S]],
        _ => &[],
    }
}

fn type_record(
    ctx: &DecodeContext<'_>,
    name: &str,
    prims: &[Prim],
    scale: f64,
    save_format: u32,
    tokens: &mut Vec<Token>,
    removed: &mut crate::sab::ExtendedBaseRemoval,
) -> Result<bool, TypedRecordFailure> {
    let head = name.split_once('-').map_or(name, |(head, _)| head);
    if save_format < 700 {
        if let Some(used_legacy) =
            legacy::type_record(ctx, head, prims, scale, save_format, tokens)?
        {
            return Ok(used_legacy);
        }
    }
    if crate::kernel_header::EXTENDED_ACIS_SAVE_FORMATS.contains(&save_format)
        && !crate::sab::is_attribute_name(name)
    {
        if let Some(used_legacy) =
            legacy::type_extended_record(ctx, head, prims, scale, save_format, tokens, removed)?
        {
            return Ok(used_legacy);
        }
    }
    for slots in head_shapes(head) {
        if let Some(used_legacy) = try_shape(ctx, prims, scale, slots, save_format, tokens)? {
            return Ok(used_legacy);
        }
    }
    let mut cur = Cur {
        prims,
        pos: 0,
        scale,
        save_format,
        failure: None,
        resource: None,
        ctx,
        used_legacy_cache_tail: false,
    };
    tokens.clear();
    for prim in prims {
        cur.push_lexical_token(tokens, prim);
    }
    if let Some(error) = cur.resource {
        return Err(TypedRecordFailure::Resource(error));
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn sat_subtype_typing_refuses_depth_before_recursive_descent() {
        let prefix = "{ cyl_spl_sur 0 intcurve forward { int_int_cur 0 full nubs 1 open 2 0 2 1 2 0 0 0 1 0 0 2 0 0 3 0 0 0 spline forward ";
        for (repetitions, limit) in [(1, 0), (3, 2)] {
            let source = asm_stream(&format!(
                "spline $-1 -1 $-1 forward {}{} #\n",
                prefix.repeat(repetitions),
                "} } ".repeat(repetitions),
            ));
            crate::test_support::with_service_context(&source, |service| {
                let mut policy = *service.policy();
                policy.limits.max_recursion_depth = limit;
                let arena = DecodeArena::new();
                let (ctx, _) = DecodeContext::from_root_bytes(&source, &arena, &policy)
                    .expect("source fits input limit");
                let error = super::parse(&ctx, &source).expect_err("depth must refuse");
                let StreamFailure::Resource(refusal) = error else {
                    panic!("expected resource refusal, got {error:?}");
                };
                assert_eq!(refusal.dimension, ResourceDimension::RecursionDepth);
                assert_eq!(refusal.operation, "SAT subtype typing");
                assert_eq!(refusal.limit, limit);
                assert_eq!(refusal.used, limit);
                assert_eq!(refusal.additional, 1);
            })
            .expect("fixture fits service profile");
        }
    }

    #[test]
    fn counted_float_array_refuses_an_unavailable_huge_count_without_allocating() {
        let prims = [Prim::Integer(i64::MAX)];
        crate::test_support::with_service_context(&[], |ctx| {
            let mut cur = Cur {
                prims: &prims,
                pos: 0,
                scale: 10.0,
                save_format: 23_200,
                failure: None,
                resource: None,
                ctx,
                used_legacy_cache_tail: false,
            };
            let mut output = Vec::new();
            assert_eq!(cur.float_array(&mut output), None);
            assert_eq!(cur.pos, 0);
            assert!(output.is_empty());
        })
        .expect("fixture fits service profile");
    }

    #[test]
    fn numerical_audit_sat_integer_fields_preserve_exact_values_and_reject_overflow() {
        let stream = parse(&asm_stream(
            "audit-integer 9007199254740993 -9223372036854775808 9223372036854775807 #\n",
        ))
        .unwrap();
        let tokens = &stream.records[0].tokens;
        assert!(tokens.contains(&Token::Long(9_007_199_254_740_993)));
        assert!(tokens.contains(&Token::Long(i64::MIN)));
        assert!(tokens.contains(&Token::Long(i64::MAX)));
        for value in ["9223372036854775808", "-9223372036854775809"] {
            assert!(parse(&asm_stream(&format!("audit-integer {value} #\n"))).is_err());
        }
    }

    use super::{bs_curve_block, BsKind, Cur, Prim, TextStream, TypeFailure};
    use crate::sab::Token;
    use crate::stream_error::{StreamError, StreamFailure};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

    #[test]
    fn sat_framing_refuses_entities_before_record_materialization() {
        let source = asm_stream("point $-1 -1 $-1 10 0 0 #\npoint $-1 -1 $-1 20 0 0 #\n");
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 1;
        let (ctx, _) = DecodeContext::from_root_bytes(&source, &arena, &policy)
            .expect("source fits input limit");
        let error = super::parse(&ctx, &source).expect_err("entity limit must refuse");
        let StreamFailure::Resource(limit) = error else {
            panic!("expected resource refusal, got {error:?}");
        };
        assert_eq!(limit.dimension, ResourceDimension::Entities);
        assert_eq!(
            parse(&source)
                .expect("parse the point stream")
                .records
                .len(),
            2
        );
    }

    fn parse(bytes: &[u8]) -> Result<TextStream, StreamError> {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())
            .expect("test stream fits the service input limit");
        crate::test_support::stream_outcome(super::parse(&ctx, bytes))
    }

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1.0e-12 * a.abs().max(b.abs()).max(1.0)
    }

    fn asm_stream(body: &str) -> Vec<u8> {
        let mut text = String::from("23200 0 2 2 \n");
        text.push_str(
            "16 Autodesk Neutron 21 ASM 232.4.0.65535 OSX 24 Fri Jul 17 14:46:47 2026 \n",
        );
        text.push_str("1 1e-06 1.0e-10 \n");
        text.push_str(body);
        text.push_str("End-of-ASM-data \n");
        text.into_bytes()
    }

    #[test]
    fn numeric_slots_refuse_inexact_integer_coordinates() {
        let source = asm_stream("point $-1 -1 $-1 9007199254740993 0 0 #\n");
        let stream = parse(&source).expect("inexact numeric shape keeps lexical tokens");
        assert_eq!(stream.records[0].tokens.len(), 6);
        assert_eq!(
            stream.records[0].tokens[3],
            Token::Long(9_007_199_254_740_993)
        );
    }

    #[test]
    fn positive_subnormal_scale_preserves_or_refuses_each_point_coordinate() {
        let source = String::from_utf8(asm_stream("point $-1 -1 $-1 10 0 0 #\n"))
            .expect("ASCII stream")
            .replacen("1 1e-06 1.0e-10", "5e-324 0 0", 1);
        let stream = parse(source.as_bytes()).expect("representable subnormal coordinate");
        assert_eq!(stream.header.scale().get(), f64::from_bits(1));
        assert_eq!(
            stream.records[0].tokens[3],
            Token::Position([f64::from_bits(1), 0.0, 0.0])
        );

        let collapsed = source.replacen(" 10 0 0 #", " 1 0 0 #", 1);
        let error = parse(collapsed.as_bytes()).expect_err("unrepresentable coordinate");
        assert_eq!(
            error.reason,
            "source length cannot be represented in centimetres"
        );
    }

    #[test]
    fn curve_multiplicity_overflow_is_a_malformed_count() {
        let prims = [
            Prim::Word("nubs".into()),
            Prim::Integer(1),
            Prim::Word("open".into()),
            Prim::Integer(2),
            Prim::Real(0.0),
            Prim::Integer(i64::MAX),
            Prim::Real(1.0),
            Prim::Integer(1),
        ];
        crate::test_support::with_service_context(&[], |ctx| {
            let mut cur = Cur {
                prims: &prims,
                pos: 0,
                scale: 10.0,
                save_format: 23_200,
                failure: None,
                resource: None,
                ctx,
                used_legacy_cache_tail: false,
            };
            assert_eq!(
                bs_curve_block(&mut cur, BsKind::Model, &mut Vec::new()),
                None
            );
            assert_eq!(cur.failure, Some(TypeFailure::InvalidSplineCount));
        })
        .expect("fixture fits service profile");

        let text = asm_stream(
            "intcurve-curve $-1 -1 $-1 forward { exact_int_cur 23100 full nubs 1 open 2 0 9223372036854775807 1 1 1 2 3 4 5 6 0 null_surface null_surface nullbs nullbs I I 0 0 0 0 F 1 F 0 UNEXTENDED UNEXTENDED } I I #\n",
        );
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&text, &arena, &DecodePolicy::service())
            .expect("source fits input limit");
        assert!(matches!(
            super::parse(&ctx, &text),
            Err(StreamFailure::Malformed(error))
                if error.reason == "spline multiplicity or degree is invalid"
        ));
    }

    fn inch_stream(body: &str) -> Vec<u8> {
        let mut text = String::from("23200 0 2 2 \n");
        text.push_str("16 Autodesk Neutron 21 ASM 232.4.0.65535 OSX 9 Synthetic \n");
        text.push_str("25.4 1e-06 1.0e-10 \n");
        text.push_str(body);
        text.push_str("End-of-ASM-data \n");
        text.into_bytes()
    }

    fn bs2_poles(tokens: &[Token], ordinal: usize) -> Vec<f64> {
        let marker = tokens
            .iter()
            .enumerate()
            .filter(|(_, token)| matches!(token, Token::Ident(name) if name == "nubs"))
            .nth(ordinal)
            .map(|(pos, _)| pos)
            .expect("BS2 marker");
        tokens[marker + 8..marker + 12]
            .iter()
            .map(|token| match token {
                Token::Double(value) => *value,
                other => panic!("pole coordinate {other:?}"),
            })
            .collect()
    }

    #[test]
    fn plane_support_pcurve_lengths_take_the_stream_unit() {
        let stream = parse(&inch_stream(
            "intcurve-curve $-1 -1 $-1 forward { int_int_cur 23100 full nubs 1 open 2 0 1 1 1 \
             1 2 3 4 5 6 0 plane 0 0 0 0 0 1 1 0 0 reverse_v I I I I cone 0 0 0 0 0 1 1 0 0 1 \
             I I 0 1 1 forward I I I I nubs 1 open 2 0 1 1 1 1 2 3 4 nubs 1 open 2 0 1 1 1 1 2 \
             3 4 I I 0 0 0 0 } I I #\n",
        ))
        .expect("intersection curve");
        let tokens = &stream.records[0].tokens;
        let plane = bs2_poles(tokens, 1);
        let cone = bs2_poles(tokens, 2);
        for (converted, stored) in plane.iter().zip([1.0, 2.0, 3.0, 4.0]) {
            assert!(approx(*converted, stored * 2.54), "{plane:?}");
        }
        assert_eq!(cone, [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn face_bound_pcurve_on_a_plane_face_takes_the_stream_unit() {
        let pcurve = |u: f64| {
            format!(
                "pcurve $-1 -1 $-1 0 forward {{ exp_par_cur nubs 1 open 2 0 1 1 1 {u} 2 3 4 0 \
                 spline forward {{ ref 9 }} I I I I }} 0 0 #\n"
            )
        };
        let mut body = String::from(
            "face $-1 -1 $-1 $1 $2 $-1 $-1 $4 forward single #\n\
             face $-1 -1 $-1 $-1 $3 $-1 $-1 $5 forward single #\n\
             loop $-1 -1 $-1 $-1 $6 $0 #\n\
             loop $-1 -1 $-1 $-1 $7 $1 #\n\
             plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n\
             cone-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 1 I I 0 1 1 forward I I I I #\n\
             coedge $-1 -1 $-1 $6 $6 $-1 $-1 forward $2 0 $8 #\n\
             coedge $-1 -1 $-1 $7 $7 $-1 $-1 forward $3 0 $9 #\n",
        );
        body.push_str(&pcurve(1.0));
        body.push_str(&pcurve(1.0));
        let stream = parse(&inch_stream(&body)).expect("two faces");
        let plane = bs2_poles(&stream.records[8].tokens, 0);
        for (converted, stored) in plane.iter().zip([1.0, 2.0, 3.0, 4.0]) {
            assert!(approx(*converted, stored * 2.54), "{plane:?}");
        }
        assert_eq!(
            bs2_poles(&stream.records[9].tokens, 0),
            [1.0, 2.0, 3.0, 4.0]
        );
    }

    #[test]
    fn bogus_declared_counts_and_truncated_sat_frames_never_panic() {
        let huge_string = inch_stream("body $-1 -1 $-1 @999999999999 hi #\n");
        assert!(matches!(
            parse(&huge_string),
            Err(super::StreamError {
                format: super::StreamFormat::Text,
                ..
            })
        ));

        let huge_float_array = inch_stream(
            "intcurve $-1 -1 $-1 forward { exact_int_cur full nubs 1 open 2 0 1 1 1 \
             0 0 0 1 0 0 0 null_surface null_surface nullbs nullbs I I 999999999 0 0 0 \
             I I } I I #\n",
        );
        drop(parse(&huge_float_array));

        let huge_knots = inch_stream(
            "spline $-1 -1 $-1 forward { exact_spl_sur full nubs 3 3 open open none none \
             999999999 999999999 } I I I I #\n",
        );
        assert!(matches!(
            parse(&huge_knots),
            Err(super::StreamError {
                format: super::StreamFormat::Text,
                ..
            })
        ));

        let full = inch_stream("point $-1 -1 $-1 1 2 3 #\n");
        for len in 0..full.len() {
            drop(parse(&full[..len]));
            drop(super::parse_container(&full[..len]));
            let _ = super::has_text_magic(&full[..len]);
        }
    }
}
