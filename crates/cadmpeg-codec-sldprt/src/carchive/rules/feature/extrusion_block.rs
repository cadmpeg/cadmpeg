// SPDX-License-Identifier: Apache-2.0
//! Extrusion blocks that stand in place of the 76-byte block: the block after
//! a zero word, the 74-byte block, the 72-byte block and the block of an
//! extrusion that ends at a vertex.

use super::{is76, is76_bytes, objat, SHORT_BLOCK, SHORT_BLOCK_LEADS};
use crate::carchive::reader::{Reader, Res};

/// i32 `-12345`, little-endian.
const MINUS_12345: [u8; 4] = (-12345i32).to_le_bytes();
/// Where the vertex of an up-to-vertex extrusion's block stands.
const VERTEX_POINT: usize = 58;
/// Length of the extrusion block that lacks the 76-byte block's first two zero bytes.
const BLOCK74: usize = 74;

/// Whether four zero bytes, then the 76-byte block of an extrusion and an object, follow at the reader,
/// with no block at the reader itself.
pub(super) fn block_after_zero_word(reader: &Reader<'_>) -> bool {
    !is76(reader, reader.p)
        && reader.zeros(reader.p, 4)
        && is76(reader, reader.p + 4)
        && objat(reader, reader.p + 80)
}

/// A 74-byte extrusion block at the reader that ends at an object: the 76-byte block without its
/// first two zero bytes. Moves the reader behind it and returns whether it was there.
pub(super) fn block74_at(reader: &mut Reader<'_>) -> bool {
    let mut joined = vec![0, 0];
    joined.extend_from_slice(reader.slice(reader.p, BLOCK74));
    if is76_bytes(&joined) && objat(reader, reader.p + BLOCK74) {
        reader.p += BLOCK74;
        return true;
    }
    false
}

/// The block of an extrusion that ends at a vertex, at the reader: `00 00 01 00 00`, five zero
/// bytes, a little-endian u16, fourteen zero bytes, three i32 `-12345`, u32 `0`, a little-endian
/// u32 identifier, twelve zero bytes, the vertex as three f64, then the 74-byte block and an
/// object. Moves the reader behind it and returns whether it was there.
pub(super) fn vertex_block_at(reader: &mut Reader<'_>) -> Res<bool> {
    let at = reader.p;
    if !(reader.eq(at, &[0, 0, 1, 0, 0])
        && reader.zeros(at + 5, 5)
        && reader.zeros(at + 12, 14)
        && (0..3).all(|i| reader.eq(at + 26 + 4 * i, &MINUS_12345))
        && reader.zeros(at + 38, 4)
        && reader.zeros(at + 46, 12))
    {
        return Ok(false);
    }
    let mut point = [0.0; 3];
    for (i, value) in point.iter_mut().enumerate() {
        *value = reader.pf64(at + VERTEX_POINT + 8 * i)?;
    }
    if !point.iter().all(|value| value.is_finite()) {
        return Ok(false);
    }
    let saved = reader.p;
    reader.p = at + VERTEX_POINT + 24;
    if block74_at(reader) {
        return Ok(true);
    }
    reader.p = saved;
    Ok(false)
}

/// A 72-byte extrusion block that starts [`super::SHORT_BLOCK_LEAD`] bytes behind the reader or at the
/// reader and ends at an object: u32 `0x10000`, `00 01 00 00`, zero bytes, u32 `1` or `0` at +64
/// and four zero bytes. Moves the reader behind it and returns whether it was there.
pub(super) fn short_block_behind(reader: &mut Reader<'_>) -> bool {
    for lead in SHORT_BLOCK_LEADS {
        let Some(start) = reader.p.checked_sub(lead) else {
            continue;
        };
        if short_block_at(reader, start) {
            reader.p = start + SHORT_BLOCK;
            return true;
        }
    }
    false
}

/// Whether a 72-byte extrusion block that ends at an object starts at `start`.
fn short_block_at(reader: &Reader<'_>, start: usize) -> bool {
    reader.eq(start, &[0, 0, 1, 0])
        && reader.eq(start + 4, &[0, 1, 0, 0])
        && reader.zeros(start + 8, 56)
        && (reader.eq(start + 64, &[1, 0, 0, 0]) || reader.zeros(start + 64, 4))
        && reader.zeros(start + 68, 4)
        && objat(reader, start + SHORT_BLOCK)
}
