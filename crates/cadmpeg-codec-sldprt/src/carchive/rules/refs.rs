//! Face, edge, loop and vertex references.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::reader::{bad, Ptr, Reader, Res, V};
use super::feature::{
    before_named_string, is_version, isclass, objat, two_handle_at, M12345, TWO_HANDLE_RUN,
};
use crate::layout::identity_reference_header as header;
use crate::layout::three_sentinel_box_block as sentinel_box;
use crate::stored::{marker_count, marker_header};
use crate::word::LONG_TAG_WORD;
use cadmpeg_core::mfc_string::text_range;

/// The zero bytes that end the entries of a reference in a file whose `swVersion` is below 10000.
const REF_TRAILER_BEFORE_10000: usize = 4;

pub(super) fn identity_reference_at(r: &Reader<'_>, at: usize) -> bool {
    let (Some(form), Some(zero_word), Some(marker)) = (
        at.checked_add(header::FORM),
        at.checked_add(header::ZERO_WORD),
        at.checked_add(header::MARKER),
    ) else {
        return false;
    };
    r.pu32(form).ok() == Some(header::FORM_VALUE)
        && r.pu32(zero_word).ok() == Some(header::ZERO_WORD_VALUE)
        && marker_header(r.b, marker).is_some_and(|count| count <= crate::word::REFERENCE_HOP_LIMIT)
}

use crate::word::is_id_rep_class;

pub(crate) fn hop_at(r: &Reader<'_>, at: usize) -> bool {
    super::feature::class_name_at(r, at)
        .ok()
        .flatten()
        .is_some_and(|class| is_id_rep_class(&class))
}

fn back_ref_hop_at(r: &Reader<'_>, at: usize) -> bool {
    r.back_ref_class(at).is_some_and(is_id_rep_class)
}

const EXTRA_HOP_ZEROS: usize = 16;
const EXTRA_HOPS: usize = 256;

const TRAILER_LEAD: usize = 8;
const SHORT_TRAILER_LEADS: [usize; 2] = [2, 4];

/// The zero bytes of a reference's trailer at the reader's position: eight, or two or four when
/// the version and four zero bytes follow them.
fn trailer_lead(r: &Reader<'_>) -> Option<usize> {
    if r.zeros(r.p, TRAILER_LEAD) {
        return Some(TRAILER_LEAD);
    }
    SHORT_TRAILER_LEADS.into_iter().find(|&z| {
        r.zeros(r.p, z)
            && r.p
                .checked_add(z)
                .is_some_and(|at| super::feature::isver(r, at))
            && r.p
                .checked_add(z)
                .and_then(|at| at.checked_add(4))
                .is_some_and(|at| r.zeros(at, 4))
    })
}

pub(crate) const VERSION_GAPS: [usize; 3] = [2, 4, 6];
const REFERENCE_LONG_VERSION_GAP: usize = 8;
const HOP_SEPARATOR_MAX: u32 = 1;
const HOP_GROUP_WORD_MAX: u32 = 16;
const VERTEX_HEADER: usize = 36;
/// The hop separator u32 `1` that can follow a reference's last hop.
const LAST_HOP_SEPARATOR: [u8; 4] = [1, 0, 0, 0];
/// The u32 `2`, alone or before u32 `0`, that can follow one of a
/// reference's hops.
const HOP_WORD: [u8; 4] = [2, 0, 0, 0];
const WORDED_FACE_TAIL: usize = 6;
/// The zero bytes after the trailer of an edge reference whose last hop
/// is followed by that word or by u32 `1`.
const WORDED_EDGE_TAIL: usize = 4;
/// The most zero bytes between the last word of a reference's tail and the face GUID that follows
/// it: the four optional zero bytes, the u16 `0` that opens the GUID's `CString` and fourteen
/// further zero bytes (§2.3).
const GUID_LEAD: usize = 20;
const MARK_RECORD: &str = "moPMarkRecord_c";
/// The UTF-16 code units of a GUID: eight, four, four, four and twelve
/// hexadecimal digits, separated by hyphens.
const GUID_UNITS: usize = 36;
const GUID_HYPHENS: [usize; 4] = [8, 13, 18, 23];

fn guid_at(r: &Reader<'_>, at: usize) -> bool {
    let Some(text) = text_range(r.b, at).filter(|text| text.len() == 2 * GUID_UNITS) else {
        return false;
    };
    (0..GUID_UNITS).all(|i| {
        let Some(unit_at) = i.checked_mul(2).and_then(|off| text.start.checked_add(off)) else {
            return false;
        };
        let Ok(unit) = r.pu16(unit_at) else {
            return false;
        };
        if GUID_HYPHENS.contains(&i) {
            unit == u16::from(b'-')
        } else {
            u8::try_from(unit)
                .ok()
                .is_some_and(|byte| char::from(byte).is_ascii_hexdigit())
        }
    })
}

