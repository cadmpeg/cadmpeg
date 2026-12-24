//! The favourite handle (`moFavoriteHandle_c`): a dimension's display
//! placement, its strings, and the tail and view block its flag word selects.

use super::super::reader::{bad, Reader, Res, V};
use super::feature::dimension::{display_object_at, DISPLAY};
use super::feature::extrusion_block::EXTRUSION_OVERLAP_VERSION;
use super::feature::{
    before_named_string, f64s, fill_rings_at, is76, isclass, list, objat, ver_or, FFFEFF, SUOBLIST,
};
use crate::layout::extrusion_start_block as extrusion_block;
use crate::layout::favourite_drafted_block_lead as drafted_lead;
/// `favblock`: the length of a dimension's view block at `p`.
pub(crate) fn favblock(reader: &Reader<'_>, pos: usize) -> Option<usize> {
    let second = reader.b;
    if pos + 122 > second.len()
        || !(reader.zeros(pos, 4) || reader.eq(pos, &[1, 0, 0, 0]))
        || !reader.zeros(pos + 76, 8)
        || second[pos + 84] > 1
    {
        return None;
    }
    let count = if second[pos + 84] != 0 { 12 } else { 3 };
    let at = pos + 85 + 8 * count;
    if at + 13 > second.len()
        || reader.pf64(at).ok()? != 1.0
        || !reader.eq(at + 8, &[0, 1, 0, 0, 0])
    {
        return None;
    }
    Some(at + 13 - pos)
}

/// The most bytes after a favourite handle's zero flag word before the next object.
const FAV_FLAG_BYTES: usize = 4;
/// The zero bytes after a pre-12000 favourite handle's bit-7 string when its sketch's settings
/// follow.
const FAV_OLD_SKETCH_TAIL: usize = 12;
/// The most groups a sketch's settings count.
const FAV_SKETCH_GROUPS: u16 = 256;
/// The zero bytes before a favourite handle's bit-7 string.
const FAV_STRING_LEAD: usize = 52;
/// The most zero bytes before that string.
const FAV_STRING_REACH: usize = 160;
/// The fewest zero bytes after that string before the next object.
const FAV_TAIL_SHORTEST: usize = 8;

/// The first `swVersion` whose favourite handle writes twelve bytes, a third `CString` and a
/// block after its second group of strings.
const FAV_THIRD_GROUP_VERSION: u32 = 9000;

/// The first `swVersion` whose favourite handle writes a `CString` after its last 40 bytes.
const FAVOURITE_LAST_STRING_VERSION: u32 = 11000;

/// The flag word of a favourite handle that writes zero bytes and an empty name after it.
const FAV_ZERO_NAME_FLAG: u32 = 6;
/// The fewest zero bytes after that flag word before the name.
const FAV_ZERO_NAME_LEAD: usize = 96;
/// The most zero bytes after that flag word before the name.
const FAV_ZERO_NAME_REACH: usize = 128;
/// The zero bytes after that name before the next object.
const FAV_ZERO_NAME_TAIL: usize = 12;

/// The bytes after a zero flag word before a display object that follows the handle, in a file
/// whose `swVersion` is below [`FAVOURITE_LAST_STRING_VERSION`].
const FAV_OLD_DISPLAY_TAIL: usize = 42;
/// The zero bytes that open the 42 bytes of [`FAV_OLD_DISPLAY_TAIL`].
const FAV_OLD_DISPLAY_ZEROS: usize = 36;

/// The flag bit of a favourite handle's word that announces the handle's view block.
const FAV_VIEW_BLOCK: u32 = 0x1_0000;

/// The first `swVersion` whose favourite handle writes four zero bytes before a flag word with
/// bit 7 set.
const FAV_LED_FLAG_VERSION: u32 = 20000;
/// The bytes of a favourite handle's flag word, and of the zero bytes that can lead it.
const FAV_FLAG_WORD: usize = 4;
/// The bytes between a flag word with bit 7 set and the lead of the string it announces.
const FAV_FLAGGED_TAIL: usize = 50;

