//! The favourite handle (`moFavoriteHandle_c`): a dimension's display
//! placement, its strings, and the tail and view block its flag word selects.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::reader::{bad, Reader, Res, V};
use super::feature::dimension::{display_object_at, DISPLAY};
use super::feature::extrusion_block::EXTRUSION_OVERLAP_VERSION;
use super::feature::{
    before_named_string, f64s, fill_rings_at, is76, isclass, list, objat, object_after_zeros,
    ver_or, SUOBLIST,
};
use super::frame::{frame, frame_end};
use crate::layout::extrusion_start_block as extrusion_block;
use crate::layout::favourite_drafted_block_lead as drafted_lead;
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;
pub(crate) fn favblock(reader: &Reader<'_>, pos: usize) -> Option<usize> {
    let second = reader.b;
    if pos.checked_add(122).is_none_or(|end| end > second.len())
        || !(reader.zeros(pos, 4) || reader.eq(pos, &[1, 0, 0, 0]))
        || !reader.zeros(pos.checked_add(76)?, 8)
    {
        return None;
    }
    let end = frame_end(reader, pos.checked_add(84)?)?;
    let tails = [[0, 1, 0, 0, 0], [0; 5]];
    let tail = tails.iter().find(|tail| reader.eq(end, *tail))?;
    end.checked_add(tail.len())?.checked_sub(pos)
}

const FAV_FLAG_BYTES: usize = 4;
/// The zero bytes after a pre-12000 favourite handle's bit-7 string when its sketch's settings
/// follow.
const FAV_OLD_SKETCH_TAIL: usize = 12;
const FAV_SKETCH_GROUPS: u16 = 256;
/// The zero bytes before a favourite handle's bit-7 string.
const FAV_STRING_LEAD: usize = 52;
const FAV_STRING_REACH: usize = 160;
const FAV_TAIL_SHORTEST: usize = 8;

/// The first `swVersion` whose favourite handle writes twelve bytes, a third `CString` and a
/// block after its second group of strings.
const FAV_THIRD_GROUP_VERSION: u32 = 9000;

/// The first `swVersion` whose favourite handle writes a `CString` after its last 40 bytes.
const FAVOURITE_LAST_STRING_VERSION: u32 = 11000;

const FAV_ZERO_NAME_FLAG: u32 = 6;
const FAV_ZERO_NAME_LEAD: usize = 96;
const FAV_ZERO_NAME_REACH: usize = 128;
const FAV_ZERO_NAME_TAIL: usize = 12;

/// The bytes after a zero flag word before a display object that follows the handle, in a file
/// whose `swVersion` is below [`FAVOURITE_LAST_STRING_VERSION`].
const FAV_OLD_DISPLAY_TAIL: usize = 42;
const FAV_OLD_DISPLAY_ZEROS: usize = 36;

const FAV_VIEW_BLOCK: u32 = 0x1_0000;

/// The first `swVersion` whose favourite handle writes four zero bytes before its flag word.
const FAV_LED_FLAG_VERSION: u32 = 20000;
const FAV_FLAG_WORD: usize = 4;
/// The bytes between a flag word with bit 7 set and the lead of the string it announces.
const FAV_FLAGGED_TAIL: usize = 50;

/// Whether four zero bytes stand before a flag word that has bit 7 set, told by the string that
/// the flag announces.
fn led_string_flag(r: &Reader<'_>) -> bool {
    let Some(word) = r.p.checked_add(FAV_FLAG_WORD) else {
        return false;
    };
    let Some(marker) = word.checked_add(FAV_FLAG_WORD + FAV_FLAGGED_TAIL + FAV_STRING_LEAD) else {
        return false;
    };
    ver_or(r, 0) >= FAV_LED_FLAG_VERSION
        && r.zeros(r.p, FAV_FLAG_WORD)
        && r.pu32(word).is_ok_and(|flag| flag & 0x80 != 0)
        && r.eq(marker, &STRING_MARKER)
}