pub(crate) fn ref_(r: &mut Reader<'_>) -> Res<V> {
    let face = r.last_class().is_some_and(|c| &*c == "moFaceRef_c");
    let h = r.p;
    let marker_at = h.checked_add(20);
    let pushed = if face
        && !r.eq(h, &[2, 0, 0, 0])
        && marker_at.is_some_and(|at| r.eq(at, &header::MARKER_VALUE))
    {
        if let (Some(&(_, start)), Some(marker)) = (r.open.last(), marker_at) {
            r.begin_face_ref(start, marker);
            true
        } else {
            false
        }
    } else {
        false
    };
    let edge = r.last_class().is_some_and(|c| &*c == "moEdgeRef_c")
        && marker_at.is_some_and(|at| r.eq(at, &header::MARKER_VALUE));
    let around = r.last_class().is_some_and(|c| &*c == "moLoopRef_c")
        && marker_at.is_some_and(|at| r.eq(at, &header::MARKER_VALUE));
    let [mut from, _] = r.hop_marks();
    let result = ref_inner(r, &mut from);
    if edge && result.is_ok() {
        let marker = marker_at.ok_or_else(|| bad("edge ref marker offset"))?;
        let entries = marker_count(r.b, marker).ok_or_else(|| bad("edge ref count"))?;
        r.note_edge_ref(marker, entries, from);
    }
    if let (true, true, Some(marker)) = (around, result.is_ok(), marker_at) {
        let entries = marker_count(r.b, marker).ok_or_else(|| bad("loop ref count"))?;
        r.note_loop_ref(marker, entries, from);
    }
    if pushed {
        r.end_face_ref(result.is_ok());
    }
    result
}

const EDGE_IDENTITY_ENTRY: u32 = 4;

pub(crate) fn marker_at(r: &Reader<'_>, body: usize) -> bool {
    body.checked_add(20)
        .is_some_and(|at| r.eq(at, &header::MARKER_VALUE))
}

