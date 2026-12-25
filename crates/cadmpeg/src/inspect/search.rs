// SPDX-License-Identifier: Apache-2.0
//! Byte-pattern search and printable-string extraction.
use std::num::NonZeroUsize;

mod pattern;
use pattern::{Pattern, PatternByte};

/// Parses a hexadecimal search pattern.
///
/// Digits are read in pairs. `??` matches any byte. Whitespace between pairs is
/// ignored, so `4d 5a ?? 00` and `4d5a??00` are the same pattern.
///
/// # Errors
///
/// Returns a message when the pattern is empty, holds a character that is
/// neither a hexadecimal digit nor `?`, mixes a digit with `?` inside one pair,
/// or ends on a half byte.
pub(super) fn parse_pattern(text: &str) -> Result<Pattern, String> {
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    if !chars.len().is_multiple_of(2) {
        return Err(format!(
            "pattern `{text}` has {} hexadecimal digits; byte patterns need an even count",
            chars.len()
        ));
    }
    let mut pattern = Vec::new();
    for pair in chars.chunks(2) {
        let (high, low) = (pair[0], pair[1]);
        match (high, low) {
            ('?', '?') => pattern.push(None),
            ('?', _) | (_, '?') => {
                return Err(format!(
                    "pattern `{text}`: `{high}{low}` mixes a wildcard with a digit; \
                     a wildcard covers a whole byte and is written `??`"
                ))
            }
            _ => {
                let high = hex_digit(high, text)?;
                let low = hex_digit(low, text)?;
                pattern.push(Some(high << 4 | low));
            }
        }
    }
    Pattern::new(pattern)
}

fn hex_digit(c: char, text: &str) -> Result<u8, String> {
    c.to_digit(16)
        .and_then(|value| u8::try_from(value).ok())
        .ok_or_else(|| format!("pattern `{text}`: `{c}` is not a hexadecimal digit or `?`"))
}

/// Encodes an ASCII search term, rejecting anything outside 7-bit ASCII.
///
/// # Errors
///
/// Returns a message when the term is empty or holds a non-ASCII character.
pub(super) fn ascii_pattern(text: &str) -> Result<Pattern, String> {
    if !text.is_ascii() {
        return Err(format!(
            "`{text}` is not ASCII; use --encoding utf16le or --encoding hex for other encodings"
        ));
    }
    Pattern::new(text.bytes().map(Some).collect()).map_err(|_| "empty ASCII search term".into())
}

/// Encodes a search term as UTF-16LE code units.
///
/// # Errors
///
/// Returns a message when the term is empty.
pub(super) fn utf16le_pattern(text: &str) -> Result<Pattern, String> {
    Pattern::new(
        text.encode_utf16()
            .flat_map(u16::to_le_bytes)
            .map(Some)
            .collect(),
    )
    .map_err(|_| "empty UTF-16LE search term".into())
}

/// Returns every offset in `haystack` where `pattern` matches, in order.
///
/// `limit` caps the number of reported offsets; `None` reports all of them. The
/// match is byte exact except at wildcard positions.
pub(super) fn find_all(
    haystack: &[u8],
    pattern: &Pattern,
    limit: Option<NonZeroUsize>,
) -> Vec<u64> {
    let mut hits = Vec::new();
    if haystack.len() < pattern.len() {
        return hits;
    }
    // Anchoring on a fixed byte lets `memchr` skip most of the file when the
    // pattern does not start with a wildcard.
    let anchor = pattern
        .bytes()
        .iter()
        .enumerate()
        .find_map(|(index, byte)| byte.map(|byte| (index, byte)));
    let last_start = haystack.len() - pattern.len();
    let mut start = 0usize;
    while start <= last_start {
        let candidate = match anchor {
            Some((index, byte)) => match memchr::memchr(byte, &haystack[start + index..]) {
                Some(found) => start + found,
                None => break,
            },
            None => start,
        };
        if candidate > last_start {
            break;
        }
        if matches_at(haystack, candidate, pattern.bytes()) {
            hits.push(cadmpeg_core::decode::u64_from_index(candidate));
            if limit.is_some_and(|max| hits.len() >= max.get()) {
                break;
            }
        }
        start = candidate + 1;
    }
    hits
}

fn matches_at(haystack: &[u8], at: usize, pattern: &[PatternByte]) -> bool {
    pattern
        .iter()
        .zip(&haystack[at..at + pattern.len()])
        .all(|(expected, actual)| expected.is_none_or(|byte| byte == *actual))
}

/// Concrete character encoding of one extracted string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::inspect) enum StringEncoding {
    /// A run of printable single-byte ASCII.
    Ascii,
    /// A run of printable ASCII widened to UTF-16LE code units.
    Utf16le,
}

