// SPDX-License-Identifier: Apache-2.0
//! The radius entries of a fillet and the end forms that differ by file version.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{fillet_end_at, isclass, objat, ver_or, EF};
use crate::carchive::reader::{bad, FilletEnd, Reader, Res};
use crate::layout::{
    fillet_end_block_before_10000 as short_end, fillet_entry_tail_before_10000 as short_tail,
    fillet_stream_end_zeros as stream_end,
};

/// The oldest `swVersion` whose fillets write the short entry tail.
const SHORT_FORM_FROM: u32 = 6000;
/// The newest `swVersion` whose fillets write the short entry tail.
const SHORT_FORM_UNTIL: u32 = 9000;
/// The oldest `swVersion` whose short end block holds nine bytes after its head.
const SHORT_END_BYTES_FROM: u32 = 7000;
/// A missing or zero `swVersion` reads as this version. It is outside the short form.
const UNSTATED_VERSION: u32 = 10000;
/// The oldest `swVersion` whose fillet can end its stream with zero bytes in place of its end
/// block.
const STREAM_END_SINCE: u32 = 16000;
const LONG_TAIL: usize = 62;
const ENTRY_FLAG_MAX: u32 = 1;

/// Whether the file's fillets write the 58-byte entry tail: `swVersion` 6000 to 9000.
fn short_form(r: &Reader<'_>) -> bool {
    (SHORT_FORM_FROM..=SHORT_FORM_UNTIL).contains(&ver_or(r, UNSTATED_VERSION))
}

pub(super) fn note_finished(r: &mut Reader<'_>, entries: u32, short_end: bool) {
    if !short_form(r) {
        return;
    }
    if entries > 0 {
        r.note_fillet_end(FilletEnd::Entries);
    } else if short_end {
        r.note_fillet_end(FilletEnd::EndBlock);
    }
}

/// Reads `count` radius entries: two little-endian u32 (the second a flag), the radius as a
/// little-endian f64, a `moCompEdge_c` or `moCompFace_c`, and the entry's tail.
pub(super) fn read_entries(r: &mut Reader<'_>, count: u32) -> Res<()> {
    for _ in 0..count {
        r.u32()?;
        let flag = r.u32()?;
        if short_form(r) && flag > ENTRY_FLAG_MAX {
            return Err(bad(format!("fillet entry flag {flag} at +{}", r.p)));
        }
        r.f64()?;
        r.ptr(Some(EF))?;
        let short = short_form(r) || short_tail_before_6000(r);
        entry_tail(r, short)?;
    }
    Ok(())
}

/// Whether the short entry tail stands at the reader in a file of a `swVersion` below 6000: the
/// zero bytes, then the next entry (two u32, an f64 and its edge or face) or the end block.
fn short_tail_before_6000(r: &Reader<'_>) -> bool {
    const TO_EDGE: usize = 16;
    let Some(next) = r.p.checked_add(short_tail::LEN) else {
        return false;
    };
    let Some(edge_at) = next.checked_add(TO_EDGE) else {
        return false;
    };
    ver_or(r, UNSTATED_VERSION) < SHORT_FORM_FROM
        && r.zeros(r.p, short_tail::LEN)
        && (isclass(r, edge_at, EF).unwrap_or(false) || fillet_end_at(r, next, short_end::ZEROS))
}

/// Skips the zero bytes after a radius entry's edge: 58 of the short tail, which must stand; 62 in
/// other files, when they stand.
fn entry_tail(r: &mut Reader<'_>, short: bool) -> Res<()> {
    if short {
        if !r.zeros(r.p, short_tail::LEN) {
            return Err(bad(format!("fillet entry tail at +{}", r.p)));
        }
        r.skip(short_tail::LEN);
    } else if r.zeros(r.p, LONG_TAIL) {
        r.skip(LONG_TAIL);
    }
    Ok(())
}

