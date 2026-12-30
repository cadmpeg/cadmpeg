//! The bounding-box feature object (`moBBoxCenterData_c`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    bad, bbox_bodies, body_selector_len, contour_group_at, inplace_pmark_at, isclass, list, objat,
    object_after_zeros, ptrs, short_or_long_ref, zrun_object, zrun_to, Reader, Res,
    BODY_SELECTOR_IDS, SPLIT_ITEMS, V,
};
use crate::framed_string::MARKER as STRING_MARKER;
use crate::word::tagword;

const BODY_LIST_WORDS: usize = 4;
const BODY_LIST_TRAILER: usize = 4 * BODY_LIST_WORDS;

/// Where a bounding box's body list identifiers starting at `at` end: a u32 count, that many
/// u32 identifiers and four u32 words, then the next object or the stream's end.
fn body_list_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let count = r
        .pu32(at)
        .ok()
        .filter(|&count| count <= BODY_SELECTOR_IDS)?;
    let ids_bytes = usize::try_from(count).ok()?.checked_mul(4)?;
    let end = at
        .checked_add(4)?
        .checked_add(ids_bytes)?
        .checked_add(BODY_LIST_TRAILER)?;
    (end == r.len() || objat(r, end)).then_some(end)
}

/// Whether a body selector stands at the reader's position after a body of a bounding box's
/// body list: the next body follows it, or after the `last` body, where its last two words are
/// `0`, the list's identifiers. After the last body, the list's identifiers without a selector
/// take precedence.
pub(super) fn body_selector_at(r: &Reader<'_>, last: bool) -> bool {
    if last && body_list_end(r, r.p).is_some() {
        return false;
    }
    let Some(len) = body_selector_len(r, r.p) else {
        return false;
    };
    let Some(next) = r.p.checked_add(len) else {
        return false;
    };
    isclass(r, next, &["moCompSolidBody_c"]).unwrap_or(false)
        || (last
            && next.checked_sub(8).is_some_and(|tail| r.zeros(tail, 8))
            && body_list_end(r, next).is_some())
}

pub(super) fn body_selector(r: &mut Reader<'_>) -> Res<V> {
    let (ids, [word, second, third]) = super::body_selector(r)?;
    Ok(V::map([
        ("ids", list(ids)),
        ("word", word),
        ("words", list(vec![second, third])),
    ]))
}

const BBOX_FLAG_TAIL: usize = 18;
const BBOX_TAIL_BODIES: u16 = 64;

/// The words a bounding box writes before the next body chooser in its
/// short form: u16 `0` and u32 `1`.
const BBOX_MORE_WORDS: [u8; 6] = [0, 0, 1, 0, 0, 0];

const BBOX_SHORT_ZEROS: usize = 6;

/// The words after the back-reference of a bounding box's short form: u16 `0` and two u16 `1`.
const BBOX_MORE_REFERENCE_FLAGS: [u8; 6] = [0, 0, 1, 0, 1, 0];

fn more_reference_end(r: &Reader<'_>) -> Option<usize> {
    let at = r.p.checked_add(BBOX_MORE_WORDS.len())?;
    let flags = r.tag_end(at);
    let end = flags.checked_add(BBOX_MORE_REFERENCE_FLAGS.len())?;
    let ref_len = flags.checked_sub(at)?;
    (r.eq(r.p, &BBOX_MORE_WORDS)
        && !r.zeros(at, ref_len)
        && r.eq(flags, &BBOX_MORE_REFERENCE_FLAGS)
        && objat(r, end))
    .then_some(end)
}

/// Whether the short form of a bounding box ends at `at`: the next object,
/// or a `CString` and up to six zero bytes before it.
fn bbox_short_end(r: &Reader<'_>, at: usize) -> bool {
    objat(r, at)
        || r.cstring_end(at)
            .is_some_and(|end| object_after_zeros(r, end, BBOX_SHORT_ZEROS).is_some())
}

const BBOX2_HEAD: u32 = 3;
const BBOX2_TAIL_ZEROS: usize = 6;

