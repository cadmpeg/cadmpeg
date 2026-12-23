// SPDX-License-Identifier: Apache-2.0
//! Early forms of the geometry container stream, rewritten as `e5 0d`
//! records.
//!
//! The early stream states its byte order in the first byte. Its records store
//! the payload fields of the `e5 0d` record of the same class. A wide record
//! stores a `u32` where the `e5 0d` payload stores a reference token.

use cadmpeg_core::decode::View;

use super::conics::MAX_FUNCTION_DEPTH;
use super::limit_program::CurveLimits;
use super::records::read_nurbs_axis;
use crate::layout::{early_geometry_header as stream_header, early_geometry_record as wide_record};

/// Text prefixes of the stream header.
const HEADER_TEXTS: [&[u8]; 3] = [b"CGA-", b"CGM-", b"CXR"];
/// Record kinds of the wide form and the `e5 0d` kind of each.
const WIDE_KINDS: [(u8, u8); 3] = [(0x00, 0x03), (0x80, 0x13), (0x81, 0x53)];
/// Records that a walk holds before it selects the stream.
const MIN_RECORDS: usize = 10;
const E5_MARK: [u8; 2] = [0xe5, 0x0d];
/// Constant that follows the class of a wide record.
const WIDE_MARK: u16 = 0x00b3;
/// Identity of the first record of the model.
const FIRST_IDENTITY: u32 = 1;
/// First scalar of the stream trailer.
const MODEL_TOLERANCE: f64 = 0.001;
/// Bytes that a header test reads: the fixed fields and the longest text
/// prefix.
pub(crate) const HEAD: usize = stream_header::LEN + HEADER_TEXTS[0].len();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ByteOrder {
    Little,
    Big,
}

/// How a payload stores a record reference or a member count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Integers {
    Wide,
    Token,
}

/// The records of an early stream in the `e5 0d` form.
#[derive(Debug)]
pub(crate) struct EarlyRecords {
    pub(crate) bytes: Vec<u8>,
    /// The offset of each record in `bytes` and in the source stream.
    starts: Vec<(usize, usize)>,
    /// Records whose payload has no known field layout.
    pub(crate) unread: usize,
    /// Bytes between the last readable record and the end of the stream, when
    /// they are not the stream trailer.
    pub(crate) unread_tail: usize,
}

/// The leading fields of the stream.
struct Header {
    order: ByteOrder,
    /// The offset after the header text.
    text_end: usize,
    /// The stream length that the header states.
    end: usize,
}

struct SourceRecord<'a> {
    at: usize,
    identity: u32,
    class: u16,
    kind: u8,
    payload: &'a [u8],
    end: usize,
}

impl EarlyRecords {
    /// The source offset of the record that holds the byte at `position`.
    pub(crate) fn source_offset(&self, position: usize) -> Option<usize> {
        let index = self
            .starts
            .partition_point(|(start, _)| *start <= position)
            .checked_sub(1)?;
        (position < self.bytes.len())
            .then(|| self.starts.get(index).map(|(_, source)| *source))
            .flatten()
    }
}

/// Whether a stream of `length` bytes that starts with `head` has the header
/// of an early geometry stream. `head` holds [`HEAD`] bytes, or the complete
/// stream when that is shorter.
pub(crate) fn has_header(head: &[u8], length: usize) -> bool {
    header(head, length).is_some()
}

