// SPDX-License-Identifier: Apache-2.0
//! IGES Compressed ASCII expansion into the fixed-card parser's input model.
//!
//! The Compressed ASCII representation shares the Start, Global, and Terminate
//! records with Fixed ASCII. Its Data records carry inherited Directory Entry
//! fields followed by variable-length Parameter Data lines. Expansion derives
//! the four redundant Directory Entry fields and the fixed-card sequence
//! fields, then delegates all semantic work to the existing parser.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::card::write::{CardWriter, CARD_DATA_WIDTH, PARAMETER_DATA_WIDTH};
use crate::card::CARD_WIDTH;
use crate::directory::{
    entry_fields, integer_field, render_field, DirectoryFieldSlot, MAX_POINTER_SEQUENCE,
};
use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, Part};
use std::num::NonZeroUsize;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompressedField {
    Shared(DirectoryFieldSlot),
    ParameterLineCount,
}

const PARAMETER_LINE_COUNT_SLOT: usize = 10;
const FIELDS: [(CompressedField, usize); 16] = [
    (CompressedField::Shared(DirectoryFieldSlot::EntityType), 1),
    (CompressedField::Shared(DirectoryFieldSlot::Structure), 3),
    (CompressedField::Shared(DirectoryFieldSlot::LineFont), 4),
    (CompressedField::Shared(DirectoryFieldSlot::Level), 5),
    (CompressedField::Shared(DirectoryFieldSlot::View), 6),
    (CompressedField::Shared(DirectoryFieldSlot::Transform), 7),
    (CompressedField::Shared(DirectoryFieldSlot::LabelDisplay), 8),
    (CompressedField::Shared(DirectoryFieldSlot::Status), 9),
    (CompressedField::Shared(DirectoryFieldSlot::LineWeight), 12),
    (CompressedField::Shared(DirectoryFieldSlot::Color), 13),
    (CompressedField::ParameterLineCount, 14),
    (CompressedField::Shared(DirectoryFieldSlot::Form), 15),
    (
        CompressedField::Shared(DirectoryFieldSlot::ReservedFirst),
        16,
    ),
    (
        CompressedField::Shared(DirectoryFieldSlot::ReservedSecond),
        17,
    ),
    (CompressedField::Shared(DirectoryFieldSlot::Label), 18),
    (CompressedField::Shared(DirectoryFieldSlot::Subscript), 19),
];

const _: () = {
    let mut index = 0_usize;
    while index < FIELDS.len() {
        assert!(FIELDS[index].0.slot() == index);
        match index.checked_add(1) {
            Some(next) => index = next,
            None => break,
        }
    }
};

impl CompressedField {
    const fn slot(self) -> usize {
        match self {
            Self::ParameterLineCount => PARAMETER_LINE_COUNT_SLOT,
            Self::Shared(field) => {
                let slot = field.slot();
                if slot < PARAMETER_LINE_COUNT_SLOT {
                    slot
                } else {
                    match slot.checked_add(1) {
                        Some(next) => next,
                        None => slot,
                    }
                }
            }
        }
    }

    const fn number(self) -> usize {
        FIELDS[self.slot()].1
    }
}

#[derive(Debug, Clone)]
struct DirectoryFields([Rc<Vec<u8>>; 16]);

impl DirectoryFields {
    fn get(&self, field: CompressedField) -> &[u8] {
        self.0[field.slot()].as_slice()
    }
}

#[derive(Debug, Clone)]
struct DataEntity {
    sequence: u32,
    fields: DirectoryFields,
    parameter_lines: Vec<Vec<u8>>,
}

#[derive(Debug)]
struct ParsedDirectoryRecord {
    sequence: u32,
    specs: [Option<Rc<Vec<u8>>>; 16],
    next: usize,
}

#[derive(Debug, Clone, Copy)]
enum ParameterLexState {
    FieldStart { digits: Option<usize> },
    InField,
    Hollerith { remaining: NonZeroUsize },
}

impl Default for ParameterLexState {
    fn default() -> Self {
        Self::FieldStart { digits: None }
    }
}

fn malformed(message: impl Into<String>) -> CodecError {
    crate::error::malformed(format!("IGES Compressed ASCII: {}", message.into()))
}

