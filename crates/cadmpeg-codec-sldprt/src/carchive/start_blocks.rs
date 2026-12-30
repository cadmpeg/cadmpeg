// SPDX-License-Identifier: Apache-2.0
//! The 74-byte start block and the vertex block of an extrusion, read from a
//! payload at a byte offset.

use cadmpeg_core::decode::View;

pub(crate) const START_VERTEX: u32 = 2;

pub(crate) const START_SURFACE: u32 = 1;

pub(crate) fn block74_at(payload: &[u8], offset: usize) -> bool {
    use crate::layout::extrusion_start_block as block;
    plain_block_at(payload, offset)
        && zeros_at(
            payload,
            offset + block::TRAILING_ZEROS - block::ANCHOR,
            WORD_BLOCK_LEN - block::TRAILING_ZEROS,
        )
}

/// The length of the block whose u32 word is followed by eight zero bytes.
pub(crate) const WORD_BLOCK_LEN: usize = crate::layout::extrusion_start_block::LEN;

/// Whether the extrusion block whose [`BLOCK_ANCHOR`] stands at `anchor` has
/// its written fields up to and with its u32 word, with a zero pointer slot:
/// zero bytes, the two u32 flags `0` or `1`, and the word `0` or `1`.
pub(crate) fn plain_block_at(payload: &[u8], anchor: usize) -> bool {
    use crate::layout::extrusion_start_block as block;
    let at = |field: usize| anchor + field - block::ANCHOR;
    let flag = |field: usize| View::u32_le_at(payload, at(field)).is_some_and(|word| word <= 1);
    payload.get(anchor..anchor + BLOCK_ANCHOR.len()) == Some(&BLOCK_ANCHOR)
        && zeros_at(
            payload,
            at(block::HEAD_ZEROS),
            block::FIRST_FLAG - block::HEAD_ZEROS,
        )
        && flag(block::FIRST_FLAG)
        && flag(block::SECOND_FLAG)
        && zeros_at(
            payload,
            at(block::MIDDLE_ZEROS),
            block::POINTER_SLOT - block::MIDDLE_ZEROS,
        )
        && View::u16_le_at(payload, at(block::POINTER_SLOT)) == Some(0)
        && zeros_at(
            payload,
            at(block::SLOT_ZEROS),
            block::WORD - block::SLOT_ZEROS,
        )
        && flag(block::WORD)
}

/// The bytes at +2 of the extrusion's block. The 74-byte block opens with
/// them, and the 72-byte and 76-byte blocks write them after two bytes.
pub(crate) const BLOCK_ANCHOR: [u8; 6] = [1, 0, 0, 1, 0, 0];

pub(crate) fn zeros_at(payload: &[u8], offset: usize, len: usize) -> bool {
    payload
        .get(offset..offset + len)
        .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
}

#[derive(Clone, Copy)]
pub(crate) struct DraftedTail {
    pub(crate) len: usize,
    flag: usize,
    trailing: usize,
    value: u32,
    allow_zero: bool,
}

impl DraftedTail {
    /// Whether this drafted extrusion tail matches `payload` at `start`.
    pub(crate) fn at(self, payload: &[u8], start: usize) -> bool {
        let Some(word) = View::u32_le_at(payload, start + self.flag) else {
            return false;
        };
        zeros_at(payload, start, self.flag)
            && (word == self.value || (self.allow_zero && word == 0))
            && zeros_at(payload, start + self.trailing, self.len - self.trailing)
    }
}

pub(crate) const DRAFTED_SHORT: DraftedTail = {
    use crate::layout::extrusion_drafted_short_tail as t;
    DraftedTail {
        len: t::LEN,
        flag: t::FLAG - t::LEADING_ZEROS,
        trailing: t::TRAILING_ZEROS,
        value: t::FLAG_VALUE,
        allow_zero: false,
    }
};
pub(crate) const DRAFTED_COMPACT: DraftedTail = {
    use crate::layout::extrusion_drafted_compact_tail as t;
    DraftedTail {
        len: t::LEN,
        flag: t::FLAG - t::LEADING_ZEROS,
        trailing: t::TRAILING_ZEROS,
        value: t::FLAG_VALUE,
        allow_zero: false,
    }
};
pub(crate) const DRAFTED_LONG: DraftedTail = DraftedTail {
    len: 34,
    allow_zero: true,
    ..DRAFTED_SHORT
};
pub(crate) const DRAFTED_SECOND_SLOT: DraftedTail = {
    use crate::layout::extrusion_drafted_second_slot_tail as t;
    DraftedTail {
        len: t::LEN,
        flag: t::FLAG,
        trailing: t::TRAILING_ZEROS,
        value: t::FLAG_VALUE,
        allow_zero: false,
    }
};

pub(crate) fn vertex_block(payload: &[u8], block: usize) -> Option<([f64; 3], usize)> {
    use crate::layout::extrusion_vertex_block_head as head;
    if payload.get(block + head::LEAD..block + head::LEAD + VERTEX_BLOCK_LEAD.len())
        != Some(&VERTEX_BLOCK_LEAD)
        || !zeros_at(
            payload,
            block + head::LEAD_ZEROS,
            head::TOKEN - head::LEAD_ZEROS,
        )
        || !zeros_at(payload, block + head::ZEROS, head::LEN - head::ZEROS)
    {
        return None;
    }
    let (point, point_end) = handle_run_point(payload, block + head::LEN)?;
    block74_at(payload, point_end).then_some((point, point_end + BLOCK74_LEN))
}

const VERTEX_BLOCK_LEAD: [u8; 5] = [0, 0, 1, 0, 0];

/// The vertex position, in metres, that a run of two or three i32 `-12345`
/// words at `run` stores: after the run, a zero u32, the schema version, as
/// many zero u32 words as the run holds and three finite f64. Also where the
/// position ends.
pub(crate) fn handle_run_point(payload: &[u8], run: usize) -> Option<([f64; 3], usize)> {
    use crate::layout::extrusion_vertex_point_tail as tail;
    let words = handle_run_len(payload, run);
    let run_end = run + HANDLE_RUN_WORD.len() * words;
    let point = run_end + tail::LEN + HANDLE_RUN_WORD.len() * words;
    if !HANDLE_RUN_WORDS.contains(&words)
        || View::u32_le_at(payload, run_end + tail::ZERO_WORD) != Some(tail::ZERO_WORD_VALUE)
        || !zeros_at(payload, run_end + tail::LEN, point - run_end - tail::LEN)
    {
        return None;
    }
    let mut position = [0.0; 3];
    for (index, coordinate) in position.iter_mut().enumerate() {
        *coordinate = View::f64_le_at(payload, point + index * size_of::<f64>())
            .filter(|value| value.is_finite())?;
    }
    Some((position, point + 3 * size_of::<f64>()))
}

/// The number of i32 `-12345` words that start at `offset`.
pub(crate) fn handle_run_len(payload: &[u8], offset: usize) -> usize {
    payload
        .get(offset..)
        .unwrap_or_default()
        .chunks_exact(HANDLE_RUN_WORD.len())
        .take_while(|word| *word == HANDLE_RUN_WORD)
        .count()
}

/// The i32 `-12345` word of a handle run.
const HANDLE_RUN_WORD: [u8; 4] = (-12_345_i32).to_le_bytes();

/// The number of i32 `-12345` words a handle run before a stored position holds.
const HANDLE_RUN_WORDS: std::ops::RangeInclusive<usize> = 2..=3;

const BLOCK74_LEN: usize = WORD_BLOCK_LEN - crate::layout::extrusion_start_block::ANCHOR;
