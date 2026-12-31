// SPDX-License-Identifier: Apache-2.0
//! Byte-pattern search and printable-string extraction.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
use std::num::NonZeroUsize;

mod pattern;
use pattern::{Pattern, PatternByte};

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

pub(super) fn ascii_pattern(text: &str) -> Result<Pattern, String> {
    if !text.is_ascii() {
        return Err(format!(
            "`{text}` is not ASCII; use --encoding utf16le or --encoding hex for other encodings"
        ));
    }
    Pattern::new(text.bytes().map(Some).collect()).map_err(|_| "empty ASCII search term".into())
}

pub(super) fn utf16le_pattern(text: &str) -> Result<Pattern, String> {
    Pattern::new(
        text.encode_utf16()
            .flat_map(u16::to_le_bytes)
            .map(Some)
            .collect(),
    )
    .map_err(|_| "empty UTF-16LE search term".into())
}

pub(super) fn find_all(
    haystack: &[u8],
    pattern: &Pattern,
    limit: Option<NonZeroUsize>,
) -> Vec<u64> {
    let mut hits = Vec::new();
    if haystack.len() < pattern.len() {
        return hits;
    }
    let anchor = pattern
        .bytes()
        .iter()
        .enumerate()
        .find_map(|(index, byte)| byte.map(|byte| (index, byte)));
    let Some(last_start) = haystack.len().checked_sub(pattern.len()) else {
        return hits;
    };
    let mut start = 0usize;
    while start <= last_start {
        let candidate = match anchor {
            Some((index, byte)) => {
                let Some(search_start) = start.checked_add(index) else {
                    break;
                };
                match memchr::memchr(byte, &haystack[search_start..]) {
                    Some(found) => {
                        let Some(found_at) = start.checked_add(found) else {
                            break;
                        };
                        found_at
                    }
                    None => break,
                }
            }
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
        let Some(next) = candidate.checked_add(1_usize) else {
            break;
        };
        start = next;
    }
    hits
}

fn matches_at(haystack: &[u8], at: usize, pattern: &[PatternByte]) -> bool {
    at.checked_add(pattern.len())
        .and_then(|end| haystack.get(at..end))
        .is_some_and(|slice| {
            pattern
                .iter()
                .zip(slice)
                .all(|(expected, actual)| expected.is_none_or(|byte| byte == *actual))
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::inspect) enum StringEncoding {
    Ascii,
    Utf16le,
}

impl StringEncoding {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::inspect) struct FoundString {
    pub(super) offset: u64,
    pub(super) encoding: StringEncoding,
    pub(super) text: String,
}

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
    let width = match encoding {
        StringEncoding::Ascii => 1_usize,
        StringEncoding::Utf16le => 2_usize,
    };
    let mut out = Vec::new();
    let mut start = 0_usize;
    let mut run = String::new();
    let mut index = 0_usize;
    while index < bytes.len() {
        let unit = index
            .checked_add(width)
            .and_then(|end| bytes.get(index..end))
            .filter(|unit| is_printable(unit[0]) && unit[1..].iter().all(|&byte| byte == 0));
        if let Some(unit) = unit {
            if run.is_empty() {
                start = index;
            }
            run.push(char::from(unit[0]));
            let Some(next) = index.checked_add(width) else {
                break;
            };
            index = next;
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
        let Some(next) = index.checked_add(1_usize) else {
            break;
        };
        index = next;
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

fn long_enough(run: &str, min_len: usize) -> bool {
    run.chars().count() >= min_len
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
