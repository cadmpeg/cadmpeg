// SPDX-License-Identifier: Apache-2.0
//! Writing of Fixed ASCII cards.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{counted_string, CardWidth, CountedStringFault, CARD_WIDTH};
use crate::error::malformed;
use cadmpeg_core::CodecError;

pub(crate) const CARD_DATA_WIDTH: usize = CardWidth::GLOBAL.columns();
pub(crate) const PARAMETER_DATA_WIDTH: usize = CardWidth::PARAMETER.columns();
const CARD_LINE_WIDTH: usize = CARD_WIDTH + 1;
const CARD_SEQUENCE_START: usize = CARD_DATA_WIDTH + 1;
const SEVEN_DIGIT_LIMIT: u32 = 10_000_000;

pub(crate) struct CardWriter {
    leading: Vec<u8>,
    parameters: Vec<u8>,
    start_count: u32,
    global_count: u32,
    directory_count: u32,
    parameter_count: u32,
    fault: fn(&'static str) -> CodecError,
}

impl CardWriter {
    pub(crate) fn new(fault: fn(&'static str) -> CodecError) -> Self {
        Self {
            leading: Vec::new(),
            parameters: Vec::new(),
            start_count: 0,
            global_count: 0,
            directory_count: 0,
            parameter_count: 0,
            fault,
        }
    }

    pub(crate) fn source_start_and_global(
        &mut self,
        start: &[&[u8]],
        global: &[&[u8]],
    ) -> Result<(), CodecError> {
        let count = |cards: &[&[u8]]| {
            u32::try_from(cards.len()).map_err(|_| (self.fault)("section count is out of range"))
        };
        (self.start_count, self.global_count) = (count(start)?, count(global)?);
        for card in start.iter().chain(global) {
            self.leading.extend_from_slice(card);
            self.leading.push(b'\n');
        }
        Ok(())
    }

    pub(crate) fn start_line(&mut self, line: &[u8]) -> Result<(), CodecError> {
        line.chunks(CARD_DATA_WIDTH)
            .chain(line.is_empty().then_some(line))
            .try_for_each(|data| {
                push_card(
                    &mut self.leading,
                    data,
                    b'S',
                    &mut self.start_count,
                    self.fault,
                )
            })
    }

    pub(crate) fn global(&mut self, text: &[u8]) -> Result<(), CodecError> {
        lay_out(FreeFormat::Global, text, (b',', b';'), |data| {
            push_card(
                &mut self.leading,
                data,
                b'G',
                &mut self.global_count,
                self.fault,
            )
        })
    }

    pub(crate) fn next_directory(&self) -> u32 {
        assert!(
            self.directory_count < SEVEN_DIGIT_LIMIT,
            "directory sequence exceeds seven-digit invariant"
        );
        self.directory_count
            .checked_add(1)
            .unwrap_or(self.directory_count)
    }

    pub(crate) fn next_parameter(&self) -> u32 {
        assert!(
            self.parameter_count < SEVEN_DIGIT_LIMIT,
            "parameter sequence exceeds seven-digit invariant"
        );
        self.parameter_count
            .checked_add(1)
            .unwrap_or(self.parameter_count)
    }

    pub(crate) fn directory(&mut self, fields: &[[u8; 8]; 18]) -> Result<(), CodecError> {
        fields
            .as_flattened()
            .chunks_exact(CARD_DATA_WIDTH)
            .try_for_each(|data| {
                push_card(
                    &mut self.leading,
                    data,
                    b'D',
                    &mut self.directory_count,
                    self.fault,
                )
            })
    }

    pub(crate) fn parameters(&mut self, text: &[u8], owner: u32) -> Result<(), CodecError> {
        let estimated = text
            .len()
            .checked_div(PARAMETER_DATA_WIDTH)
            .and_then(|lines| lines.checked_add(1))
            .and_then(|lines| CARD_LINE_WIDTH.checked_mul(lines))
            .ok_or_else(|| (self.fault)("Parameter Data reservation overflows"))?;
        self.parameters.reserve(estimated);
        lay_out(FreeFormat::Parameter, text, (b',', b';'), |data| {
            self.parameter(data, owner)
        })
    }

    pub(crate) fn parameter(&mut self, data: &[u8], owner: u32) -> Result<(), CodecError> {
        let mut columns = [b' '; CARD_DATA_WIDTH];
        let (text, pointer) = columns.split_at_mut(PARAMETER_DATA_WIDTH);
        cadmpeg_core::bytes::overwrite(text, 0, data)
            .map_err(|_| (self.fault)("Parameter Data payload exceeds 64 columns"))?;
        if !write_right_aligned_u32(pointer, owner) {
            return Err((self.fault)("Directory pointer exceeds eight columns"));
        }
        push_card(
            &mut self.parameters,
            &columns,
            b'P',
            &mut self.parameter_count,
            self.fault,
        )
    }

    pub(crate) fn finish(mut self) -> Result<Vec<u8>, CodecError> {
        let mut counts = [b'0'; 32];
        for (field, (section, count)) in counts.chunks_exact_mut(8).zip([
            (b'S', self.start_count),
            (b'G', self.global_count),
            (b'D', self.directory_count),
            (b'P', self.parameter_count),
        ]) {
            field[0] = section;
            if !write_right_aligned_u32(&mut field[1..], count) {
                return Err((self.fault)("section count exceeds seven digits"));
            }
        }
        let reserve = self
            .parameters
            .len()
            .checked_add(CARD_LINE_WIDTH)
            .ok_or_else(|| (self.fault)("Terminate card reservation overflows"))?;
        self.leading.reserve_exact(reserve);
        self.leading.append(&mut self.parameters);
        push_card(&mut self.leading, &counts, b'T', &mut 0, self.fault)?;
        Ok(self.leading)
    }
}

fn push_card(
    cards: &mut Vec<u8>,
    data: &[u8],
    section: u8,
    count: &mut u32,
    fault: fn(&'static str) -> CodecError,
) -> Result<(), CodecError> {
    let mut card = [b' '; CARD_LINE_WIDTH];
    cadmpeg_core::bytes::overwrite(&mut card[..CARD_DATA_WIDTH], 0, data)
        .map_err(|_| fault("card payload exceeds 72 columns"))?;
    card[CARD_DATA_WIDTH] = section;
    card[CARD_WIDTH] = b'\n';
    *count = count
        .checked_add(1)
        .filter(|next| write_right_aligned_u32(&mut card[CARD_SEQUENCE_START..CARD_WIDTH], *next))
        .ok_or_else(|| fault("card sequence exceeds seven digits"))?;
    cards.extend_from_slice(&card);
    Ok(())
}

fn write_right_aligned_u32(field: &mut [u8], mut value: u32) -> bool {
    const DIGITS: &[u8; 10] = b"0123456789";
    for column in field.iter_mut().rev() {
        let Some(digit) = usize::try_from(value % 10)
            .ok()
            .and_then(|idx| DIGITS.get(idx).copied())
        else {
            return false;
        };
        *column = digit;
        let Some(next) = value.checked_div(10) else {
            return false;
        };
        value = next;
        if value == 0 {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FreeFormat {
    Global,
    Parameter,
}

impl FreeFormat {
    const fn width(self) -> usize {
        match self {
            Self::Global => CardWidth::GLOBAL,
            Self::Parameter => CardWidth::PARAMETER,
        }
        .columns()
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Parameter => "Parameter Data",
        }
    }

    const fn admits_an_empty_string(self) -> bool {
        matches!(self, Self::Global)
    }

    fn malformed(self, fault: &str) -> CodecError {
        malformed(format!("IGES {} {fault}", self.name()))
    }

    fn string(self, bytes: &[u8], start: usize) -> Result<Option<(usize, usize)>, CodecError> {
        let Some(string) = counted_string(bytes, start) else {
            return Ok(None);
        };
        let payload = string.payload.map_err(|fault| {
            self.malformed(match fault {
                CountedStringFault::Count => "Hollerith count is out of range",
                CountedStringFault::Truncated => "Hollerith payload is truncated",
            })
        })?;
        if payload.is_empty() && !self.admits_an_empty_string() {
            return Err(self.malformed("Hollerith count must be positive"));
        }
        Ok(Some((payload.start, payload.end)))
    }
}

pub(crate) fn lay_out(
    section: FreeFormat,
    bytes: &[u8],
    (parameter_delimiter, record_delimiter): (u8, u8),
    emit: impl FnMut(&[u8]) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    let mut card = OpenCard {
        columns: [b' '; CARD_DATA_WIDTH],
        width: section.width(),
        filled: 0,
        emit,
    };
    let mut cursor = 0_usize;
    loop {
        let start = cursor;
        let ws = bytes[start..]
            .iter()
            .take_while(|byte| byte.is_ascii_whitespace())
            .count();
        let value = start
            .checked_add(ws)
            .ok_or_else(|| section.malformed("offset overflows"))?;
        let string = section.string(bytes, value)?;
        let mut end = string.map_or(value, |(_, payload_end)| payload_end);
        while bytes
            .get(end)
            .is_some_and(|byte| *byte != parameter_delimiter && *byte != record_delimiter)
        {
            end = end
                .checked_add(1)
                .ok_or_else(|| section.malformed("offset overflows"))?;
        }
        let delimiter = *bytes
            .get(end)
            .ok_or_else(|| section.malformed("delimiter is missing"))?;
        cursor = end
            .checked_add(1)
            .ok_or_else(|| section.malformed("offset overflows"))?;
        let unbroken = string
            .map_or(cursor, |(header_end, _)| header_end)
            .checked_sub(start)
            .ok_or_else(|| section.malformed("field length underflows"))?;
        if unbroken > section.width() {
            return Err(section.malformed("field exceeds one card"));
        }
        card.make_room(unbroken)?;
        card.push(&bytes[start..cursor])?;
        if delimiter == record_delimiter {
            break;
        }
    }
    card.push(&bytes[cursor..])?;
    if card.filled > 0 {
        (card.emit)(&card.columns[..card.filled])?;
    }
    Ok(())
}

struct OpenCard<E> {
    columns: [u8; CARD_DATA_WIDTH],
    width: usize,
    filled: usize,
    emit: E,
}

impl<E: FnMut(&[u8]) -> Result<(), CodecError>> OpenCard<E> {
    fn make_room(&mut self, columns: usize) -> Result<(), CodecError> {
        let needed = self
            .filled
            .checked_add(columns)
            .ok_or_else(|| malformed("IGES card column count overflows"))?;
        if needed > self.width {
            self.columns[self.filled..self.width].fill(b' ');
            (self.emit)(&self.columns[..self.width])?;
            self.filled = 0;
        }
        Ok(())
    }

    fn push(&mut self, mut rest: &[u8]) -> Result<(), CodecError> {
        while !rest.is_empty() {
            self.make_room(1)?;
            let room = self
                .width
                .checked_sub(self.filled)
                .ok_or_else(|| malformed("IGES card remaining width underflows"))?;
            let (taken, left) = rest.split_at(rest.len().min(room));
            cadmpeg_core::bytes::overwrite(&mut self.columns, self.filled, taken)
                .map_err(|_| malformed("IGES card column offset overflows"))?;
            self.filled = self
                .filled
                .checked_add(taken.len())
                .ok_or_else(|| malformed("IGES card column offset overflows"))?;
            rest = left;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::push_card;
    use cadmpeg_core::CodecError;

    #[test]
    fn generated_card_sequence_exhaustion_is_not_implemented() {
        let error = push_card(&mut Vec::new(), b"", b'D', &mut 9_999_999, |fault| {
            CodecError::NotImplemented(fault.into())
        })
        .expect_err("seven-digit sequence field");
        assert!(matches!(error, CodecError::NotImplemented(_)));
    }
}
