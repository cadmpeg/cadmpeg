// SPDX-License-Identifier: Apache-2.0
//! The model file names in the text of a reference stream.
//!
//! A reference stream stores a text after its length. The record layouts are
//! not known, so a name is found by a value that counts its code units. The
//! name is stated only if that value cannot be a letter of the text. Each other
//! name is the most likely of its readings and is assumed.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::Range;

use cadmpeg_core::decode::{utf16le_lossy, View};
use cadmpeg_core::text::windows_1252_defined;

/// The most UTF-16 code units in a Windows path.
const LONGEST_PATH: usize = 32_767;

const EXTENSIONS: [&[u8; 4]; 4] = [b".ipt", b".iam", b".ipn", b".idw"];

const SPACE: Option<u16> = Some(0x20);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ModelName {
    /// The bytes allow no other reading of the name.
    Stated(String),
    /// The start, the end or the encoding of the name is the most likely one.
    Assumed(String),
    /// Text without a length that ends as a model file name and is longer than
    /// a path.
    TooLong,
}

/// A key that two paths share if they differ only in the case of letters. A
/// letter has another case only if the two map to each other one to one.
pub(crate) fn path_key(path: &str) -> String {
    fn single(mut letters: impl Iterator<Item = char>) -> Option<char> {
        letters.next().filter(|_| letters.next().is_none())
    }
    path.chars()
        .map(|letter| {
            single(letter.to_uppercase())
                .filter(|upper| single(upper.to_lowercase()) == Some(letter))
                .unwrap_or(letter)
        })
        .collect()
}

/// Gives `found` the model file names in the UTF-16LE text of `bytes` at each
/// alignment, then those in its 8-bit text.
pub(crate) fn read<E>(
    bytes: &[u8],
    mut found: impl FnMut(ModelName) -> Result<(), E>,
) -> Result<(), E> {
    let has_counts = each_run(bytes, |units, run| {
        if units.shows_count(&run) {
            return Err(());
        }
        Ok(())
    })
    .is_err();
    each_run(bytes, |units, run| {
        units.read_run(&run, has_counts, &mut found)
    })
}