/// `moBBoxCenterData2_c`: u32 `3`, four f64, u32 `0`, a u32 flag (`0` or
/// `1`) and six zero bytes.
pub(crate) fn bbox2(r: &mut Reader<'_>) -> Res<V> {
    if r.u32()? != BBOX2_HEAD {
        return Err(bad("bbox2 u32 3"));
    }
    let mut v = Vec::new();
    for _ in 0..4 {
        v.push(V::from(r.f64()?));
    }
    r.expect_zeros(4, "bbox2 u32 0")?;
    let flag = r.u32()?;
    if flag > 1 {
        return Err(bad("bbox2 flag"));
    }
    r.expect_zeros(BBOX2_TAIL_ZEROS, "bbox2 zero bytes")?;
    Ok(V::map([("v", V::List(v)), ("flag", V::from(flag))]))
}

pub(crate) fn bbox(r: &mut Reader<'_>) -> Res<V> {
    if r.u32()? != 1 {
        return Err(bad("bbox u32 1"));
    }
    let mut v = Vec::new();
    for _ in 0..4 {
        v.push(V::from(r.f64()?));
    }
    if r.st.core.skbox {
        r.u32()?;
        let bid = short_or_long_ref(r)?;
        let c = r.u16()?;
        r.expect_zeros(14, "sketch box 14 zero")?;
        let x = r.u32()?;
        r.note_contour_box(&v);
        if 1 < c && c < 16 {
            if let Some(pad) = c.checked_sub(1).and_then(|n| usize::from(n).checked_mul(2)) {
                if r.zeros(r.p, pad) {
                    r.skip(pad);
                }
            }
        }
        return Ok(V::map([
            ("v", V::List(v)),
            ("id", V::from(bid)),
            ("x", V::from(x)),
        ]));
    }
    r.u32()?;
    r.u32()?;
    let n = r.pu16(r.p)?;
    if n > 0
        && r.p
            .checked_add(2)
            .is_some_and(|at| contour_group_at(r, at).is_some())
        || bbox_index_list(r, r.p)
    {
        r.skip(2);
        for _ in 0..n {
            r.u32()?;
        }
        r.expect_zeros(4, "bbox ids u32 0")?;
        if let Some(end) = super::super::endspec::id_list_box_end(r, &v)? {
            return Ok(end);
        }
    } else if let Some(end) = more_reference_end(r) {
        // The short form's words, a back-reference and flags before the next body chooser.
        r.skip(BBOX_MORE_WORDS.len());
        let bid = short_or_long_ref(r)?;
        r.p = end;
        return Ok(V::map([
            ("v", V::List(v)),
            ("id", V::from(bid)),
            ("more", V::Bool(true)),
        ]));
    } else if r.eq(r.p, &BBOX_MORE_WORDS)
        && r.p
            .checked_add(BBOX_MORE_WORDS.len())
            .is_some_and(|at| bbox_short_end(r, at))
    {
        r.skip(BBOX_MORE_WORDS.len());
        let name = if r.eq(r.p, &STRING_MARKER) {
            V::Str(r.cstring()?)
        } else {
            V::None
        };
        for _ in 0..BBOX_SHORT_ZEROS {
            if objat(r, r.p) {
                break;
            }
            r.skip(1);
        }
        return Ok(V::map([
            ("v", V::List(v)),
            ("id", V::None),
            ("name", name),
            ("more", V::Bool(true)),
        ]));
    } else {
        let fl = r.u32()?;
        if r.eq(r.p, &[0, 0])
            && r.p
                .checked_add(2)
                .is_some_and(|at| r.eq(at, &STRING_MARKER))
        {
            r.skip(2);
            r.cstring()?;
            r.expect_zeros(4, "bbox guid u32 0")?;
        }
        let words = (fl & u32::from(u16::MAX)).clamp(1, BBOX_FLAG_WORDS);
        if fl != 0 {
            for _ in 0..words {
                r.u32()?;
            }
        }
        r.u16()?;
        if objat(r, r.p) {
            return Ok(V::map([
                ("v", V::List(v)),
                ("id", V::None),
                ("more", V::Bool(true)),
            ]));
        }
        let items_at = r.tag_end(r.p);
        if r.pu16(items_at)
            .is_ok_and(|n| (1..=SPLIT_ITEMS).contains(&n))
        {
            if let Some(at) = items_at.checked_add(2) {
                if isclass(r, at, &["moSplitItem_c"])? {
                    // A split body's reference, a u16 count and that many `moSplitItem_c` objects.
                    let bid = short_or_long_ref(r)?;
                    let count = r.u16()?;
                    let items = ptrs(r, usize::from(count))?;
                    return Ok(V::map([
                        ("v", V::List(v)),
                        ("id", V::from(bid)),
                        ("items", V::from(items)),
                    ]));
                }
            }
        }
    }
    if let Some((bid, len)) = bbox_long_ids(r, r.p) {
        r.skip(len);
        return Ok(V::map([
            ("v", V::List(v)),
            ("id", V::from(bid)),
            ("more", V::Bool(true)),
        ]));
    }
    let bid = short_or_long_ref(r)?;
    let more = r.u16()?;
    r.u32()?;
    if more != 0 || (bid != 0 && u32::from(r.pu16(r.p)?) == bid) {
        short_or_long_ref(r)?;
    }
    let mut tail_last = None;
    for l in [6_usize, 8, 20, 10, BBOX_FLAG_TAIL, BBOX_MARK_TAIL] {
        let w_at =
            r.p.checked_add(l)
                .ok_or(crate::carchive::reader::Stop::End(r.p))?;
        let w = r.pu16(w_at)?;
        if l == 6 {
            if r.pu32(r.p)? <= 1 && tagword(w) {
                if isclass(r, w_at, &["moCompSolidBody_c"])? {
                    r.u32()?;
                    let bodies = bbox_bodies(r)?;
                    std::sync::Arc::make_mut(&mut r.native_body_lists).push(bodies);
                } else {
                    r.skip(6);
                }
                tail_last = Some(0);
                break;
            }
            continue;
        }
        if l == 10 || l == BBOX_FLAG_TAIL || l == BBOX_MARK_TAIL {
            let flags = if l == BBOX_FLAG_TAIL {
                const FLAG_PREFIX: usize = BBOX_FLAG_TAIL - 2;
                let count_at =
                    r.p.checked_add(FLAG_PREFIX)
                        .ok_or(crate::carchive::reader::Stop::End(r.p))?;
                // The last u16 of the longer tail counts the bodies that
                // follow.
                r.slice(r.p, FLAG_PREFIX).iter().all(|&x| x <= 1)
                    && r.pu16(count_at).is_ok_and(|n| n <= BBOX_TAIL_BODIES)
            } else {
                r.slice(r.p, l).iter().all(|&x| x <= 1)
            };
            if flags && tagword(w) {
                r.skip(l);
                tail_last = Some(0);
                break;
            }
            continue;
        }
        let mut vals = Vec::new();
        for offset in (0_usize..l).step_by(4) {
            let at =
                r.p.checked_add(offset)
                    .ok_or(crate::carchive::reader::Stop::End(r.p))?;
            vals.push(r.pu32(at)?);
        }
        if l == 8
            && vals.iter().all(|&x| x <= 1)
            && (zrun_to(r, w_at, "suObList")? >= 40
                || (r.zeros(w_at, 6)
                    && r.p
                        .checked_add(18)
                        .is_some_and(|at| zrun_object(r, at) >= 40)))
        {
            r.skip(8);
            tail_last = vals.last().copied();
            break;
        }
        if vals.iter().all(|&x| x <= 1) && inplace_pmark_at(r, w_at)? {
            r.skip(l);
            tail_last = vals.last().copied();
            break;
        }
        // Before an extrusion's zero block in place of its mark record.
        if l == 20 && vals.iter().all(|&x| x <= 1) && zrun_to(r, w_at, "moEndSpec_c")? >= 40 {
            r.skip(20);
            tail_last = vals.last().copied();
            break;
        }
        if vals.iter().all(|&x| x <= 1 || x == 0x10001) && tagword(w) {
            r.skip(l);
            tail_last = vals.last().copied();
            break;
        }
    }
    let Some(tail_last) = tail_last else {
        return Err(bad(format!("bbox tail at +{}", r.p)));
    };
    Ok(V::map([
        ("v", V::List(v)),
        ("id", V::from(bid)),
        ("more", V::Bool(more != 0 && tail_last == 0x10001)),
    ]))
}