fn ref_inner(r: &mut Reader<'_>, from: &mut usize) -> Res<V> {
    let face = r.last_class().is_some_and(|c| &*c == "moFaceRef_c");
    let edge = r.last_class().is_some_and(|c| &*c == "moEdgeRef_c");
    r.st.face = face;
    let h = r.p;
    let vertex_at = h
        .checked_add(VERTEX_HEADER)
        .ok_or_else(|| bad("ref vertex offset"))?;
    let marker = h.checked_add(20).ok_or_else(|| bad("ref marker offset"))?;
    let kind2 =
        r.eq(h, &[2, 0, 0, 0]) || super::feature::isclass(r, vertex_at, &["moVertexRef_c"])?;
    r.skip(if kind2 { VERTEX_HEADER } else { 38 });
    let Some(cnt) = marker_count(r.b, marker) else {
        return Err(bad("no marker"));
    };
    if cnt > crate::word::REFERENCE_HOP_LIMIT {
        return Err(bad("count"));
    }
    if kind2 {
        let [before, _] = r.hop_marks();
        let vertex = r.ptr(Some(&["moVertexRef_c"]))?;
        if let Ptr::Obj { value, .. } = &vertex {
            let counted = value.as_int().and_then(|n| usize::try_from(n).ok());
            *from = from
                .checked_add(counted.unwrap_or(0))
                .ok_or_else(|| bad("hop count overflow"))?;
        } else {
            r.forget_hops(before);
        }
    }
    let mut worded = false;
    let mut last_null = false;
    for entry in 0..cnt {
        let [before, _] = r.hop_marks();
        last_null = r.ptr(None)?.is_null();
        if edge && entry == EDGE_IDENTITY_ENTRY {
            r.note_edge_identity(marker, before);
        }
        if r.eq(r.p, &HOP_WORD)
            && (r.p.checked_add(4).is_some_and(|at| hop_at(r, at))
                || r.p.checked_add(4).is_some_and(|at| r.zeros(at, 8)))
        {
            r.skip(HOP_WORD.len());
            worded = true;
        } else if r.eq(r.p, &HOP_WORD)
            && r.p.checked_add(4).is_some_and(|at| r.zeros(at, 4))
            && r.p.checked_add(8).is_some_and(|at| hop_at(r, at))
        {
            r.skip(const { HOP_WORD.len() + 4 });
            worded = true;
        }
    }
    let mut extra = 0_usize;
    loop {
        if extra >= EXTRA_HOPS {
            break;
        }
        if r.zeros(r.p, 8) {
            let Some(z) = (8..=EXTRA_HOP_ZEROS)
                .find(|&z| r.zeros(r.p, z) && r.p.checked_add(z).is_some_and(|at| hop_at(r, at)))
            else {
                break;
            };
            r.skip(z);
        }
        if !hop_at(r, r.p)
            && r.pu32(r.p)? <= HOP_SEPARATOR_MAX
            && r.p.checked_add(4).is_some_and(|at| hop_at(r, at))
        {
            r.skip(4);
        } else if !hop_at(r, r.p)
            && r.pu32(r.p)? <= HOP_SEPARATOR_MAX
            && r.p.checked_add(4).is_some_and(|at| r.zeros(at, 4))
            && r.p.checked_add(8).is_some_and(|at| hop_at(r, at))
        {
            r.skip(8);
        } else if r.eq(r.p, &HOP_WORD) && r.p.checked_add(4).is_some_and(|at| hop_at(r, at)) {
            r.skip(HOP_WORD.len());
            worded = true;
        } else if !hop_at(r, r.p)
            && r.zeros(r.p, 4)
            && r.p.checked_add(4).is_some_and(|at| {
                r.eq(at, &HOP_WORD) || r.pu32(at).is_ok_and(|w| w <= HOP_SEPARATOR_MAX)
            })
            && r.p.checked_add(8).is_some_and(|at| hop_at(r, at))
        {
            // u32 `0` before the hop word or a separator.
            worded |= r.p.checked_add(4).is_some_and(|at| r.eq(at, &HOP_WORD));
            r.skip(8);
        } else if r.eq(r.p, &HOP_WORD)
            && r.p.checked_add(4).is_some_and(|at| r.zeros(at, 4))
            && r.p.checked_add(8).is_some_and(|at| hop_at(r, at))
        {
            r.skip(const { HOP_WORD.len() + 4 });
            worded = true;
        } else if !hop_at(r, r.p)
            && r.zeros(r.p, 2)
            && r.p.checked_add(2).is_some_and(|at| hop_at(r, at))
        {
            r.skip(2);
        } else if !hop_at(r, r.p)
            && r.zeros(r.p, 6)
            && r.p.checked_add(6).is_some_and(|at| hop_at(r, at))
        {
            // u32 `0` and u16 `0`.
            r.skip(6);
        } else if !hop_at(r, r.p)
            && r.pu32(r.p)? <= HOP_SEPARATOR_MAX
            && r.p
                .checked_add(4)
                .is_some_and(|at| r.pu32(at).is_ok_and(|w| w <= HOP_GROUP_WORD_MAX))
            && r.p
                .checked_add(8)
                .is_some_and(|at| r.pu32(at).is_ok_and(|w| w <= HOP_SEPARATOR_MAX))
            && r.p.checked_add(12).is_some_and(|at| hop_at(r, at))
        {
            // Three words: a flag, a small count and a flag.
            r.skip(12);
        }
        if !hop_at(r, r.p) {
            break;
        }
        r.ptr(None)?;
        extra = extra
            .checked_add(1)
            .ok_or_else(|| bad("extra hop count overflow"))?;
    }
    if r.eq(r.p, &HOP_WORD)
        && r.p
            .checked_add(HOP_WORD.len())
            .is_some_and(|at| r.zeros(at, 8))
    {
        r.skip(HOP_WORD.len());
        worded = true;
    } else if r.zeros(r.p, 4)
        && r.p.checked_add(4).is_some_and(|at| r.eq(at, &HOP_WORD))
        && r.p
            .checked_add(const { 4 + HOP_WORD.len() })
            .is_some_and(|at| r.zeros(at, 8))
    {
        // u32 `0` before the hop word.
        r.skip(const { 4 + HOP_WORD.len() });
        worded = true;
    }
    let mut separated = worded;
    if r.eq(r.p, &LAST_HOP_SEPARATOR)
        && r.p
            .checked_add(LAST_HOP_SEPARATOR.len())
            .is_some_and(|at| r.zeros(at, 8))
    {
        r.skip(LAST_HOP_SEPARATOR.len());
        separated = true;
    }
    if !r.zeros(r.p, 8)
        && r.zeros(r.p, 2)
        && r.p
            .checked_add(2)
            .is_some_and(|at| back_ref_hop_at(r, at) && r.zeros(r.tag_end(at), 8))
    {
        // u16 `0` and a further hop written as a back-reference before the trailer.
        r.skip(2);
        r.ptr(None)?;
    }
    if !r.zeros(r.p, 8)
        && r.zeros(r.p, 4)
        && r.p
            .checked_add(4)
            .is_some_and(|at| r.eq(at, &LAST_HOP_SEPARATOR))
        && r.p
            .checked_add(const { 4 + LAST_HOP_SEPARATOR.len() })
            .is_some_and(|at| r.zeros(at, 8))
    {
        // u32 `0` before the last hop's separator.
        r.skip(const { 4 + LAST_HOP_SEPARATOR.len() });
        separated = true;
    }
    let Some(lead) = trailer_lead(r) else {
        // Below 10000 the entries end with four zero bytes; the structure after the reference
        // can begin with four more, which the eight-byte read above takes in.
        if !face && before_named_string(r) && r.zeros(r.p, 4) {
            r.skip(REF_TRAILER_BEFORE_10000);
            return Ok(V::map([("cnt", V::from(cnt))]));
        }
        if last_null && extra == 0 {
            return Ok(V::map([("cnt", V::from(cnt)), ("guid", V::None)]));
        }
        return Err(bad("trailer zeros"));
    };
    r.skip(lead);
    if let Some(gap) = VERSION_GAPS
        .into_iter()
        .chain([REFERENCE_LONG_VERSION_GAP])
        .find(|&gap| {
            r.zeros(r.p, gap)
                && r.p
                    .checked_add(gap)
                    .is_some_and(|at| super::feature::isver(r, at))
                && r.p
                    .checked_add(gap)
                    .and_then(|at| at.checked_add(4))
                    .is_some_and(|at| r.zeros(at, 4))
        })
    {
        r.skip(gap);
    }
    let nv = if r.p.checked_add(8).is_some_and(|end| end <= r.len()) {
        Some(r.pu32(r.p)?)
    } else {
        None
    };
    let padded = !r.st.reference.unpadded_face;
    if nv.is_some_and(is_version) && r.p.checked_add(4).is_some_and(|at| r.zeros(at, 4)) {
        r.skip(8);
        if r.st.face && padded && r.zeros(r.p, 4) {
            r.skip(4);
        }
    } else if r.st.face && padded && worded && r.zeros(r.p, WORDED_FACE_TAIL) {
        r.skip(WORDED_FACE_TAIL);
    } else if !r.st.face && separated && r.zeros(r.p, WORDED_EDGE_TAIL) {
        r.skip(WORDED_EDGE_TAIL);
    } else if r.st.face && padded && super::feature::ver_or(r, 99999) < 14000 && r.zeros(r.p, 4) {
        r.skip(4);
        if !super::feature::objat(r, r.p)
            && r.zeros(r.p, 2)
            && r.p.checked_add(2).is_some_and(|at| {
                super::feature::objat(r, at) || r.eq(at, &[0, 0, 0xff, 0xfe, 0xff])
            })
        {
            r.skip(2);
        }
    }
    let mut guid = V::None;
    if r.st.face && !r.open.iter().any(|(class, _)| &**class == MARK_RECORD) {
        // The face's GUID stands behind the tail bytes this reference wrote, its version among
        // them. A mark record writes the GUID of each of its faces itself.
        if let Some(z) = (0..=GUID_LEAD)
            .step_by(2)
            .find(|&z| r.zeros(r.p, z) && r.p.checked_add(z).is_some_and(|at| guid_at(r, at)))
        {
            // The lead bytes are zero, so no object stands in them and the walk passes over
            // nothing.
            r.skip(z);
            guid = V::from(r.cstring()?);
        }
    }
    Ok(V::map([("cnt", V::from(cnt)), ("guid", guid)]))
}