/// Reads the records of an early geometry stream.
pub(crate) fn read(stream: &[u8]) -> Option<EarlyRecords> {
    let Header {
        order,
        text_end,
        end,
    } = header(stream, stream.len())?;
    let stream = stream.get(..end)?;
    let (integers, records) = [Integers::Wide, Integers::Token]
        .into_iter()
        .find_map(|integers| Some((integers, walk(stream, text_end, order, integers)?)))?;
    let walked = records.last()?.end;
    let tail = View::over_retained(stream.get(walked..)?);
    let mut read = EarlyRecords {
        bytes: Vec::new(),
        starts: Vec::new(),
        unread: 0,
        unread_tail: match trailer(tail, order, integers) {
            Some(()) => 0,
            None => end - walked,
        },
    };
    for record in records {
        let Some(payload) = canonical_payload(record.class, record.payload, order, integers) else {
            read.unread += 1;
            continue;
        };
        let Ok(size) = u16::try_from(payload.len()) else {
            read.unread += 1;
            continue;
        };
        read.starts.push((read.bytes.len(), record.at));
        read.bytes.extend_from_slice(&E5_MARK);
        read.bytes.push(record.kind);
        read.bytes.extend_from_slice(&record.class.to_le_bytes());
        read.bytes.extend_from_slice(&size.to_le_bytes());
        read.bytes.extend_from_slice(&[0, 0]);
        read.bytes.extend_from_slice(&record.identity.to_le_bytes());
        read.bytes.extend_from_slice(&payload);
    }
    Some(read)
}

fn header(head: &[u8], stream_length: usize) -> Option<Header> {
    let order = match head.first()? {
        0 => ByteOrder::Big,
        1 => ByteOrder::Little,
        _ => return None,
    };
    let word = |at| match order {
        ByteOrder::Little => View::u32_le_at(head, at),
        ByteOrder::Big => View::u32_be_at(head, at),
    };
    let end = usize::try_from(word(stream_header::BYTE_LENGTH)?)
        .ok()?
        .checked_add(stream_header::TEXT_LENGTH)?;
    let text_length = usize::try_from(word(stream_header::TEXT_LENGTH)?).ok()?;
    let text_end = stream_header::LEN.checked_add(text_length)?;
    let text = head.get(stream_header::LEN..text_end.min(head.len()))?;
    (end <= stream_length
        && text_end <= end
        && HEADER_TEXTS.iter().any(|prefix| text.starts_with(prefix)))
    .then_some(Header {
        order,
        text_end,
        end,
    })
}

/// Reads the start of the stream trailer: a counted list of identities, the
/// last identity of the model, one `f32`, and the model tolerance.
fn trailer(mut view: View<'_>, order: ByteOrder, integers: Integers) -> Option<()> {
    let integer = |view: &mut View<'_>| match integers {
        Integers::Wide => word(view, order),
        Integers::Token => reference(view),
    };
    for _ in 0..integer(&mut view)? {
        integer(&mut view)?;
    }
    integer(&mut view)?;
    word(&mut view, order)?;
    (scalar(&mut view, order)? == MODEL_TOLERANCE).then_some(())
}

/// The records from the first one that has identity 1 and starts a walk.
fn walk(
    stream: &[u8],
    from: usize,
    order: ByteOrder,
    integers: Integers,
) -> Option<Vec<SourceRecord<'_>>> {
    let frame = |at| match integers {
        Integers::Wide => wide_frame(stream, at, order),
        Integers::Token => token_frame(stream, at, order),
    };
    let mut at = from;
    while at < stream.len() {
        let Some(first) = frame(at).filter(|record| record.identity == FIRST_IDENTITY) else {
            at += 1;
            continue;
        };
        let mut end = first.end;
        let mut records = vec![first];
        while let Some(record) = frame(end) {
            end = record.end;
            records.push(record);
        }
        if records.len() >= MIN_RECORDS {
            return Some(records);
        }
        at += 1;
    }
    None
}

