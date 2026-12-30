// SPDX-License-Identifier: Apache-2.0
//! Extrusion blocks that stand in place of the 76-byte block: the drafted
//! block, the up-to-face block start, the block after a zero word, the
//! 74-byte block, the 72-byte block and the block of an extrusion that ends at
//! a vertex.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::dimension::DISPLAY;
use super::{is76, isclass, objat, ver_or};
use crate::carchive::reader::{bad, Reader, Res};
use crate::carchive::start_blocks::{
    DRAFTED_COMPACT, DRAFTED_LONG, DRAFTED_SECOND_SLOT, DRAFTED_SHORT,
};
use crate::layout::extrusion_start_block as extrusion_block_layout;

const SHORT_BLOCK: usize = 72;

/// Bytes that a drafted extrusion's block leads with before the reader's position, in files that
/// write two zero bytes more than the favourite handle's tail accounts for.
const DRAFTED_BLOCK_LEAD: usize = 2;

const SHORT_BLOCK_LEAD: usize = 4;

const SHORT_BLOCK_LEADS: [usize; 2] = [SHORT_BLOCK_LEAD, 0];

/// The first `swVersion` whose drafted block can end with the compact tail.
const COMPACT_TAIL_SINCE: u32 = 10000;

pub(super) fn drafted_tail_len(reader: &Reader<'_>) -> Res<Option<usize>> {
    let t = reader.slice(reader.p, DRAFTED_LONG.len);
    if ver_or(reader, 99999) >= COMPACT_TAIL_SINCE && DRAFTED_COMPACT.at(t, 0) {
        if let Some(at) = reader.p.checked_add(DRAFTED_COMPACT.len) {
            if objat(reader, at) && isclass(reader, at, &["moFromEndSpec_c"])? {
                return Ok(Some(DRAFTED_COMPACT.len));
            }
        }
    }
    if DRAFTED_LONG.at(t, 0) {
        return Ok(Some(DRAFTED_LONG.len));
    }
    let Some(short_at) = reader.p.checked_add(DRAFTED_SHORT.len) else {
        return Ok(None);
    };
    Ok((DRAFTED_SHORT.at(t, 0)
        && ver_or(reader, 99999) == EXTRUSION_OVERLAP_VERSION
        && objat(reader, short_at)
        && isclass(reader, short_at, &["moFromEndSpec_c"])?)
    .then_some(DRAFTED_SHORT.len))
}

pub(super) fn drafted_block(reader: &mut Reader<'_>) -> Res<()> {
    reader.skip(extrusion_block_layout::POINTER_SLOT);
    reader.ptr(None)?;
    if isclass(reader, reader.p, DISPLAY)? {
        reader.ptr(Some(DISPLAY))?;
        if let Some(tail) = second_slot_tail_len(reader)? {
            reader.skip(tail);
            return Ok(());
        }
    }
    let Some(tail) = drafted_tail_len(reader)? else {
        return Err(bad("drafted extrusion block tail"));
    };
    reader.skip(tail);
    Ok(())
}

pub(crate) const EXTRUSION_OVERLAP_VERSION: u32 = 9000;

/// The length of a drafted block's bytes after a second display object, which stands in the two
/// bytes after the pointer slot, in a file of `swVersion` 9000: twenty zero bytes, u32 `1` and four
/// zero bytes before a `moFromEndSpec_c` object. Later files end the block with the compact tail.
pub(super) fn second_slot_tail_len(reader: &Reader<'_>) -> Res<Option<usize>> {
    let Some(at) = reader.p.checked_add(DRAFTED_SECOND_SLOT.len) else {
        return Ok(None);
    };
    let tail = reader.slice(reader.p, DRAFTED_SECOND_SLOT.len);
    Ok((ver_or(reader, 99999) == EXTRUSION_OVERLAP_VERSION
        && DRAFTED_SECOND_SLOT.at(tail, 0)
        && isclass(reader, at, &["moFromEndSpec_c"])?)
    .then_some(DRAFTED_SECOND_SLOT.len))
}

pub(super) fn face_block_start(reader: &Reader<'_>) -> Res<Option<usize>> {
    if reader.eq(reader.p, &[0, 0, 1, 1, 0])
        && reader.p.checked_add(5).is_some_and(|at| objat(reader, at))
    {
        return Ok(Some(reader.p));
    }
    let Some(start) = reader.p.checked_sub(SHORT_BLOCK_LEAD) else {
        return Ok(None);
    };
    let Some(obj_at) = start.checked_add(5) else {
        return Ok(None);
    };
    Ok((ver_or(reader, 99999) == EXTRUSION_OVERLAP_VERSION
        && reader.eq(start, &[0, 0, 1, 1, 0])
        && objat(reader, obj_at)
        && isclass(reader, obj_at, &["moSingleFaceRef_w"])?)
    .then_some(start))
}

