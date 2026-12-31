// SPDX-License-Identifier: Apache-2.0
//! Framed Parasolid attribute-value records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::counted_values::{nonzero_references_end, BorrowedValues, CountedValues, ReferenceLane};
use super::unicode_value::{UnicodeLane, UnicodeValue};
use crate::pointer::read_at as read_xmt;
use crate::records::node_type::{
    AXIS_VALUES, CHAR_VALUES, DIRECTION_VALUES, INT_VALUES, POINT_VALUES, REAL_VALUES, TAG_VALUES,
    UNICODE_VALUES, VECTOR_VALUES,
};
use crate::records::{DataType, PrimaryRecords};
use crate::xmt::past_escape;
use crate::xmt::NonNullXmt;
use cadmpeg_core::decode::View;
use cadmpeg_core::printable::PrintableString;
use cadmpeg_core::CodecError;
use std::collections::{BTreeMap, BTreeSet};

/// A framed record with a checked family-specific value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueRecord<T> {
    /// Inflated-stream offset of the record tag.
    pub offset: usize,
    /// Framed record length.
    pub byte_len: usize,
    /// Stream-local record identity.
    pub xmt: NonNullXmt,
    /// Checked value of the record family.
    pub value: T,
}

/// Framed value records of every family, in source order per family.
#[derive(Default)]
pub struct EntityValueRecords<'a> {
    /// Type-82 integer value records.
    pub integers: Vec<ValueRecord<CountedValues<u32>>>,
    /// Type-83 real value records.
    pub doubles: Vec<ValueRecord<CountedValues<f64>>>,
    /// Type-84 character string value records.
    pub strings: Vec<ValueRecord<PrintableString<&'a str>>>,
    /// Type-84 character string value records carrying non-ASCII printable bytes.
    pub raw_strings: Vec<ValueRecord<Vec<u8>>>,
    /// Type-85 point value records.
    pub points: Vec<ValueRecord<CountedValues<[f64; 3]>>>,
    /// Type-86 vector value records.
    pub vectors: Vec<ValueRecord<CountedValues<[f64; 3]>>>,
    /// Type-87 axis value records.
    pub axes: Vec<ValueRecord<CountedValues<[[f64; 3]; 2]>>>,
    /// Type-88 tag value records; each value is an encoded node index.
    pub tags: Vec<ValueRecord<CountedValues<u32>>>,
    /// Type-89 direction value records.
    pub directions: Vec<ValueRecord<CountedValues<[f64; 3]>>>,
    /// Type-98 Unicode value records.
    pub unicode: Vec<ValueRecord<UnicodeValue>>,
}

#[cfg(test)]
pub(crate) fn entity_value_records(bytes: &[u8]) -> Result<EntityValueRecords<'_>, CodecError> {
    let mut records = EntityValueRecords::default();
    let mut offset = 0;
    while offset < bytes.len() {
        let Some(frame) = value_record_frame_at(bytes, offset) else {
            offset += 1;
            continue;
        };
        offset = frame.end;
        append_value_record(frame, &mut records)?;
    }
    Ok(records)
}

pub(crate) fn entity_value_records_at(
    bytes: &[u8],
    offsets: impl IntoIterator<Item = usize>,
) -> Result<EntityValueRecords<'_>, CodecError> {
    let mut records = EntityValueRecords::default();
    append_value_records_at(bytes, offsets, &mut records)?;
    Ok(records)
}

pub(crate) fn append_value_records_at<'a>(
    bytes: &'a [u8],
    offsets: impl IntoIterator<Item = usize>,
    records: &mut EntityValueRecords<'a>,
) -> Result<(), CodecError> {
    for offset in offsets {
        if let Some(frame) = value_record_frame_at(bytes, offset) {
            append_value_record(frame, records)?;
        }
    }
    Ok(())
}

/// Locate every framed record candidate that an owner reference names.
pub fn value_record_candidates(
    bytes: &[u8],
    references: &BTreeSet<u32>,
) -> BTreeMap<u32, Vec<usize>> {
    value_record_candidates_from(bytes, 0, references)
}

/// Locate every framed record candidate at or after `start` that an owner
/// reference names.
pub(crate) fn value_record_candidates_from(
    bytes: &[u8],
    start: usize,
    references: &BTreeSet<u32>,
) -> BTreeMap<u32, Vec<usize>> {
    let mut candidates = BTreeMap::<u32, Vec<usize>>::new();
    let mut offset = start;
    while offset < bytes.len() {
        let Some(next) = offset.checked_add(1) else {
            break;
        };
        let header = bytes
            .get(next)
            .filter(|tag| matches!(**tag, 0x52..=0x59 | 0x62))
            .and_then(|&tag| value_record_header_at(bytes, offset, tag));
        let Some(header) = header else {
            offset = next;
            continue;
        };
        if !references.contains(&u32::from(header.xmt)) {
            offset = next;
            continue;
        }
        let Some(frame) = value_record_frame_at(bytes, offset) else {
            offset = next;
            continue;
        };
        candidates
            .entry(u32::from(frame.xmt))
            .or_default()
            .push(offset);
        offset = frame.end;
    }
    candidates
}

