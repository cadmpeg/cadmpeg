// SPDX-License-Identifier: Apache-2.0
//! Validated UTF-16 text borrowed from a counted source field.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::utf16le_units;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Utf16View<'a> {
    raw: &'a [u8],
    utf8_len: usize,
}

impl<'a> Utf16View<'a> {
    pub fn new(raw: &'a [u8]) -> Option<Self> {
        Self::scan(raw, |_| false)
    }

    pub fn new_no_control(raw: &'a [u8]) -> Option<Self> {
        Self::scan(raw, char::is_control)
    }

    fn scan(raw: &'a [u8], rejects: impl Fn(char) -> bool) -> Option<Self> {
        if !raw.len().is_multiple_of(2) {
            return None;
        }
        let mut ascii_units = 0_usize;
        for chunk in raw.chunks_exact(2) {
            if chunk[1] == 0 && chunk[0] < 0x80 {
                if rejects(char::from(chunk[0])) {
                    return None;
                }
                ascii_units = ascii_units.checked_add(1)?;
            } else {
                let mut utf8_len = ascii_units;
                let tail_start = ascii_units.checked_mul(2)?;
                for character in char::decode_utf16(utf16le_units(raw.get(tail_start..)?)) {
                    let ch = character.ok()?;
                    if rejects(ch) {
                        return None;
                    }
                    utf8_len = utf8_len.checked_add(ch.len_utf8())?;
                }
                return Some(Self { raw, utf8_len });
            }
        }
        Some(Self {
            raw,
            utf8_len: ascii_units,
        })
    }

    pub fn to_owned_string(self) -> String {
        let mut out = String::with_capacity(self.utf8_len);
        if self.utf8_len.checked_mul(2) == Some(self.raw.len()) {
            for chunk in self.raw.chunks_exact(2) {
                out.push(char::from(chunk[0]));
            }
            return out;
        }
        for character in self.chars() {
            out.push(character);
        }
        out
    }

    pub fn chars(self) -> impl Iterator<Item = char> + 'a {
        char::decode_utf16(utf16le_units(self.raw)).flatten()
    }
    pub fn is_empty(self) -> bool {
        self.utf8_len == 0
    }
    pub fn is_guid_hyphenated(self) -> bool {
        self.len() == 36 && self.guid_prefix()
    }
    pub fn len(self) -> usize {
        self.utf8_len
    }
    pub fn eq_str(self, text: &str) -> bool {
        self.chars().eq(text.chars())
    }
    pub fn eq_ignore_ascii_case(self, other: Self) -> bool {
        self.chars()
            .map(|character| character.to_ascii_lowercase())
            .eq(other
                .chars()
                .map(|character| character.to_ascii_lowercase()))
    }
    pub fn is_guid_relaxed(self) -> bool {
        matches!(self.len(), 36..=38)
            && self.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
            })
    }
    fn guid_prefix(self) -> bool {
        self.len() >= 36
            && self.chars().take(36).enumerate().all(|(index, character)| {
                if matches!(index, 8 | 13 | 18 | 23) {
                    character == '-'
                } else {
                    character.is_ascii_hexdigit()
                }
            })
    }
    pub fn is_guid_urn_role(self) -> bool {
        self.guid_prefix() && self.chars().skip(36).take(5).eq("_urn:".chars())
    }
}

impl std::fmt::Display for Utf16View<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for character in self.chars() {
            formatter.write_char(character)?;
        }
        Ok(())
    }
}
impl std::fmt::Debug for Utf16View<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("\"")?;
        for character in self.chars() {
            if character == '\'' {
                formatter.write_char(character)?;
            } else {
                for escaped in character.escape_debug() {
                    formatter.write_char(escaped)?;
                }
            }
        }
        formatter.write_str("\"")
    }
}
