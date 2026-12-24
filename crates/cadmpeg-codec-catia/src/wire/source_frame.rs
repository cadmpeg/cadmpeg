// SPDX-License-Identifier: Apache-2.0
//! Readers for `7C` source frames and their packed integers.

use std::ops::Range;

use cadmpeg_core::decode::{index_from_u64, View};

use crate::layout::value_block_7c0b::DECLARED_LEN;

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

/// Every `7C` block of one `kind` that `parse` accepts, in source order.
///
/// Each kind has the header of the `7C0B` block. A block is its declared
/// length and the `trailer` bytes after it. A mark
/// whose block lies inside an accepted block is content of that block.
/// `parse` gets the byte range of a block that fits into `bytes`.
pub(crate) fn blocks<T>(
    bytes: &[u8],
    kind: u8,
    trailer: usize,
    mut parse: impl FnMut(Range<usize>) -> Option<T>,
) -> Vec<T> {
    let mut blocks = Vec::new();
    let mut accepted_end = 0;
    for pos in memchr::memmem::find_iter(bytes, &[0x7c, kind]) {
        let Some(end) = View::u32_le_at(bytes, pos + DECLARED_LEN)
            .and_then(|length| usize::try_from(length).ok())
            .and_then(|length| pos.checked_add(length)?.checked_add(trailer))
            .filter(|end| *end <= bytes.len() && *end > accepted_end)
        else {
            continue;
        };
        if let Some(block) = parse(pos..end) {
            accepted_end = end;
            blocks.push(block);
        }
    }
    blocks
}

/// The `7C` frame of `length` bytes at `offset` that states `marker` and that
/// length, positioned after its header.
pub(crate) fn framed(source: View<'_>, offset: u64, length: u64, marker: u8) -> Option<View<'_>> {
    let start = index_from_u64(offset)?;
    let end = index_from_u64(offset.checked_add(length)?)?;
    let mut frame = source.child(start, end)?;
    (frame.array::<2>()? == [0x7c, marker] && u64::from(frame.u32_le()?) == length).then_some(frame)
}
