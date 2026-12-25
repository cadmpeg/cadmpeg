// SPDX-License-Identifier: Apache-2.0
//! The standalone transmit-file preamble.
//!
//! A standalone transmit file (`.x_b`, `.x_t`) opens with a text preamble of
//! two banner lines, `**PART<n>;` sections of `KEY=value;` lines, and an
//! end-of-header line. [`read`] frames the preamble and states where the
//! transmit stream starts, and [`write()`] states a preamble that it frames. The binary stream after it is the neutral-binary
//! form that [`crate::xt::stream`] reads.

use cadmpeg_core::bytes::find;

/// The head of the first banner line: `**` and the 52 ASCII letters.
const LETTERS_BANNER_HEAD: &[u8] = b"**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// The head of the second banner line: `**PARASOLID `, the ASCII punctuation,
/// and the ten digits.
const PUNCTUATION_BANNER_HEAD: &[u8] = b"**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789";

/// The character width of each banner line, `*` padding included.
const BANNER_WIDTH: usize = 80;

/// The head of a section line.
const PART_HEAD: &[u8] = b"**PART";

/// The head of the end-of-header line.
const END_OF_HEADER_HEAD: &[u8] = b"**END_OF_HEADER";

/// The preamble key that names the stream form.
const FORMAT_KEY: &[u8] = b"FORMAT";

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

/// One `KEY=value;` line of a preamble section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreambleEntry<'a> {
    /// The section number of the enclosing `**PART<n>;` line.
    pub part: u32,
    /// Key bytes before `=`.
    pub key: &'a [u8],
    /// Value bytes between `=` and the final `;`.
    pub value: &'a [u8],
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
    for (offset, line) in lines.by_ref() {
        if is_end_of_header(line) {
            let form = entries
                .iter()
                .find(|entry: &&PreambleEntry<'_>| entry.key == FORMAT_KEY)
                .map_or(TransmitFileForm::Undeclared, |entry| match entry.value {
                    b"binary" => TransmitFileForm::Binary,
                    b"text" => TransmitFileForm::Text,
                    _ => TransmitFileForm::Undeclared,
                });
            return Ok(TransmitFile {
                form,
                entries,
                noncanonical_lines,
                stream_start: lines.position,
            });
        }
        if let Some(number) = part_number(line) {
            part = Some(number);
            continue;
        }
        match (part, entry(line)) {
            (Some(part), Some((key, value))) => entries.push(PreambleEntry { part, key, value }),
            _ => noncanonical_lines.push(offset),
        }
    }
    Err(PreambleError::EndOfHeaderMissing)
}

/// The byte after the first end-of-header line of a text header that a host
/// stores without the banner lines of a transmit file.
#[must_use]
pub fn after_header(bytes: &[u8]) -> Option<usize> {
    let mut search = 0;
    loop {
        let after = search + find(bytes.get(search..)?, END_OF_HEADER_HEAD)?;
        let mut lines = Lines::new(bytes.get(after..)?);
        if lines.next().is_some_and(|(_, line)| is_end_of_header(line)) {
            return after.checked_add(lines.position);
        }
        search = after + END_OF_HEADER_HEAD.len();
    }
}

/// The section count of a written preamble.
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
        line.resize(BANNER_WIDTH, b'*');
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
            bytes.extend_from_slice(entry.value);
            bytes.push(b';');
            line(&bytes);
        }
    }
    line(&banner(END_OF_HEADER_HEAD));
    out
}

/// Whether `line` is `head` followed by `*` characters to the banner width.
fn is_banner(line: &[u8], head: &[u8]) -> bool {
    line.len() == BANNER_WIDTH
        && line.starts_with(head)
        && line[head.len()..].iter().all(|byte| *byte == b'*')
}

/// Whether `line` is `**END_OF_HEADER` followed by `*` characters.
fn is_end_of_header(line: &[u8]) -> bool {
    line.strip_prefix(END_OF_HEADER_HEAD)
        .is_some_and(|rest| rest.iter().all(|byte| *byte == b'*'))
}

/// The decimal section number of a `**PART<n>;` line.
fn part_number(line: &[u8]) -> Option<u32> {
    let digits = line.strip_prefix(PART_HEAD)?.strip_suffix(b";")?;
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// The key and value of a `KEY=value;` line.
fn entry(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let body = line.strip_suffix(b";")?;
    let split = body.iter().position(|byte| *byte == b'=')?;
    let (key, value) = (&body[..split], &body[split + 1..]);
    (!key.is_empty() && !key.starts_with(b"*")).then_some((key, value))
}

/// The LF- or CR-LF-terminated lines of a byte sequence, with their offsets.
///
/// A line is the bytes before its LF, with one trailing CR removed. The final
/// unterminated bytes form no line.
struct Lines<'a> {
    bytes: &'a [u8],
    /// Byte offset of the next line.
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
        self.position = start + length + 1;
        let line = &rest[..length];
        Some((start, line.strip_suffix(b"\r").unwrap_or(line)))
    }
}

#[cfg(test)]
mod tests;
