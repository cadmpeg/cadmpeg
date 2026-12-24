//! The bounding-box feature object (`moBBoxCenterData_c`).

use super::{
    bad, bbox_bodies, inplace_pmark_at, isclass, list, objat, ptrs, short_or_long_ref, u32s,
    zrun_object, zrun_to, Reader, Res, FFFEFF, LONG_REF_EXTRA, LONG_REF_MARK, SPLIT_ITEMS, V,
};

/// The most identifiers a body selector in a bounding box's body list holds.
const BODY_SELECTOR_IDS: u32 = 64;
/// The bytes of such a selector after its identifiers: a u32 word and eight zero bytes.
const BODY_SELECTOR_TAIL: usize = 12;
/// The most identifiers that can follow a bounding box's body list.
const BODY_LIST_IDS: u32 = 4096;

/// The words after a bounding box's body list identifiers.
const BODY_LIST_WORDS: usize = 4;

/// Where a bounding box's body list identifiers starting at `at` end: a u32 count, that many
/// u32 identifiers and four u32 words, then the next object or the stream's end.
fn body_list_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let count = r.pu32(at).ok().filter(|&count| count <= BODY_LIST_IDS)?;
    let end = at + 4 + 4 * usize::try_from(count).ok()? + 4 * BODY_LIST_WORDS;
    (end == r.len() || objat(r, end)).then_some(end)
}

/// The length of the body selector at the reader's position after a body of a bounding box's
/// body list: a u32 count *n*, *n* u32 identifiers and three u32 words, then the next body, or
/// after the `last` body, where the last two words are `0`, the list's identifiers. After the last body, the list's
/// identifiers without a selector take precedence.
pub(super) fn body_selector_len(r: &Reader<'_>, last: bool) -> Option<usize> {
    if last && body_list_end(r, r.p).is_some() {
        return None;
    }
    let n = r
        .pu32(r.p)
        .ok()
        .filter(|n| (1..=BODY_SELECTOR_IDS).contains(n))?;
    let ids = 4 * usize::try_from(n).ok()?;
    let len = 4 + ids + BODY_SELECTOR_TAIL;
    let next = r.p + len;
    (isclass(r, next, &["moCompSolidBody_c"]).unwrap_or(false)
        || (last
            && r.zeros(r.p + 4 + ids + 4, BODY_SELECTOR_TAIL - 4)
            && body_list_end(r, next).is_some()))
    .then_some(len)
}

/// Reads the body selector that [`body_selector_len`] finds: its identifiers and its word.
pub(super) fn body_selector(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u32()?;
    let ids = u32s(r, n)?;
    let word = r.u32()?;
    let words = u32s(r, 2)?;
    Ok(V::map([
        ("ids", list(ids)),
        ("word", V::from(word)),
        ("words", list(words)),
    ]))
}

/// The bytes of a bounding box's longest zero and flag tail before the next
/// object.
const BBOX_FLAG_TAIL: usize = 18;
/// The most bodies the last u16 of a box's 18-byte tail counts.
const BBOX_TAIL_BODIES: u16 = 64;

/// The words a bounding box writes before the next body chooser in its
/// short form: u16 `0` and u32 `1`.
const BBOX_MORE_WORDS: [u8; 6] = [0, 0, 1, 0, 0, 0];

/// The most zero bytes between a short bounding box's name and the next
/// body chooser.
const BBOX_SHORT_ZEROS: usize = 6;

/// The words after the back-reference of a bounding box's short form: u16 `0` and two u16 `1`.
const BBOX_MORE_REFERENCE_FLAGS: [u8; 6] = [0, 0, 1, 0, 1, 0];

