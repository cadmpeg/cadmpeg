// SPDX-License-Identifier: Apache-2.0
//! Framed-block and next-object scanners split from [`super`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    at_byte_ok, at_eq, at_obj, at_zeros, class_name_at, declaration_at, fixed, isblob, isclass,
    named_object_start, objat, rep_declared_at, tagword, tailat, word_lead_at, Reader, Res,
    BLOB_MARK, BLOCK_TAIL_ZEROS,
};

/// The first position within `reach` where the block tail of an `owner`
/// feature stands: zero bytes (or u32 `1` and twelve or four zero bytes) before its
/// tail record.
pub(super) fn owner_block_tail(r: &Reader<'_>, owner: &str, reach: usize) -> Option<usize> {
    let end = r.p.checked_add(reach).unwrap_or(r.len()).min(r.len());
    for q in r.p..end {
        for z in BLOCK_TAIL_ZEROS {
            if r.zeros(q, z)
                && q.checked_add(z)
                    .and_then(|p| p.checked_add(fixed(owner)))
                    .is_some_and(|p| tailat(r, p).is_some())
            {
                return Some(q);
            }
        }
        if r.eq(q, &[1, 0, 0, 0])
            && q.checked_add(4)
                .is_some_and(|p| r.zeros(p, 12) || word_lead_at(r, p))
            && q.checked_add(16)
                .and_then(|p| p.checked_add(fixed(owner)))
                .is_some_and(|p| tailat(r, p).is_some())
        {
            return Some(q);
        }
        if r.eq(q, &[1, 0, 0, 0])
            && at_zeros(r, q, 4, 4)
            && q.checked_add(8)
                .and_then(|p| p.checked_add(fixed(owner)))
                .is_some_and(|p| tailat(r, p).is_some())
        {
            return Some(q);
        }
    }
    None
}

/// The offset of a compressed body's zlib header from its first byte.
pub(super) const BLOB_ZLIB_HEADER_AT: usize = 34;
/// The first byte of a zlib stream.
pub(super) const ZLIB_HEADER: u8 = 0x78;

const FRAMED_POINTS_GAP: usize = 64;
const FRAMED_POINTS_LIMIT: f64 = 1.0e3;
const FRAMED_POINTS_MIN: u32 = 8;
const FRAMED_POINTS: u32 = 1 << 16;

/// The end of a point list after zero bytes at the reader: a little-endian u32 count *n* (at least
/// [`FRAMED_POINTS_MIN`]), *n* points of three finite f64 and zero bytes before the next object.
pub(super) fn framed_points_end(r: &Reader<'_>) -> Option<usize> {
    let z = r.zero_run(r.p, FRAMED_POINTS_GAP);
    let min_k = z.checked_sub(z.min(3))?;
    (min_k..=z).find_map(|k| {
        let start = r.p.checked_add(k)?;
        let n = r
            .pu32(start)
            .ok()
            .filter(|n| (FRAMED_POINTS_MIN..=FRAMED_POINTS).contains(n))?;
        let n = usize::try_from(n).ok()?;
        let data_start = start.checked_add(4)?;
        if objat(r, data_start) {
            return None;
        }
        let end = data_start.checked_add(24_usize.checked_mul(n)?)?;
        let value_count = 3_usize.checked_mul(n)?;
        let finite = (0..value_count).all(|i| {
            i.checked_mul(8)
                .and_then(|off| data_start.checked_add(off))
                .is_some_and(|p| {
                    r.pf64(p)
                        .is_ok_and(|v| v.is_finite() && v.abs() < FRAMED_POINTS_LIMIT)
                })
        });
        if !finite {
            return None;
        }
        let gap = (0..=FRAMED_POINTS_GAP).find(|&g| r.zeros(end, g) && at_obj(r, end, g))?;
        end.checked_add(gap)
    })
}

const ID_MAP_LEAD: usize = 32;
const ID_MAP_GAP: usize = 128;
const ID_MAP_ENTRIES: u32 = 1 << 16;

