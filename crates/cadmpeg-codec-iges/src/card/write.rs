// SPDX-License-Identifier: Apache-2.0
//! Writing of Fixed ASCII cards.

use super::{counted_string, CountedStringFault, CARD_WIDTH};
use crate::error::malformed;
use cadmpeg_core::CodecError;

/// The columns before the section letter.
pub(crate) const CARD_DATA_WIDTH: usize = 72;
/// The columns before the Directory pointer of a Parameter Data card.
pub(crate) const PARAMETER_DATA_WIDTH: usize = 64;

/// The cards of one file. Each section numbers its own cards, and
/// [`CardWriter::finish`] states the counts in the Terminate card.
pub(crate) struct CardWriter {
    /// The Start, Global and Directory cards.
    leading: Vec<u8>,
    parameters: Vec<u8>,
    start_count: u32,
    global_count: u32,
    directory_count: u32,
    parameter_count: u32,
    /// The error of a value that its columns cannot hold.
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

    /// Copies Start and Global cards that the source states with their
    /// sequence numbers.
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

    /// Adds the Start cards of one line of text. An empty line is one card.
    pub(crate) fn start_line(&mut self, line: &[u8]) -> Result<(), CodecError> {
        for data in line
            .chunks(CARD_DATA_WIDTH)
            .chain(line.is_empty().then_some(line))
        {
            push_card(
                &mut self.leading,
                data,
                b'S',
                &mut self.start_count,
                self.fault,
            )?;
        }
        Ok(())
    }

    /// Adds the Global section, whose delimiters are the comma and the
    /// semicolon.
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

    /// The sequence number of the next Directory card.
    pub(crate) fn next_directory(&self) -> u32 {
        self.directory_count + 1
    }

    /// The sequence number of the next Parameter Data card.
    pub(crate) fn next_parameter(&self) -> u32 {
        self.parameter_count + 1
    }

    /// Adds the card pair of one Directory Entry.
    pub(crate) fn directory(&mut self, fields: &[[u8; 8]; 18]) -> Result<(), CodecError> {
        for data in fields.as_flattened().chunks_exact(CARD_DATA_WIDTH) {
            push_card(
                &mut self.leading,
                data,
                b'D',
                &mut self.directory_count,
                self.fault,
            )?;
        }
        Ok(())
    }

    /// Adds the Parameter Data cards of the entity at Directory sequence
    /// `owner`, whose delimiters are the comma and the semicolon.
    pub(crate) fn parameters(&mut self, text: &[u8], owner: u32) -> Result<(), CodecError> {
        self.parameters
            .reserve((CARD_WIDTH + 1) * (text.len() / PARAMETER_DATA_WIDTH + 1));
        lay_out(FreeFormat::Parameter, text, (b',', b';'), |data| {
            self.parameter(data, owner)
        })
    }

    /// Adds one Parameter Data card of the entity at Directory sequence
    /// `owner`.
    pub(crate) fn parameter(&mut self, data: &[u8], owner: u32) -> Result<(), CodecError> {
        let mut columns = [b' '; CARD_DATA_WIDTH];
        let (text, pointer) = columns.split_at_mut(PARAMETER_DATA_WIDTH);
        text.get_mut(..data.len())
            .ok_or_else(|| (self.fault)("Parameter Data payload exceeds 64 columns"))?
            .copy_from_slice(data);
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

    /// The file: every card in section order and the Terminate card.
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
        self.leading
            .reserve_exact(self.parameters.len() + CARD_WIDTH + 1);
        self.leading.append(&mut self.parameters);
        push_card(&mut self.leading, &counts, b'T', &mut 0, self.fault)?;
        Ok(self.leading)
    }
}

/// Adds the card after the `count` cards of its section.
fn push_card(
    cards: &mut Vec<u8>,
    data: &[u8],
    section: u8,
    count: &mut u32,
    fault: fn(&'static str) -> CodecError,
) -> Result<(), CodecError> {
    let mut card = [b' '; CARD_WIDTH + 1];
    card[..CARD_DATA_WIDTH]
        .get_mut(..data.len())
        .ok_or_else(|| fault("card payload exceeds 72 columns"))?
        .copy_from_slice(data);
    card[CARD_DATA_WIDTH] = section;
    card[CARD_WIDTH] = b'\n';
    *count = count
        .checked_add(1)
        .filter(|next| write_right_aligned_u32(&mut card[CARD_DATA_WIDTH + 1..CARD_WIDTH], *next))
        .ok_or_else(|| fault("card sequence exceeds seven digits"))?;
    cards.extend_from_slice(&card);
    Ok(())
}

/// Writes `value` in the last columns of `field`. Returns whether it fits.
fn write_right_aligned_u32(field: &mut [u8], mut value: u32) -> bool {
    for column in field.iter_mut().rev() {
        *column = b'0' + u8::try_from(value % 10).unwrap_or(0);
        value /= 10;
        if value == 0 {
            return true;
        }
    }
    false
}

/// A section whose text is a sequence of free-format fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FreeFormat {
    Global,
    Parameter,
}