/// Where a bounding box's short form with a back-reference ends: [`BBOX_MORE_WORDS`], the
/// back-reference and [`BBOX_MORE_REFERENCE_FLAGS`] before the next object.
fn more_reference_end(r: &Reader<'_>) -> Option<usize> {
    let at = r.p + BBOX_MORE_WORDS.len();
    let held = if r.eq(at, &LONG_REF_MARK) {
        2 + LONG_REF_EXTRA
    } else {
        2
    };
    let end = at + held + BBOX_MORE_REFERENCE_FLAGS.len();
    (r.eq(r.p, &BBOX_MORE_WORDS)
        && !r.zeros(at, held)
        && r.eq(at + held, &BBOX_MORE_REFERENCE_FLAGS)
        && objat(r, end))
    .then_some(end)
}

/// Whether the short form of a bounding box ends at `at`: the next object,
/// or a `CString` and up to six zero bytes before it.
fn bbox_short_end(r: &Reader<'_>, at: usize) -> Res<bool> {
    if objat(r, at) {
        return Ok(true);
    }
    if !r.eq(at, &FFFEFF) {
        return Ok(false);
    }
    let len = usize::from(r.byte(at + 3)?);
    let end = at + 4 + 2 * len;
    Ok((0..=BBOX_SHORT_ZEROS).any(|z| r.zeros(end, z) && objat(r, end + z)))
}

/// The u32 that opens a `moBBoxCenterData2_c`.
const BBOX2_HEAD: u32 = 3;
/// The zero bytes that end a `moBBoxCenterData2_c`.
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

