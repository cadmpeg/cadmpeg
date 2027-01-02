// SPDX-License-Identifier: Apache-2.0
//! Shared byte-order assembly and byte-slice search over decode data.
//!
//! Empty needles are never a match. That matches the codec helpers this
//! module replaces and avoids `memchr`'s empty-needle-at-zero behavior.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// Assemble a 16-bit little-endian integer from an exact byte array.
pub const fn assemble_u16_le(bytes: [u8; 2]) -> u16 {
    // endian-exception: reconstructed-scalar
    u16::from_le_bytes(bytes)
}

/// Assemble a 16-bit big-endian integer from an exact byte array.
pub const fn assemble_u16_be(bytes: [u8; 2]) -> u16 {
    // endian-exception: reconstructed-scalar
    u16::from_be_bytes(bytes)
}

/// Assemble a 24-bit little-endian integer from an exact byte array.
pub const fn assemble_u24_le(bytes: [u8; 3]) -> u32 {
    // endian-exception: reconstructed-scalar
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0])
}

/// Assemble a 24-bit big-endian integer from an exact byte array.
pub const fn assemble_u24_be(bytes: [u8; 3]) -> u32 {
    // endian-exception: reconstructed-scalar
    u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]])
}

/// Assemble a 32-bit little-endian integer from an exact byte array.
pub const fn assemble_u32_le(bytes: [u8; 4]) -> u32 {
    // endian-exception: reconstructed-scalar
    u32::from_le_bytes(bytes)
}

/// Assemble a 32-bit big-endian integer from an exact byte array.
pub const fn assemble_u32_be(bytes: [u8; 4]) -> u32 {
    // endian-exception: reconstructed-scalar
    u32::from_be_bytes(bytes)
}

/// Assemble a 64-bit little-endian integer from an exact byte array.
pub const fn assemble_u64_le(bytes: [u8; 8]) -> u64 {
    // endian-exception: reconstructed-scalar
    u64::from_le_bytes(bytes)
}

/// Assemble a 64-bit big-endian integer from an exact byte array.
pub const fn assemble_u64_be(bytes: [u8; 8]) -> u64 {
    // endian-exception: reconstructed-scalar
    u64::from_be_bytes(bytes)
}

/// Assemble an IEEE-754 binary32 value from exact little-endian bytes.
pub const fn assemble_f32_le(bytes: [u8; 4]) -> f32 {
    f32::from_bits(assemble_u32_le(bytes))
}

/// Assemble an IEEE-754 binary32 value from exact big-endian bytes.
pub const fn assemble_f32_be(bytes: [u8; 4]) -> f32 {
    f32::from_bits(assemble_u32_be(bytes))
}

/// Assemble an IEEE-754 binary64 value from exact little-endian bytes.
pub const fn assemble_f64_le(bytes: [u8; 8]) -> f64 {
    f64::from_bits(assemble_u64_le(bytes))
}

/// Assemble an IEEE-754 binary64 value from exact big-endian bytes.
pub const fn assemble_f64_be(bytes: [u8; 8]) -> f64 {
    f64::from_bits(assemble_u64_be(bytes))
}

/// First offset of `byte` in `haystack`.
pub fn find_byte(haystack: &[u8], byte: u8) -> Option<usize> {
    memchr::memchr(byte, haystack)
}

/// First offset of `byte` in `haystack[start..end]`, returned as an absolute offset.
pub fn find_byte_in(haystack: &[u8], byte: u8, start: usize, end: usize) -> Option<usize> {
    let window = haystack.get(start..end)?;
    memchr::memchr(byte, window).and_then(|relative| start.checked_add(relative))
}

/// First offset of `needle` in `haystack`, or `None` when `needle` is empty.
pub fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    memchr::memmem::find(haystack, needle)
}

/// Last offset of `needle` in `haystack`, or `None` when `needle` is empty.
pub fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    memchr::memmem::rfind(haystack, needle)
}

/// Last offset of `needle` in `haystack[start..end]`, returned as an absolute offset.
pub fn rfind_in(haystack: &[u8], needle: &[u8], start: usize, end: usize) -> Option<usize> {
    let window = haystack.get(start..end)?;
    rfind(window, needle).and_then(|relative| start.checked_add(relative))
}

/// Slice equality in a `const` context.
pub const fn bytes_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        match index.checked_add(1) {
            Some(next) => index = next,
            None => return false,
        }
    }
    true
}

/// First offset of `needle` at or after `from`, or `None` when `needle` is empty.
pub fn find_from(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let tail = haystack.get(from..)?;
    find(tail, needle).and_then(|relative| from.checked_add(relative))
}