fn split_lines(source: &[u8]) -> Result<Vec<&[u8]>, CodecError> {
    if source.is_empty() {
        return Err(malformed("source is empty"));
    }
    let mut lines = Vec::new();
    let mut rest = source;
    while let Some((payload, _, next)) = crate::card::next_line(rest) {
        lines.push(payload);
        rest = next;
    }
    Ok(lines)
}

fn compressed_delimiters(cards: &[&[u8]]) -> Result<(u8, u8), CodecError> {
    if cards.iter().any(|card| card.len() != CARD_WIDTH) {
        return Err(malformed("Start and Global records must be 80 columns"));
    }
    let mut bytes = cards
        .iter()
        .flat_map(|card| card[..CARD_DATA_WIDTH].iter().copied());
    let parameter = delimiter_field(&mut bytes, b',', b',')?;
    let record = delimiter_field(&mut bytes, parameter, b';')?;
    if record == b'@' {
        return Err(malformed(
            "record delimiter conflicts with the Directory field-specifier marker",
        ));
    }
    if parameter == record {
        return Err(malformed("parameter and record delimiters are equal"));
    }
    Ok((parameter, record))
}

fn delimiter_field(
    bytes: &mut impl Iterator<Item = u8>,
    separator: u8,
    default: u8,
) -> Result<u8, CodecError> {
    let next = |bytes: &mut dyn Iterator<Item = u8>| -> Result<u8, CodecError> {
        loop {
            let byte = bytes
                .next()
                .ok_or_else(|| malformed("Global delimiter declaration is truncated"))?;
            if byte != b' ' {
                return Ok(byte);
            }
        }
    };
    let mut byte = next(bytes)?;
    if byte == separator {
        return Ok(default);
    }
    let mut count = 0_u64;
    let mut digits = false;
    while byte.is_ascii_digit() {
        digits = true;
        count = byte
            .checked_sub(b'0')
            .and_then(|digit| count.checked_mul(10)?.checked_add(u64::from(digit)))
            .ok_or_else(|| malformed("Global delimiter Hollerith count overflows"))?;
        byte = next(bytes)?;
    }
    if !digits || !matches!(byte, b'H' | b'h') || count != 1 {
        return Err(malformed(
            "Global delimiter is not a one-byte Hollerith field",
        ));
    }

    let value = bytes
        .next()
        .ok_or_else(|| malformed("Global delimiter payload is truncated"))?;
    let terminator = next(bytes)?;
    // The first declaration terminates itself. The second uses the first.
    let expected = if default == b',' { value } else { separator };
    if terminator != expected {
        return Err(malformed(
            "Global delimiter field has an invalid terminator",
        ));
    }
    Ok(value)
}

fn parse_sequence(bytes: &[u8], start: usize, label: &str) -> Result<(u32, usize), CodecError> {
    let mut end = start;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end = end
            .checked_add(1)
            .ok_or_else(|| malformed(format!("{label} sequence offset overflows")))?;
    }
    if end == start {
        return Err(malformed(format!(
            "{label} has no unsigned sequence number"
        )));
    }
    let value = std::str::from_utf8(&bytes[start..end])
        .map_err(|_| malformed(format!("{label} sequence is not ASCII")))?
        .parse::<u32>()
        .map_err(|_| malformed(format!("{label} sequence is out of range")))?;
    if value == 0 || value > MAX_POINTER_SEQUENCE {
        return Err(malformed(format!(
            "{label} sequence is outside the seven-digit range"
        )));
    }
    Ok((value, end))
}

