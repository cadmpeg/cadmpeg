// SPDX-License-Identifier: Apache-2.0
//! Nullable and required operation-state index tokens.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::number_token::read_short;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IndexBytes {
    Direct(u8),
    Compact([u8; 2]),
    Word([u8; 3]),
    Packed([u8; 3]),
    Extended([u8; 4]),
}

pub(super) fn index_token_width(first: u8) -> Option<usize> {
    match first {
        0x00..=0x7f => Some(1),
        0x80..=0x8f => Some(2),
        0x90 | 0xa0..=0xaf | 0xf1 => Some(3),
        0xc0..=0xdf => Some(4),
        _ => None,
    }
}

/// The integer of a whole index token: the low bits of its marker over the
/// bytes that follow it. A one-byte token is its own value, and the markers
/// `90` and `f1` carry no bits.
pub(super) fn index_token_value(raw: &[u8]) -> u32 {
    let Some((&marker, rest)) = raw.split_first() else {
        return 0;
    };
    let high = match marker {
        _ if rest.is_empty() => marker,
        0x90 | 0xf1 => 0,
        0xc0..=0xdf => marker & 0x1f,
        _ => marker & 0x0f,
    };
    rest.iter().fold(u32::from(high), |value, &byte| {
        (value << 8) | u32::from(byte)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StateIndexToken(IndexBytes);

impl StateIndexToken {
    pub(crate) fn read_at(bytes: &[u8], at: usize) -> Option<Self> {
        let slice = bytes.get(at..)?;
        let &first = slice.first()?;
        let width = index_token_width(first)?;
        let bytes = match slice.get(..width)? {
            [value] => IndexBytes::Direct(*value),
            [marker @ 0x80..=0x8f, value] => IndexBytes::Compact([*marker, *value]),
            [marker @ (0x90 | 0xf1), a, b] => IndexBytes::Word([*marker, *a, *b]),
            [marker @ 0xa0..=0xaf, a, b] => IndexBytes::Packed([*marker, *a, *b]),
            [marker @ 0xc0..=0xdf, a, b, c] => IndexBytes::Extended([*marker, *a, *b, *c]),
            _ => return None,
        };
        Some(Self(bytes))
    }

    pub(crate) fn from_wire(value: u32, raw: &[u8]) -> Result<Self, &'static str> {
        super::check_wire(
            Self::read_at(raw, 0).filter(|t| t.raw().len() == raw.len()),
            |t| t.value() == value,
            "invalid non-null state-index token",
            "decoded value disagrees with raw token",
        )
    }

    pub(crate) fn value(self) -> u32 {
        index_token_value(self.raw())
    }

    /// The object number that the token states. The one-byte form is one more
    /// than the number, so `00` is none; the longer forms start at 127.
    pub(crate) fn object_number(self) -> Option<u32> {
        match self.0 {
            IndexBytes::Direct(value) => value.checked_sub(1).map(u32::from),
            _ => Some(self.value()),
        }
    }

    pub(super) fn byte_len(self) -> u8 {
        match self.0 {
            IndexBytes::Direct(_) => 1,
            IndexBytes::Compact(_) => 2,
            IndexBytes::Word(_) | IndexBytes::Packed(_) => 3,
            IndexBytes::Extended(_) => 4,
        }
    }

    pub(crate) fn raw(&self) -> &[u8] {
        match &self.0 {
            IndexBytes::Direct(value) => std::slice::from_ref(value),
            IndexBytes::Compact(bytes) => bytes,
            IndexBytes::Word(bytes) | IndexBytes::Packed(bytes) => bytes,
            IndexBytes::Extended(bytes) => bytes,
        }
    }
}

/// A token with the id of an object that it states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NumberToken {
    token: StateIndexToken,
    number: u32,
}

impl NumberToken {
    /// `None` also for `00`, which states no number.
    pub(crate) fn read_at(bytes: &[u8], at: usize) -> Option<Self> {
        let token = StateIndexToken::read_at(bytes, at)?;
        let number = token.object_number()?;
        Some(Self { token, number })
    }

    pub(crate) fn from_wire(number: u32, raw: &[u8]) -> Result<Self, &'static str> {
        super::check_wire(
            Self::read_at(raw, 0).filter(|token| token.raw().len() == raw.len()),
            |token| token.number == number,
            "invalid number token",
            "number disagrees with raw token",
        )
    }

    pub(crate) fn number(self) -> u32 {
        self.number
    }

    pub(crate) fn raw(&self) -> &[u8] {
        self.token.raw()
    }
}

/// The bytes of a field with 16 bits and the number that they state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShortToken {
    number: u16,
    bytes: [u8; 3],
    width: usize,
}

impl ShortToken {
    /// `None` also for a negative number.
    pub(crate) fn read_at(bytes: &[u8], at: usize) -> Option<Self> {
        let mut end = at;
        let number = u16::try_from(read_short(bytes, &mut end)?).ok()?;
        let raw = bytes.get(at..end)?;
        let mut stored = [0; 3];
        stored.get_mut(..raw.len())?.copy_from_slice(raw);
        Some(Self {
            number,
            bytes: stored,
            width: raw.len(),
        })
    }

    pub(crate) fn from_wire(number: u16, raw: &[u8]) -> Result<Self, &'static str> {
        super::check_wire(
            Self::read_at(raw, 0).filter(|token| token.width == raw.len()),
            |token| token.number == number,
            "invalid token of a 16-bit number",
            "number disagrees with raw token",
        )
    }

    pub(crate) fn number(self) -> u16 {
        self.number
    }

    pub(crate) fn raw(&self) -> &[u8] {
        self.bytes.get(..self.width).unwrap_or_default()
    }
}

pub(super) fn read_framed_row<T>(
    bytes: &[u8],
    at: usize,
    base: usize,
    open: u8,
    close: u8,
    body: impl FnOnce(&[u8], &mut usize) -> Option<T>,
) -> Option<(usize, T)> {
    let tail = bytes.get(at..)?;
    if tail.first() != Some(&open) {
        return None;
    }
    let mut cursor: usize = 1;
    let value = body(tail, &mut cursor)?;
    if tail.get(cursor) != Some(&close) {
        return None;
    }
    let offset = base.checked_add(at)?;
    offset.checked_add(cursor.checked_add(1)?)?;
    Some((offset, value))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OperationStateIndex {
    token: Option<StateIndexToken>,
}

impl OperationStateIndex {
    pub(super) fn read_at(bytes: &[u8], at: usize, base_offset: usize) -> Option<Self> {
        let token = if *bytes.get(at)? == 0xff {
            None
        } else {
            Some(StateIndexToken::read_at(bytes, at)?)
        };
        base_offset.checked_add(at)?;
        Some(Self { token })
    }

    pub(super) fn token(self) -> Option<StateIndexToken> {
        self.token
    }

    pub(super) fn raw(&self) -> &[u8] {
        self.token.as_ref().map_or(&[0xff], StateIndexToken::raw)
    }
}