fn wide_frame(stream: &[u8], at: usize, order: ByteOrder) -> Option<SourceRecord<'_>> {
    let head = stream.get(at..at.checked_add(wide_record::LEN)?)?;
    let mut view = View::over_retained(head);
    let identity = word(&mut view, order)?;
    let class = half(&mut view, order)?;
    let mark = half(&mut view, order)?;
    let zero = word(&mut view, order)?;
    let size = usize::try_from(word(&mut view, order)?).ok()?;
    let second_zero = word(&mut view, order)?;
    let stored_kind = view.u8()?;
    if mark != WIDE_MARK || zero != 0 || second_zero != 0 {
        return None;
    }
    let (_, kind) = WIDE_KINDS
        .into_iter()
        .find(|(stored, _)| *stored == stored_kind)?;
    let start = at.checked_add(wide_record::LEN)?;
    let end = start.checked_add(size)?;
    Some(SourceRecord {
        at,
        identity,
        class,
        kind,
        payload: stream.get(start..end)?,
        end,
    })
}

/// An `e5 0d` frame. The big-endian frame stores its size in the second half
/// of the size field.
fn token_frame(stream: &[u8], at: usize, order: ByteOrder) -> Option<SourceRecord<'_>> {
    use crate::layout::e5_record_frame as frame;
    let start = at.checked_add(frame::LEN)?;
    let head = stream.get(at..start)?;
    if !head.starts_with(&E5_MARK) {
        return None;
    }
    let mut view = View::over_retained(head);
    view.seek(E5_MARK.len())?;
    let kind = view.u8()?;
    let class = half(&mut view, order)?;
    let size = usize::try_from(word(&mut view, order)?).ok()?;
    let identity = word(&mut view, order)?;
    let end = start.checked_add(size)?;
    Some(SourceRecord {
        at,
        identity,
        class,
        kind,
        payload: stream.get(start..end)?,
        end,
    })
}

fn word(view: &mut View<'_>, order: ByteOrder) -> Option<u32> {
    match order {
        ByteOrder::Little => view.u32_le(),
        ByteOrder::Big => view.u32_be(),
    }
}

fn half(view: &mut View<'_>, order: ByteOrder) -> Option<u16> {
    match order {
        ByteOrder::Little => view.u16_le(),
        ByteOrder::Big => view.u16_be(),
    }
}

fn scalar(view: &mut View<'_>, order: ByteOrder) -> Option<f64> {
    match order {
        ByteOrder::Little => view.f64_le(),
        ByteOrder::Big => view.f64_be(),
    }
}

/// A reference token. Its value bytes are little-endian in each stream.
fn reference(view: &mut View<'_>) -> Option<u32> {
    let lead = view.u8()?;
    if lead >= 0x80 {
        return Some(u32::from(lead - 0x80));
    }
    if !matches!(lead, 0x08 | 0x10 | 0x18 | 0x20 | 0x28 | 0x30 | 0x38) {
        return None;
    }
    let mut value = 0;
    for (flag, shift) in [(0x08, 0), (0x10, 8), (0x20, 16)] {
        if lead & flag != 0 {
            value |= u32::from(view.u8()?) << shift;
        }
    }
    Some(value)
}

/// Copies the fields of one payload to the little-endian token form.
struct Fields<'a> {
    view: View<'a>,
    order: ByteOrder,
    integers: Integers,
    out: Vec<u8>,
}

fn canonical_payload(
    class: u16,
    payload: &[u8],
    order: ByteOrder,
    integers: Integers,
) -> Option<Vec<u8>> {
    [LinearFunction::ThreeScalars, LinearFunction::TwoScalars]
        .into_iter()
        .find_map(|linear| {
            let mut fields = Fields {
                view: View::over_retained(payload),
                order,
                integers,
                out: Vec::new(),
            };
            fields.payload(class, linear)?;
            Some(fields.out)
        })
}

/// Scalars of a linear chart function. The two-scalar form omits the zero.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LinearFunction {
    ThreeScalars,
    TwoScalars,
}