struct ValueRecordHeader {
    count: usize,
    xmt: NonNullXmt,
    payload_offset: usize,
}

fn value_record_header_at(bytes: &[u8], offset: usize, tag: u8) -> Option<ValueRecordHeader> {
    let tag_end = offset.checked_add(2)?;
    (bytes.get(offset..tag_end) == Some(&[0, tag])).then_some(())?;
    let mut at = past_escape(bytes, tag_end)?;
    let count = cadmpeg_core::decode::index_from_u32(View::u32_be_at(bytes, at)?);
    (count != 0).then_some(())?;
    at = at.checked_add(4)?;
    let xmt = NonNullXmt::try_from(read_xmt(bytes, &mut at)?).ok()?;
    Some(ValueRecordHeader {
        count,
        xmt,
        payload_offset: at,
    })
}

/// The identity, the values and the end of the type-83 record of `N` values
/// at `offset`.
pub fn real_values_at<const N: usize>(
    bytes: &[u8],
    offset: usize,
) -> Option<(NonNullXmt, [f64; N], usize)> {
    let header = value_record_header_at(bytes, offset, 0x53)?;
    (header.count == N).then_some(())?;
    let mut at = header.payload_offset;
    let mut values = [0.0; N];
    for value in &mut values {
        *value = View::f64_be_at(bytes, at)?;
        at = at.checked_add(8)?;
    }
    Some((header.xmt, values, at))
}