/// Whether four zero bytes stand before a flag word that has bit 7 set, told by the string that
/// the flag announces.
fn led_string_flag(r: &Reader<'_>) -> bool {
    let word = r.p + FAV_FLAG_WORD;
    ver_or(r, 0) >= FAV_LED_FLAG_VERSION
        && r.zeros(r.p, FAV_FLAG_WORD)
        && r.pu32(word).is_ok_and(|flag| flag & 0x80 != 0)
        && r.eq(
            word + FAV_FLAG_WORD + FAV_FLAGGED_TAIL + FAV_STRING_LEAD,
            &FFFEFF,
        )
}

/// The distance from the end of a favourite handle's flag word to a display object that follows it directly, when the
/// handle's view block is not written.
const FAV_NEAR_DISPLAY: usize = 30;

/// The bytes a favourite handle writes after its third `CString`, before its flag word.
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
        || (before_named_string(r) && r.pu32(r.p + FAV_SHORT_BLOCK).is_ok_and(|word| word != 0))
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
        && r.pu16(at + 2).is_ok_and(|count| count > 0)
        && objat(r, at + 4)
}

/// `moFavoriteHandle_c`.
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
    if r.trace.len() > 1 && r.trace[r.trace.len() - 2].class.ends_with("PattCnt_c") {
        return Ok(list(s));
    }
    if r.trace.len() > 1
        && &*r.trace[r.trace.len() - 2].class == "moSkDimHandleSpline_c"
        && objat(r, r.p + 8)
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
    if r.eq(r.p, &[0, 0]) && objat(r, r.p + 2) {
        r.skip(2);
        return Ok(list(s));
    }
    for l in [54_usize, 52, 50] {
        if r.zeros(r.p, l) && is76(r, r.p + l) {
            r.skip(l);
            return Ok(list(s));
        }
    }
    let block = r.p + drafted_lead::BLOCK_LEAD;
    if version == EXTRUSION_OVERLAP_VERSION
        && r.zeros(r.p, drafted_lead::WORD)
        && r.eq(block, &drafted_lead::BLOCK_LEAD_VALUE)
        && objat(r, block + extrusion_block::POINTER_SLOT)
    {
        // A zero flag word, 36 zero bytes and a u32 before a drafted extrusion block whose
        // pointer slot holds an object.
        r.p = block;
        return Ok(list(s));
    }
    if fill_rings_at(r, r.p) {
        // A fill pattern's ring block follows the last dimension's handle at
        // once.
        return Ok(list(s));
    }
    if led_string_flag(r) {
        r.skip(FAV_FLAG_WORD);
    }
    let fl = r.u32()?;
    if let Some(name) = (r.p + FAV_ZERO_NAME_LEAD..r.p + FAV_ZERO_NAME_REACH).find(|&q| {
        fl == FAV_ZERO_NAME_FLAG
            && r.zeros(r.p, q - r.p)
            && r.eq(q, &[0xff, 0xfe, 0xff, 0])
            && r.zeros(q + 4, FAV_ZERO_NAME_TAIL)
    }) {
        // Zero bytes and an empty name, then zero bytes before the next object or the owner's
        // fields.
        r.p = name;
        s.push(V::from(r.cstring()?));
        if objat(r, r.p + FAV_ZERO_NAME_TAIL) {
            r.skip(FAV_ZERO_NAME_TAIL);
        }
        return Ok(list(s));
    }
    if fl == 0 && r.p + 8 <= r.len() && r.pu32(r.p)? == 8 && r.pu32(r.p + 4)? == 0x0100_0000 {
        // A view block follows; a top-level display dimension consumes it (`displaydim`).
        r.favflag = Some(r.p - 4);
    }
    if (fl == 0 && objat(r, r.p)) || isclass(r, r.p, DISPLAY)? {
        return Ok(list(s));
    }
    if fl & FAV_VIEW_BLOCK != 0 && display_object_at(r, r.p + FAV_NEAR_DISPLAY)? {
        r.skip(FAV_NEAR_DISPLAY);
        return Ok(list(s));
    }
    if let Some(z) = (fl == 0)
        .then(|| (1..=FAV_FLAG_BYTES).find(|&z| objat(r, r.p + z)))
        .flatten()
    {
        // A few bytes after the zero flag word before the next object.
        s.push(V::Bytes(r.slice(r.p, z).to_vec()));
        r.skip(z);
        return Ok(list(s));
    }
    let name_at = r.p + FAV_VALUES_AT + 8 * FAV_VALUES + FAV_VALUES_GAP;
    if fl & FAV_VALUES_FLAG != 0
        && fl & 0x80 == 0
        && r.zeros(r.p, FAV_VALUES_AT)
        && r.eq(name_at, &FFFEFF)
    {
        // Zero bytes, five f64, zero bytes and a `CString`, then zero bytes up
        // to the next object.
        r.skip(FAV_VALUES_AT);
        let values = f64s(r, FAV_VALUES)?;
        r.p = name_at;
        s.push(V::from(r.cstring()?));
        let Some(z) = (0..=FAV_TAIL_SHORTEST * 2).find(|&z| r.zeros(r.p, z) && objat(r, r.p + z))
        else {
            return Err(bad(format!("favourite handle values tail at +{}", r.p)));
        };
        r.skip(z);
        s.push(V::List(values));
        return Ok(list(s));
    }
    if let Some(end) = word_view_frames_end(r, fl) {
        // A small u32, three zero bytes and a pair of view frames.
        r.p = end;
        return Ok(list(s));
    }
    if fl & 0x80 == 0 && r.eq(r.p + 2, &FAV_PLACED_MARK) && objat(r, r.p + FAV_PLACED_TAIL) {
        r.skip(FAV_PLACED_TAIL);
        return Ok(list(s));
    }
    if fl & 0x80 == 0 && r.eq(r.p + 2, &FAV_PLACED_MARK) {
        if let Some(end) = (r.p + FAV_PLACED_TAIL..r.p + FAV_PLACED_TAIL + FAV_VIEW_REACH)
            .find_map(|q| view_frames_end(r, q))
        {
            // The placed tail, words and the view frames.
            r.p = end;
            return Ok(list(s));
        }
    }
    if fl & 0x10080 == 0 && r.zeros(r.p, 6) && r.eq(r.p + 6, &FFFEFF) {
        let q = r.p;
        r.skip(6);
        s.push(V::from(r.cstring()?));
        if objat(r, r.p + 28) {
            r.skip(28);
            return Ok(list(s));
        }
        let reference = r.pu16(r.p + 28)?;
        if reference != 0 && reference & 0x8000 == 0 && objat(r, r.p + 30) {
            r.skip(28);
            r.ptr(None)?;
            return Ok(list(s));
        }
        r.p = q;
    }
    let l = if ver_or(r, 99999) < 15000 && fl & 0x10080 == 0 {
        46
    } else {
        50
    };
    let short = if fl == 0
        && ver_or(r, 99999) < FAVOURITE_LAST_STRING_VERSION
        && r.zeros(r.p, FAV_OLD_DISPLAY_TAIL)
        && object_list_at(r, r.p + FAV_OLD_DISPLAY_TAIL)
    {
        // The list's first entry stands four bytes after its tag, where the longer tail ends.
        Some(FAV_OLD_DISPLAY_TAIL)
    } else if fl & 0x10080 == 0 && !objat(r, r.p + l) {
        [28_usize, 30]
            .into_iter()
            .find(|&k| objat(r, r.p + k))
            .or_else(|| (fl == 0 && r.zeros(r.p, l + 1) && objat(r, r.p + l + 1)).then_some(l + 1))
            .or_else(|| {
                (fl == 0
                    && ver_or(r, 99999) < FAVOURITE_LAST_STRING_VERSION
                    && r.zeros(r.p, FAV_OLD_DISPLAY_ZEROS)
                    && isclass(r, r.p + FAV_OLD_DISPLAY_TAIL, DISPLAY).unwrap_or(false))
                .then_some(FAV_OLD_DISPLAY_TAIL)
            })
    } else {
        None
    };
    // Files of `swVersion` 20000 write four more zero bytes before the next object.
    let later = (ver_or(r, 0) >= 20000
        && fl & 0x10080 == 0
        && !objat(r, r.p + l)
        && r.zeros(r.p + l, 4)
        && objat(r, r.p + l + 4))
    .then_some(l + 4);
    let tail = short.or(later).unwrap_or(l);
    if r.p + tail > r.len() && r.zeros(r.p, r.len() - r.p) {
        // The handle is the stream's last object.
        r.p = r.len();
        return Ok(list(s));
    }
    r.skip(tail);
    if fl & 0x10000 != 0 {
        r.skip(35);
        if fl & 1 != 0 && r.eq(r.p, &[0, 0, 0, 0, 0xff, 0xfe, 0xff]) {
            r.skip(4);
            s.push(V::from(r.cstring()?));
        } else if fl & 1 != 0 && r.byte(r.p)? == 1 && objat(r, r.p + 1) {
            // The view fields of a flag with bit 0 can end with byte `1`
            // before the next object.
            r.skip(1);
            return Ok(list(s));
        }
    }
    if fl & 0x80 != 0 {
        let lead = if r.eq(r.p + FAV_STRING_LEAD, &[0xff, 0xfe, 0xff]) {
            FAV_STRING_LEAD
        } else {
            (FAV_STRING_LEAD..FAV_STRING_REACH)
                .find(|&n| r.zeros(r.p, n) && r.eq(r.p + n, &[0xff, 0xfe, 0xff]))
                .unwrap_or(FAV_STRING_LEAD)
        };
        r.skip(lead);
        s.push(V::from(r.cstring()?));
        let mut l = if ver_or(r, 0) >= 16000 || r.ver.is_none() {
            18
        } else if (13000..14000).contains(&ver_or(r, 0)) {
            if r.zeros(r.p, 14) && !objat(r, r.p + 12) && objat(r, r.p + 14) {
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
                if r.zeros(r.p, l2) && objat(r, r.p + l2) {
                    l = l2;
                    break;
                }
            }
            if !objat(r, r.p + l)
                && r.zeros(r.p, FAV_OLD_SKETCH_TAIL + 4)
                && r.pu16(r.p + FAV_OLD_SKETCH_TAIL + 4)
                    .is_ok_and(|count| (1..=FAV_SKETCH_GROUPS).contains(&count))
            {
                // Twelve zero bytes before the sketch's settings word and group count.
                l = FAV_OLD_SKETCH_TAIL;
            }
        } else if !objat(r, r.p + l) || !r.zeros(r.p, l) {
            if let Some(l2) =
                (FAV_TAIL_SHORTEST..l).find(|&l2| r.zeros(r.p, l2) && objat(r, r.p + l2))
            {
                l = l2;
            }
        }
        if matches!(r.ver, Some(10000 | 11000 | 12000))
            && fl & 0x8800 == 0x8800
            && r.zeros(r.p, FAV_VIEW_STRING_GAP)
            && favblock(r, r.p + l).is_none()
            && favblock(r, r.p + FAV_VIEW_STRING_GAP).is_some()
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

/// The largest u32 before the view frames of a favourite handle whose flag word is `1`.
const FAV_FRAMES_WORD_MAX: u32 = 16;
/// The bytes of that u32 and the three zero bytes after it.
const FAV_FRAMES_WORD_LEAD: usize = 7;

/// Where the view frames of a favourite handle whose flag word `fl` is `1` end, when the reader's
/// position holds a small u32, three zero bytes and a pair of view frames.
fn word_view_frames_end(r: &Reader<'_>, fl: u32) -> Option<usize> {
    (fl == 1
        && r.pu32(r.p).is_ok_and(|w| w <= FAV_FRAMES_WORD_MAX)
        && r.zeros(r.p + 4, FAV_FRAMES_WORD_LEAD - 4))
    .then(|| view_frames_end(r, r.p + FAV_FRAMES_WORD_LEAD))
    .flatten()
}

/// The head of a favourite handle's short form: u32 `4` and i32 `-1`.
const FAV_SHORT_HEAD: [u8; 8] = [4, 0, 0, 0, 0xff, 0xff, 0xff, 0xff];
/// The zero bytes after that head before the frame flag.
const FAV_SHORT_ZEROS: usize = 30;
/// The most zero bytes after the short form's scale before the next object.
const FAV_SHORT_TAIL: usize = 64;

/// A favourite handle's short form (a weld symbol's): u32 `4`, i32 `-1`, 30
/// zero bytes, a flag byte, twelve f64 (three when the flag is `0`), f64 `1`
/// and zero bytes up to the next object (none before its owner's block
/// tail); or the head and u32 `0` alone.
fn short_favhandle(r: &mut Reader<'_>) -> Res<Option<V>> {
    let start = r.p;
    let bare = start + FAV_SHORT_HEAD.len() + 4;
    if r.eq(start, &FAV_SHORT_HEAD) && r.zeros(start + FAV_SHORT_HEAD.len(), 4) && objat(r, bare) {
        // The head and u32 `0`, with no frame.
        r.p = bare;
        return Ok(Some(V::map([("frame", V::None)])));
    }
    let flag_at = start + FAV_SHORT_HEAD.len() + FAV_SHORT_ZEROS;
    if !r.eq(start, &FAV_SHORT_HEAD)
        || !r.zeros(start + FAV_SHORT_HEAD.len(), FAV_SHORT_ZEROS)
        || r.byte(flag_at)? > 1
    {
        return Ok(None);
    }
    let count = if r.byte(flag_at)? != 0 { 12 } else { 3 };
    let scale_at = flag_at + 1 + 8 * count;
    if r.pf64(scale_at)? != 1.0 {
        return Ok(None);
    }
    let from = scale_at + 8;
    // Zero bytes up to the next object, or none before the owner's block
    // tail.
    let z = (0..=FAV_SHORT_TAIL)
        .find(|&z| r.zeros(from, z) && objat(r, from + z))
        .unwrap_or(0);
    r.p = flag_at + 1;
    let values = f64s(r, count)?;
    r.p = from + z;
    Ok(Some(V::map([("frame", V::List(values))])))
}

/// The flag bit of a favourite handle whose tail holds five f64.
const FAV_VALUES_FLAG: u32 = 0x10;
/// The zero bytes before those values.
const FAV_VALUES_AT: usize = 48;
/// The values a favourite handle's tail holds under that flag.
const FAV_VALUES: usize = 5;
/// The zero bytes between those values and the handle's `CString`.
const FAV_VALUES_GAP: usize = 14;

/// How far after a favourite handle's placed tail its view frames can start.
const FAV_VIEW_REACH: usize = 64;
/// The bytes of a favourite handle's placed tail after its flag word.
const FAV_PLACED_TAIL: usize = 30;
/// f64 `-1` and i32 `-1`, two bytes into a favourite handle's placed tail.
const FAV_PLACED_MARK: [u8; 12] = [0, 0, 0, 0, 0, 0, 0xf0, 0xbf, 0xff, 0xff, 0xff, 0xff];

/// The bytes of a view block before its frames: u32 `0`, u32 `8` and three zero bytes.
const DISPLAY_VIEW_HEAD: usize = 11;

/// The words before a pair of view frames: u32 `1` and u16 `0`.
const VIEW_FRAMES_HEAD: [u8; 6] = [1, 0, 0, 0, 0, 0];

/// The frames of a view block.
const DISPLAY_VIEW_FRAMES: usize = 2;

/// Where the frames of a nested display dimension's view block at `fp` end.
pub(crate) fn view_block_end(r: &Reader<'_>, fp: usize) -> Option<usize> {
    if r.pu32(fp).ok()? != 0 || r.pu32(fp + 4).ok()? != 8 {
        return None;
    }
    view_frames_end(r, fp + DISPLAY_VIEW_HEAD)
}

/// Where a pair of view frames at `at` ends: u32 `1`, u16 `0`, then each frame is a flag byte, twelve f64 (three
/// when the flag is `0`) and f64 `1`; a zero byte separates the frames.
pub(crate) fn view_frames_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    if !r.eq(at, &VIEW_FRAMES_HEAD) {
        return None;
    }
    let mut q = at + VIEW_FRAMES_HEAD.len();
    for frame in 0..DISPLAY_VIEW_FRAMES {
        if frame != 0 {
            if r.byte(q).ok()? != 0 {
                return None;
            }
            q += 1;
        }
        let flag = r.byte(q).ok()?;
        if flag > 1 {
            return None;
        }
        let count = if flag != 0 { 12 } else { 3 };
        let scale = q + 1 + 8 * count;
        if r.pf64(scale).ok()? != 1.0 {
            return None;
        }
        q = scale + 8;
    }
    Some(q)
}

#[cfg(test)]
mod tests;