/// The end of an identifier map at the reader: within [`ID_MAP_LEAD`] bytes, a little-endian u32
/// count *n* and *n* ascending u32 identifiers; within [`ID_MAP_GAP`] bytes, u32 `1`, *n* and *n*
/// pairs of u32; then u32 `0`, *n* and per identifier, that identifier and a `CString`.
pub(super) fn framed_id_map_end(r: &Reader<'_>) -> Option<usize> {
    (0..=ID_MAP_LEAD).step_by(2).find_map(|k| {
        let start = r.p.checked_add(k)?;
        let count = r
            .pu32(start)
            .ok()
            .filter(|n| (1..=ID_MAP_ENTRIES).contains(n))?;
        let n = usize::try_from(count).ok()?;
        let list_start = start.checked_add(4)?;
        let ids = (0..n)
            .map(|i| {
                i.checked_mul(4)
                    .and_then(|off| list_start.checked_add(off))
                    .and_then(|p| r.pu32(p).ok())
            })
            .collect::<Option<Vec<_>>>()?;
        if !ids.windows(2).all(|w| w[0] < w[1]) {
            return None;
        }
        let mut head = [1, 0, 0, 0, 0, 0, 0, 0];
        head[4..].copy_from_slice(&count.to_le_bytes());
        let after = list_start.checked_add(4_usize.checked_mul(n)?)?;
        let search_end = after.checked_add(ID_MAP_GAP)?;
        let pairs = (after..=search_end).find(|&q| r.eq(q, &head))?;
        let mut q = pairs.checked_add(8)?.checked_add(8_usize.checked_mul(n)?)?;
        head[0] = 0;
        if !r.eq(q, &head) {
            return None;
        }
        q = q.checked_add(8)?;
        for id in ids {
            if r.pu32(q).ok()? != id {
                return None;
            }
            q = r.cstring_end(q.checked_add(4)?)?;
        }
        Some(q)
    })
}

pub(super) fn blob_around_next(r: &Reader<'_>, reach: usize, next: Option<usize>) -> Option<usize> {
    let end = next
        .or_else(|| r.p.checked_add(reach))
        .unwrap_or(r.len())
        .min(r.len());
    (r.p..end).find(|&q| {
        isblob(r, q).unwrap_or(false)
            && at_byte_ok(r, q, BLOB_ZLIB_HEADER_AT, |b| b == ZLIB_HEADER)
            && next.map_or_else(
                || at_eq(r, q, 10, &BLOB_MARK),
                |next| {
                    q.checked_add(6).is_some_and(|q6| {
                        r.pu32(q6)
                            .ok()
                            .and_then(|b| usize::try_from(b).ok())
                            .and_then(|b| q6.checked_add(b))
                            .is_some_and(|end| end > next)
                    })
                },
            )
    })
}

const MARKED_REFERENCES: &[&str] = &[
    "moFaceRef_c",
    "moEdgeRef_c",
    "moLoopRef_c",
    "moSilhEdgeRef_c",
    "moSilhVertexRef_c",
];

const COMPONENT_BODIES: &[&str] = &[
    "moCompSketchEntHandle_c",
    "moCompFace_c",
    "moCompEdge_c",
    "moCompVertex_c",
    "moRefPlane_c",
    "moAtom_c",
];

pub(super) const BEND_VIEW_REACH: usize = 600;

pub(super) fn next_object_tag(r: &Reader<'_>, from: usize) -> Res<Option<usize>> {
    next_object_within(r, from, BEND_VIEW_REACH)
}

pub(super) fn next_object_within(r: &Reader<'_>, from: usize, reach: usize) -> Res<Option<usize>> {
    let limit = from.checked_add(reach).unwrap_or(r.len());
    let mut j = from;
    while j < limit && j.checked_add(4).is_some_and(|end| end < r.len()) {
        let w = r.pu16(j)?;
        if hop_count_at(r, j) {
            // A count of the identity hops that follow, not a back-reference.
            let Some(next) = j.checked_add(2) else {
                break;
            };
            j = next;
            continue;
        }
        if let Some(end) = reference_list_end(r, j) {
            // A counted list of back-references to earlier objects.
            j = end;
            continue;
        }
        let body = r.tag_end(j);
        if r.tagged_class_at(j).is_some_and(|c| {
            super::super::rule(c).is_some()
                && (!c.ends_with("Handle") || handle_body_at(r, body))
                && (!sketch_dimension_class(c) || r.zeros(body, 4))
                && (!super::super::refs::is_id_rep_class(c) || id_rep_body_at(r, body))
                && (!COMPONENT_BODIES.contains(&&**c) || objat(r, body))
                && !c.ends_with("Units_c")
                && (!c.ends_with("Folder_c") || objat(r, body))
                && (!MARKED_REFERENCES.contains(&&**c) || super::super::refs::marker_at(r, body))
                && (!(c.ends_with("Parameter_c") || c.ends_with("Ref_w")) || pointer_at(r, body))
                && (!matches!(&**c, "suObList" | "moOneContour_c") || list_body_at(r, body))
                && (&**c != "moSketchRegion_c" || region_body_at(r, body))
        }) {
            return Ok(Some(j));
        }
        let schema_zero = || declaration_at(r.b, j).is_some_and(|found| found.schema == 0);
        if w == 0xffff
            && (j.checked_add(2).is_some_and(|p| r.eq(p, &[1, 0])) || schema_zero())
            && declared_rule(r, j)?
        {
            return Ok(Some(j));
        }
        let Some(next) = j.checked_add(1) else {
            break;
        };
        j = next;
    }
    Ok(None)
}

fn pointer_at(r: &Reader<'_>, at: usize) -> bool {
    objat(r, at) || r.zeros(at, 2) || r.back_ref_class(at).is_some()
}

