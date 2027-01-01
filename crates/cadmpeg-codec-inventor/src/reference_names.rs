// SPDX-License-Identifier: Apache-2.0
//! The model file names in the text of a reference stream.
//!
//! A reference stream stores a text after its length. A name in such a text is
//! stated. Text without a length has no stored start or end, so a name in it is
//! assumed.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::Range;

use cadmpeg_core::decode::{utf16le_lossy, View};
use cadmpeg_core::text::windows_1252_defined;
use cadmpeg_core::CodecError;

/// The most UTF-16 code units in a Windows path.
const LONGEST_PATH: usize = 32_767;

const EXTENSIONS: [&[u8; 4]; 4] = [b".ipt", b".iam", b".ipn", b".idw"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ModelName {
    /// The stored length gives the start and the end of the name.
    Stated(String),
    /// The start, the end or the encoding of the name is the most likely one.
    Assumed(String),
    /// Text without a length that ends as a model file name and is longer than
    /// a path.
    TooLong,
}

/// Gives `found` the model file names in the UTF-16LE text of `bytes` at each
/// alignment, then those in its 8-bit text.
pub(crate) fn read(
    bytes: &[u8],
    mut found: impl FnMut(ModelName) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    for (skipped, width) in [(0, 2), (1, 2), (0, 1)] {
        let units = Units {
            bytes: bytes.get(skipped..).unwrap_or(&[]),
            width,
        };
        let mut run = None;
        for index in 0..=units.len() {
            if units.is_path_unit(index) {
                run.get_or_insert(index);
            } else if let Some(start) = run.take() {
                units.read_run(start..index, &mut found)?;
            }
        }
    }
    Ok(())
}

/// Text code units of one width.
#[derive(Clone, Copy)]
struct Units<'a> {
    bytes: &'a [u8],
    /// 2 for UTF-16LE and 1 for 8-bit text.
    width: usize,
}

