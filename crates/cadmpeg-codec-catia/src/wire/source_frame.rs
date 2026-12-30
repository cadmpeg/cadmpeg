// SPDX-License-Identifier: Apache-2.0
//! Readers for `7C` source frames and their packed integers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::Range;

use cadmpeg_core::decode::{index_from_u64, View};

use crate::layout::value_block_7c0b::DECLARED_LEN;
use crate::wire::tokens::{read_compact_atom, read_entity_identity};

pub(crate) fn identity(view: &mut View<'_>) -> Option<u32> {
    read_entity_identity(view, true)
}

pub(crate) fn compact(view: &mut View<'_>) -> Option<u32> {
    read_compact_atom(view)
}

pub(crate) fn blocks<T>(
    bytes: &[u8],
    kind: u8,
    trailer: usize,
    mut parse: impl FnMut(Range<usize>) -> Option<T>,
) -> Vec<T> {
    let mut blocks = Vec::new();
    let mut accepted_end = 0;
    for pos in memchr::memmem::find_iter(bytes, &[0x7c, kind]) {
        let Some(end) = pos
            .checked_add(DECLARED_LEN)
            .and_then(|at| View::u32_le_at(bytes, at))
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

pub(crate) fn framed(source: View<'_>, offset: u64, length: u64, marker: u8) -> Option<View<'_>> {
    let start = index_from_u64(offset)?;
    let end = index_from_u64(offset.checked_add(length)?)?;
    let mut frame = source.child(start, end)?;
    (frame.array::<2>()? == [0x7c, marker] && u64::from(frame.u32_le()?) == length).then_some(frame)
}