/// The words between a vertex reference's hop chains: u32 `1` and eight zero bytes.
const VERTEX_HOP_SEPARATOR: [u8; 12] = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

const VERTEX_TRAILER_WORD_MAX: u32 = 3;

/// The word of a vertex reference's trailer that stands only before a version and one point.
const VERTEX_TRAILER_POINT_WORD: u32 = 4;

/// Whether a vertex reference's 8-byte trailer starts at `at`: eight zero
/// bytes, or u32 `1` to `3` and u32 `0`; or u32 `4` and u32 `0` before the version, u32 `0` and the
/// point count `1`.
fn vertex_trailer_at(r: &Reader<'_>, at: usize) -> bool {
    let zero_word = |delta: usize| at.checked_add(delta).is_some_and(|p| r.zeros(p, 4));
    let one_point = || {
        at.checked_add(8)
            .is_some_and(|p| super::feature::isver(r, p))
            && zero_word(12)
            && at.checked_add(16).is_some_and(|p| r.eq(p, &[1, 0, 0, 0]))
    };
    r.pu32(at).is_ok_and(|word| {
        word <= VERTEX_TRAILER_WORD_MAX || (word == VERTEX_TRAILER_POINT_WORD && one_point())
    }) && zero_word(4)
}

/// The hop count of the edge reference whose header stands before the vertex reference that is
/// being read.
fn edge_hops_around_vertex(r: &Reader<'_>) -> Option<u32> {
    const COUNT_AT: usize = 8;
    let [.., (outer, _), (_, vertex)] = r.open.as_slice() else {
        return None;
    };
    if &**outer != "moEdgeRef_c" {
        return None;
    }
    let header = vertex.checked_sub(VERTEX_HEADER)?;
    r.pu32(header.checked_add(COUNT_AT)?).ok()
}