impl Units<'_> {
    fn len(&self) -> usize {
        self.bytes.len().checked_div(self.width).unwrap_or(0)
    }

    fn slice(&self, range: Range<usize>) -> Option<&[u8]> {
        let start = range.start.checked_mul(self.width)?;
        let end = range.end.checked_mul(self.width)?;
        self.bytes.get(start..end)
    }

    fn unit(&self, index: usize) -> Option<u16> {
        let unit = self.slice(index..index.checked_add(1)?)?;
        match unit {
            [byte] => Some(u16::from(*byte)),
            _ => View::over_retained(unit).u16_le(),
        }
    }

    /// The `N` units at `start` if each is an ASCII character.
    fn ascii<const N: usize>(&self, start: usize) -> Option<[u8; N]> {
        let mut characters = [0; N];
        for (character, index) in characters.iter_mut().zip(start..) {
            *character = u8::try_from(self.unit(index)?).ok().filter(u8::is_ascii)?;
        }
        Some(characters)
    }

    fn unit_before(&self, index: usize) -> Option<u16> {
        self.unit(index.checked_sub(1)?)
    }

    /// The unit can be in a path: it is no control character, no character that
    /// Windows reserves, no half of a broken surrogate pair and no noncharacter.
    fn is_path_unit(&self, index: usize) -> bool {
        let Some(unit) = self.unit(index) else {
            return false;
        };
        match unit {
            0..=0x1f | 0x7f => false,
            0x22 | 0x2a | 0x3c | 0x3e | 0x3f | 0x7c => false,
            0x80..=0x9f => self.width == 1,
            0xd800..=0xdbff => index
                .checked_add(1)
                .and_then(|next| self.unit(next))
                .is_some_and(|next| matches!(next, 0xdc00..=0xdfff)),
            0xdc00..=0xdfff => self
                .unit_before(index)
                .is_some_and(|before| matches!(before, 0xd800..=0xdbff)),
            0xfdd0..=0xfdef | 0xfffe | 0xffff => false,
            _ => true,
        }
    }

    /// The unit is one of the ASCII characters that most paths consist of. A
    /// binary value next to a text is seldom one of them.
    fn is_plain(&self, index: usize) -> bool {
        self.ascii(index).is_some_and(|[character]| {
            character.is_ascii_alphanumeric() || b"_-./\\: ()".contains(&character)
        })
    }

    /// A text starts at `index`: the stream starts there, or the unit before
    /// ends or encloses a text.
    fn starts_text(&self, index: usize) -> bool {
        self.unit_before(index).is_none_or(|before| {
            matches!(
                before,
                0 | 0x09 | 0x0a | 0x0d | 0x22 | 0x2a | 0x3c | 0x3e | 0x3f | 0x7c
            )
        })
    }

    fn starts_with_drive(&self, index: usize) -> bool {
        matches!(self.ascii(index), Some([letter, b':', b'\\']) if letter.is_ascii_alphabetic())
    }

    fn starts_with_share(&self, index: usize) -> bool {
        self.ascii(index) == Some(*b"\\\\")
    }

    /// A model file extension after at least one unit ends at `end`.
    fn ends_model_name(&self, start: usize, end: usize) -> bool {
        end.checked_sub(4)
            .filter(|dot| *dot > start)
            .and_then(|dot| self.ascii::<4>(dot))
            .is_some_and(|extension| {
                EXTENSIONS
                    .iter()
                    .any(|known| extension.eq_ignore_ascii_case(*known))
            })
    }

    /// The end of the text at `start` that the u16 or the u32 before it counts.
    /// The text is a model file name or the rest of the run that ends at
    /// `run_end`. The count can include a final NUL. `colon` is the first colon
    /// that no drive letter at `start` explains, and a path holds no such colon.
    fn counted_end(&self, start: usize, colon: usize, run_end: usize) -> Option<usize> {
        let before = self.slice(0..start)?;
        let short = before
            .last_chunk::<2>()
            .and_then(|count| View::over_retained(count).u16_le());
        let long = before
            .last_chunk::<4>()
            .and_then(|count| View::over_retained(count).u32_le());
        [short.map(u32::from), long]
            .into_iter()
            .flatten()
            .filter_map(|count| usize::try_from(count).ok())
            .filter(|count| *count <= LONGEST_PATH)
            .filter_map(|count| {
                let end = start.checked_add(count)?;
                let with_nul = end.checked_sub(1) == Some(run_end) && self.unit(run_end) == Some(0);
                Some(if with_nul { run_end } else { end })
            })
            .find(|&end| {
                start < end
                    && end <= run_end
                    && if self.ends_model_name(start, end) {
                        end <= colon
                    } else {
                        end == run_end
                    }
            })
    }

    /// A text of `run` can start at `start` after its count. `free` is the
    /// first unit that no counted text holds. A count of 32 or more is a path
    /// unit itself, so it can be the first unit of the run.
    fn can_follow_count(&self, start: usize, free: usize, run: &Range<usize>) -> bool {
        if start == run.start {
            return true;
        }
        let Some(count) = start.checked_sub(1).filter(|count| *count >= free) else {
            return false;
        };
        if self.starts_with_drive(count) || self.starts_with_share(count) {
            return false;
        }
        count == free
            || count
                .checked_sub(1)
                .is_some_and(|before| !self.is_plain(before))
    }

    fn read_run(
        &self,
        run: Range<usize>,
        found: &mut impl FnMut(ModelName) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        let mut free = run.start;
        let mut colon = run.start;
        for start in run.clone() {
            let after_drive = start.checked_add(2).unwrap_or(run.end);
            if colon < after_drive {
                colon = (after_drive..run.end)
                    .find(|index| self.unit(*index) == Some(u16::from(b':')))
                    .unwrap_or(run.end);
            }
            if start < free || !self.can_follow_count(start, free, &run) {
                continue;
            }
            let Some(end) = self.counted_end(start, colon, run.end) else {
                continue;
            };
            let count = start.checked_sub(1).unwrap_or(start);
            self.read_uncounted(free..count, found)?;
            if self.ends_model_name(start, end) {
                found(self.name(start..end, true))?;
            }
            free = end;
        }
        self.read_uncounted(free..run.end, found)
    }

    /// Reads the names in `text`, path units without a count. A name ends at an
    /// extension that no plain character follows. It starts at its drive, else
    /// where the text starts, else after the last unit that is not plain.
    fn read_uncounted(
        &self,
        text: Range<usize>,
        found: &mut impl FnMut(ModelName) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        let space = Some(u16::from(b' '));
        let mut free = text.start;
        for end in text.start..=text.end {
            if !self.ends_model_name(free, end)
                || (end..text.end)
                    .find(|index| self.unit(*index) != space)
                    .is_some_and(|next| self.is_plain(next))
            {
                continue;
            }
            let start = (free..end)
                .rev()
                .find(|index| self.starts_with_drive(*index))
                .or_else(|| Some(free).filter(|free| self.starts_text(*free)))
                .or_else(|| {
                    let odd = (free..end).rev().find(|index| !self.is_plain(*index))?;
                    let start = odd.checked_add(1)?;
                    self.ends_model_name(start, end).then_some(start)
                })
                .unwrap_or(free);
            let start = (start..end)
                .find(|index| self.unit(*index) != space)
                .unwrap_or(end);
            free = end;
            if !self.ends_model_name(start, end) {
                continue;
            }
            found(if (start..end).len() > LONGEST_PATH {
                ModelName::TooLong
            } else {
                self.name(start..end, false)
            })?;
        }
        Ok(())
    }

    /// The name in `range`. 8-bit text is UTF-8, or Windows-1252 when it is no
    /// UTF-8 text.
    fn name(&self, range: Range<usize>, counted: bool) -> ModelName {
        let bytes = self.slice(range).unwrap_or(&[]);
        let (text, known_encoding) = if self.width == 2 {
            (utf16le_lossy(bytes), true)
        } else if let Ok(text) = std::str::from_utf8(bytes) {
            (text.to_owned(), true)
        } else {
            let character = |byte: &u8| windows_1252_defined(*byte).unwrap_or('\u{fffd}');
            (bytes.iter().map(character).collect(), false)
        };
        if counted && known_encoding {
            ModelName::Stated(text)
        } else {
            ModelName::Assumed(text)
        }
    }
}

#[cfg(test)]
mod tests;