/// First offset of `needle` in `haystack[start..end]`, returned as an absolute offset.
pub fn find_in(haystack: &[u8], needle: &[u8], start: usize, end: usize) -> Option<usize> {
    let window = haystack.get(start..end)?;
    find(window, needle).and_then(|relative| start.checked_add(relative))
}

/// Whether `needle` occurs in `haystack`. Empty needles are absent.
pub fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    find(haystack, needle).is_some()
}

/// Offsets of every non-overlapping occurrence of `needle`.
///
/// An empty needle yields no offsets.
pub fn find_iter<'a>(haystack: &'a [u8], needle: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    let search = if needle.is_empty() {
        None
    } else {
        Some(memchr::memmem::find_iter(haystack, needle))
    };
    search.into_iter().flatten()
}

/// Return `items[*at..*at + len]` and advance `*at`, distinguishing overflow from truncation.
pub fn take_at_checked<'a, T>(
    items: &'a [T],
    at: &mut usize,
    len: usize,
) -> Result<&'a [T], RangeError> {
    let range = take_range(at, len, items.len())?;
    items.get(range).ok_or(RangeError::Truncated)
}

/// Return `*at..*at + len` and advance `*at`, when the range ends at or before `limit`.
pub fn take_range(
    at: &mut usize,
    len: usize,
    limit: usize,
) -> Result<std::ops::Range<usize>, RangeError> {
    let end = at.checked_add(len).ok_or(RangeError::Overflow)?;
    if end > limit {
        return Err(RangeError::Truncated);
    }
    Ok(std::mem::replace(at, end)..end)
}

/// Return `items[*at..*at + len]` and advance `*at`, or `None` on overflow or truncation.
pub fn take_at<'a, T>(items: &'a [T], at: &mut usize, len: usize) -> Option<&'a [T]> {
    take_at_checked(items, at, len).ok()
}

/// Split the first `len` items off `items`, which changes only on success.
pub fn take_front<'a, T>(items: &mut &'a [T], len: usize) -> Option<&'a [T]> {
    let mut at = 0;
    let front = take_at(items, &mut at, len)?;
    *items = items.get(at..)?;
    Some(front)
}

/// Why an in-place byte write was refused without changing the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeError {
    /// The offset does not fit in `usize`.
    AddressSpace,
    /// Adding the field width to the offset overflowed `usize`.
    Overflow,
    /// The byte range extends past the buffer.
    Truncated,
}

impl std::fmt::Display for RangeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::AddressSpace => "exceeds address space",
            Self::Overflow => "offset overflows",
            Self::Truncated => "is truncated",
        })
    }
}

/// Return the mutable range `offset..offset + len` inside `items`.
pub fn slot_mut<T>(items: &mut [T], offset: usize, len: usize) -> Result<&mut [T], RangeError> {
    let end = offset.checked_add(len).ok_or(RangeError::Overflow)?;
    items.get_mut(offset..end).ok_or(RangeError::Truncated)
}

/// Return the mutable byte range of `len` bytes at a `u64` offset.
pub fn slot_mut_at(bytes: &mut [u8], offset: u64, len: usize) -> Result<&mut [u8], RangeError> {
    let start = usize::try_from(offset).map_err(|_| RangeError::AddressSpace)?;
    slot_mut(bytes, start, len)
}

/// Copy `value` into `bytes` at `offset` if the full range fits.
pub fn overwrite(bytes: &mut [u8], offset: usize, value: &[u8]) -> Result<(), RangeError> {
    slot_mut(bytes, offset, value.len())?.copy_from_slice(value);
    Ok(())
}

/// Copy `value` into `bytes` at a `u64` offset if the full range fits.
pub fn overwrite_at(bytes: &mut [u8], offset: u64, value: &[u8]) -> Result<(), RangeError> {
    slot_mut_at(bytes, offset, value.len())?.copy_from_slice(value);
    Ok(())
}

/// Why a fixed-width in-place replacement was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixedWriteError {
    /// The replacement byte length differs from the stored length.
    Resize,
    /// The stored range could not be written in place.
    Range(RangeError),
}

/// Copy `value` into `bytes` at `offset` only when its byte length equals `stored_len`.
pub fn replace_same_length(
    bytes: &mut [u8],
    offset: u64,
    stored_len: usize,
    value: &[u8],
) -> Result<(), FixedWriteError> {
    if value.len() != stored_len {
        return Err(FixedWriteError::Resize);
    }
    overwrite_at(bytes, offset, value).map_err(FixedWriteError::Range)
}