pub(crate) fn vertexref(r: &mut Reader<'_>) -> Res<V> {
    let h = r.p;
    r.skip(38);
    let cnt_at = h
        .checked_add(8)
        .ok_or_else(|| bad("vertex ref count offset"))?;
    let cnt = r.pu32(cnt_at)?;
    if !r.ffs(h, 8) || cnt > 4096 {
        return Err(bad("vertex ref header"));
    }
    for _ in 0..cnt {
        r.ptr(None)?;
    }
    let mut own_hops = None;
    let mut further_hops = 0_u32;
    loop {
        let skip = if r.eq(r.p, &VERTEX_HOP_SEPARATOR)
            && r.p
                .checked_add(VERTEX_HOP_SEPARATOR.len())
                .is_some_and(|at| hop_at(r, at))
        {
            // u32 `1` and eight zero bytes before further hops.
            VERTEX_HOP_SEPARATOR.len()
        } else if !vertex_trailer_at(r, r.p) || r.p.checked_add(8).is_some_and(|at| hop_at(r, at)) {
            let Some(z) = (2..=EXTRA_HOP_ZEROS)
                .find(|&z| r.zeros(r.p, z) && r.p.checked_add(z).is_some_and(|at| hop_at(r, at)))
            else {
                break;
            };
            z
        } else {
            break;
        };
        r.skip(skip);
        own_hops.get_or_insert_with(|| r.snapshot());
        while hop_at(r, r.p) {
            r.ptr(None)?;
            further_hops = further_hops
                .checked_add(1)
                .ok_or_else(|| bad("vertex ref hop count"))?;
        }
    }
    if r.eq(r.p, &LAST_HOP_SEPARATOR)
        && r.p
            .checked_add(LAST_HOP_SEPARATOR.len())
            .is_some_and(|at| vertex_trailer_at(r, at))
    {
        r.skip(LAST_HOP_SEPARATOR.len());
    }
    if !vertex_trailer_at(r, r.p) {
        if before_named_string(r)
            && r.zeros(r.p, REF_TRAILER_BEFORE_10000)
            && edge_hops_around_vertex(r) == Some(further_hops)
        {
            if let Some(end) = own_hops {
                // The further hops and the four zero bytes after them are the edge's.
                r.restore(end);
                return Ok(V::from(cnt));
            }
        }
        return Err(bad(format!("vertex ref trailer at +{}", r.p)));
    }
    if let Some(end) = own_hops.filter(|_| {
        r.p.checked_add(8)
            .is_some_and(|at| super::feature::isclass(r, at, &["moEdgeRef_c"]).unwrap_or(false))
    }) {
        r.restore(end);
        return Ok(V::from(cnt));
    }
    r.skip(8);
    let nv = r.pu32(r.p)?;
    if is_version(nv) && r.p.checked_add(4).is_some_and(|at| r.zeros(at, 4)) {
        r.skip(8);
    }
    let k = r.u32()?;
    for _ in 0..k {
        r.f64()?;
        r.f64()?;
        r.f64()?;
    }
    Ok(V::from(cnt))
}

const REF_BLOCK_LONG_LEAD: usize = 44;

/// The bytes of a handle block's -12345 run and the u32 `0` after it.
const REF_BLOCK_RUN: usize = 16;

/// Whether three u32, u32 `0` and a version number stand at the reader's position, where a
/// handle block's -12345 run and u32 `0` stand before the version.
fn words_before_version(r: &Reader<'_>) -> bool {
    r.p.checked_add(REF_BLOCK_RUN - 4)
        .is_some_and(|at| r.zeros(at, 4))
        && r.p
            .checked_add(REF_BLOCK_RUN)
            .is_some_and(|at| super::feature::isver(r, at))
}

/// Whether a face's handle block starts at `at` with ten zero bytes: a u32 identifier, u32 `0`,
/// i32 `-1`, u32 `0` and a run of two i32 `-12345`.
fn zero_led_face_block_at(r: &Reader<'_>, at: usize) -> bool {
    const ZEROS: usize = 10;
    const FRAME: [u8; 12] = [0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];
    const RUN: usize = ZEROS + 4 + FRAME.len();
    r.zeros(at, ZEROS)
        && at
            .checked_add(ZEROS)
            .is_some_and(|p| r.pu32(p).is_ok_and(|id| id != 0))
        && at.checked_add(ZEROS + 4).is_some_and(|p| r.eq(p, &FRAME))
        && at.checked_add(RUN).is_some_and(|p| two_handle_at(r, p))
}