/// Whether a box's identifier list at `at` holds descending indices: a
/// little-endian u16 count *n* above `1`, the u32 values *n*−1 down to `0`,
/// and u32 `0`.
fn bbox_index_list(r: &Reader<'_>, at: usize) -> bool {
    let Ok(n) = r.pu16(at) else {
        return false;
    };
    let Some(ids_at) = at.checked_add(2) else {
        return false;
    };
    (2..=BODY_SELECTOR_IDS).contains(&u32::from(n))
        && (0..n).all(|i| {
            let Some(pos) = usize::from(i)
                .checked_mul(4)
                .and_then(|off| ids_at.checked_add(off))
            else {
                return false;
            };
            let Some(expected) = n.checked_sub(1).and_then(|m| m.checked_sub(i)) else {
                return false;
            };
            r.pu32(pos).is_ok_and(|v| v == u32::from(expected))
        })
        && usize::from(n)
            .checked_mul(4)
            .and_then(|off| ids_at.checked_add(off))
            .is_some_and(|z_at| r.zeros(z_at, 4))
}

const BBOX_MARK_TAIL: usize = 14;

const BBOX_FLAG_WORDS: u32 = 2;

/// The bytes of a box's identifier block in its long form: a little-endian
/// u32 identifier, u32 `1`, the identifier again and the u16 words `0`, `1`
/// and `1`.
const BBOX_LONG_IDS: usize = 18;