/// Whether four zero bytes stand before a flag word that has bit 16 and not bit 7 set, told by the
/// view block after the word: it opens with a byte `1`, or with a byte `0` and a unit vector.
fn led_view_flag(r: &Reader<'_>) -> bool {
    let Some(word) = r.p.checked_add(FAV_FLAG_WORD) else {
        return false;
    };
    ver_or(r, 0) >= FAV_LED_FLAG_VERSION
        && r.zeros(r.p, FAV_FLAG_WORD)
        && r.pu32(word)
            .is_ok_and(|flag| flag & !FAV_VIEW_BLOCK <= 1 && flag & FAV_VIEW_BLOCK != 0)
        && word
            .checked_add(FAV_FLAG_WORD)
            .is_some_and(|at| match r.byte(at) {
                Ok(0) => at
                    .checked_add(1)
                    .is_some_and(|axis| unit_vector_at(r, axis)),
                Ok(byte) => byte == 1,
                Err(_) => false,
            })
}

/// Whether the three f64 at `at` are a unit vector.
fn unit_vector_at(r: &Reader<'_>, at: usize) -> bool {
    const UNIT_TOLERANCE: f64 = 1e-9;
    let square = |step: usize| {
        let value = r.pf64(at.checked_add(step)?).ok()?;
        Some(value * value)
    };
    [0, 8, 16]
        .into_iter()
        .map(square)
        .sum::<Option<f64>>()
        .is_some_and(|length| (length - 1.0).abs() <= UNIT_TOLERANCE)
}

/// Whether the first direction of the linear pattern that is being read follows its reverse-flags
/// record at `at`.
fn linear_direction_at(r: &Reader<'_>, at: usize) -> bool {
    use crate::layout::linear_pattern_reverse_flags as flags;
    const SEPARATOR: usize = flags::LEN - flags::SEPARATOR_VALUE.len();
    r.open.iter().any(|(class, _)| &**class == "moLPattern_c")
        && at
            .checked_add(SEPARATOR)
            .is_some_and(|separator| r.eq(separator, &flags::SEPARATOR_VALUE))
        && at
            .checked_add(flags::LEN)
            .is_some_and(|direction| objat(r, direction))
}

const FAV_NEAR_DISPLAY: usize = 30;

const FAV_BLOCK: usize = 40;

/// The bytes a favourite handle in the short form writes after its third `CString`, before its flag word, in a file
/// whose `swVersion` is below [`NAMED_STRING_VERSION`].
const FAV_SHORT_BLOCK: usize = 36;

/// The bytes between the string that the flag `0x80` announces and the next field, in a favourite handle in the short
/// form and in every favourite handle of a file whose `swVersion` is below [`FAV_THIRD_GROUP_VERSION`].
const FAV_SHORT_STRING_GAP: usize = 8;

const FAV_VIEW_STRING_GAP: usize = crate::layout::favourite_view_string_tail::LEN;

/// Whether the favourite handle being read has the short form: a file whose `swVersion` is below
/// [`NAMED_STRING_VERSION`] writes the handle of a sketch dimension's display in it, and writes any other handle in it
/// when the u32 that stands where the long form's block ends is not zero (that u32 is the flag word, or the class tag
/// of an object that follows the handle at once).
fn short_favourite(r: &Reader<'_>) -> bool {
    sketch_favourite(r)
        || (before_named_string(r)
            && r.p
                .checked_add(FAV_SHORT_BLOCK)
                .is_some_and(|at| r.pu32(at).is_ok_and(|word| word != 0)))
}

/// Whether the favourite handle being read is a sketch dimension's handle in a file whose
/// `swVersion` is below [`NAMED_STRING_VERSION`]: it has the short form.
fn sketch_favourite(r: &Reader<'_>) -> bool {
    before_named_string(r) && r.open.iter().any(|(class, _)| &**class == "sgSketch")
}

/// Whether a `suObList` with a count from 1 and a first entry that is an object stands at `at`.
fn object_list_at(r: &Reader<'_>, at: usize) -> bool {
    isclass(r, at, SUOBLIST).unwrap_or(false)
        && r.tagged_class_at(at).is_some()
        && at
            .checked_add(2)
            .is_some_and(|p| r.pu16(p).is_ok_and(|count| count > 0))
        && at.checked_add(4).is_some_and(|p| objat(r, p))
}

/// The zero bytes between a flag word without a view and the `CString` behind it: six, or ten from
/// `swVersion` 20000.
fn plain_string_lead(r: &Reader<'_>) -> Option<usize> {
    const LEAD: usize = 6;
    const LATER_LEAD: usize = LEAD + FAV_FLAG_WORD;
    let string_at = |lead: usize| {
        r.zeros(r.p, lead)
            && r.p
                .checked_add(lead)
                .is_some_and(|at| r.eq(at, &STRING_MARKER))
    };
    if string_at(LEAD) {
        Some(LEAD)
    } else if ver_or(r, 0) >= FAV_LED_FLAG_VERSION && string_at(LATER_LEAD) {
        Some(LATER_LEAD)
    } else {
        None
    }
}

