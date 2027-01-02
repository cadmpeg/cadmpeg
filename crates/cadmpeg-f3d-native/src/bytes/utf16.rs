// SPDX-License-Identifier: Apache-2.0
//! Validated UTF-16 text borrowed from a counted source field.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_core::decode::utf16le_units;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Utf16View<'a> {
    raw: &'a [u8],
    utf8_len: usize,
}

impl<'a> Utf16View<'a> {
    pub fn new(raw: &'a [u8]) -> Option<Self> {
        Self::scan::<false>(raw)
    }

    pub fn new_no_control(raw: &'a [u8]) -> Option<Self> {
        Self::scan::<true>(raw)
    }

    #[inline]
    fn swar_ascii_ok<const REJECT_CONTROL: bool>(word: u64) -> bool {
        if (word & 0xFF80_FF80_FF80_FF80) != 0 {
            return false;
        }
        if REJECT_CONTROL {
            // Every lane is now in 0x0000..=0x007F; reject 0x0000..=0x001F
            // (neither bit 5 nor bit 6 set) and 0x007F (all bits 0..=6 set).
            const HAS_0X20_OR_0X40: u64 = 0x0020_0020_0020_0020;
            if ((word & 0x0020_0020_0020_0020) | ((word & 0x0040_0040_0040_0040) >> 1))
                != HAS_0X20_OR_0X40
            {
                return false;
            }
            let pair = word & (word >> 1);
            let quad = pair & (pair >> 2);
            if (quad & (pair >> 4) & (pair >> 5) & 0x0001_0001_0001_0001) != 0 {
                return false;
            }
        }
        true
    }

    fn scan<const REJECT_CONTROL: bool>(raw: &'a [u8]) -> Option<Self> {
        if !raw.len().is_multiple_of(2) {
            return None;
        }
        let mut ascii_units = 0_usize;
        let mut byte_offset = 0_usize;
        while let Some(word) = cadmpeg_core::decode::View::u64_le_at(raw, byte_offset) {
            if !Self::swar_ascii_ok::<REJECT_CONTROL>(word) {
                break;
            }
            ascii_units = ascii_units.checked_add(4)?;
            byte_offset = byte_offset.checked_add(8)?;
        }
        let tail = raw.get(byte_offset..)?;
        for chunk in tail.chunks_exact(2) {
            if let &[lo, 0] = chunk {
                if lo < 0x80 {
                    if REJECT_CONTROL && char::from(lo).is_control() {
                        return None;
                    }
                    ascii_units = ascii_units.checked_add(1)?;
                    continue;
                }
            }
            let mut utf8_len = ascii_units;
            let tail_start = ascii_units.checked_mul(2)?;
            for character in char::decode_utf16(utf16le_units(raw.get(tail_start..)?)) {
                let ch = character.ok()?;
                if REJECT_CONTROL && ch.is_control() {
                    return None;
                }
                utf8_len = utf8_len.checked_add(ch.len_utf8())?;
            }
            return Some(Self { raw, utf8_len });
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
                if let &[lo, _] = chunk {
                    out.push(char::from(lo));
                }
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

#[cfg(test)]
mod tests {
    use super::Utf16View;

    fn scalar_ref(raw: &[u8], reject_control: bool) -> Option<usize> {
        if !raw.len().is_multiple_of(2) {
            return None;
        }
        let mut utf8_len = 0_usize;
        for ch in char::decode_utf16(cadmpeg_core::decode::utf16le_units(raw)) {
            let ch = ch.ok()?;
            if reject_control && ch.is_control() {
                return None;
            }
            utf8_len = utf8_len.checked_add(ch.len_utf8())?;
        }
        Some(utf8_len)
    }

    #[test]
    fn swar_scan_matches_scalar_for_all_units_in_all_lanes() {
        for unit in 0_u16..=u16::MAX {
            for lane in 0..4 {
                let mut units = [u16::from(b'A'); 4];
                units[lane] = unit;
                let mut raw = Vec::with_capacity(8);
                for u in units {
                    raw.extend_from_slice(&u.to_le_bytes());
                }
                assert_eq!(
                    Utf16View::new(&raw).map(Utf16View::len),
                    scalar_ref(&raw, false),
                    "new mismatch at unit={unit:#06x} lane={lane}"
                );
                assert_eq!(
                    Utf16View::new_no_control(&raw).map(Utf16View::len),
                    scalar_ref(&raw, true),
                    "new_no_control mismatch at unit={unit:#06x} lane={lane}"
                );
            }
        }
    }

    #[test]
    fn swar_scan_handles_tails_surrogates_and_odd_lengths() {
        let samples = [
            "",
            "a",
            "ab",
            "abc",
            "abcd",
            "abcde",
            "abcdefg\u{00E9}h",
            "abcd\u{1F600}xyz",
            "line1\nline2",
            "del\x7Fend",
            "nul\0end",
            "pad01234\u{0085}z",
        ];
        for s in samples {
            let raw: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
            assert_eq!(
                Utf16View::new(&raw).map(Utf16View::len),
                scalar_ref(&raw, false)
            );
            assert_eq!(
                Utf16View::new_no_control(&raw).map(Utf16View::len),
                scalar_ref(&raw, true)
            );
        }
        assert!(Utf16View::new(&[0x41]).is_none());
        assert!(Utf16View::new_no_control(&[0x41, 0x00, 0x42]).is_none());
    }
}
