// SPDX-License-Identifier: Apache-2.0
//! The standalone transmit-file preamble.
//!
//! A standalone transmit file (`.x_b`, `.x_t`) opens with a text preamble of
//! two banner lines, `**PART<n>;` sections of `KEY=value;` lines, and an
//! end-of-header line. [`read`] frames the preamble and states where the
//! transmit stream starts, and [`write()`] states a preamble that it frames. The binary stream after it is the neutral-binary
//! form that [`crate::stream`] reads.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::borrow::Cow;

use cadmpeg_core::bytes::find;

const LETTERS_BANNER_HEAD: &[u8] = b"**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

const PUNCTUATION_BANNER_HEAD: &[u8] = b"**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789";

const BANNER_WIDTH: usize = 80;

const PART_HEAD: &[u8] = b"**PART";

const END_OF_HEADER_HEAD: &[u8] = b"**END_OF_HEADER";

const FORMAT_KEY: &[u8] = b"FORMAT";

const GUISE_KEY: &[u8] = b"GUISE";

/// The transmit-stream form a preamble declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransmitFileForm {
    /// `FORMAT=binary`: the neutral-binary stream.
    Binary,
    /// `FORMAT=text`: the text stream.
    Text,
    /// The preamble states no `FORMAT` key, or a value other than `binary`
    /// and `text`.
    Undeclared,
}

/// The Parasolid file guise a preamble declares via `GUISE=<value>;`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransmitFileGuise {
    /// `GUISE=transmit`: a transmit model file.
    Transmit,
    /// `GUISE=schema`: a schema definition file (carries no geometry).
    Schema,
    /// `GUISE=journal`: a session journal file (carries no geometry).
    Journal,
    /// The preamble states no `GUISE` key, or another value.
    Other,
}

impl TransmitFile<'_> {
    /// The file guise declared by the preamble's `GUISE` entry.
    #[must_use]
    pub fn guise(&self) -> TransmitFileGuise {
        self.entries
            .iter()
            .find(|entry| entry.key.as_ref() == GUISE_KEY)
            .map_or(TransmitFileGuise::Other, |entry| {
                match entry.value.as_ref() {
                    b"transmit" => TransmitFileGuise::Transmit,
                    b"schema" => TransmitFileGuise::Schema,
                    b"journal" => TransmitFileGuise::Journal,
                    _ => TransmitFileGuise::Other,
                }
            })
    }
}

/// One `KEY=value;` entry of a preamble section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreambleEntry<'a> {
    /// The section number of the enclosing `**PART<n>;` line.
    pub part: u32,
    /// Key bytes before `=`.
    pub key: Cow<'a, [u8]>,
    /// Value bytes between `=` and the final `;`.
    pub value: Cow<'a, [u8]>,
}

/// One framed transmit-file preamble.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransmitFile<'a> {
    /// The stream form the `FORMAT` key declares.
    pub form: TransmitFileForm,
    /// Section entries in file order.
    pub entries: Vec<PreambleEntry<'a>>,
    /// Byte offsets of the preamble lines that are neither a section line nor
    /// a `KEY=value;` line inside a section.
    pub noncanonical_lines: Vec<usize>,
    /// Byte offset of the transmit stream: the byte after the end-of-header
    /// line terminator.
    pub stream_start: usize,
}

/// Why a byte sequence frames no transmit-file preamble.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreambleError {
    /// The first two lines are not the transmit-file banner lines.
    BannerMismatch,
    /// No end-of-header line follows the banner lines.
    EndOfHeaderMissing,
}

/// Whether `prefix` opens with the two transmit-file banner lines.
#[must_use]
pub fn has_banner(prefix: &[u8]) -> bool {
    let mut lines = Lines::new(prefix);
    lines
        .next()
        .is_some_and(|(_, line)| is_banner(line, LETTERS_BANNER_HEAD))
        && lines
            .next()
            .is_some_and(|(_, line)| is_banner(line, PUNCTUATION_BANNER_HEAD))
}

