// SPDX-License-Identifier: Apache-2.0
//! The numbers of an object-model field (`siemens_nx.md` §3.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::take_at;

/// Reads a number. The first byte states the width and the sign. `None` for a
/// first byte whose form is not known.
pub(crate) fn read_number(bytes: &[u8], at: &mut usize) -> Option<i64> {
    let first = *bytes.get(*at)?;
    let digit = i64::from(first & 0x0f);
    // The bits above the digit of a negative number.
    let negative = digit | !0x0f;
    let (high, low) = match first {
        0x00..=0x7f => (i64::from(first).checked_sub(1)?, 0),
        0x80..=0x8f => (digit, 1),
        0x91..=0x9f => (negative, 1),
        0xa0..=0xaf => (digit, 2),
        0xb0..=0xbf => (negative, 2),
        0xc0..=0xcf => (digit, 3),
        0xd0..=0xdf => (negative, 3),
        0xe0 => (0, 4),
        0xff => (-1, 4),
        _ => return None,
    };
    read_low(bytes, at, high, low)
}

/// Reads a number of a field with 16 bits: in one or two bytes as
/// [`read_number`] reads it, else `c0` and the number.
pub(crate) fn read_short(bytes: &[u8], at: &mut usize) -> Option<i64> {
    match *bytes.get(*at)? {
        0x00..=0x8f => read_number(bytes, at),
        WIDE_SHORT => read_low(bytes, at, 0, 2),
        _ => None,
    }
}

const WIDE_SHORT: u8 = 0xc0;

/// The number of the bits `high` and of the `low` bytes behind the first one.
fn read_low(bytes: &[u8], at: &mut usize, high: i64, low: usize) -> Option<i64> {
    let mut end = at.checked_add(1)?;
    let low = take_at(bytes, &mut end, low)?;
    *at = end;
    Some(
        low.iter()
            .fold(high, |number, byte| number << 8 | i64::from(*byte)),
    )
}

/// Reads a number that counts or selects something.
pub(crate) fn read_index(bytes: &[u8], at: &mut usize) -> Option<usize> {
    usize::try_from(read_number(bytes, at)?).ok()
}

#[cfg(test)]
mod tests;