/// Gives `read` each longest range of path units.
fn each_run<'a, E>(
    bytes: &'a [u8],
    mut read: impl FnMut(Units<'a>, Range<usize>) -> Result<(), E>,
) -> Result<(), E> {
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
                read(units, start..index)?;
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

/// A model file name that a value counts.
struct Counted {
    name: Range<usize>,
    /// The bytes allow no other start of the name.
    certain: bool,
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

    /// The start of `text` is the start of a text: the stream starts there, the
    /// unit before is a NUL or a character that encloses a text, or the value
    /// before counts `text`.
    fn is_whole(&self, text: &Range<usize>) -> bool {
        self.unit_before(text.start)
            .is_none_or(|before| matches!(before, 0 | 0x22 | 0x2a | 0x3c | 0x3e | 0x3f | 0x7c))
            || self.values_before(text.start).contains(&Some(text.len()))
    }

    fn starts_with_drive(&self, index: usize) -> bool {
        matches!(self.ascii(index), Some([letter, b':', b'\\']) if letter.is_ascii_alphabetic())
    }

    /// A path starts at `index` with its drive or its share. No text of a path
    /// stands before these.
    fn starts_with_root(&self, index: usize) -> bool {
        self.starts_with_drive(index) || self.ascii(index) == Some(*b"\\\\")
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

    /// The end of the model file name at `start` whose text has `length` units.
    /// The length can include spaces after the name and a final NUL.
    fn name_end(&self, start: usize, length: usize, run_end: usize) -> Option<usize> {
        let mut end = start.checked_add(length)?;
        if end.checked_sub(1) == Some(run_end) && self.unit(run_end) == Some(0) {
            end = run_end;
        }
        if end > run_end || length > LONGEST_PATH {
            return None;
        }
        while start < end && self.unit_before(end) == SPACE {
            end = end.checked_sub(1)?;
        }
        self.ends_model_name(start, end).then_some(end)
    }

    /// The u16 and the u32 before `start`.
    fn values_before(&self, start: usize) -> [Option<usize>; 2] {
        let before = self.slice(0..start).unwrap_or(&[]);
        let short = before
            .last_chunk::<2>()
            .and_then(|value| View::over_retained(value).u16_le());
        let long = before
            .last_chunk::<4>()
            .and_then(|value| View::over_retained(value).u32_le());
        [
            short.map(usize::from),
            long.and_then(|value| usize::try_from(value).ok()),
        ]
    }

    /// The unit at `index` as a count. A count of 32 or more is a path unit
    /// itself, so it can be in the same run as its text.
    fn count(&self, index: usize) -> Option<usize> {
        self.unit(index)
            .filter(|_| self.width == 2)
            .map(usize::from)
    }

    /// The unit at `index` counts a model file name after it.
    fn counted_end(&self, index: usize, run_end: usize) -> Option<usize> {
        self.name_end(index.checked_add(1)?, self.count(index)?, run_end)
    }

    /// A value before a text of `run` is its length. A shorter text can have its
    /// length before it by accident.
    fn shows_count(&self, run: &Range<usize>) -> bool {
        const SHORTEST: usize = 4;
        (self.width == 2
            && run.len() >= SHORTEST
            && self.values_before(run.start).contains(&Some(run.len())))
            || self
                .counted_before_run(run)
                .is_some_and(|counted| self.continuation(counted.name.end, run.end).is_none())
            || run.clone().skip(1).any(|start| {
                self.starts_with_root(start)
                    && start
                        .checked_sub(1)
                        .is_some_and(|count| self.counted_end(count, run.end).is_some())
            })
    }

    /// The start nearest to `end` that the units from `start` count: a unit
    /// that few paths hold is more likely a count than a letter.
    fn nearest_start(&self, mut start: usize, end: usize, run_end: usize) -> usize {
        while let Some(next) = start
            .checked_add(1)
            .filter(|next| !self.is_plain(start) || self.starts_with_root(*next))
            .filter(|_| self.counted_end(start, run_end) == Some(end))
        {
            start = next;
        }
        start
    }

    /// The name at the start of `run` that the value before the run counts.
    fn counted_before_run(&self, run: &Range<usize>) -> Option<Counted> {
        let end = self
            .values_before(run.start)
            .into_iter()
            .flatten()
            .find_map(|length| self.name_end(run.start, length, run.end))?;
        let start = self.nearest_start(run.start, end, run.end);
        let plain = run.clone().find(|index| self.is_plain(*index));
        let other_count = (run.start..end)
            .take_while(|index| plain.is_none_or(|plain| *index <= plain))
            .any(|index| self.counted_end(index, run.end) == Some(end));
        Some(Counted {
            name: start..end,
            certain: self.starts_with_root(start) || !other_count,
        })
    }

    /// The first plain unit after `end` and its spaces that continues the text.
    fn continuation(&self, end: usize, text_end: usize) -> Option<usize> {
        (end..text_end)
            .find(|index| self.unit(*index) != SPACE)
            .filter(|next| self.is_plain(*next) && !self.starts_with_drive(*next))
    }

    /// Reads the names in `run`, path units without a gap. A counted text that
    /// is no model file name only shows where the next count stands. A plain unit
    /// before a name is its count if it stands directly after a counted text or
    /// `has_counts` tells that the stream shows other counts.
    fn read_run<E>(
        &self,
        run: &Range<usize>,
        has_counts: bool,
        found: &mut impl FnMut(ModelName) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut free = run.start;
        let mut binary = true;
        let [label, _] = self.values_before(run.start);
        let mut text_ends: Vec<usize> = label
            .filter(|length| *length > 0)
            .and_then(|length| run.start.checked_add(length))
            .into_iter()
            .collect();
        let mut later_end = run.start..run.start;
        for start in run.clone() {
            let before = start.checked_sub(1).filter(|_| start > run.start);
            let counted = if let Some(count) = before {
                if count < free {
                    continue;
                }
                let after_text = text_ends.contains(&count);
                let after_binary = binary;
                binary &= !self.is_plain(count);
                if self.starts_with_root(count)
                    || !(after_text || after_binary || self.starts_with_root(start))
                {
                    continue;
                }
                let end = self.counted_end(count, run.end);
                // A name without a count does not end before a plain unit.
                let likely = has_counts
                    || !self.is_plain(count)
                    || end.is_some_and(|end| self.continuation(end, run.end).is_some());
                let Some(end) = end else {
                    if after_text || (count == free && likely) {
                        text_ends.retain(|end| *end > count);
                        text_ends.extend(self.count(count).and_then(|n| start.checked_add(n)));
                    }
                    continue;
                };
                if !(after_text || likely || self.starts_with_root(start)) {
                    continue;
                }
                let start = self.nearest_start(start, end, run.end);
                let rooted = self.starts_with_root(start);
                // A path that starts before the count goes on to the same end.
                if !rooted && (free..count).any(|index| self.starts_with_root(index)) {
                    continue;
                }
                Counted {
                    name: start..end,
                    certain: rooted,
                }
            } else if let Some(counted) = self.counted_before_run(run) {
                counted
            } else {
                continue;
            };
            let Counted { name, mut certain } = counted;
            if name
                .clone()
                .skip(1)
                .any(|index| self.starts_with_drive(index))
            {
                continue;
            }
            if self.continuation(name.end, run.end).is_some() {
                if self.counted_end(name.end, run.end).is_some() {
                    certain &= name
                        .end
                        .checked_add(1)
                        .is_some_and(|next| self.starts_with_root(next));
                } else {
                    if !later_end.contains(&name.end) {
                        let end = (name.end..=run.end).skip(1).find(|end| {
                            self.ends_model_name(name.start, *end)
                                && self.continuation(*end, run.end).is_none()
                        });
                        later_end = name.end..end.unwrap_or(run.end);
                    }
                    if self.ends_model_name(name.start, later_end.end) {
                        let one_name = (name.end..later_end.end)
                            .all(|index| self.is_plain(index) && !self.starts_with_drive(index));
                        if one_name {
                            continue;
                        }
                        certain = false;
                    }
                }
            }
            self.read_uncounted(free..before.unwrap_or(start), found)?;
            free = name.end;
            binary = true;
            text_ends = vec![free];
            self.give(name, certain, found)?;
        }
        self.read_uncounted(free..run.end, found)
    }

    /// Reads the names in `text`, path units without a count. A name ends at an
    /// extension that no plain character follows. It starts at its drive, else
    /// where the text starts, else after the last unit that is not plain. Units
    /// that are not plain and have no plain unit before them are binary data.
    fn read_uncounted<E>(
        &self,
        text: Range<usize>,
        found: &mut impl FnMut(ModelName) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut free = text.start;
        for end in text.start..=text.end {
            if !self.ends_model_name(free, end) || self.continuation(end, text.end).is_some() {
                continue;
            }
            let after_odd = || {
                let odd = (free..end).rev().find(|index| !self.is_plain(*index))?;
                let start = (odd..end)
                    .skip(1)
                    .find(|index| self.unit(*index) != SPACE)?;
                let in_text = free == text.start
                    && self.is_whole(&text)
                    && (free..odd).any(|index| self.is_plain(index))
                    && self.counted_end(odd, text.end) != Some(end)
                    && !self.starts_with_root(start);
                (self.ends_model_name(start, end) && !in_text).then_some(start)
            };
            let start = (free..end)
                .rev()
                .find(|index| self.starts_with_drive(*index))
                .or_else(after_odd)
                .unwrap_or(free);
            free = end;
            self.give(start..end, false, found)?;
        }
        Ok(())
    }

    /// Gives `found` the name in `range` without the spaces before it.
    fn give<E>(
        &self,
        range: Range<usize>,
        certain: bool,
        found: &mut impl FnMut(ModelName) -> Result<(), E>,
    ) -> Result<(), E> {
        let start = range
            .clone()
            .find(|index| self.unit(*index) != SPACE)
            .unwrap_or(range.end);
        if !self.ends_model_name(start, range.end) {
            return Ok(());
        }
        found(if (start..range.end).len() > LONGEST_PATH {
            ModelName::TooLong
        } else {
            self.name(start..range.end, certain)
        })
    }

    /// The name in `range`. 8-bit text is UTF-8, or Windows-1252 when it is no
    /// UTF-8 text.
    fn name(&self, range: Range<usize>, certain: bool) -> ModelName {
        let bytes = self.slice(range).unwrap_or(&[]);
        let (text, known_encoding) = if self.width == 2 {
            (utf16le_lossy(bytes), true)
        } else if let Ok(text) = std::str::from_utf8(bytes) {
            (text.to_owned(), true)
        } else {
            let character = |byte: &u8| windows_1252_defined(*byte).unwrap_or('\u{fffd}');
            (bytes.iter().map(character).collect(), false)
        };
        if certain && known_encoding {
            ModelName::Stated(text)
        } else {
            ModelName::Assumed(text)
        }
    }
}

#[cfg(test)]
mod tests;