/// Puts the reader at the start of a face's handle block whose first four zero bytes the face
/// reference took as its padding.
pub(crate) fn face_handle_start(r: &mut Reader<'_>) {
    const PADDING: usize = 4;
    if let Some(start) =
        r.p.checked_sub(PADDING)
            .filter(|&start| zero_led_face_block_at(r, start))
    {
        r.p = start;
    }
}

pub(crate) fn refblock(r: &mut Reader<'_>) -> Res<()> {
    if r.eq(r.p, &[0, 0, 1, 0])
        && r.p
            .checked_add(4)
            .is_some_and(|at| isclass(r, at, &["moContextChainComponent_c"]).unwrap_or(false))
    {
        r.skip(4);
        r.ptr(None)?;
        if r.zeros(r.p, 12) && r.p.checked_add(12).is_some_and(|at| !r.ffs(at, 4)) {
            r.skip(12);
        } else {
            let mut x = vec![0; 12];
            x.extend_from_slice(&[0xff; 4]);
            r.expect_bytes(&x, "ref block context -1")?;
        }
        return Ok(());
    }
    let z = r.zero_run(r.p, usize::MAX);
    let long =
        r.p.checked_add(z)
            .ok_or_else(|| bad("ref block offset overflow"))?;
    if r.eq(long, &[1, 0, 0, 0])
        && long.checked_add(8).is_some_and(|at| r.ffs(at, 4))
        && long.checked_add(12).is_some_and(|at| r.zeros(at, 16))
        && long.checked_add(32).is_some_and(|at| r.zeros(at, 4))
        && long.checked_add(36).is_some_and(|at| r.ffs(at, 4))
        && long.checked_add(40).is_some_and(|at| r.zeros(at, 4))
        && long
            .checked_add(REF_BLOCK_LONG_LEAD)
            .is_some_and(|at| r.eq(at, &M12345) || two_handle_at(r, at))
    {
        // u32 `1`, a u32, i32 `-1`, sixteen zero bytes, a u32, u32 `0`, i32 `-1` and u32 `0`.
        r.skip(
            z.checked_add(REF_BLOCK_LONG_LEAD)
                .ok_or_else(|| bad("ref block skip overflow"))?,
        );
    } else if r.eq(long, &[1, 0, 0, 0])
        && long
            .checked_add(24)
            .is_some_and(|at| r.eq(at, &M12345) || two_handle_at(r, at))
    {
        r.skip(
            z.checked_add(8)
                .ok_or_else(|| bad("ref block skip overflow"))?,
        );
        r.u32()?;
        // Zero bytes, or u32 `0`, u32 `1` and u32 `0`.
        if r.zeros(r.p, 4)
            && r.p.checked_add(4).is_some_and(|at| r.eq(at, &[1, 0, 0, 0]))
            && r.p.checked_add(8).is_some_and(|at| r.zeros(at, 4))
        {
            r.skip(12);
        } else {
            r.expect_zeros(12, "ref block 12 zero")?;
        }
    } else if r.zeros(r.p, 10)
        && r.p.checked_add(14).is_some_and(|at| r.zeros(at, 12))
        && r.p.checked_add(26).is_some_and(|at| r.eq(at, &M12345))
    {
        r.skip(10);
        r.u32()?;
        r.skip(12);
    } else {
        r.expect_zeros(10, "ref block 10 zero")?;
        r.u32()?;
        r.expect_bytes(
            &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0],
            "ref block 0 -1 0",
        )?;
    }
    if two_handle_at(r, r.p) {
        r.skip(TWO_HANDLE_RUN);
        r.u32()?;
        return r.expect_zeros(8, "ref block 8 zero after the version");
    }
    if !r.eq(r.p, &M12345) && words_before_version(r) {
        // Three u32 and u32 `0` in place of the -12345 run, then the version.
        r.skip(REF_BLOCK_RUN);
        return version_tail(r);
    }
    handle_run(r)
}