enum ValuePayload<'a> {
    Integers(BorrowedValues<'a, u32>),
    Doubles(BorrowedValues<'a, f64>),
    String(PrintableString<&'a str>),
    RawString(&'a [u8]),
    Points(BorrowedValues<'a, [f64; 3]>),
    Vectors(BorrowedValues<'a, [f64; 3]>),
    Axes(BorrowedValues<'a, [[f64; 3]; 2]>),
    Tags(ReferenceLane<'a>),
    Directions(BorrowedValues<'a, [f64; 3]>),
    Unicode(UnicodeLane<'a>),
}
struct ValueRecordFrame<'a> {
    offset: usize,
    end: usize,
    xmt: NonNullXmt,
    payload: ValuePayload<'a>,
}
fn retained<T>(offset: usize, byte_len: usize, xmt: NonNullXmt, value: T) -> ValueRecord<T> {
    ValueRecord {
        offset,
        byte_len,
        xmt,
        value,
    }
}
fn value_record_frame_at(bytes: &[u8], offset: usize) -> Option<ValueRecordFrame<'_>> {
    let tag = *bytes.get(offset.checked_add(1)?)?;
    let header = value_record_header_at(bytes, offset, tag)?;
    let at = header.payload_offset;
    let end = if u16::from(tag) == TAG_VALUES {
        nonzero_references_end(bytes, at, header.count)?
    } else {
        at.checked_add(header.count.checked_mul(value_width(tag)?)?)?
    };
    let payload = value_payload(tag, bytes.get(at..end)?)?;
    if matches!(
        payload,
        ValuePayload::String(_) | ValuePayload::RawString(_)
    ) {
        (bytes.get(end) == Some(&0)).then_some(())?;
    }
    Some(ValueRecordFrame {
        offset,
        end,
        xmt: header.xmt,
        payload,
    })
}

pub(super) fn stored_value(bytes: &[u8], offset: usize) -> Option<(u8, &[u8])> {
    let tag = *bytes.get(offset.checked_add(1)?)?;
    let header = value_record_header_at(bytes, offset, tag)?;
    let end = value_record_frame_at(bytes, offset)?.end;
    Some((tag, bytes.get(header.payload_offset..end)?))
}

fn value_width(tag: u8) -> Option<usize> {
    match tag {
        0x52 => Some(4),
        0x53 => Some(8),
        0x54 => Some(1),
        0x55..=0x57 | 0x59 => Some(24),
        0x62 => Some(2),
        _ => None,
    }
}

fn value_payload(tag: u8, raw: &[u8]) -> Option<ValuePayload<'_>> {
    match tag {
        0x52 => BorrowedValues::new(raw).map(ValuePayload::Integers),
        0x53 => BorrowedValues::new(raw).map(ValuePayload::Doubles),
        0x54 => std::str::from_utf8(raw)
            .ok()
            .and_then(|text| PrintableString::new(text).ok())
            .map(ValuePayload::String)
            .or_else(|| {
                (!raw.is_empty() && raw.iter().all(|byte| *byte >= 0x20 && *byte != 0x7f))
                    .then_some(ValuePayload::RawString(raw))
            }),
        0x55 => BorrowedValues::new(raw).map(ValuePayload::Points),
        0x56 => BorrowedValues::new(raw).map(ValuePayload::Vectors),
        0x57 => BorrowedValues::new(raw).map(ValuePayload::Axes),
        0x58 => ReferenceLane::new(raw).map(ValuePayload::Tags),
        0x59 => BorrowedValues::new(raw).map(ValuePayload::Directions),
        0x62 => UnicodeLane::new(raw).map(ValuePayload::Unicode),
        _ => None,
    }
}

pub(crate) fn entity_value_records_of_nodes<'a>(
    bytes: &'a [u8],
    primary: &PrimaryRecords<'_>,
    starts: &BTreeSet<usize>,
) -> Result<EntityValueRecords<'a>, CodecError> {
    let mut records = EntityValueRecords::default();
    for node in primary.nodes() {
        let range = node.range();
        if !starts.contains(&range.start) {
            continue;
        }
        let frame = (|| {
            let tag = u8::try_from(node.kind()).ok()?;
            let values = node.variable_range("values", value_data_type(node.kind())?)?;
            let payload = value_payload(tag, bytes.get(values)?)?;
            Some(ValueRecordFrame {
                offset: range.start,
                end: range.end,
                xmt: NonNullXmt::try_from(node.index()).ok()?,
                payload,
            })
        })();
        if let Some(frame) = frame {
            append_value_record(frame, &mut records)?;
        }
    }
    Ok(records)
}

fn value_data_type(kind: u16) -> Option<DataType> {
    match kind {
        INT_VALUES => Some(DataType::Integer),
        REAL_VALUES => Some(DataType::Real),
        CHAR_VALUES => Some(DataType::Char),
        POINT_VALUES | VECTOR_VALUES | AXIS_VALUES | DIRECTION_VALUES => Some(DataType::Vector),
        TAG_VALUES => Some(DataType::Tag),
        UNICODE_VALUES => Some(DataType::Word),
        _ => None,
    }
}

fn append_value_record<'a>(
    frame: ValueRecordFrame<'a>,
    records: &mut EntityValueRecords<'a>,
) -> Result<(), CodecError> {
    let (offset, end, xmt) = (frame.offset, frame.end, frame.xmt);
    let byte_len = end
        .checked_sub(offset)
        .ok_or_else(|| CodecError::malformed("value record length underflows"))?;
    match frame.payload {
        ValuePayload::Integers(value) => {
            records
                .integers
                .push(retained(offset, byte_len, xmt, value.materialize()?));
        }
        ValuePayload::Doubles(value) => {
            records
                .doubles
                .push(retained(offset, byte_len, xmt, value.materialize()?));
        }
        ValuePayload::String(value) => {
            records.strings.push(retained(offset, byte_len, xmt, value));
        }
        ValuePayload::RawString(value) => {
            records
                .raw_strings
                .push(retained(offset, byte_len, xmt, value.to_vec()));
        }
        ValuePayload::Points(value) => {
            records
                .points
                .push(retained(offset, byte_len, xmt, value.materialize()?));
        }
        ValuePayload::Vectors(value) => {
            records
                .vectors
                .push(retained(offset, byte_len, xmt, value.materialize()?));
        }
        ValuePayload::Axes(value) => {
            records
                .axes
                .push(retained(offset, byte_len, xmt, value.materialize()?));
        }
        ValuePayload::Tags(value) => {
            records
                .tags
                .push(retained(offset, byte_len, xmt, value.materialize()?));
        }
        ValuePayload::Directions(value) => {
            records
                .directions
                .push(retained(offset, byte_len, xmt, value.materialize()?));
        }
        ValuePayload::Unicode(value) => {
            records
                .unicode
                .push(retained(offset, byte_len, xmt, value.materialize()?));
        }
    }
    Ok(())
}

#[cfg(test)]
fn entity_54_string_record_at(
    bytes: &[u8],
    offset: usize,
) -> Option<ValueRecord<PrintableString<&str>>> {
    let frame = value_record_frame_at(bytes, offset)?;
    let ValuePayload::String(value) = frame.payload else {
        return None;
    };
    Some(retained(
        frame.offset,
        frame.end.checked_sub(frame.offset)?,
        frame.xmt,
        value,
    ))
}

#[cfg(test)]
mod tests;
