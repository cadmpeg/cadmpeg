//! The extrusion end block that writes an offset and three words in place of its zero bytes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::Reader;
use super::objat;

/// The block's head: `00 00 01 00 00 01 00 00`.
const HEAD: [u8; 8] = [0, 0, 1, 0, 0, 1, 0, 0];
const ZEROS: usize = 48;
/// The three u32 `1` that end the block.
const WORDS: [u8; 12] = [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
pub(super) const LEN: usize = HEAD.len() + 8 + ZEROS + WORDS.len();

/// Whether the 76-byte block at the reader's position holds an offset: its head, a normal f64,
/// 48 zero bytes and three u32 `1`, with the next object after it.
pub(super) fn offset_block_at(r: &Reader<'_>) -> bool {
    const F64_AT: usize = HEAD.len();
    const ZEROS_AT: usize = HEAD.len() + 8;
    const WORDS_AT: usize = HEAD.len() + 8 + ZEROS;
    let Some(f64_at) = r.p.checked_add(F64_AT) else {
        return false;
    };
    let Some(zeros_at) = r.p.checked_add(ZEROS_AT) else {
        return false;
    };
    let Some(words_at) = r.p.checked_add(WORDS_AT) else {
        return false;
    };
    let Some(end) = r.p.checked_add(LEN) else {
        return false;
    };
    r.eq(r.p, &HEAD)
        && r.pf64(f64_at).is_ok_and(f64::is_normal)
        && r.zeros(zeros_at, ZEROS)
        && r.eq(words_at, &WORDS)
        && objat(r, end)
}
