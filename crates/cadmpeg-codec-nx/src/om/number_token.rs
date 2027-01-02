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
    let high = match first {
        0x00..=0x7f => i64::from(first).checked_sub(1)?,
        0x80..=0x8f | 0xa0..=0xaf | 0xc0..=0xcf => digit,
        0x91..=0x9f | 0xb0..=0xbf | 0xd0..=0xdf => negative,
        0xe0 => 0,
        0xff => -1,
        _ => return None,
    };
    let low = match first {
        0x00..=0x7f => 0,
        _ => long_width(first)?.checked_sub(1)?,
    };
    read_low(bytes, at, high, low)
}

/// The width of a number of two bytes or more, from its first byte.
pub(crate) fn long_width(first: u8) -> Option<usize> {
    match first {
        0x80..=0x9f => Some(2),
        0xa0..=0xbf => Some(3),
        0xc0..=0xdf => Some(4),
        0xe0 | 0xff => Some(5),
        _ => None,
    }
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