impl StringEncoding {
    /// Returns the label printed next to each extracted string.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Ascii => "ascii",
            Self::Utf16le => "utf16le",
        }
    }
}

/// Character encodings selected for one string-extraction scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(super) enum StringScan {
    /// Runs of printable single-byte ASCII.
    Ascii,
    /// Runs of printable ASCII widened to UTF-16LE code units.
    Utf16le,
    /// Both of the above, merged and sorted by offset.
    Both,
}

/// One printable run found in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::inspect) struct FoundString {
    /// Offset of the first byte of the run.
    pub(super) offset: u64,
    /// Encoding the run was read in.
    pub(super) encoding: StringEncoding,
    /// The decoded text.
    pub(super) text: String,
}

/// Extracts printable runs of at least `min_len` characters.
///
/// Runs are maximal: a longer run is never reported as several shorter ones. For
/// [`StringScan::Both`] the ASCII and UTF-16LE passes run independently and
/// the results are sorted by offset, so a UTF-16LE run is also visible as the
/// ASCII characters interleaved with its zero bytes only when those characters
/// themselves form a long enough ASCII run.
pub(super) fn extract_strings(
    bytes: &[u8],
    min_len: NonZeroUsize,
    encoding: StringScan,
) -> Vec<FoundString> {
    let min_len = min_len.get();
    let mut found = match encoding {
        StringScan::Ascii => encoded_runs(bytes, min_len, StringEncoding::Ascii),
        StringScan::Utf16le => encoded_runs(bytes, min_len, StringEncoding::Utf16le),
        StringScan::Both => {
            let mut all = encoded_runs(bytes, min_len, StringEncoding::Ascii);
            all.extend(encoded_runs(bytes, min_len, StringEncoding::Utf16le));
            all
        }
    };
    found.sort_by_key(|item| (item.offset, item.text.len()));
    found
}

const fn is_printable(byte: u8) -> bool {
    byte.is_ascii_graphic() || byte == b' ' || byte == b'\t'
}

fn encoded_runs(bytes: &[u8], min_len: usize, encoding: StringEncoding) -> Vec<FoundString> {
    // A code unit is one ASCII byte, then zero bytes up to the unit width.
    let width = match encoding {
        StringEncoding::Ascii => 1,
        StringEncoding::Utf16le => 2,
    };
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut run = String::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let unit = bytes
            .get(index..index + width)
            .filter(|unit| is_printable(unit[0]) && unit[1..].iter().all(|&byte| byte == 0));
        if let Some(unit) = unit {
            if run.is_empty() {
                start = index;
            }
            run.push(char::from(unit[0]));
            index += width;
            continue;
        }
        if long_enough(&run, min_len) {
            out.push(FoundString {
                offset: cadmpeg_core::decode::u64_from_index(start),
                encoding,
                text: std::mem::take(&mut run),
            });
        } else {
            run.clear();
        }
        index += 1;
    }
    if long_enough(&run, min_len) {
        out.push(FoundString {
            offset: cadmpeg_core::decode::u64_from_index(start),
            encoding,
            text: run,
        });
    }
    out
}

/// Reports whether the pending run is long enough to emit.
fn long_enough(run: &str, min_len: usize) -> bool {
    run.chars().count() >= min_len
}

/// Escapes a decoded string for single-line output.
pub(super) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{ascii_pattern, extract_strings, find_all, parse_pattern, StringScan};
    use std::num::NonZeroUsize;

    #[test]
    fn finds_every_occurrence_including_overlaps() {
        let haystack = b"aaaa";
        let pattern = ascii_pattern("aa").unwrap();
        assert_eq!(find_all(haystack, &pattern, None), vec![0, 1, 2]);
    }

    #[test]
    fn matches_a_leading_wildcard_pattern() {
        let haystack = &[0x00, 0x11, 0x22, 0x11, 0x22];
        let pattern = parse_pattern("??1122").unwrap();
        assert_eq!(find_all(haystack, &pattern, None), vec![0, 2]);
    }

    #[test]
    fn both_encodings_are_merged_and_sorted_by_offset() {
        let mut bytes = b"header".to_vec();
        bytes.push(0xff);
        for c in "wide".bytes() {
            bytes.push(c);
            bytes.push(0);
        }
        let found = extract_strings(&bytes, NonZeroUsize::new(4).unwrap(), StringScan::Both);
        let pairs: Vec<(u64, &str)> = found
            .iter()
            .map(|item| (item.offset, item.text.as_str()))
            .collect();
        assert_eq!(pairs, [(0, "header"), (7, "wide")]);
    }
}