pub(crate) fn favhandle(r: &mut Reader<'_>) -> Res<V> {
    if let Some(handle) = short_favhandle(r)? {
        return Ok(handle);
    }
    r.skip(206);
    let mut s = Vec::new();
    for _ in 0..4 {
        s.push(V::from(r.cstring()?));
    }
    let version = ver_or(r, 99999);
    let run = match version {
        0..5000 => Some((
            crate::layout::favourite_flag_lead_before_5000::HEAD_VALUE,
            crate::layout::favourite_flag_lead_before_5000::FLAG,
        )),
        5000..6000 => Some((
            crate::layout::favourite_flag_lead_before_6000::HEAD_VALUE,
            crate::layout::favourite_flag_lead_before_6000::FLAG,
        )),
        6000..7000 => Some((
            crate::layout::favourite_flag_lead_before_7000::HEAD_VALUE,
            crate::layout::favourite_flag_lead_before_7000::FLAG,
        )),
        _ => None,
    };
    let short_form = if let Some((head, flag)) = run {
        // A run of bytes and the flag word follow the four strings.
        if !r.eq(r.p, &head) {
            return Err(bad(format!("favourite handle run at +{}", r.p)));
        }
        r.skip(flag);
        true
    } else {
        r.skip(92);
        s.push(V::from(r.cstring()?));
        s.push(V::from(r.cstring()?));
        if version < FAV_THIRD_GROUP_VERSION {
            // i32 `-1` in place of the twelve bytes, the third `CString` and the block; the flag
            // word follows.
            if !r.ffs(r.p, 4) {
                return Err(bad(format!("favourite handle -1 at +{}", r.p)));
            }
            r.skip(4);
            true
        } else {
            r.skip(12);
            s.push(V::from(r.cstring()?));
            let short_form = short_favourite(r);
            r.skip(if short_form {
                FAV_SHORT_BLOCK
            } else {
                FAV_BLOCK
            });
            if version >= FAVOURITE_LAST_STRING_VERSION {
                s.push(V::from(r.cstring()?));
            }
            short_form
        }
    };
    if r.trace
        .len()
        .checked_sub(2)
        .and_then(|i| r.trace.get(i))
        .is_some_and(|entry| entry.class.ends_with("PattCnt_c"))
    {
        return Ok(list(s));
    }
    if r.trace
        .len()
        .checked_sub(2)
        .and_then(|i| r.trace.get(i))
        .is_some_and(|entry| &*entry.class == "moSkDimHandleSpline_c")
        && r.p.checked_add(8).is_some_and(|at| objat(r, at))
        && r.pf64(r.p)?.is_finite()
    {
        // A spline dimension's handle: an f64 in place of the flag word, then
        // the next object.
        s.push(V::from(r.f64()?));
        return Ok(list(s));
    }
    if objat(r, r.p) {
        return Ok(list(s));
    }
    if r.eq(r.p, &[0, 0]) && r.p.checked_add(2).is_some_and(|at| objat(r, at)) {
        r.skip(2);
        return Ok(list(s));
    }
    for l in [54_usize, 52, 50] {
        if r.zeros(r.p, l) && r.p.checked_add(l).is_some_and(|at| is76(r, at)) {
            r.skip(l);
            return Ok(list(s));
        }
    }
    if let Some(block) = r.p.checked_add(drafted_lead::BLOCK_LEAD) {
        if version == EXTRUSION_OVERLAP_VERSION
            && r.zeros(r.p, drafted_lead::WORD)
            && r.eq(block, &drafted_lead::BLOCK_LEAD_VALUE)
            && block
                .checked_add(extrusion_block::POINTER_SLOT)
                .is_some_and(|at| objat(r, at))
        {
            // A zero flag word, 36 zero bytes and a u32 before a drafted extrusion block whose
            // pointer slot holds an object.
            r.p = block;
            return Ok(list(s));
        }
    }
    if fill_rings_at(r, r.p) {
        return Ok(list(s));
    }
    if led_string_flag(r) || led_view_flag(r) {
        r.skip(FAV_FLAG_WORD);
    }
    let fl_at = r.p;
    let fl = r.u32()?;
    if fl == FAV_ZERO_NAME_FLAG {
        if let (Some(start), Some(end)) = (
            r.p.checked_add(FAV_ZERO_NAME_LEAD),
            r.p.checked_add(FAV_ZERO_NAME_REACH),
        ) {
            if let Some(name) = (start..end).find(|&q| {
                q.checked_sub(r.p).is_some_and(|len| r.zeros(r.p, len))
                    && r.eq(q, &[0xff, 0xfe, 0xff, 0])
                    && q.checked_add(4)
                        .is_some_and(|at| r.zeros(at, FAV_ZERO_NAME_TAIL))
            }) {
                // Zero bytes and an empty name, then zero bytes before the next object or the owner's
                // fields.
                r.p = name;
                s.push(V::from(r.cstring()?));
                if r.p
                    .checked_add(FAV_ZERO_NAME_TAIL)
                    .is_some_and(|at| objat(r, at))
                {
                    r.skip(FAV_ZERO_NAME_TAIL);
                }
                return Ok(list(s));
            }
        }
    }
    if fl == 0
        && r.p.checked_add(8).is_some_and(|end| end <= r.len())
        && r.pu32(r.p)? == 8
        && r.p
            .checked_add(4)
            .is_some_and(|at| r.pu32(at).is_ok_and(|w| w == 0x0100_0000))
    {
        // A view block follows; a top-level display dimension consumes it (`displaydim`).
        r.favflag = Some(fl_at);
    }
    if (fl == 0 && objat(r, r.p)) || isclass(r, r.p, DISPLAY)? {
        return Ok(list(s));
    }
    if fl & FAV_VIEW_BLOCK != 0
        && r.p
            .checked_add(FAV_NEAR_DISPLAY)
            .is_some_and(|at| display_object_at(r, at).unwrap_or(false))
    {
        r.skip(FAV_NEAR_DISPLAY);
        return Ok(list(s));
    }
    if let Some(z) = (fl == 0)
        .then(|| (1..=FAV_FLAG_BYTES).find(|&z| r.p.checked_add(z).is_some_and(|at| objat(r, at))))
        .flatten()
    {
        // A few bytes after the zero flag word before the next object.
        s.push(V::Bytes(r.slice(r.p, z).to_vec()));
        r.skip(z);
        return Ok(list(s));
    }
    if let Some(name_at) =
        r.p.checked_add(FAV_VALUES_AT + 8 * FAV_VALUES + FAV_VALUES_GAP)
    {
        if fl & FAV_VALUES_FLAG != 0
            && fl & 0x80 == 0
            && r.zeros(r.p, FAV_VALUES_AT)
            && r.eq(name_at, &STRING_MARKER)
        {
            // Zero bytes, five f64, zero bytes and a `CString`, then zero bytes up
            // to the next object.
            r.skip(FAV_VALUES_AT);
            let values = f64s(r, FAV_VALUES)?;
            r.p = name_at;
            s.push(V::from(r.cstring()?));
            r.p = object_after_zeros(r, r.p, FAV_TAIL_SHORTEST * 2)
                .ok_or_else(|| bad(format!("favourite handle values tail at +{}", r.p)))?;
            s.push(V::List(values));
            return Ok(list(s));
        }
    }
    if let Some(end) = word_view_frames_end(r, fl) {
        // A small u32, three zero bytes and a pair of view frames.
        r.p = end;
        return Ok(list(s));
    }
    if fl & 0x80 == 0
        && r.p
            .checked_add(2)
            .is_some_and(|at| r.eq(at, &FAV_PLACED_MARK))
        && r.p
            .checked_add(FAV_PLACED_TAIL)
            .is_some_and(|at| objat(r, at))
    {
        r.skip(FAV_PLACED_TAIL);
        return Ok(list(s));
    }
    if fl & 0x80 == 0
        && r.p
            .checked_add(2)
            .is_some_and(|at| r.eq(at, &FAV_PLACED_MARK))
    {
        if let (Some(start), Some(end_reach)) = (
            r.p.checked_add(FAV_PLACED_TAIL),
            r.p.checked_add(FAV_PLACED_TAIL + FAV_VIEW_REACH),
        ) {
            if let Some(end) = (start..end_reach).find_map(|q| view_frames_end(r, q)) {
                // The placed tail, words and the view frames.
                r.jump(end)?;
                return Ok(list(s));
            }
        }
    }
    if let Some(lead) = (fl & 0x10080 == 0).then(|| plain_string_lead(r)).flatten() {
        let q = r.p;
        r.skip(lead);
        s.push(V::from(r.cstring()?));
        if r.p.checked_add(28).is_some_and(|at| objat(r, at)) {
            r.skip(28);
            return Ok(list(s));
        }
        if r.p
            .checked_add(28)
            .is_some_and(|at| r.back_ref_at(at).is_some() && objat(r, r.tag_end(at)))
        {
            r.skip(28);
            r.ptr(None)?;
            return Ok(list(s));
        }
        r.p = q;
    }
    let l: usize = if ver_or(r, 99999) < 15000 && fl & 0x10080 == 0 {
        46
    } else {
        50
    };
    let short = if fl == 0
        && ver_or(r, 99999) < FAVOURITE_LAST_STRING_VERSION
        && r.zeros(r.p, FAV_OLD_DISPLAY_TAIL)
        && r.p
            .checked_add(FAV_OLD_DISPLAY_TAIL)
            .is_some_and(|at| object_list_at(r, at))
    {
        // The list's first entry stands four bytes after its tag, where the longer tail ends.
        Some(FAV_OLD_DISPLAY_TAIL)
    } else if fl & 0x10080 == 0 && r.p.checked_add(l).is_none_or(|at| !objat(r, at)) {
        [28_usize, 30]
            .into_iter()
            .find(|&k| r.p.checked_add(k).is_some_and(|at| objat(r, at)))
            .or_else(|| {
                let l1 = l.checked_add(1)?;
                (fl == 0 && r.zeros(r.p, l1) && r.p.checked_add(l1).is_some_and(|at| objat(r, at)))
                    .then_some(l1)
            })
            .or_else(|| {
                (fl == 0
                    && ver_or(r, 99999) < FAVOURITE_LAST_STRING_VERSION
                    && r.zeros(r.p, FAV_OLD_DISPLAY_ZEROS)
                    && r.p
                        .checked_add(FAV_OLD_DISPLAY_TAIL)
                        .is_some_and(|at| isclass(r, at, DISPLAY).unwrap_or(false)))
                .then_some(FAV_OLD_DISPLAY_TAIL)
            })
    } else {
        None
    };
    // Files of `swVersion` 20000 write four more zero bytes before the next object, or before the
    // record between a linear pattern's dimensions and its first direction.
    let later = (ver_or(r, 0) >= 20000
        && fl & 0x10080 == 0
        && r.p.checked_add(l).is_some_and(|at| {
            !objat(r, at)
                && r.zeros(at, 4)
                && at.checked_add(4).is_some_and(|next| {
                    objat(r, next) || (!linear_direction_at(r, at) && linear_direction_at(r, next))
                })
        }))
    .then(|| l.checked_add(4))
    .flatten();
    let tail = short.or(later).unwrap_or(l);
    if r.p.checked_add(tail).is_none_or(|end| end > r.len())
        && r.len()
            .checked_sub(r.p)
            .is_some_and(|rest| r.zeros(r.p, rest))
    {
        r.p = r.len();
        return Ok(list(s));
    }
    r.skip(tail);
    if fl & 0x10000 != 0 {
        r.skip(35);
        if fl & 1 != 0 && r.eq(r.p, &[0, 0, 0, 0, 0xff, 0xfe, 0xff]) {
            r.skip(4);
            s.push(V::from(r.cstring()?));
        } else if fl & 1 != 0
            && r.byte(r.p)? == 1
            && r.p.checked_add(1).is_some_and(|at| objat(r, at))
        {
            // The view fields of a flag with bit 0 can end with byte `1`
            // before the next object.
            r.skip(1);
            return Ok(list(s));
        }
    }
    if fl & 0x80 != 0 {
        let shortest =
            r.p.checked_add(FAV_STRING_LEAD)
                .ok_or_else(|| bad("favourite handle string lead overflow"))?;
        r.p = r
            .string_after_zeros(r.p, FAV_STRING_REACH - 1)
            .map_or(shortest, |string| string.max(shortest));
        s.push(V::from(r.cstring()?));
        let mut l: usize = if ver_or(r, 0) >= 16000 || r.ver.is_none() {
            18
        } else if (13000..14000).contains(&ver_or(r, 0)) {
            if r.zeros(r.p, 14)
                && r.p.checked_add(12).is_some_and(|at| !objat(r, at))
                && r.p.checked_add(14).is_some_and(|at| objat(r, at))
            {
                14
            } else {
                12
            }
        } else {
            14
        };
        if short_form {
            l = FAV_SHORT_STRING_GAP;
        } else if ver_or(r, 99999) < 12000 {
            for l2 in [12_usize, 13, 14] {
                if r.zeros(r.p, l2) && r.p.checked_add(l2).is_some_and(|at| objat(r, at)) {
                    l = l2;
                    break;
                }
            }
            if r.p.checked_add(l).is_none_or(|at| !objat(r, at))
                && r.zeros(r.p, FAV_OLD_SKETCH_TAIL + 4)
                && r.p.checked_add(FAV_OLD_SKETCH_TAIL + 4).is_some_and(|at| {
                    r.pu16(at)
                        .is_ok_and(|count| (1..=FAV_SKETCH_GROUPS).contains(&count))
                })
            {
                // Twelve zero bytes before the sketch's settings word and group count.
                l = FAV_OLD_SKETCH_TAIL;
            }
        } else if r.p.checked_add(l).is_none_or(|at| !objat(r, at)) || !r.zeros(r.p, l) {
            if let Some(l2) = (FAV_TAIL_SHORTEST..l)
                .find(|&l2| r.zeros(r.p, l2) && r.p.checked_add(l2).is_some_and(|at| objat(r, at)))
            {
                l = l2;
            }
        }
        if matches!(r.ver, Some(10000 | 11000 | 12000))
            && fl & 0x8800 == 0x8800
            && r.zeros(r.p, FAV_VIEW_STRING_GAP)
            && r.p
                .checked_add(l)
                .is_none_or(|at| favblock(r, at).is_none())
            && r.p
                .checked_add(FAV_VIEW_STRING_GAP)
                .is_some_and(|at| favblock(r, at).is_some())
        {
            l = FAV_VIEW_STRING_GAP;
        }
        r.skip(l);
    }
    if fl & 0x8800 == 0x8800 {
        let Some(n) = favblock(r, r.p) else {
            return Err(bad(format!(
                "favourite handle view block {fl:#x} at +{}",
                r.p
            )));
        };
        r.skip(n);
    } else if let Some(n) = favblock(r, r.p) {
        r.skip(n);
    }
    Ok(list(s))
}