/// The bytes of a handle-only reference before its back-reference.
pub(crate) const HANDLE_ONLY_LEAD: [u8; 10] = [0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
/// The zero bytes between that back-reference and the handle run.
const HANDLE_ONLY_ZEROS: usize = 14;
/// Those bytes when u32 `0`, u32 `1` and u32 `0` follow their first two, as in [`refblock`].
const HANDLE_ONLY_WORDS: [u8; HANDLE_ONLY_ZEROS] = [0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
/// The bytes from the start of a handle-only reference to its handle run.
const HANDLE_ONLY_RUN: usize = 26;

pub(crate) fn handle_only_at(r: &Reader<'_>) -> bool {
    r.eq(r.p, &HANDLE_ONLY_LEAD)
        && r.p
            .checked_add(HANDLE_ONLY_RUN)
            .is_some_and(|at| r.eq(at, &M12345))
}

/// The handle block of a reference that writes no reference object: u16 `0`,
/// u32 `1`, u32 `0`, a back-reference, fourteen zero bytes or [`HANDLE_ONLY_WORDS`], three i32
/// `-12345`, u32 `0` and the version with its tail.
pub(crate) fn handle_only(r: &mut Reader<'_>) -> Res<()> {
    r.skip(HANDLE_ONLY_LEAD.len());
    r.ptr(None)?;
    if r.eq(r.p, &HANDLE_ONLY_WORDS) {
        r.skip(HANDLE_ONLY_ZEROS);
    } else {
        r.expect_zeros(HANDLE_ONLY_ZEROS, "handle-only reference zero bytes")?;
    }
    handle_run(r)
}

/// Reads the handle run at the reader's position; see [`handle_run_end`].
pub(crate) fn handle_run(r: &mut Reader<'_>) -> Res<()> {
    r.p = handle_run_end(r, r.p).ok_or_else(|| bad(format!("handle run at +{}", r.p)))?;
    Ok(())
}

/// Reads the version that follows a handle run, and its tail; see [`version_tail_end`].
pub(crate) fn version_tail(r: &mut Reader<'_>) -> Res<()> {
    r.p = version_tail_end(r, r.p).ok_or_else(|| bad(format!("handle version at +{}", r.p)))?;
    Ok(())
}

/// Where the handle run at `at` ends: three i32 `-12345`, u32 `0` and the version with its tail.
pub(crate) fn handle_run_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    (r.eq(
        at.checked_add(sentinel_box::SENTINELS)?,
        &sentinel_box::SENTINELS_VALUE,
    ) && r.zeros(at.checked_add(sentinel_box::ZERO)?, 4))
    .then(|| {
        at.checked_add(sentinel_box::VERSION)
            .and_then(|v| version_tail_end(r, v))
    })
    .flatten()
}

/// Where the tail of the handle block version at `at` ends: twelve zero bytes and, in one form,
/// i32 `-1`.
fn version_tail_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let end = at.checked_add(sentinel_box::BOX - sentinel_box::VERSION)?;
    let z_at = at.checked_add(4)?;
    let z_len = end.checked_sub(z_at)?;
    r.zeros(z_at, z_len)
        .then(|| end.checked_add(if r.ffs(end, 4) { 4 } else { 0 }))
        .flatten()
}

/// The zero bytes before the back-reference count of a mark record's close.
const PMARK_CLOSE_REFS_LEAD: usize = 8;
const PMARK_CLOSE_REFS_TAIL: usize = 4;
const PMARK_CLOSE_REFS: u16 = 4096;

/// The back-references that close the mark record at `at` and where they end: eight zero bytes, a
/// u16 count, that many back-references to earlier objects (a u16, or `ff 7f` and a u32) and four
/// zero bytes.
pub(crate) fn pmark_close_refs_at(r: &Reader<'_>, at: usize) -> Option<(Vec<u32>, usize)> {
    let n = r.pu16(at.checked_add(PMARK_CLOSE_REFS_LEAD)?).ok()?;
    if !r.zeros(at, PMARK_CLOSE_REFS_LEAD) || !(1..=PMARK_CLOSE_REFS).contains(&n) {
        return None;
    }
    let mut q = at.checked_add(PMARK_CLOSE_REFS_LEAD + 2)?;
    let mut refs = Vec::new();
    for _ in 0..n {
        refs.push(r.back_ref_at(q).filter(|&index| index < r.counter)?);
        q = r.tag_end(q);
    }
    r.zeros(q, PMARK_CLOSE_REFS_TAIL)
        .then(|| q.checked_add(PMARK_CLOSE_REFS_TAIL).map(|end| (refs, end)))
        .flatten()
}

const DERIVED_FIELDS_REACH: usize = 256;