impl FreeFormat {
    /// The columns of a card that hold fields.
    const fn width(self) -> usize {
        match self {
            Self::Global => CARD_DATA_WIDTH,
            Self::Parameter => PARAMETER_DATA_WIDTH,
        }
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

    /// The ends of the header and of the payload of the string at `start`.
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

/// Lays out the fields of a section, each with its delimiter, into card
/// payloads.
///
/// The count and the `H` of a string stay on one card, and its payload may
/// cross cards. Every other field stays on one card with its delimiter. Bytes
/// after the record delimiter are a comment and have no field rule.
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
    let mut cursor = 0;
    loop {
        let start = cursor;
        let value = start
            + bytes[start..]
                .iter()
                .take_while(|byte| byte.is_ascii_whitespace())
                .count();
        let string = section.string(bytes, value)?;
        let mut end = string.map_or(value, |(_, payload_end)| payload_end);
        while bytes
            .get(end)
            .is_some_and(|byte| *byte != parameter_delimiter && *byte != record_delimiter)
        {
            end += 1;
        }
        let delimiter = *bytes
            .get(end)
            .ok_or_else(|| section.malformed("delimiter is missing"))?;
        cursor = end + 1;
        let unbroken = string.map_or(cursor, |(header_end, _)| header_end) - start;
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

/// The card that a layout fills.
struct OpenCard<E> {
    columns: [u8; CARD_DATA_WIDTH],
    width: usize,
    filled: usize,
    emit: E,
}

impl<E: FnMut(&[u8]) -> Result<(), CodecError>> OpenCard<E> {
    /// Starts a new card when this one has fewer than `columns` free columns.
    fn make_room(&mut self, columns: usize) -> Result<(), CodecError> {
        if self.filled + columns > self.width {
            self.columns[self.filled..self.width].fill(b' ');
            (self.emit)(&self.columns[..self.width])?;
            self.filled = 0;
        }
        Ok(())
    }

    fn push(&mut self, mut rest: &[u8]) -> Result<(), CodecError> {
        while !rest.is_empty() {
            self.make_room(1)?;
            let (taken, left) = rest.split_at(rest.len().min(self.width - self.filled));
            self.columns[self.filled..self.filled + taken.len()].copy_from_slice(taken);
            self.filled += taken.len();
            rest = left;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{push_card, CardWriter};
    use crate::error::malformed;
    use cadmpeg_core::CodecError;

    #[test]
    fn parameter_card_refuses_an_unrenderable_directory_sequence() {
        let mut cards = CardWriter::new(malformed);
        assert!(cards.parameter(b"116;", 100_000_000).is_err());
        assert!(cards.parameters.is_empty());
    }

    #[test]
    fn generated_card_sequence_exhaustion_is_not_implemented() {
        let error = push_card(&mut Vec::new(), b"", b'D', &mut 9_999_999, |fault| {
            CodecError::NotImplemented(fault.into())
        })
        .expect_err("seven-digit sequence field");
        assert!(matches!(error, CodecError::NotImplemented(_)));
    }

    #[test]
    fn the_terminate_card_states_the_count_of_each_section() {
        let mut cards = CardWriter::new(malformed);
        cards.start_line(&[b'x'; 73]).expect("Start text");
        cards.start_line(b"").expect("empty Start line");
        cards.global(b",,2Hid,;").expect("Global fields");
        cards.directory(&[*b"       1"; 18]).expect("Directory");
        cards.parameters(b"116,1.,2.,3.;", 1).expect("Parameter");
        let file = cards.finish().expect("a complete file");
        let lines: Vec<_> = file.chunks_exact(81).collect();
        assert_eq!(lines.len(), 8);
        assert_eq!(lines[1], format!("x{:71}S      2\n", "").as_bytes());
        assert_eq!(lines[2], format!("{:72}S      3\n", "").as_bytes());
        assert_eq!(
            lines[6],
            format!("{:64}{:>8}P      1\n", "116,1.,2.,3.;", 1).as_bytes()
        );
        assert_eq!(
            lines[7],
            format!("{:72}T      1\n", "S0000003G0000001D0000002P0000001").as_bytes()
        );
    }
}