/// `moBBoxCenterData_c`.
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
        if 1 < c && c < 16 && r.zeros(r.p, 2 * usize::from(c - 1)) {
            r.skip(2 * usize::from(c - 1));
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
    if 0 < n && n <= 64 && (100_000..100_064).contains(&r.pu32(r.p + 2)?) || bbox_index_list(r, r.p)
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
    } else if r.eq(r.p, &BBOX_MORE_WORDS) && bbox_short_end(r, r.p + BBOX_MORE_WORDS.len())? {
        r.skip(BBOX_MORE_WORDS.len());
        let name = if r.eq(r.p, &FFFEFF) {
            V::Str(r.cstring()?)
        } else {
            V::None
        };
        let mut z = 0;
        while z < BBOX_SHORT_ZEROS && !objat(r, r.p) {
            r.skip(1);
            z += 1;
        }
        return Ok(V::map([
            ("v", V::List(v)),
            ("id", V::None),
            ("name", name),
            ("more", V::Bool(true)),
        ]));
    } else {
        let fl = r.u32()?;
        if r.eq(r.p, &[0, 0]) && r.eq(r.p + 2, &FFFEFF) {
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
        let held = if r.eq(r.p, &LONG_REF_MARK) {
            2 + LONG_REF_EXTRA
        } else {
            2
        };
        if r.pu16(r.p + held)
            .is_ok_and(|n| (1..=SPLIT_ITEMS).contains(&n))
            && isclass(r, r.p + held + 2, &["moSplitItem_c"])?
        {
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
        let w = r.pu16(r.p + l)?;
        if l == 6 {
            if r.pu32(r.p)? <= 1 && box_tail_tag(w) {
                if isclass(r, r.p + 6, &["moCompSolidBody_c"])? {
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
                // The last u16 of the longer tail counts the bodies that
                // follow.
                r.slice(r.p, l - 2).iter().all(|&x| x <= 1)
                    && r.pu16(r.p + l - 2).is_ok_and(|n| n <= BBOX_TAIL_BODIES)
            } else {
                r.slice(r.p, l).iter().all(|&x| x <= 1)
            };
            if flags && box_tail_tag(w) {
                r.skip(l);
                tail_last = Some(0);
                break;
            }
            continue;
        }
        let mut vals = Vec::new();
        for i in 0..l / 4 {
            vals.push(r.pu32(r.p + 4 * i)?);
        }
        if l == 8
            && vals.iter().all(|&x| x <= 1)
            && (zrun_to(r, r.p + 8, "suObList")? >= 40
                || (r.zeros(r.p + 8, 6) && zrun_object(r, r.p + 18)? >= 40))
        {
            r.skip(8);
            tail_last = vals.last().copied();
            break;
        }
        if vals.iter().all(|&x| x <= 1) && inplace_pmark_at(r, r.p + l)? {
            r.skip(l);
            tail_last = vals.last().copied();
            break;
        }
        // Before an extrusion's zero block in place of its mark record.
        if l == 20 && vals.iter().all(|&x| x <= 1) && zrun_to(r, r.p + 20, "moEndSpec_c")? >= 40 {
            r.skip(20);
            tail_last = vals.last().copied();
            break;
        }
        if vals.iter().all(|&x| x <= 1 || x == 0x10001) && box_tail_tag(w) {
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

/// The most entries of a box's descending index list.
const BBOX_INDEX_LIST_MAX: u16 = 64;

/// Whether a box's identifier list at `at` holds descending indices: a
/// little-endian u16 count *n* above `1`, the u32 values *n*−1 down to `0`,
/// and u32 `0`.
fn bbox_index_list(r: &Reader<'_>, at: usize) -> bool {
    let Ok(n) = r.pu16(at) else {
        return false;
    };
    (2..=BBOX_INDEX_LIST_MAX).contains(&n)
        && (0..n).all(|i| {
            r.pu32(at + 2 + 4 * usize::from(i))
                .is_ok_and(|v| v == u32::from(n - 1 - i))
        })
        && r.zeros(at + 2 + 4 * usize::from(n), 4)
}

/// Whether `w` opens an object after a box's tail: a declaration, a class
/// tag or the long form's u16 `0x7fff`.
fn box_tail_tag(w: u16) -> bool {
    w == 0xffff || w == 0x7fff || w & 0x8000 != 0
}

/// The bytes `0` and `1` that can close a box before the next object (a mark record).
const BBOX_MARK_TAIL: usize = 14;

/// The most u32 values a box's flag word counts in its low sixteen bits.
const BBOX_FLAG_WORDS: u32 = 2;

/// The bytes of a box's identifier block in its long form: a little-endian
/// u32 identifier, u32 `1`, the identifier again and the u16 words `0`, `1`
/// and `1`.
const BBOX_LONG_IDS: usize = 18;

/// The identifier of a box's long identifier block at `at`, when one stands
/// there before the next object.
fn bbox_long_ids(r: &Reader<'_>, at: usize) -> Option<(u32, usize)> {
    let (id, len) = if r.eq(at, &LONG_REF_MARK) {
        // A long reference in place of the identifier, u32 `1` and the identifier; u32 `1` can
        // stand in place of the u16 `0` that follows it.
        let id = r.pu32(at + LONG_REF_MARK.len()).ok()?;
        let words = at + LONG_REF_MARK.len() + 4;
        let extra = usize::from(r.eq(words, &[1, 0, 0, 0, 1, 0, 1, 0])) * 2;
        (id, LONG_REF_MARK.len() + 4 + extra + BBOX_LONG_WORDS.len())
    } else {
        let id = r.pu32(at).ok()?;
        if !(r.pu32(at + 4).ok()? == 1 && r.pu32(at + 8).ok()? == id) {
            return None;
        }
        (id, BBOX_LONG_IDS)
    };
    let words = at + len - BBOX_LONG_WORDS.len();
    if !(id > u32::from(u16::MAX)
        && ((r.eq(words, &BBOX_LONG_WORDS[..4])
            && r.pu16(words + 4).is_ok_and(|w| (1..=2).contains(&w)))
            || r.eq(words - 2, &[1, 0, 0, 0, 1, 0, 1, 0])))
    {
        return None;
    }
    if objat(r, at + len) {
        return Some((id, len));
    }
    // A further u32 identifier before the next object.
    (r.pu32(at + len).ok()? > u32::from(u16::MAX) && objat(r, at + len + 4))
        .then_some((id, len + 4))
}

/// The u16 words `0`, `1` and `1` (or `2`) that end a box's long identifier block.
const BBOX_LONG_WORDS: [u8; 6] = [0, 0, 1, 0, 1, 0];