/// A source text copied forward while ranges of it are replaced, for a writer
/// that appends each replacement itself. [`splice_str`] takes replacements
/// that are already built.
pub struct TextRewrite<'a> {
    source: &'a str,
    out: Option<String>,
    copied: usize,
}

impl<'a> TextRewrite<'a> {
    /// Start a rewrite of `source`.
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            out: None,
            copied: 0,
        }
    }

    /// Drop `range` of the source and return the output, which holds all that
    /// precedes it; the caller appends the replacement.
    ///
    /// # Errors
    ///
    /// Refuses, and changes nothing, a range outside the source, before the
    /// end of the previous one, or splitting a character.
    pub fn replace(&mut self, range: std::ops::Range<usize>) -> Result<&mut String, SpliceError> {
        if !self.source.is_char_boundary(range.start) || !self.source.is_char_boundary(range.end) {
            return Err(SpliceError::Utf8);
        }
        let gap = gap_before(&range, self.source.len(), &mut self.copied)?;
        let out = self
            .out
            .get_or_insert_with(|| String::with_capacity(self.source.len()));
        out.push_str(&self.source[gap]);
        Ok(out)
    }

    /// The rewritten text, or `None` when nothing was replaced.
    pub fn finish(self) -> Option<String> {
        let mut out = self.out?;
        out.push_str(&self.source[self.copied..]);
        Some(out)
    }
}

/// One replacement over a byte range of the original source buffer.
pub struct Splice<'a> {
    /// Range in the original source buffer to replace.
    pub range: std::ops::Range<usize>,
    /// Replacement bytes.
    pub with: std::borrow::Cow<'a, [u8]>,
}

/// Why a set of source-relative splices could not be applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpliceError {
    /// A range is inverted (`start > end`) or extends past the source buffer.
    OutOfBounds,
    /// Two ranges overlap.
    Overlap,
    /// A boundary or replacement breaks UTF-8 validity.
    Utf8,
}

impl std::fmt::Display for SpliceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::OutOfBounds => "splice range is inverted or past the source",
            Self::Overlap => "splice ranges overlap",
            Self::Utf8 => "splice breaks UTF-8",
        })
    }
}

impl std::error::Error for SpliceError {}

/// The source range that a forward copy keeps before `range`, the next range
/// that it replaces. `copied` moves to the end of `range`.
fn gap_before(
    range: &std::ops::Range<usize>,
    source_len: usize,
    copied: &mut usize,
) -> Result<std::ops::Range<usize>, SpliceError> {
    if range.start > range.end || range.end > source_len {
        return Err(SpliceError::OutOfBounds);
    }
    if range.start < *copied {
        return Err(SpliceError::Overlap);
    }
    let gap = *copied..range.start;
    *copied = range.end;
    Ok(gap)
}