impl Fields<'_> {
    fn payload(&mut self, class: u16, linear: LinearFunction) -> Option<()> {
        match class {
            0x0a | 0x64 | 0x65 | 0xc8..=0xcc => {
                self.token()?;
                self.scalars_to_end()?;
            }
            0x0c | 0x96 => {
                self.references()?;
                self.scalars_to_end()?;
            }
            0x0d => {
                self.references()?;
                self.token()?;
            }
            0x0e => {
                self.references()?;
                for _ in 0..self.word()? {
                    self.scalar()?;
                    self.word()?;
                }
            }
            0x97 => {
                self.references()?;
                self.scalars(2)?;
                self.words(2)?;
                self.scalars_to_end()?;
            }
            0x9b => {
                self.references()?;
                self.scalars(4)?;
                self.function(linear, MAX_FUNCTION_DEPTH)?;
                self.function(linear, MAX_FUNCTION_DEPTH)?;
            }
            0xa0 => {
                self.references()?;
                self.words(3)?;
                let sites = self.word()?;
                self.word()?;
                self.scalars(sites)?;
                self.words(sites)?;
                self.half()?;
                self.half()?;
                self.scalars(sites.checked_mul(4)?)?;
                self.half()?;
                self.scalars_to_end()?;
            }
            0xbf..=0xc1 => self.edge_support()?,
            0xf1 => {
                self.references()?;
                for _ in 0..2 {
                    self.half()?;
                    self.half()?;
                    self.scalar()?;
                }
                self.half()?;
                self.half()?;
            }
            0x1f4 => {
                self.references()?;
                self.word()?;
                self.byte()?;
                self.scalars_to_end()?;
            }
            0x1f6 | 0x208 | 0x209 => {
                self.references()?;
                self.token()?;
                while !self.view.is_empty() {
                    self.half()?;
                }
            }
            0x1fe => {
                self.references()?;
                if !self.view.is_empty() {
                    self.token()?;
                }
            }
            0x1ff => {
                self.references()?;
                self.half()?;
                if !self.view.is_empty() {
                    self.token()?;
                }
            }
            0x200 => {
                self.references()?;
                self.half()?;
                self.byte()?;
            }
            0x201 => {
                self.references()?;
            }
            0x20c => {
                self.references()?;
                self.half()?;
            }
            0x20d => {
                self.references()?;
                self.word()?;
                self.half()?;
            }
            0xd3 => {
                self.references()?;
                self.scalars(16)?;
                self.words(2)?;
                self.scalars(4)?;
                self.word()?;
                if self.view.is_empty() {
                    self.out.extend_from_slice(&[0; 8]);
                } else {
                    self.scalar()?;
                }
            }
            // The remaining fields of these classes have the same bytes in the
            // little-endian forms.
            0x69 | 0x78 | 0xe7 if self.order == ByteOrder::Little => {
                self.token()?;
            }
            0xaa if self.order == ByteOrder::Little => {
                self.references()?;
                let rest = self.view.take(self.view.remaining())?;
                self.out.extend_from_slice(rest);
                if omits_extrapolation_control(rest) == Some(true) {
                    self.out.push(0);
                }
            }
            0xd2 if self.order == ByteOrder::Little => self.references()?,
            _ => return None,
        }
        match self.order {
            ByteOrder::Little => {
                let rest = self.view.take(self.view.remaining())?;
                self.out.extend_from_slice(rest);
                Some(())
            }
            ByteOrder::Big => self.view.is_empty().then_some(()),
        }
    }

    /// The facets, the program header, and the first correspondence program of
    /// an edge support.
    fn edge_support(&mut self) -> Option<()> {
        let facets = self.references_counted()?;
        self.word()?;
        let mode = self.half()?;
        self.scalars(3)?;
        if facets > 1 {
            self.scalars(2)?;
            match mode {
                2 => self.scalars(2)?,
                3 => self.scalars(4)?,
                5 => {
                    let samples = self.word()?;
                    self.scalars(samples.checked_mul(2)?.checked_add(2)?)?;
                }
                _ => {}
            }
            self.scalar()?;
        }
        self.word()?;
        Some(())
    }

    fn function(&mut self, linear: LinearFunction, depth: usize) -> Option<()> {
        let depth = depth.checked_sub(1)?;
        match self.half()? {
            1 => {
                self.word()?;
                match linear {
                    LinearFunction::ThreeScalars => self.scalars(3),
                    LinearFunction::TwoScalars => {
                        self.scalars(2)?;
                        self.out.extend_from_slice(&[0; 8]);
                        Some(())
                    }
                }
            }
            2 => self.scalars(4),
            3 => {
                self.function(linear, depth)?;
                self.function(linear, depth)
            }
            4 => {
                self.word()?;
                self.scalars(3)?;
                self.function(linear, depth)?;
                self.function(linear, depth)
            }
            7 => self.scalars(5),
            _ => None,
        }
    }

    fn references(&mut self) -> Option<()> {
        self.references_counted().map(|_| ())
    }

    fn references_counted(&mut self) -> Option<u32> {
        let count = self.token()?;
        for _ in 0..count {
            self.token()?;
        }
        Some(count)
    }

    fn token(&mut self) -> Option<u32> {
        let value = match self.integers {
            Integers::Wide => word(&mut self.view, self.order)?,
            Integers::Token => reference(&mut self.view)?,
        };
        push_token(&mut self.out, value)?;
        Some(value)
    }

    fn word(&mut self) -> Option<u32> {
        let value = word(&mut self.view, self.order)?;
        self.out.extend_from_slice(&value.to_le_bytes());
        Some(value)
    }

    fn words(&mut self, count: u32) -> Option<()> {
        for _ in 0..count {
            self.word()?;
        }
        Some(())
    }

    fn half(&mut self) -> Option<u16> {
        let value = half(&mut self.view, self.order)?;
        self.out.extend_from_slice(&value.to_le_bytes());
        Some(value)
    }

    fn byte(&mut self) -> Option<()> {
        let value = self.view.u8()?;
        self.out.push(value);
        Some(())
    }

    fn scalar(&mut self) -> Option<()> {
        let value = scalar(&mut self.view, self.order)?;
        self.out.extend_from_slice(&value.to_le_bytes());
        Some(())
    }

    fn scalars(&mut self, count: u32) -> Option<()> {
        for _ in 0..count {
            self.scalar()?;
        }
        Some(())
    }

    fn scalars_to_end(&mut self) -> Option<()> {
        while self.view.remaining() >= 8 {
            self.scalar()?;
        }
        Some(())
    }
}