/// Frame the transmit-file preamble at the start of `bytes`.
///
/// # Errors
///
/// Returns [`PreambleError::BannerMismatch`] when the first two lines are not
/// the banner lines, and [`PreambleError::EndOfHeaderMissing`] when no
/// end-of-header line follows them.
pub fn read(bytes: &[u8]) -> Result<TransmitFile<'_>, PreambleError> {
    if !has_banner(bytes) {
        return Err(PreambleError::BannerMismatch);
    }
    let mut lines = Lines::new(bytes);
    lines.next();
    lines.next();
    let mut part = None;
    let mut entries = Vec::new();
    let mut noncanonical_lines = Vec::new();
    let mut pending: Option<(usize, u32, Vec<u8>)> = None;
    for (offset, line) in lines.by_ref() {
        if is_end_of_header(line) {
            if let Some((start, section, buf)) = pending.take() {
                parse_section_buffer(
                    start,
                    section,
                    SectionBuffer::Owned(&buf),
                    &mut entries,
                    &mut noncanonical_lines,
                );
            }
            let form = entries
                .iter()
                .find(|entry: &&PreambleEntry<'_>| entry.key.as_ref() == FORMAT_KEY)
                .map_or(TransmitFileForm::Undeclared, |entry| {
                    match entry.value.as_ref() {
                        b"binary" => TransmitFileForm::Binary,
                        b"text" => TransmitFileForm::Text,
                        _ => TransmitFileForm::Undeclared,
                    }
                });
            return Ok(TransmitFile {
                form,
                entries,
                noncanonical_lines,
                stream_start: lines.position,
            });
        }
        if let Some((number, rest)) = part_prefix(line) {
            if let Some((start, section, buf)) = pending.take() {
                parse_section_buffer(
                    start,
                    section,
                    SectionBuffer::Owned(&buf),
                    &mut entries,
                    &mut noncanonical_lines,
                );
            }
            part = Some(number);
            if rest.is_empty() {
                continue;
            }
            if line.len() == BANNER_WIDTH && !line.ends_with(b";") {
                pending = Some((offset, number, rest.to_vec()));
            } else {
                parse_section_buffer(
                    offset,
                    number,
                    SectionBuffer::Borrowed(rest),
                    &mut entries,
                    &mut noncanonical_lines,
                );
            }
            continue;
        }
        if let Some((start, section, mut buf)) = pending.take() {
            buf.extend_from_slice(line);
            if line.len() == BANNER_WIDTH && !line.ends_with(b";") {
                pending = Some((start, section, buf));
            } else {
                parse_section_buffer(
                    start,
                    section,
                    SectionBuffer::Owned(&buf),
                    &mut entries,
                    &mut noncanonical_lines,
                );
            }
            continue;
        }
        match part {
            Some(section) => {
                if line.len() == BANNER_WIDTH && !line.ends_with(b";") {
                    pending = Some((offset, section, line.to_vec()));
                } else {
                    parse_section_buffer(
                        offset,
                        section,
                        SectionBuffer::Borrowed(line),
                        &mut entries,
                        &mut noncanonical_lines,
                    );
                }
            }
            None => noncanonical_lines.push(offset),
        }
    }
    Err(PreambleError::EndOfHeaderMissing)
}

/// The byte after the line of the first end-of-header marker of a text header
/// that a host stores without the banner lines of a transmit file, and the
/// bytes that fill that line after the marker.
#[must_use]
pub fn after_header(bytes: &[u8]) -> Option<(usize, &[u8])> {
    let fill = find(bytes, END_OF_HEADER_HEAD)?.checked_add(END_OF_HEADER_HEAD.len())?;
    let mut lines = Lines {
        bytes,
        position: fill,
    };
    let (_, filling) = lines.next()?;
    Some((lines.position, filling))
}

const WRITTEN_SECTIONS: u32 = 3;