/// The length of a fillet's end block at the reader in a file of the short form: in a file of
/// `swVersion` 7000 to 9000, the 26-byte head, five zero bytes, a byte `0` or `1` and three zero
/// bytes, then an object, or zero bytes up to the end of the stream, which the length includes; in
/// a file of `swVersion` 6000 or below, the head alone before an object. A file of `swVersion` 6001 to 6999
/// has the short entry tail and no short end block.
pub(super) fn short_end_len(r: &Reader<'_>) -> Option<usize> {
    const PAD_LEN: usize = short_end::BYTE - short_end::ZEROS;
    const TRAILING_LEN: usize = short_end::LEN - short_end::TRAILING_ZEROS;
    if !fillet_end_at(r, r.p, short_end::ZEROS) {
        return None;
    }
    let version = ver_or(r, UNSTATED_VERSION);
    if version <= SHORT_FORM_FROM {
        return objat(r, r.p.checked_add(short_end::ZEROS)?).then_some(short_end::ZEROS);
    }
    if !(SHORT_END_BYTES_FROM..=SHORT_FORM_UNTIL).contains(&version) {
        return None;
    }
    let zeros_at = r.p.checked_add(short_end::ZEROS)?;
    let byte_at = r.p.checked_add(short_end::BYTE)?;
    let trailing_at = r.p.checked_add(short_end::TRAILING_ZEROS)?;
    if !(r.zeros(zeros_at, PAD_LEN)
        && r.byte(byte_at).is_ok_and(|byte| byte <= 1)
        && r.zeros(trailing_at, TRAILING_LEN))
    {
        return None;
    }
    let after = r.p.checked_add(short_end::LEN)?;
    if objat(r, after) {
        return Some(short_end::LEN);
    }
    let rest = r.len().checked_sub(after)?;
    r.zeros(after, rest)
        .then_some(short_end::LEN.checked_add(rest)?)
}

/// The most vertices whose positions the tail of an edge dimension states.
const DIMENSION_VERTICES: u32 = 4096;

/// The tail of a variable fillet's edge dimension at the reader, and its length: the zero bytes of
/// a radius entry's tail, then the positions of the edge's start and end vertex in the fillet's
/// list of vertex dimensions, as two little-endian u32. An object follows the tail.
pub(super) fn edge_ends(r: &Reader<'_>) -> Option<(usize, [u32; 2])> {
    [short_tail::LEN, LONG_TAIL].into_iter().find_map(|zeros| {
        let start_at = r.p.checked_add(zeros)?;
        let end_at = start_at.checked_add(4)?;
        let next = end_at.checked_add(4)?;
        let ends = [r.pu32(start_at).ok()?, r.pu32(end_at).ok()?];
        let [start, end] = ends;
        (r.zeros(r.p, zeros)
            && start != end
            && start.max(end) < DIMENSION_VERTICES
            && objat(r, next))
        .then_some((next.checked_sub(r.p)?, ends))
    })
}

/// The length, from the reader, of the tail of an edge dimension that has lost its edge: both
/// positions are `ff ff ff ff`. The edge names no component, so its reader can take the zero bytes
/// before the positions with its own. An object follows the tail.
pub(super) fn lost_edge_ends(r: &Reader<'_>) -> Option<usize> {
    const POSITIONS: usize = 8;
    [0, short_tail::LEN, LONG_TAIL]
        .into_iter()
        .find_map(|lead| {
            let positions = r.p.checked_add(lead)?;
            let zeros_at = positions.checked_sub(short_tail::LEN)?;
            let next = positions.checked_add(POSITIONS)?;
            (r.zeros(r.p, lead)
                && r.zeros(zeros_at, short_tail::LEN)
                && r.ffs(positions, POSITIONS)
                && objat(r, next))
            .then_some(next.checked_sub(r.p)?)
        })
}

/// Whether the 22 zero bytes that end the stream in place of a fillet's end block stand at the
/// reader, in a file of `swVersion` 16000 or later.
pub(super) fn stream_end_at(r: &Reader<'_>) -> bool {
    ver_or(r, 0) >= STREAM_END_SINCE
        && r.len().checked_sub(r.p) == Some(stream_end::LEN)
        && r.zeros(r.p, stream_end::LEN)
}