/// Apply source-relative byte replacements in one forward pass, refusing
/// out-of-bounds, inverted, or overlapping ranges.
pub fn splice(source: &[u8], edits: &mut [Splice<'_>]) -> Result<Vec<u8>, SpliceError> {
    edits.sort_unstable_by_key(|edit| (edit.range.start, edit.range.end));
    let mut out = Vec::new();
    drop(out.try_reserve_exact(source.len()));
    let mut copied = 0;
    for edit in edits.iter() {
        let gap = gap_before(&edit.range, source.len(), &mut copied)?;
        let chunk = source.get(gap).ok_or(SpliceError::OutOfBounds)?;
        out.extend_from_slice(chunk);
        out.extend_from_slice(&edit.with);
    }
    let tail = source.get(copied..).ok_or(SpliceError::OutOfBounds)?;
    out.extend_from_slice(tail);
    Ok(out)
}

/// Apply source-relative UTF-8 replacements via [`splice`].
pub fn splice_str(source: &str, edits: &mut [Splice<'_>]) -> Result<String, SpliceError> {
    if edits
        .iter()
        .any(|edit| edit.range.start > edit.range.end || edit.range.end > source.len())
    {
        return Err(SpliceError::OutOfBounds);
    }
    if edits.iter().any(|edit| {
        !source.is_char_boundary(edit.range.start) || !source.is_char_boundary(edit.range.end)
    }) {
        return Err(SpliceError::Utf8);
    }
    let bytes = splice(source.as_bytes(), edits)?;
    String::from_utf8(bytes).map_err(|_| SpliceError::Utf8)
}

#[cfg(test)]
mod tests {
    use super::{
        contains, find, find_from, find_in, find_iter, overwrite, overwrite_at,
        replace_same_length, splice, splice_str, take_at, take_range, FixedWriteError, RangeError,
        Splice, SpliceError, TextRewrite,
    };
    use std::borrow::Cow;

    #[test]
    fn empty_needle_is_never_a_match() {
        assert_eq!(find(b"abc", b""), None);
        assert_eq!(find_from(b"abc", b"", 1), None);
        assert_eq!(find_in(b"abc", b"", 0, 3), None);
        assert!(!contains(b"abc", b""));
        assert_eq!(
            find_iter(b"abc", b"").collect::<Vec<_>>(),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn text_rewrite_replaces_ascending_ranges() {
        assert_eq!(TextRewrite::new("abcdef").finish(), None);
        let mut rewrite = TextRewrite::new("abcdéf");
        rewrite.replace(1..2).unwrap().push('X');
        assert_eq!(rewrite.replace(1..3), Err(SpliceError::Overlap));
        assert_eq!(rewrite.replace(3..5), Err(SpliceError::Utf8));
        assert_eq!(rewrite.replace(9..9), Err(SpliceError::Utf8));
        rewrite.replace(3..4).unwrap().push_str("YZ");
        assert_eq!(rewrite.finish().as_deref(), Some("aXcYZéf"));
    }

    #[test]
    fn take_at_advances_and_rejects_overflow_or_short_slice() {
        let mut at = 1;
        assert_eq!(take_at(b"abcd", &mut at, 2), Some(b"bc".as_slice()));
        assert_eq!(at, 3);
        assert_eq!(take_at(b"abcd", &mut at, 2), None);
        assert_eq!(at, 3);
        let mut max = usize::MAX;
        assert_eq!(take_at(b"a", &mut max, 1), None);
    }

    #[test]
    fn take_range_stops_at_the_limit_and_stays_on_refusal() {
        let mut at = 2;
        assert_eq!(take_range(&mut at, 3, 5), Ok(2..5));
        assert_eq!(take_range(&mut at, 1, 5), Err(RangeError::Truncated));
        assert_eq!(
            take_range(&mut at, usize::MAX, 5),
            Err(RangeError::Overflow)
        );
        assert_eq!(at, 5);
    }

    #[test]
    fn overwrite_and_replace_same_length_check_bounds_and_width() {
        let mut buf = [0_u8; 6];
        overwrite(&mut buf, 2, b"ab").unwrap();
        assert_eq!(&buf, &[0, 0, b'a', b'b', 0, 0]);
        assert_eq!(
            overwrite(&mut buf, usize::MAX, b"x"),
            Err(RangeError::Overflow)
        );
        assert_eq!(overwrite(&mut buf, 5, b"xy"), Err(RangeError::Truncated));
        assert_eq!(
            overwrite_at(&mut buf, u64::MAX, b"x"),
            Err(RangeError::Overflow)
        );
        assert_eq!(
            replace_same_length(&mut buf, 2, 2, b"xyz"),
            Err(FixedWriteError::Resize)
        );
        replace_same_length(&mut buf, 2, 2, b"cd").unwrap();
        assert_eq!(&buf, &[0, 0, b'c', b'd', 0, 0]);
    }

    #[test]
    fn splice_sorts_rejects_overlap_and_checks_utf8() {
        let mut edits = [
            Splice {
                range: 4..5,
                with: Cow::Borrowed(b"!"),
            },
            Splice {
                range: 0..2,
                with: Cow::Borrowed(b"HI"),
            },
        ];
        assert_eq!(splice(b"hello", &mut edits).unwrap(), b"HIll!");
        let mut overlap = [
            Splice {
                range: 1..3,
                with: Cow::Borrowed(b"x"),
            },
            Splice {
                range: 2..4,
                with: Cow::Borrowed(b"y"),
            },
        ];
        assert_eq!(splice(b"abcd", &mut overlap), Err(SpliceError::Overlap));
        let mut bad = [Splice {
            range: 0..1,
            with: Cow::Borrowed(b"x"),
        }];
        assert_eq!(splice_str("é", &mut bad), Err(SpliceError::Utf8));
        let (start, end) = (2, 1);
        let mut oob = [Splice {
            range: start..end,
            with: Cow::Borrowed(b""),
        }];
        assert_eq!(splice(b"ab", &mut oob), Err(SpliceError::OutOfBounds));
        let mut past_end = [Splice {
            range: 0..10,
            with: Cow::Borrowed(b"x"),
        }];
        assert_eq!(
            splice_str("ab", &mut past_end),
            Err(SpliceError::OutOfBounds)
        );
    }
}