/// Write a transmit-file preamble that [`read`] frames back.
///
/// The preamble states the two banner lines, the sections `**PART1;` to
/// `**PART3;` or to the highest section an entry names, each section's
/// entries in order, and the end-of-header line. Each line ends with LF.
/// The transmit stream starts at the end of the returned bytes.
#[must_use]
pub fn write(entries: &[PreambleEntry<'_>]) -> Vec<u8> {
    let banner = |head: &[u8]| {
        let mut line = head.to_vec();
        if let Some(pad) = BANNER_WIDTH.checked_sub(line.len()) {
            line.extend((0..pad).map(|_| b'*'));
        }
        line
    };
    let mut out = Vec::new();
    let mut line = |bytes: &[u8]| {
        out.extend_from_slice(bytes);
        out.push(b'\n');
    };
    line(&banner(LETTERS_BANNER_HEAD));
    line(&banner(PUNCTUATION_BANNER_HEAD));
    let sections = entries
        .iter()
        .map(|entry| entry.part)
        .max()
        .unwrap_or(0)
        .max(WRITTEN_SECTIONS);
    for part in 1..=sections {
        line(format!("**PART{part};").as_bytes());
        for entry in entries.iter().filter(|entry| entry.part == part) {
            let mut bytes = entry.key.to_vec();
            bytes.push(b'=');
            bytes.extend_from_slice(entry.value.as_ref());
            bytes.push(b';');
            line(&bytes);
        }
    }
    line(&banner(END_OF_HEADER_HEAD));
    out
}

fn is_banner(line: &[u8], head: &[u8]) -> bool {
    line.len() == BANNER_WIDTH
        && line.starts_with(head)
        && line
            .get(head.len()..)
            .is_some_and(|rest| rest.iter().all(|byte| *byte == b'*'))
}

fn is_end_of_header(line: &[u8]) -> bool {
    line.strip_prefix(END_OF_HEADER_HEAD)
        .is_some_and(|rest| rest.iter().all(|byte| *byte == b'*'))
}

fn part_prefix(line: &[u8]) -> Option<(u32, &[u8])> {
    let rest = line.strip_prefix(PART_HEAD)?;
    let semi = rest.iter().position(|byte| *byte == b';')?;
    let digits = rest.get(..semi)?;
    let number = cadmpeg_core::text::decimal_number(std::str::from_utf8(digits).ok()?)?;
    Some((number, rest.get(semi.checked_add(1)?..)?))
}

#[derive(Clone, Copy)]
enum SectionBuffer<'a, 'b> {
    Borrowed(&'a [u8]),
    Owned(&'b [u8]),
}

fn parse_section_buffer<'a>(
    offset: usize,
    part: u32,
    buffer: SectionBuffer<'a, '_>,
    entries: &mut Vec<PreambleEntry<'a>>,
    noncanonical_lines: &mut Vec<usize>,
) {
    let mut marked = false;
    let slice = match buffer {
        SectionBuffer::Borrowed(bytes) | SectionBuffer::Owned(bytes) => bytes,
    };
    let mut start = 0_usize;
    while start < slice.len() {
        let Some(rest) = slice.get(start..) else {
            return;
        };
        let Some(rel_semi) = rest.iter().position(|byte| *byte == b';') else {
            if !marked {
                noncanonical_lines.push(offset);
            }
            return;
        };
        let seg_start = start;
        let Some(end) = seg_start.checked_add(rel_semi) else {
            if !marked {
                noncanonical_lines.push(offset);
            }
            return;
        };
        let Some(segment) = slice.get(seg_start..end) else {
            if !marked {
                noncanonical_lines.push(offset);
            }
            return;
        };
        let Some(next_start) = end.checked_add(1) else {
            if !marked {
                noncanonical_lines.push(offset);
            }
            return;
        };
        start = next_start;
        if segment.is_empty() {
            continue;
        }
        let Some(split) = segment.iter().position(|byte| *byte == b'=') else {
            if !marked {
                noncanonical_lines.push(offset);
                marked = true;
            }
            continue;
        };
        let key_len = split;
        let Some(key_bytes) = segment.get(..key_len) else {
            return;
        };
        if key_bytes.is_empty() || key_bytes.starts_with(b"*") {
            if !marked {
                noncanonical_lines.push(offset);
                marked = true;
            }
            continue;
        }
        let Some(key_end) = seg_start.checked_add(key_len) else {
            if !marked {
                noncanonical_lines.push(offset);
            }
            return;
        };
        let Some(val_start) = key_end.checked_add(1) else {
            if !marked {
                noncanonical_lines.push(offset);
            }
            return;
        };
        let (key, value) = match buffer {
            SectionBuffer::Borrowed(bytes) => {
                let (Some(key), Some(value)) =
                    (bytes.get(seg_start..key_end), bytes.get(val_start..end))
                else {
                    return;
                };
                (Cow::Borrowed(key), Cow::Borrowed(value))
            }
            SectionBuffer::Owned(bytes) => {
                let (Some(key), Some(value)) =
                    (bytes.get(seg_start..key_end), bytes.get(val_start..end))
                else {
                    return;
                };
                (Cow::Owned(key.to_vec()), Cow::Owned(value.to_vec()))
            }
        };
        entries.push(PreambleEntry { part, key, value });
    }
}

struct Lines<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Lines<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }
}

impl<'a> Iterator for Lines<'a> {
    type Item = (usize, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let start = self.position;
        let rest = self.bytes.get(start..)?;
        let length = rest.iter().position(|byte| *byte == b'\n')?;
        self.position = start.checked_add(length)?.checked_add(1)?;
        let line = rest.get(..length)?;
        Some((start, line.strip_suffix(b"\r").unwrap_or(line)))
    }
}

#[cfg(test)]
mod tests;