fn parse_field_specs(bytes: &[u8]) -> Result<[Option<Rc<Vec<u8>>>; 16], CodecError> {
    let mut specs = std::array::from_fn(|_| None);
    let mut cursor = 0_usize;
    while cursor < bytes.len() {
        if bytes[cursor] != b'@' {
            return Err(malformed(
                "Directory field continuation does not begin with @",
            ));
        }
        cursor = cursor
            .checked_add(1)
            .ok_or_else(|| malformed("Directory field cursor overflows"))?;
        let field_start = cursor;
        while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
            cursor = cursor
                .checked_add(1)
                .ok_or_else(|| malformed("Directory field cursor overflows"))?;
        }
        if field_start == cursor || bytes.get(cursor) != Some(&b'_') {
            return Err(malformed("Directory field specifier lacks an underscore"));
        }
        let field = std::str::from_utf8(&bytes[field_start..cursor])
            .map_err(|_| malformed("Directory field number is not ASCII"))?
            .parse::<usize>()
            .map_err(|_| malformed("Directory field number is out of range"))?;
        let compressed_field = FIELDS
            .iter()
            .find_map(|(candidate, number)| (*number == field).then_some(*candidate))
            .ok_or_else(|| {
                if matches!(field, 2 | 10 | 11 | 20) {
                    malformed(format!(
                        "Directory field {field} is redundant in Compressed ASCII"
                    ))
                } else {
                    malformed(format!(
                        "Directory field number {field} is outside 1 through 20"
                    ))
                }
            })?;
        if specs[compressed_field.slot()].is_some() {
            return Err(malformed(format!(
                "Directory field {field} is specified more than once"
            )));
        }
        cursor = cursor
            .checked_add(1)
            .ok_or_else(|| malformed("Directory field cursor overflows"))?;
        let value_start = cursor;
        while bytes.get(cursor).is_some_and(|byte| *byte != b'@') {
            cursor = cursor
                .checked_add(1)
                .ok_or_else(|| malformed("Directory field cursor overflows"))?;
        }
        let value = &bytes[value_start..cursor];
        if value
            .iter()
            .any(|byte| !byte.is_ascii() || byte.is_ascii_control())
        {
            return Err(malformed(format!(
                "Directory field {field} contains a non-printable byte"
            )));
        }
        specs[compressed_field.slot()] = Some(Rc::new(value.to_vec()));
    }
    Ok(specs)
}

fn parse_directory_record(
    lines: &[&[u8]],
    start: usize,
    record_delimiter: u8,
) -> Result<ParsedDirectoryRecord, CodecError> {
    let first = lines
        .get(start)
        .ok_or_else(|| malformed("Data section ends before a Directory record"))?;
    if first.is_empty() || first[0] != b'D' {
        return Err(malformed("Data record does not begin with D"));
    }
    if first.len() > CARD_DATA_WIDTH {
        return Err(malformed("Directory field line exceeds 72 columns"));
    }
    let (sequence, cursor) = parse_sequence(first, 1, "Data record")?;
    let mut line_index = start;
    let delimiter_offset = loop {
        let line = if line_index == start {
            &first[cursor..]
        } else {
            lines[line_index]
        };
        if let Some(delimiter) = line.iter().position(|byte| *byte == record_delimiter) {
            let after_delimiter = delimiter
                .checked_add(1)
                .ok_or_else(|| malformed("Directory field delimiter offset overflows"))?;
            if line[after_delimiter..].iter().any(|byte| *byte != b' ') {
                return Err(malformed(
                    "Directory field record has data after its record delimiter",
                ));
            }
            break delimiter;
        }
        line_index = line_index
            .checked_add(1)
            .ok_or_else(|| malformed("Directory field line index overflows"))?;
        let continuation = lines
            .get(line_index)
            .ok_or_else(|| malformed("Directory field record has no record delimiter"))?;
        if continuation.len() > CARD_DATA_WIDTH {
            return Err(malformed("Directory field line exceeds 72 columns"));
        }
        if continuation.first() != Some(&b'@') {
            return Err(malformed(
                "Directory field continuation does not begin with @",
            ));
        }
    };
    let mut spec_bytes = Vec::new();
    if line_index == start {
        let end = cursor
            .checked_add(delimiter_offset)
            .ok_or_else(|| malformed("Directory field record offset overflows"))?;
        spec_bytes.extend_from_slice(&first[cursor..end]);
    } else {
        spec_bytes.extend_from_slice(&first[cursor..]);
        let skip_to = start
            .checked_add(1)
            .ok_or_else(|| malformed("Directory field start offset overflows"))?;
        for continuation in lines.iter().take(line_index).skip(skip_to) {
            spec_bytes.extend_from_slice(continuation);
        }
        spec_bytes.extend_from_slice(&lines[line_index][..delimiter_offset]);
    }
    Ok(ParsedDirectoryRecord {
        sequence,
        specs: parse_field_specs(&spec_bytes)?,
        next: line_index
            .checked_add(1)
            .ok_or_else(|| malformed("Directory field next line overflows"))?,
    })
}