pub(crate) fn derivedfeatref(r: &mut Reader<'_>) -> Res<V> {
    let feature = r.ptr(None)?;
    // The words after a component of another document are values: none of them opens an object.
    let in_context = r
        .trace
        .last()
        .is_some_and(|object| &*object.class == "moContextUnitComponent_c");
    if r.ffs(r.p, 4)
        && r.p
            .checked_add(4)
            .is_some_and(|at| isclass(r, at, &["moFR_c"]).unwrap_or(false))
    {
        // i32 `-1` after the feature's component.
        r.skip(4);
    } else if let Some(at) = r.p.checked_add(DERIVED_FIELDS_REACH).and_then(|reach| {
        (r.p..reach)
            .find(|&q| {
                r.ffs(q, 4)
                    && q.checked_add(4)
                        .is_some_and(|next| isclass(r, next, &["moFR_c"]).unwrap_or(false))
            })
            .filter(|&at| in_context || !(r.p..at).any(|q| objat(r, q)))
    }) {
        // The feature's words and handle block, which end with i32 `-1`, before its `moFR_c`.
        r.p = at
            .checked_add(4)
            .ok_or_else(|| bad("derived feat ref offset"))?;
    }
    let fr = r.ptr(Some(&["moFR_c"]))?;
    let word = r.u32()?;
    if r.zeros(r.p, 2) && r.p.checked_add(2).is_some_and(|at| objat(r, at)) {
        // u16 `0` before the feature's data object.
        r.skip(2);
    }
    let data = r.ptr(None)?;
    Ok(V::map([
        ("feature", V::from(feature)),
        ("fr", V::from(fr)),
        ("word", V::from(word)),
        ("data", V::from(data)),
    ]))
}

const SELECTOR_WORD_IDS: u32 = 4096;
const SELECTOR_WORDS_REACH: usize = 200;

/// The next object after a body selector at the reader's position and the words that follow it:
/// a u32 count, that many u32 identifiers, three u32, then words without `ff` bytes.
pub(crate) fn selector_words_end(r: &Reader<'_>) -> Option<usize> {
    let n = r.pu32(r.p).ok()?;
    if !(1..=SELECTOR_WORD_IDS).contains(&n) {
        return None;
    }
    let ids = usize::try_from(n).ok()?;
    if !(0..ids).all(|i| {
        i.checked_mul(4)
            .and_then(|off| off.checked_add(4))
            .and_then(|off| r.p.checked_add(off))
            .is_some_and(|at| {
                r.pu32(at)
                    .is_ok_and(|id| id != 0 && u16::try_from(id).is_ok())
            })
    }) {
        return None;
    }
    let words = 4_usize
        .checked_mul(ids)?
        .checked_add(16)?
        .checked_add(r.p)?;
    if (r.p..words).any(|q| {
        r.pu16(q).is_ok_and(|word| word == LONG_TAG_WORD) && r.tagged_class_at(q).is_some()
    }) {
        // A long class tag opens an object among these bytes: they are no selector.
        return None;
    }
    (words..words.checked_add(SELECTOR_WORDS_REACH)?)
        .find(|&q| objat(r, q))
        .filter(|&q| {
            let Some(len) = q.checked_sub(words) else {
                return false;
            };
            let between = r.slice(words, len);
            // Words without `ff` bytes, or a reference handle block (its i32 `-12345` run).
            !between.contains(&0xff) || between.windows(8).any(|w| w == &M12345[..8])
        })
}

const COUNTED_WORDS_LEAD: usize = 128;
const COUNTED_WORDS_MIN: u16 = 8;
const COUNTED_WORD_MAX: u32 = 0xffff;

/// The end of zero bytes, a u16 count and that many small u32 at the reader's position (a
/// framed block's index list): no objects among them.
pub(crate) fn counted_words_end(r: &Reader<'_>) -> Option<usize> {
    r.zero_leads(r.p, COUNTED_WORDS_LEAD, size_of::<u16>())
        .find_map(|lead| counted_words_at(r, r.p.checked_add(lead)?))
}

fn counted_words_at(r: &Reader<'_>, start: usize) -> Option<usize> {
    let n = r.pu16(start).ok().filter(|&n| n >= COUNTED_WORDS_MIN)?;
    let words = start.checked_add(2)?;
    let bytes = 4_usize.checked_mul(usize::from(n))?;
    let end = words.checked_add(bytes)?;
    (end <= r.len()
        && (0..usize::from(n)).all(|i| {
            i.checked_mul(4)
                .and_then(|off| words.checked_add(off))
                .is_some_and(|at| r.pu32(at).is_ok_and(|w| w <= COUNTED_WORD_MAX))
        })
        && !r.zeros(words, bytes))
    .then_some(end)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod zero_lead_tests {
    use super::counted_words_end;
    use crate::test_support::carchive::read_with;

    #[test]
    fn a_count_of_256_words_keeps_its_low_zero_byte() {
        let mut bytes = vec![0; 8];
        bytes.extend(256_u16.to_le_bytes());
        for word in 0..256_u32 {
            bytes.extend((word + 1).to_le_bytes());
        }
        let end = read_with(&bytes, None, |reader| counted_words_end(reader));
        assert_eq!(end, Some(bytes.len()));
    }
}
