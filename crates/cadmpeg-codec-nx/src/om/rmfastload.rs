// SPDX-License-Identifier: Apache-2.0
//! The physical storage and the link rows of `RMFastLoad`, an OM section
//! (`siemens_nx.md` §3.4), measured from the start of the entry.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{bounded_len, index_from_u32, View};
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::{Deserialize, Serialize};

use crate::layout::{om_section_prefix as prefix, om_section_words as header};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AtomBytes {
    One([u8; 1]),
    Two([u8; 2]),
    Three([u8; 3]),
    Four([u8; 4]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TerminalAtom(AtomBytes);

impl TerminalAtom {
    fn width(first: u8) -> Option<usize> {
        matches!(first, 0x00..=0x7f | 0x80..=0x8f | 0xa0..=0xaf | 0xc0)
            .then(|| super::state_index::index_token_width(first))
            .flatten()
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if Self::width(*bytes.first()?)? != bytes.len() {
            return None;
        }
        Some(Self(match bytes {
            [p] => AtomBytes::One([*p]),
            [p, a] => AtomBytes::Two([*p, *a]),
            [p, a, b] => AtomBytes::Three([*p, *a, *b]),
            [p, a, b, c] => AtomBytes::Four([*p, *a, *b, *c]),
            _ => return None,
        }))
    }

    fn read(view: &mut View<'_>) -> Option<Self> {
        let first = view.u8()?;
        let width = Self::width(first)?;
        let mut bytes = [0_u8; 4];
        bytes[0] = first;
        for byte in &mut bytes[1..width] {
            *byte = view.u8()?;
        }
        Self::from_bytes(&bytes[..width])
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        match &self.0 {
            AtomBytes::One(b) => b,
            AtomBytes::Two(b) => b,
            AtomBytes::Three(b) => b,
            AtomBytes::Four(b) => b,
        }
    }
}

impl Serialize for TerminalAtom {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        NativeBytes::from(self.bytes()).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for TerminalAtom {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct AtomVisitor;
        impl serde::de::Visitor<'_> for AtomVisitor {
            type Value = TerminalAtom;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("one complete opaque RMFastLoad terminal token in lowercase hex")
            }
            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                if !matches!(value.len(), 2 | 4 | 6 | 8) {
                    return Err(E::custom(
                        "terminal token width must be one through four bytes",
                    ));
                }
                let digit = |b: u8| match b {
                    b'0'..=b'9' => b.checked_sub(b'0'),
                    b'a'..=b'f' => b.checked_sub(b'a').and_then(|n| n.checked_add(10)),
                    _ => None,
                };
                let mut bytes = [0_u8; 4];
                for (target, pair) in bytes.iter_mut().zip(value.as_bytes().chunks_exact(2)) {
                    *target = digit(pair[0])
                        .zip(digit(pair[1]))
                        .and_then(|(a, b)| a.checked_mul(16)?.checked_add(b))
                        .ok_or_else(|| {
                            E::custom("terminal token must use lowercase hexadecimal")
                        })?;
                }
                TerminalAtom::from_bytes(&bytes[..value.len() / 2])
                    .ok_or_else(|| E::custom("terminal token leader and width disagree"))
            }
        }
        deserializer.deserialize_str(AtomVisitor)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Triple {
    pub(crate) offset: usize,
    pub(crate) atoms: [TerminalAtom; 3],
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Storage<'a> {
    bytes: &'a [u8],
    pub(crate) header_offset: usize,
    pub(crate) header_words: [u32; 9],
    pub(crate) boundary_offset: usize,
    pub(crate) count_offset: usize,
    pub(crate) table_end: usize,
    pub(crate) terminal_offset: usize,
    pub(crate) trailer_offset: usize,
}

impl<'a> Storage<'a> {
    pub(crate) fn read(bytes: &'a [u8], class_count: usize) -> Option<Self> {
        let head = (|| {
            if bytes.get(..8)? != prefix::SIGNATURE_VALUE
                || bytes.get(prefix::MARKER..prefix::MARKER.checked_add(4)?)?
                    != prefix::MARKER_VALUE
                || index_from_u32(View::u32_be_at(bytes, prefix::PAYLOAD_SIZE)?).checked_add(12)?
                    != bytes.len()
            {
                return None;
            }
            let mut view = View::over_retained(bytes);
            view.skip(prefix::PLATFORM_LENGTH)?;
            let platform_len = index_from_u32(view.u32_le()?);
            view.skip(platform_len)?;
            let name_len = index_from_u32(view.u32_le()?);
            view.skip(name_len)?;
            let header_offset = view.position();
            let mut words = [0_u32; 9];
            for word in &mut words {
                *word = view.u32_le()?;
            }
            if words[0] == 0
                || index_from_u32(words[3]) != class_count
                || [2, 5, 6, 7].into_iter().any(|i| words[i] != 0)
            {
                return None;
            }
            let terminal = index_from_u32(words[8]);
            if terminal < header_offset.checked_add(header::LEN)?
                || terminal.checked_add(24)? > bytes.len()
            {
                return None;
            }
            Some((header_offset, words, terminal))
        })();
        let (header_offset, header_words, terminal_offset) = head?;
        let count = index_from_u32(header_words[0]);
        let index_len = count.checked_add(1).and_then(|n| n.checked_mul(4))?;
        let scan_end = bytes.len().checked_sub(3)?;
        let (boundary_offset, count_offset, table_end) =
            super::unique_candidate((0..scan_end).filter_map(|at| {
                if View::u32_le_at(bytes, at) != Some(header_words[0]) {
                    return None;
                }
                let start = at.checked_sub(index_len)?;
                let end = count
                    .checked_mul(4)
                    .and_then(|n| at.checked_add(4)?.checked_add(n))?;
                if start < header_offset.checked_add(header::LEN)?
                    || end > terminal_offset
                    || View::u32_le_at(bytes, start) != Some(0)
                    || View::u32_le_at(bytes, start.checked_add(4)?).is_none_or(|n| n == 0)
                {
                    return None;
                }
                let mut previous = 0;
                let monotone = (0..=count).all(|i| {
                    let Some(slot) = i.checked_mul(4).and_then(|o| start.checked_add(o)) else {
                        return false;
                    };
                    let Some(value) = View::u32_le_at(bytes, slot) else {
                        return false;
                    };
                    let valid = value >= previous && index_from_u32(value) <= terminal_offset;
                    previous = value;
                    valid
                });
                monotone.then_some((start, at, end))
            }))?;
        let row_count = index_from_u32(header_words[4]);
        let row_space = bytes.len().checked_sub(terminal_offset)?.checked_sub(24)?;
        bounded_len(u64::from(header_words[4]), 6, row_space)?;
        let row_start = terminal_offset.checked_add(12)?;
        let mut view = View::over_retained(bytes.get(row_start..)?);
        for _ in 0..row_count {
            if view.take(2) != Some(&[0x05, 0x00]) {
                return None;
            }
            for _ in 0..3 {
                TerminalAtom::read(&mut view)?;
            }
            if view.u8() != Some(0x4e) {
                return None;
            }
        }
        if view.remaining() != 12 {
            return None;
        }
        Some(Self {
            bytes,
            header_offset,
            header_words,
            boundary_offset,
            count_offset,
            table_end,
            terminal_offset,
            trailer_offset: bytes.len().checked_sub(12)?,
        })
    }

    pub(crate) fn boundaries(self) -> impl Iterator<Item = u32> + 'a {
        let slice = self
            .bytes
            .get(self.boundary_offset..self.count_offset)
            .unwrap_or(&[]);
        let mut view = View::over_retained(slice);
        std::iter::from_fn(move || view.u32_le())
    }

    pub(crate) fn table_words(self) -> impl Iterator<Item = u32> + 'a {
        let slice = self
            .count_offset
            .checked_add(4)
            .and_then(|start| self.bytes.get(start..self.table_end))
            .unwrap_or(&[]);
        let mut view = View::over_retained(slice);
        std::iter::from_fn(move || view.u32_le())
    }

    pub(crate) fn triples(self) -> impl Iterator<Item = Triple> + 'a {
        let start = self.terminal_offset.checked_add(12);
        let slice = start
            .and_then(|start| self.bytes.get(start..self.trailer_offset))
            .unwrap_or(&[]);
        let mut view = View::over_retained(slice);
        std::iter::from_fn(move || {
            let offset = start?.checked_add(view.position())?;
            view.skip(2)?;
            let atoms = [
                TerminalAtom::read(&mut view)?,
                TerminalAtom::read(&mut view)?,
                TerminalAtom::read(&mut view)?,
            ];
            view.skip(1)?;
            Some(Triple { offset, atoms })
        })
    }
}

#[cfg(test)]
mod tests;