const FAV_FRAMES_WORD_MAX: u32 = 16;
/// The bytes of that u32 and the three zero bytes after it.
const FAV_FRAMES_WORD_LEAD: usize = 7;

/// Where the view frames of a favourite handle whose flag word `fl` is `1` end, when the reader's
/// position holds a small u32, three zero bytes and a pair of view frames.
fn word_view_frames_end(r: &Reader<'_>, fl: u32) -> Option<usize> {
    (fl == 1
        && r.pu32(r.p).is_ok_and(|w| w <= FAV_FRAMES_WORD_MAX)
        && r.p
            .checked_add(4)
            .is_some_and(|at| r.zeros(at, FAV_FRAMES_WORD_LEAD - 4)))
    .then(|| {
        r.p.checked_add(FAV_FRAMES_WORD_LEAD)
            .and_then(|at| view_frames_end(r, at))
    })
    .flatten()
}

/// The head of a favourite handle's short form: u32 `4` and i32 `-1`.
const FAV_SHORT_HEAD: [u8; 8] = [4, 0, 0, 0, 0xff, 0xff, 0xff, 0xff];
const FAV_SHORT_ZEROS: usize = 30;
const FAV_SHORT_TAIL: usize = 64;

/// A favourite handle's short form (a weld symbol's): u32 `4`, i32 `-1`, 30
/// zero bytes, a flag byte, twelve f64 (three when the flag is `0`), f64 `1`
/// and zero bytes up to the next object (none before its owner's block
/// tail); or the head and u32 `0` alone.
fn short_favhandle(r: &mut Reader<'_>) -> Res<Option<V>> {
    let start = r.p;
    let Some(bare) = start.checked_add(const { FAV_SHORT_HEAD.len() + 4 }) else {
        return Ok(None);
    };
    if r.eq(start, &FAV_SHORT_HEAD)
        && start
            .checked_add(FAV_SHORT_HEAD.len())
            .is_some_and(|at| r.zeros(at, 4))
        && objat(r, bare)
    {
        // The head and u32 `0`, with no frame.
        r.p = bare;
        return Ok(Some(V::map([("frame", V::None)])));
    }
    let Some(flag_at) = start.checked_add(const { FAV_SHORT_HEAD.len() + FAV_SHORT_ZEROS }) else {
        return Ok(None);
    };
    if !r.eq(start, &FAV_SHORT_HEAD)
        || !start
            .checked_add(FAV_SHORT_HEAD.len())
            .is_some_and(|at| r.zeros(at, FAV_SHORT_ZEROS))
    {
        return Ok(None);
    }
    let Some(from) = frame_end(r, flag_at) else {
        return Ok(None);
    };
    // Zero bytes up to the next object, or none before the owner's block
    // tail.
    let end = object_after_zeros(r, from, FAV_SHORT_TAIL).unwrap_or(from);
    r.p = flag_at;
    let values = frame(r, "favourite handle frame")?;
    r.p = end;
    Ok(Some(V::map([("frame", V::List(values))])))
}