fn bbox_long_ids(r: &Reader<'_>, at: usize) -> Option<(u32, usize)> {
    let end = r.tag_end(at);
    let (id, len) = if end > at.checked_add(2)? {
        // A long reference in place of the identifier, u32 `1` and the identifier; u32 `1` can
        // stand in place of the u16 `0` that follows it.
        let id = r.pu32(at.checked_add(2)?).ok()?;
        let extra = usize::from(r.eq(end, &[1, 0, 0, 0, 1, 0, 1, 0])).checked_mul(2)?;
        let len = end
            .checked_sub(at)?
            .checked_add(extra)?
            .checked_add(BBOX_LONG_WORDS.len())?;
        (id, len)
    } else {
        let id = r.pu32(at).ok()?;
        if !(r.pu32(at.checked_add(4)?).ok()? == 1 && r.pu32(at.checked_add(8)?).ok()? == id) {
            return None;
        }
        (id, BBOX_LONG_IDS)
    };
    let words = at.checked_add(len)?.checked_sub(BBOX_LONG_WORDS.len())?;
    if !(id > u32::from(u16::MAX)
        && ((r.eq(words, &BBOX_LONG_WORDS[..4])
            && r.pu16(words.checked_add(4)?)
                .is_ok_and(|w| (1..=2).contains(&w)))
            || words
                .checked_sub(2)
                .is_some_and(|prev| r.eq(prev, &[1, 0, 0, 0, 1, 0, 1, 0]))))
    {
        return None;
    }
    let after = at.checked_add(len)?;
    if objat(r, after) {
        return Some((id, len));
    }
    // A further u32 identifier before the next object.
    (r.pu32(after).ok()? > u32::from(u16::MAX) && objat(r, after.checked_add(4)?))
        .then_some((id, len.checked_add(4)?))
}

const BBOX_LONG_WORDS: [u8; 6] = [0, 0, 1, 0, 1, 0];