/// Whether the limit program of a NURBS pcurve ends before its last byte.
/// `body` starts after the surface reference.
fn omits_extrapolation_control(body: &[u8]) -> Option<bool> {
    let mut view = View::over_retained(body);
    let lanes = match view.u16_le()? {
        0 => 2,
        1 => 3,
        _ => return None,
    };
    let axis = read_nurbs_axis(&mut view)?;
    let controls = axis
        .multiplicities
        .iter()
        .try_fold(0u32, |total, multiplicity| total.checked_add(*multiplicity))?
        .checked_sub(axis.degree.checked_add(1)?)?;
    let scalars = usize::try_from(controls).ok()?.checked_mul(lanes)?;
    view.take(scalars.checked_mul(8)?)?;
    Some(view.remaining().checked_add(1)? == CurveLimits::LEN)
}

/// Appends the shortest reference token of `value`.
fn push_token(out: &mut Vec<u8>, value: u32) -> Option<()> {
    if let Ok(small) = u8::try_from(value) {
        if small < 0x80 {
            out.push(0x80 + small);
            return Some(());
        }
    }
    let [low, middle, high, top] = value.to_le_bytes();
    if top != 0 {
        return None;
    }
    let mut lead = 0;
    for (byte, flag) in [(low, 0x08), (middle, 0x10), (high, 0x20)] {
        if byte != 0 {
            lead |= flag;
        }
    }
    out.push(lead);
    out.extend([low, middle, high].into_iter().filter(|byte| *byte != 0));
    Some(())
}

#[cfg(test)]
mod tests;