/// Whether a `moSketchRegion_c` body stands at `at`: an object, or a back-reference to a sketch or
/// profile feature.
fn region_body_at(r: &Reader<'_>, at: usize) -> bool {
    objat(r, at)
        || r.back_ref_class(at)
            .is_some_and(|c| c.contains("Sketch") || c.contains("Profile"))
}

const SCANNED_LIST_MAX: u16 = 4096;

/// Whether a `suObList` body stands at `at`: a u16 count up to [`SCANNED_LIST_MAX`].
fn list_body_at(r: &Reader<'_>, at: usize) -> bool {
    r.pu16(at).is_ok_and(|n| n <= SCANNED_LIST_MAX)
}

const REFERENCE_LIST_MIN: u16 = 4;
const REFERENCE_LIST_MAX: u16 = 4096;

/// Where a counted list of back-references at `at` ends: a little-endian u16 count *n* and *n*
/// u16 indices of objects read before.
fn reference_list_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let n = r
        .pu16(at)
        .ok()
        .filter(|n| (REFERENCE_LIST_MIN..=REFERENCE_LIST_MAX).contains(n))?;
    let start = at.checked_add(2)?;
    (0..n).try_fold(start, |at, _| {
        r.back_ref_at(at)
            .filter(|&index| index < r.counter)
            .map(|_| r.tag_end(at))
    })
}

/// Whether a little-endian u16 count of identity hops stands at `at`: a small non-zero u16 that
/// is not a class tag, then a new identity hop (its class tag and body).
fn hop_count_at(r: &Reader<'_>, at: usize) -> bool {
    let Some(at2) = at.checked_add(2) else {
        return false;
    };
    r.pu16(at).is_ok_and(|n| n != 0 && !tagword(n))
        && r.tagged_class_at(at2)
            .is_some_and(|c| super::super::refs::is_id_rep_class(c))
        && id_rep_body_at(r, r.tag_end(at2))
}

pub(super) fn id_rep_body_at(r: &Reader<'_>, at: usize) -> bool {
    isclass(r, r.tag_end(at), &["moFR_c"]).unwrap_or(false)
}

/// Whether an id-rep class declaration (`ff ff`, a schema word, the name's length and the name)
/// and its body start at `at`.
pub(super) fn declared_id_rep_body_at(r: &Reader<'_>, at: usize) -> bool {
    r.eq(at, &[0xff, 0xff])
        && rep_declared_at(r, at)
        && r.body_at(at).is_ok_and(|body| id_rep_body_at(r, body))
}

/// Whether `class` is a sketch dimension, whose body opens with u32 `0`.
fn sketch_dimension_class(class: &str) -> bool {
    class.starts_with("sg") && (class.ends_with("Dist") || class.ends_with("Dim"))
}

/// Whether a handle object's body (a u16 slot, then i32 `-1`, `-2` or a
/// small index) stands at `at`.
fn handle_body_at(r: &Reader<'_>, at: usize) -> bool {
    at.checked_add(2).is_some_and(|p| {
        r.pu32(p).is_ok_and(|word| {
            word == 0xffff_ffff || word == 0xffff_fffe || word < HANDLE_INDEX_LIMIT
        })
    })
}

/// The largest index a handle writes in place of its i32 `-1`.
const HANDLE_INDEX_LIMIT: u32 = 4096;

fn declared_rule(r: &Reader<'_>, at: usize) -> Res<bool> {
    Ok(class_name_at(r, at)?.is_some_and(|name| super::super::rule(&name).is_some()))
}

/// The most zero bytes before a compressed body that opens a framed block.
pub(super) const FRAMED_BLOB_LEAD: usize = 4;
pub(super) const FRAME_REACH: usize = 400;
pub(super) const GORDON_FRAME_REACH: usize = 4096;

pub(super) fn bend_frame(reader: &Reader<'_>, reach: usize) -> Option<usize> {
    let end = reader
        .p
        .checked_add(reach)
        .unwrap_or(reader.len())
        .min(reader.len());
    (reader.p..end).find_map(|cursor| named_object_start(reader, cursor, true))
}

pub(super) fn flag_run_end(r: &Reader<'_>, from: usize) -> Option<usize> {
    let mut flags = 0_usize;
    let end = from.checked_add(FLAG_RUN_REACH)?;
    let min_at = from.checked_add(FLAG_RUN_MIN)?;
    for at in from..end {
        if at >= min_at && objat(r, at) {
            return Some(at);
        }
        match r.byte(at).ok()? {
            0 => {}
            1 if flags < FLAG_RUN_FLAGS => flags = flags.checked_add(1_usize)?,
            _ => return None,
        }
    }
    None
}

const FLAG_RUN_REACH: usize = 80;
const FLAG_RUN_MIN: usize = 32;
const FLAG_RUN_FLAGS: usize = 6;