pub(super) fn drafted_block_start(reader: &Reader<'_>) -> Res<Option<usize>> {
    let mut found = None;
    for lead in [DRAFTED_BLOCK_LEAD, SHORT_BLOCK_LEAD] {
        let Some(start) = reader.p.checked_sub(lead) else {
            continue;
        };
        let Some(slot_at) = start.checked_add(extrusion_block_layout::POINTER_SLOT) else {
            continue;
        };
        let Some(mark_at) = start.checked_add(4) else {
            continue;
        };
        if lead == SHORT_BLOCK_LEAD
            && (ver_or(reader, 99999) != EXTRUSION_OVERLAP_VERSION
                || !reader.eq(start, &[0, 0, 1, 0])
                || !objat(reader, slot_at)
                || !isclass(reader, slot_at, &["moDisplayAngularDim_c"])?)
        {
            continue;
        }
        if reader.zeros(start, DRAFTED_BLOCK_LEAD)
            && reader.eq(mark_at, &[0, 1, 0, 0])
            && objat(reader, slot_at)
            && found.replace(start).is_some()
        {
            return Err(bad("ambiguous drafted extrusion block start"));
        }
    }
    Ok(found)
}

pub(super) fn drafted_block_behind(reader: &mut Reader<'_>) -> Res<bool> {
    let Some(start) = drafted_block_start(reader)? else {
        return Ok(false);
    };
    reader.p = start;
    drafted_block(reader)?;
    Ok(true)
}

/// Length of the extrusion block that lacks the 76-byte block's first two zero bytes.
const BLOCK74: usize = 74;

/// Whether four zero bytes, then the 76-byte block of an extrusion and an object, follow at the reader,
/// with no block at the reader itself.
pub(super) fn block_after_zero_word(reader: &Reader<'_>) -> bool {
    let (Some(at76), Some(at80)) = (reader.p.checked_add(4), reader.p.checked_add(80)) else {
        return false;
    };
    !is76(reader, reader.p)
        && reader.zeros(reader.p, 4)
        && is76(reader, at76)
        && objat(reader, at80)
}

/// A 74-byte extrusion block at the reader that ends at an object: the 76-byte block without its
/// first two zero bytes. Moves the reader behind it and returns whether it was there.
pub(super) fn block74_at(reader: &mut Reader<'_>) -> bool {
    let Some(end) = reader.p.checked_add(BLOCK74) else {
        return false;
    };
    if crate::carchive::start_blocks::block74_at(reader.slice(reader.p, BLOCK74), 0)
        && objat(reader, end)
    {
        reader.p = end;
        return true;
    }
    false
}

/// The block of an extrusion that ends at a vertex, at the reader: the block
/// head, a run of two or more i32 `-12345`, u32 `0`, the schema version, as
/// many zero u32 words as the run holds, the vertex as three f64, then the
/// 74-byte block and an object. Moves the reader behind it and returns whether
/// it was there.
pub(super) fn vertex_block_at(reader: &mut Reader<'_>) -> bool {
    let at = reader.p;
    let Some((_, end)) =
        crate::carchive::start_blocks::vertex_block(reader.slice(at, usize::MAX), 0)
    else {
        return false;
    };
    let Some(obj_at) = at.checked_add(end) else {
        return false;
    };
    if objat(reader, obj_at) {
        reader.p = obj_at;
        return true;
    }
    false
}

/// A 72-byte extrusion block that starts [`SHORT_BLOCK_LEAD`] bytes behind the reader or at the
/// reader and ends at an object: u32 `0x10000`, `00 01 00 00`, zero bytes, u32 `1` or `0` at +64
/// and four zero bytes. Moves the reader behind it and returns whether it was there.
pub(super) fn short_block_behind(reader: &mut Reader<'_>) -> bool {
    for lead in SHORT_BLOCK_LEADS {
        let Some(start) = reader.p.checked_sub(lead) else {
            continue;
        };
        if short_block_at(reader, start) {
            if let Some(end) = start.checked_add(SHORT_BLOCK) {
                reader.p = end;
                return true;
            }
        }
    }
    false
}

fn short_block_at(reader: &Reader<'_>, start: usize) -> bool {
    let (Some(at4), Some(at8), Some(at64), Some(at68), Some(end)) = (
        start.checked_add(4),
        start.checked_add(8),
        start.checked_add(64),
        start.checked_add(68),
        start.checked_add(SHORT_BLOCK),
    ) else {
        return false;
    };
    reader.eq(start, &[0, 0, 1, 0])
        && reader.eq(at4, &[0, 1, 0, 0])
        && reader.zeros(at8, 56)
        && (reader.eq(at64, &[1, 0, 0, 0]) || reader.zeros(at64, 4))
        && reader.zeros(at68, 4)
        && objat(reader, end)
}