/// The flag bit of a favourite handle whose tail holds five f64.
const FAV_VALUES_FLAG: u32 = 0x10;
const FAV_VALUES_AT: usize = 48;
const FAV_VALUES: usize = 5;
/// The zero bytes between those values and the handle's `CString`.
const FAV_VALUES_GAP: usize = 14;

const FAV_VIEW_REACH: usize = 64;
const FAV_PLACED_TAIL: usize = 30;
/// f64 `-1` and i32 `-1`, two bytes into a favourite handle's placed tail.
const FAV_PLACED_MARK: [u8; 12] = [0, 0, 0, 0, 0, 0, 0xf0, 0xbf, 0xff, 0xff, 0xff, 0xff];

/// The bytes of a view block before its frames: u32 `0`, u32 `8` and three zero bytes.
const DISPLAY_VIEW_HEAD: usize = 11;

/// The words before a pair of view frames: u32 `1` and u16 `0`.
const VIEW_FRAMES_HEAD: [u8; 6] = [1, 0, 0, 0, 0, 0];

const DISPLAY_VIEW_FRAMES: usize = 2;

pub(crate) fn view_block_end(r: &Reader<'_>, fp: usize) -> Option<usize> {
    if r.pu32(fp).ok()? != 0 || r.pu32(fp.checked_add(4)?).ok()? != 8 {
        return None;
    }
    view_frames_end(r, fp.checked_add(DISPLAY_VIEW_HEAD)?)
}

