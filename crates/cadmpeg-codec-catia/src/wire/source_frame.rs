// SPDX-License-Identifier: Apache-2.0
//! Readers for `7C` source frames and their packed integers.

use cadmpeg_core::decode::{index_from_u64, View};

/// Reads a packed persistent identity.
pub(crate) fn identity(view: &mut View<'_>) -> Option<u32> {
    match view.u8()? {
        0x32 | 0x80 => view.u32_le(),
        code @ 0x81..=0xd0 => Some(u32::from(code - 0x81)),
        code @ 0xd1..=0xe4 => Some(u32::from(code - 0xd1) * 256 + u32::from(view.u8()?)),
        _ => None,
    }
}

/// Reads a packed class number or count.
pub(crate) fn compact(view: &mut View<'_>) -> Option<u32> {
    match view.u8()? {
        code @ 0x80..=0xd0 => Some(u32::from(code - 0x80)),
        code @ 0xd1..=0xe4 => Some(u32::from(code - 0xd1) * 256 + u32::from(view.u8()?) + 1),
        _ => None,
    }
}

/// Reads a packed schema-catalog ordinal.
pub(crate) fn schema(view: &mut View<'_>) -> Option<u32> {
    match view.u8()? {
        0x32 => view.u32_le()?.checked_sub(1),
        code @ 0x34..=0xff => Some(u32::from(code - 0x34)),
        _ => None,
    }
}

/// The `7C` frame of `length` bytes at `offset` that states `marker` and that
/// length, positioned after its header.
pub(crate) fn framed(source: View<'_>, offset: u64, length: u64, marker: u8) -> Option<View<'_>> {
    let start = index_from_u64(offset)?;
    let end = index_from_u64(offset.checked_add(length)?)?;
    let mut frame = source.child(start, end)?;
    (frame.array::<2>()? == [0x7c, marker] && u64::from(frame.u32_le()?) == length).then_some(frame)
}