fn apply_field_specs(
    previous: Option<&DirectoryFields>,
    specs: [Option<Rc<Vec<u8>>>; 16],
) -> Result<DirectoryFields, CodecError> {
    if let Some(previous) = previous {
        let mut fields = previous.clone();
        for (index, value) in specs.into_iter().enumerate() {
            if let Some(value) = value {
                fields.0[index] = value;
            }
        }
        return Ok(fields);
    }
    #[rustfmt::skip]
    let [
        Some(f0), Some(f1), Some(f2), Some(f3), Some(f4), Some(f5), Some(f6), Some(f7),
        Some(f8), Some(f9), Some(f10), Some(f11), Some(f12), Some(f13), Some(f14), Some(f15),
    ] = specs
    else {
        return Err(malformed(
            "the first Data record does not specify every non-redundant Directory field",
        ));
    };
    Ok(DirectoryFields([
        f0, f1, f2, f3, f4, f5, f6, f7, f8, f9, f10, f11, f12, f13, f14, f15,
    ]))
}

fn field_i64(
    fields: &DirectoryFields,
    field: CompressedField,
    name: &str,
) -> Result<i64, CodecError> {
    let bytes = fields.get(field);
    let field = field.number();
    let text = std::str::from_utf8(bytes)
        .map_err(|_| malformed(format!("Directory field {field} ({name}) is not ASCII")))?
        .trim();
    if text.is_empty() {
        return Err(malformed(format!(
            "Directory field {field} ({name}) is blank"
        )));
    }
    text.parse::<i64>().map_err(|_| {
        malformed(format!(
            "Directory field {field} ({name}) is not a decimal integer"
        ))
    })
}

/// Advances the parameter lexer across one card and states whether the record
/// delimiter is on it.
///
/// A digit run is a Hollerith character count when an `H` closes it, so the
/// accumulator holds a count. A run that leaves the `usize` range states no
/// count that any record can carry, and this refuses it.
fn parameter_record_terminator(
    line: &[u8],
    state: &mut ParameterLexState,
    parameter_delimiter: u8,
    record_delimiter: u8,
) -> Result<bool, CodecError> {
    for byte in line.iter().copied() {
        match *state {
            ParameterLexState::Hollerith { remaining } => {
                *state = NonZeroUsize::new(remaining.get() - 1)
                    .map_or(ParameterLexState::InField, |remaining| {
                        ParameterLexState::Hollerith { remaining }
                    });
                continue;
            }
            ParameterLexState::FieldStart { digits } => {
                if byte == b' ' {
                    continue;
                }
                if byte.is_ascii_digit() {
                    let declared = byte
                        .checked_sub(b'0')
                        .and_then(|digit| {
                            digits
                                .unwrap_or_default()
                                .checked_mul(10)?
                                .checked_add(usize::from(digit))
                        })
                        .ok_or_else(|| {
                            malformed(format!(
                                "Parameter Data decimal field exceeds {}",
                                usize::MAX
                            ))
                        })?;
                    *state = ParameterLexState::FieldStart {
                        digits: Some(declared),
                    };
                    continue;
                }
                if matches!(byte, b'H' | b'h') {
                    *state = digits
                        .and_then(NonZeroUsize::new)
                        .map_or(ParameterLexState::InField, |remaining| {
                            ParameterLexState::Hollerith { remaining }
                        });
                    continue;
                }
                *state = ParameterLexState::InField;
            }
            ParameterLexState::InField => {}
        }
        if byte == parameter_delimiter {
            *state = ParameterLexState::FieldStart { digits: None };
        } else if byte == record_delimiter {
            return Ok(true);
        }
    }
    Ok(false)
}