/// Where a pair of view frames at `at` ends: u32 `1`, u16 `0`, then each frame is a flag byte, twelve f64 (three
/// when the flag is `0`) and f64 `1`; a zero byte separates the frames.
pub(crate) fn view_frames_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    if !r.eq(at, &VIEW_FRAMES_HEAD) {
        return None;
    }
    let mut q = at.checked_add(VIEW_FRAMES_HEAD.len())?;
    for index in 0..DISPLAY_VIEW_FRAMES {
        if index != 0 {
            if r.byte(q).ok()? != 0 {
                return None;
            }
            q = q.checked_add(1)?;
        }
        q = frame_end(r, q)?;
    }
    Some(q)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{favblock, favhandle};
    use crate::test_support::carchive::{read_with, read_with_classes};
    use cadmpeg_test_support::bytes::push_fields;

    /// `docs/formats/sldprt.md`, "Dimension display objects": a view block ends with a zero byte
    /// and u32 `1` or `0`.
    #[test]
    fn a_view_block_ends_with_a_word_of_one_or_zero() {
        let block = |word: u32| {
            let mut bytes = Vec::new();
            push_fields(&mut bytes, "00*4");
            for _ in 0..9 {
                push_fields(&mut bytes, "f64:-1");
            }
            push_fields(&mut bytes, "00*8 01");
            for _ in 0..12 {
                push_fields(&mut bytes, "f64:0.5");
            }
            push_fields(&mut bytes, &format!("f64:1 00 u32:{word} 00*8"));
            let len = bytes.len() - 8;
            let read = read_with(&bytes, Some(12_000), |reader| favblock(reader, 0));
            (read, len)
        };
        for word in [0, 1] {
            let (read, len) = block(word);
            assert_eq!(read, Some(len), "{word}");
        }
        assert_eq!(block(2).0, None);
    }

    /// `docs/formats/sldprt.md`, "Dimension display objects": below `swVersion` 11000 a zero flag
    /// word has 42 zero bytes after it before an object list of one or more objects.
    #[test]
    fn a_zero_flag_word_before_11000_has_42_bytes_before_an_object_list() {
        const EMPTY: &str = "ff fe ff 00";
        let after_flag = |version: u32, count: u16| {
            let mut bytes = Vec::new();
            push_fields(
                &mut bytes,
                &format!("00*206 {EMPTY} {EMPTY} {EMPTY} {EMPTY} 00*92 {EMPTY} {EMPTY}"),
            );
            push_fields(&mut bytes, &format!("00*12 {EMPTY} 00*40 u32:0"));
            let flag_end = bytes.len();
            push_fields(&mut bytes, "00*42 01 80");
            bytes.extend(count.to_le_bytes());
            push_fields(&mut bytes, "02 80 00*16");
            let known = HashMap::from([(1, "suObList".into()), (2, "moCompFace_c".into())]);
            read_with_classes(&bytes, known, 3, Some(version), |reader| {
                favhandle(reader).map(|_| reader.p - flag_end)
            })
        };
        for version in [9000, 10000] {
            assert_eq!(after_flag(version, 1), Ok(42), "{version}");
        }
        assert_ne!(after_flag(9000, 0), Ok(42));
    }
    /// `docs/formats/sldprt.md`, "Dimension display objects": files of `swVersion` 20000 write four
    /// zero bytes before the flag word, whatever follows the handle.
    #[test]
    fn four_zero_bytes_stand_before_the_flag_word_at_20000() {
        const EMPTY: &str = "ff fe ff 00";
        const VIEW: &str = "01 00*80 18 00 00 00";
        let after_strings = |version: u32, owner: &str, fields: &str| {
            let mut bytes = Vec::new();
            push_fields(
                &mut bytes,
                &format!("00*206 {EMPTY} {EMPTY} {EMPTY} {EMPTY} 00*92 {EMPTY} {EMPTY}"),
            );
            push_fields(&mut bytes, &format!("00*12 {EMPTY} 00*40 {EMPTY}"));
            let strings_end = bytes.len();
            push_fields(&mut bytes, &format!("{fields} 01 80 00*64"));
            let known = HashMap::from([(1, "moLineRef_w".into())]);
            read_with_classes(&bytes, known, 2, Some(version), |reader| {
                reader.open.push((owner.into(), 0));
                favhandle(reader).map(|_| reader.p - strings_end)
            })
        };
        let circular = "moCirPattern_c";
        let linear = "moLPattern_c";
        // The view block of an angle dimension, and u16 `0` before the axis of a circular pattern.
        let led = format!("00*4 u32:65536 {VIEW} 00*2");
        let plain = format!("u32:65536 {VIEW} 00*2");
        assert_eq!(after_strings(20_000, circular, &led), Ok(93));
        assert_eq!(after_strings(20_000, circular, &plain), Ok(89));
        assert_eq!(after_strings(19_000, circular, &plain), Ok(89));
        assert_ne!(after_strings(19_000, circular, &led), Ok(93));
        // A view block that opens with a byte `0`, told by its unit vector.
        for (axis, end) in [
            ("f64:0 f64:0.6 f64:-0.8", Some(93)),
            ("f64:0 f64:0.6 f64:-0.6", None),
        ] {
            let led = format!("00*4 u32:65537 00 {axis} 00*56 1b 00 00 00 00*2");
            let read = after_strings(20_000, circular, &led);
            assert_eq!(read.ok().filter(|&at| at == 93), end, "{axis}");
        }
        // A zero flag word and a string that the next object follows.
        let led = format!("00*4 u32:0 00*6 {EMPTY} 00*28");
        let plain = format!("u32:0 00*6 {EMPTY} 00*28");
        assert_eq!(after_strings(20_000, "moDisplayDim_c", &led), Ok(46));
        assert_eq!(after_strings(20_000, "moDisplayDim_c", &plain), Ok(42));
        assert_eq!(after_strings(19_000, "moDisplayDim_c", &plain), Ok(42));
        assert_ne!(after_strings(19_000, "moDisplayDim_c", &led), Ok(46));
        // A zero flag word and the reverse flags of a linear pattern, before its first direction.
        for flags in ["00*4", "01 00 00 00", "01 01 00 00"] {
            let led = format!("00*4 u32:0 00*50 {flags} 00*2");
            let plain = format!("u32:0 00*50 {flags} 00*2");
            assert_eq!(after_strings(20_000, linear, &led), Ok(58), "{flags}");
            assert_eq!(after_strings(20_000, linear, &plain), Ok(54), "{flags}");
            assert_eq!(after_strings(19_000, linear, &plain), Ok(54), "{flags}");
        }
    }
}
