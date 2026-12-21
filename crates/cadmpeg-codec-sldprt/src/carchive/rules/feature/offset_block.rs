//! The extrusion end block that writes an offset and three words in place of its zero bytes.

use super::super::super::reader::Reader;
use super::objat;

/// The block's head: `00 00 01 00 00 01 00 00`.
const HEAD: [u8; 8] = [0, 0, 1, 0, 0, 1, 0, 0];
/// The zero bytes between the offset and the three words.
const ZEROS: usize = 48;
/// The three u32 `1` that end the block.
const WORDS: [u8; 12] = [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
/// The block's length.
pub(super) const LEN: usize = HEAD.len() + 8 + ZEROS + WORDS.len();

/// Whether the 76-byte block at the reader's position holds an offset: its head, a normal f64,
/// 48 zero bytes and three u32 `1`, with the next object after it.
pub(super) fn offset_block_at(r: &Reader<'_>) -> bool {
    let words = r.p + HEAD.len() + 8 + ZEROS;
    r.eq(r.p, &HEAD)
        && r.pf64(r.p + HEAD.len()).is_ok_and(f64::is_normal)
        && r.zeros(r.p + HEAD.len() + 8, ZEROS)
        && r.eq(words, &WORDS)
        && objat(r, r.p + LEN)
}

#[cfg(test)]
mod tests;