fn parse_data_entity(
    lines: &[&[u8]],
    start: usize,
    previous: Option<&DirectoryFields>,
    parameter_delimiter: u8,
    record_delimiter: u8,
) -> Result<(DataEntity, usize), CodecError> {
    let directory = parse_directory_record(lines, start, record_delimiter)?;
    let fields = apply_field_specs(previous, directory.specs)?;
    let sequence = directory.sequence;
    let mut cursor = directory.next;
    let entity_type = field_i64(
        &fields,
        CompressedField::Shared(DirectoryFieldSlot::EntityType),
        "entity type",
    )?;
    let line_count = field_i64(
        &fields,
        CompressedField::ParameterLineCount,
        "Parameter Data line count",
    )?;
    let line_count = usize::try_from(line_count)
        .map_err(|_| malformed("Parameter Data line count is negative or out of range"))?;
    let mut parameter_lines = Vec::new();
    if line_count == 0 {
        if entity_type != 0 {
            return Err(malformed("a non-null entity has zero Parameter Data lines"));
        }
    } else {
        let end = cursor
            .checked_add(line_count)
            .ok_or_else(|| malformed("Parameter Data line range overflows"))?;
        let source_lines = lines
            .get(cursor..end)
            .ok_or_else(|| malformed("Parameter Data lines end before the declared count"))?;
        let mut state = ParameterLexState::default();
        let mut terminated = false;
        for line in source_lines {
            if line.len() > PARAMETER_DATA_WIDTH {
                return Err(malformed("Parameter Data line exceeds 64 columns"));
            }
            if !terminated
                && parameter_record_terminator(
                    line,
                    &mut state,
                    parameter_delimiter,
                    record_delimiter,
                )?
            {
                terminated = true;
            }
            parameter_lines.push(line.to_vec());
        }
        if !terminated {
            return Err(malformed(
                "Parameter Data record has no record delimiter in its declared lines",
            ));
        }
        cursor = end;
    }
    Ok((
        DataEntity {
            sequence,
            fields,
            parameter_lines,
        },
        cursor,
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepeatedDataRecord {
    pub(crate) sequence: u32,
    pub(crate) span: std::ops::Range<usize>,
}

impl RepeatedDataRecord {
    /// Gives the copy up as a part of `source` (CADIR §3.3) in `decoded`, and
    /// returns the part's `record.unreadable`, whose text names the
    /// restated Directory sequence and the span of the copy. The source
    /// image already retains the copy's bytes, so the part keeps their
    /// digest.
    pub(crate) fn give_up(
        &self,
        ctx: &DecodeContext<'_>,
        source: View<'_>,
        decoded: &mut Decoded,
    ) -> Result<LossNote, CodecError> {
        let extent = source
            .child(self.span.start, self.span.end)
            .ok_or_else(|| malformed("repeated Data record lies outside the source"))?;
        let part = Part::new(
            "iges",
            "compressed-data-record",
            extent,
            [ArenaClass::Model],
        )
        .digest_only();
        let error = CodecError::malformed(format_args!(
            "IGES Compressed ASCII Data record D{} restates the Directory sequence of an earlier \
             record; the first record stands and the copy at bytes {}..{} ({} bytes) is not stated",
            self.sequence,
            self.span.start,
            self.span.end,
            self.span.len()
        ));
        ctx.give_up_part(part, Cause::Unreadable, error)?.commit(
            ctx,
            &mut decoded.ir,
            &mut decoded.source_fidelity,
        )
    }
}

pub(crate) fn normalize(source: &[u8]) -> Result<Vec<u8>, CodecError> {
    expand(source).map(|(normalized, _)| normalized)
}

pub(crate) fn expand(source: &[u8]) -> Result<(Vec<u8>, Vec<RepeatedDataRecord>), CodecError> {
    let lines = split_lines(source)?;
    let span_of = |first: usize, next: usize| -> Result<std::ops::Range<usize>, CodecError> {
        let base = source.as_ptr().addr();
        let start = lines[first]
            .as_ptr()
            .addr()
            .checked_sub(base)
            .ok_or_else(|| malformed("Data record span precedes source"))?;
        let last = lines[next
            .checked_sub(1)
            .ok_or_else(|| malformed("Data record span is empty"))?];
        let end = last
            .as_ptr()
            .addr()
            .checked_sub(base)
            .and_then(|offset| offset.checked_add(last.len()))
            .ok_or_else(|| malformed("Data record span overflows"))?;
        Ok(start..end)
    };
    let flag = lines
        .first()
        .copied()
        .ok_or_else(|| malformed("flag record is missing"))?;
    if flag.len() != CARD_WIDTH || flag.get(72) != Some(&b'C') {
        return Err(malformed(
            "Compressed ASCII flag is not an 80-column C record",
        ));
    }

    let mut cursor = 1_usize;
    let start_begin = cursor;
    while lines
        .get(cursor)
        .is_some_and(|line| line.len() == CARD_WIDTH && line.get(72) == Some(&b'S'))
    {
        cursor = cursor
            .checked_add(1)
            .ok_or_else(|| malformed("Start line index overflows"))?;
    }
    if cursor == start_begin {
        return Err(malformed("Start section is missing after the flag record"));
    }
    let global_begin = cursor;
    while lines
        .get(cursor)
        .is_some_and(|line| line.len() == CARD_WIDTH && line.get(72) == Some(&b'G'))
    {
        cursor = cursor
            .checked_add(1)
            .ok_or_else(|| malformed("Global line index overflows"))?;
    }
    if cursor == global_begin {
        return Err(malformed("Global section is missing"));
    }
    let data_begin = cursor;
    let terminate_index = lines
        .get(data_begin..)
        .and_then(|tail| {
            tail.iter()
                .position(|line| line.len() == CARD_WIDTH && line.get(72) == Some(&b'T'))
        })
        .and_then(|index| data_begin.checked_add(index))
        .ok_or_else(|| malformed("Terminate section is missing"))?;

    let global_cards = &lines[global_begin..data_begin];
    let (parameter_delimiter, record_delimiter) = compressed_delimiters(global_cards)?;
    let mut entities = Vec::new();
    let mut repeated = Vec::new();
    let mut carried: Option<DataEntity> = None;
    let mut data_cursor = data_begin;
    let mut expected_sequence = 1_u32;
    while data_cursor < terminate_index {
        let (entity, next) = parse_data_entity(
            &lines,
            data_cursor,
            carried
                .as_ref()
                .or(entities.last())
                .map(|previous: &DataEntity| &previous.fields),
            parameter_delimiter,
            record_delimiter,
        )?;
        if entity.sequence % 2 == 1 && entity.sequence < expected_sequence {
            repeated.push(RepeatedDataRecord {
                sequence: entity.sequence,
                span: span_of(data_cursor, next)?,
            });
            carried = Some(entity);
            data_cursor = next;
            continue;
        }
        if entity.sequence != expected_sequence || entity.sequence % 2 == 0 {
            return Err(malformed(format!(
                "Data record sequence {} is not the next odd Directory sequence {}",
                entity.sequence, expected_sequence
            )));
        }
        expected_sequence = expected_sequence
            .checked_add(2)
            .ok_or_else(|| malformed("Directory sequence overflows"))?;
        entities.push(entity);
        carried = None;
        data_cursor = next;
    }

    let mut cards = CardWriter::new(malformed);
    cards.source_start_and_global(&lines[start_begin..global_begin], global_cards)?;
    for entity in &entities {
        let parameter_start = if entity.parameter_lines.is_empty() {
            0
        } else {
            cards.next_parameter()
        };
        for line in &entity.parameter_lines {
            cards.parameter(line, entity.sequence)?;
        }
        cards.directory(&entry_fields(
            integer_field(i64::from(parameter_start))?,
            render_field(entity.fields.get(CompressedField::ParameterLineCount))?,
            |slot| render_field(entity.fields.get(CompressedField::Shared(slot))),
        )?)?;
    }
    let mut output = cards.finish()?;
    let after_terminate = terminate_index
        .checked_add(1)
        .ok_or_else(|| malformed("Terminate line index overflows"))?;
    for line in lines.get(after_terminate..).unwrap_or_default() {
        output.extend_from_slice(line);
        output.push(b'\n');
    }
    Ok((output, repeated))
}

#[cfg(test)]
mod tests;
